use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use fluxemu_frontend::{FrontendCore, Platform, SessionId};
use fluxemu_identity::{PlayerId, Profile};
use fluxemu_program::Manifest;
use fluxemu_runtime::{ResourcePath, machine::Machine};
use tokio::sync::mpsc;

use super::{AbortOnDrop, Lobby, LobbyNotice, Phase, finish_rollback, reset_session_settings};
use crate::{
    frontend::{attach, load_snapshot, machine_identity, runs_program},
    lobby::{DeviceOwner, LobbyCommand, LobbyEvent, ProgramRun, ProgramStart, UnavailableReason},
    machine_identity::ProgramDescriptor,
    session::{Role, Session, Settings},
    stream::StreamConnection,
    transport::BoxedConnection,
};

pub(super) enum GuestProgramState {
    None,
    WaitingLibrary(ProgramStart),
    Launching {
        start: ProgramStart,
        previous_machine: Option<Arc<Machine>>,
    },
    Running {
        run: ProgramRun,
        machine: Arc<Machine>,
        assigned_device: Option<ResourcePath>,
        session: Arc<Mutex<Session>>,
    },
}

impl GuestProgramState {
    fn run(&self) -> Option<ProgramRun> {
        match self {
            Self::None => None,
            Self::WaitingLibrary(start) | Self::Launching { start, .. } => Some(start.run),
            Self::Running { run, .. } => Some(*run),
        }
    }
}

pub(super) struct GuestLobby {
    pub(super) peer: PlayerId,
    pub(super) peer_profile: Profile,
    pub(super) commands: mpsc::UnboundedSender<LobbyCommand>,
    pub(super) events: mpsc::UnboundedReceiver<LobbyEvent>,
    pub(super) _task: AbortOnDrop,
    pub(super) program: GuestProgramState,
    pub(super) device_assignments: BTreeMap<ResourcePath, DeviceOwner>,
}

impl Lobby {
    pub(super) fn enter_guest_lobby<P: Platform>(
        &mut self,
        core: &FrontendCore<P>,
        connection: StreamConnection<BoxedConnection>,
    ) {
        let peer = connection.peer;
        let peer_profile = connection.peer_profile;
        let (commands, events, task) = self.spawn_lobby_stream(core, peer, connection.stream);

        self.phase = Phase::Joined(Box::new(GuestLobby {
            peer,
            peer_profile,
            commands,
            events,
            _task: task,
            program: GuestProgramState::None,
            device_assignments: BTreeMap::new(),
        }));
    }

    pub(super) fn poll_guest_lobby<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        lobby: &mut GuestLobby,
    ) -> bool {
        while let Ok(event) = lobby.events.try_recv() {
            match event {
                LobbyEvent::StartProgram(start) => {
                    self.handle_guest_start_program(core, session_id, lobby, start);
                }
                LobbyEvent::AssignDevice { run, device } => match &mut lobby.program {
                    GuestProgramState::WaitingLibrary(start)
                    | GuestProgramState::Launching { start, .. }
                        if start.run == run =>
                    {
                        start.assigned_device = device;
                    }
                    GuestProgramState::Running {
                        run: running,
                        assigned_device,
                        session,
                        ..
                    } if *running == run => {
                        *assigned_device = device.clone();
                        core.control_guest_input_device(session_id, device.clone());
                        session.lock().unwrap().set_local_devices(device);
                    }
                    _ => {}
                },
                LobbyEvent::DeviceAssignments { run, assignments } => {
                    if lobby.program.run() == Some(run) {
                        lobby.device_assignments = assignments;
                    }
                }
                LobbyEvent::StopProgram { run } => {
                    if lobby.program.run() == Some(run) {
                        finish_rollback(core, session_id);
                        lobby.program = GuestProgramState::None;
                        lobby.device_assignments.clear();
                    }
                }
                LobbyEvent::Rejected(reason) => {
                    finish_rollback(core, session_id);
                    self.notice = Some(LobbyNotice::Rejected(reason));

                    return false;
                }
                LobbyEvent::Disconnected(result) => {
                    finish_rollback(core, session_id);
                    self.notice = Some(match result {
                        Ok(()) => LobbyNotice::PeerLeft,
                        Err(error) => LobbyNotice::Error(error.to_string()),
                    });

                    return false;
                }
                LobbyEvent::ProgramUnavailable { .. } => {}
            }
        }

        let session_failure = match &lobby.program {
            GuestProgramState::Running { run, session, .. } => session
                .try_lock()
                .ok()
                .and_then(|guard| guard.failure().map(|failure| (*run, failure.to_string()))),
            _ => None,
        };

        if let Some((run, reason)) = session_failure {
            finish_rollback(core, session_id);
            let _ = lobby.commands.send(LobbyCommand::ProgramUnavailable {
                run,
                reason: UnavailableReason::Desynced(reason.clone()),
            });
            lobby.program = GuestProgramState::None;
            self.notice = Some(LobbyNotice::Error(reason));
        }

        self.sync_guest_machine(core, session_id, lobby);

        true
    }

    fn handle_guest_start_program<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        lobby: &mut GuestLobby,
        start: ProgramStart,
    ) {
        let running_machine = match std::mem::replace(&mut lobby.program, GuestProgramState::None) {
            GuestProgramState::Running { machine, .. } => Some(machine),
            _ => None,
        };

        finish_rollback(core, session_id);
        lobby.device_assignments.clear();
        self.notice = None;

        if let Some(machine) = running_machine
            && core
                .machine(session_id)
                .is_some_and(|current| Arc::ptr_eq(current, &machine))
            && runs_program(&machine, &start.program)
        {
            core.set_saves_enabled(session_id, false);
            self.attach_guest_machine(core, session_id, lobby, start, machine);
        } else if let Some(manifest) = find_matching_manifest(core, &start.program) {
            launch_guest_manifest(core, session_id, lobby, start, manifest);
        } else if core.is_library_scanning() {
            lobby.program = GuestProgramState::WaitingLibrary(start);
        } else {
            self.report_unavailable(lobby, &start, UnavailableReason::NotInLibrary);
            lobby.program = GuestProgramState::None;
        }
    }

    fn report_unavailable(
        &mut self,
        lobby: &GuestLobby,
        start: &ProgramStart,
        reason: UnavailableReason,
    ) {
        let _ = lobby.commands.send(LobbyCommand::ProgramUnavailable {
            run: start.run,
            reason,
        });
        self.notice = Some(LobbyNotice::ProgramNotInLibrary(
            start.program.title.clone(),
        ));
    }

    fn sync_guest_machine<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        lobby: &mut GuestLobby,
    ) {
        match std::mem::replace(&mut lobby.program, GuestProgramState::None) {
            GuestProgramState::WaitingLibrary(start) => {
                if let Some(manifest) = find_matching_manifest(core, &start.program) {
                    launch_guest_manifest(core, session_id, lobby, start, manifest);
                } else if core.is_library_scanning() {
                    (self.on_wake)();
                    lobby.program = GuestProgramState::WaitingLibrary(start);
                } else {
                    self.report_unavailable(lobby, &start, UnavailableReason::NotInLibrary);
                }
            }
            GuestProgramState::Launching {
                start,
                previous_machine,
            } => {
                let started = core.machine(session_id).filter(|machine| {
                    previous_machine
                        .as_ref()
                        .is_none_or(|previous| !Arc::ptr_eq(previous, machine))
                });

                if let Some(machine) = started.cloned() {
                    self.attach_guest_machine(core, session_id, lobby, start, machine);
                } else if !core.is_initializing_machine(session_id) {
                    reset_session_settings(core, session_id);
                    self.report_unavailable(lobby, &start, UnavailableReason::LaunchFailed);
                } else {
                    (self.on_wake)();

                    lobby.program = GuestProgramState::Launching {
                        start,
                        previous_machine,
                    };
                }
            }
            GuestProgramState::Running {
                run,
                machine,
                assigned_device,
                session,
            } => {
                let machine_replaced = core
                    .machine(session_id)
                    .is_none_or(|current| !Arc::ptr_eq(current, &machine));

                if machine_replaced {
                    finish_rollback(core, session_id);
                    let _ = lobby.commands.send(LobbyCommand::StopProgram { run });
                    self.notice = Some(LobbyNotice::MachineReplaced);
                } else {
                    lobby.program = GuestProgramState::Running {
                        run,
                        machine,
                        assigned_device,
                        session,
                    };
                }
            }
            GuestProgramState::None => {}
        }
    }

    fn attach_guest_machine<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        lobby: &mut GuestLobby,
        start: ProgramStart,
        machine: Arc<Machine>,
    ) {
        core.set_start_paused(session_id, false);

        if let Err(error) = load_snapshot(&machine, &start.initial_snapshot.data) {
            finish_rollback(core, session_id);
            let _ = lobby.commands.send(LobbyCommand::ProgramUnavailable {
                run: start.run,
                reason: UnavailableReason::LoadFailed(error.to_string()),
            });
            self.notice = Some(LobbyNotice::Error(error.to_string()));

            return;
        }

        core.control_guest_input_device(session_id, start.assigned_device.clone());

        let Some(identity) = machine_identity(&machine) else {
            finish_rollback(core, session_id);
            let _ = lobby.commands.send(LobbyCommand::ProgramUnavailable {
                run: start.run,
                reason: UnavailableReason::NoProgram,
            });
            self.notice = Some(LobbyNotice::NoProgram);

            return;
        };

        let mut rollback_session = Session::new_at(
            Settings::default(),
            identity,
            Role::Guest,
            start.assigned_device.clone(),
            Some(start.initial_snapshot),
        );
        rollback_session.raise_confirmed(start.confirmed);
        rollback_session.add_peer(lobby.peer);
        let session = Arc::new(Mutex::new(rollback_session));

        if let Err(error) = attach(core, session_id, Role::Guest, session.clone()) {
            finish_rollback(core, session_id);
            self.notice = Some(LobbyNotice::Error(error.to_string()));

            return;
        }

        let _ = lobby.commands.send(LobbyCommand::AttachProgram {
            run: start.run,
            session: session.clone(),
        });

        core.resume_machine(session_id);

        lobby.program = GuestProgramState::Running {
            run: start.run,
            machine,
            assigned_device: start.assigned_device,
            session,
        };
    }
}

fn find_matching_manifest<P: Platform>(
    core: &FrontendCore<P>,
    program: &ProgramDescriptor,
) -> Option<Manifest> {
    core.library()
        .find(|entry| {
            entry.manifest.id.system == program.system
                && entry.manifest.files.len() == program.roms.len()
                && program.roms.iter().all(|(slot, rom_id)| {
                    entry
                        .manifest
                        .files
                        .get(slot)
                        .is_some_and(|file| file.rom_id == *rom_id)
                })
        })
        .map(|entry| entry.manifest.clone())
}

fn launch_guest_manifest<P: Platform>(
    core: &mut FrontendCore<P>,
    session_id: SessionId,
    lobby: &mut GuestLobby,
    start: ProgramStart,
    manifest: Manifest,
) {
    let previous_machine = core.machine(session_id).cloned();

    core.set_start_paused(session_id, true);
    core.set_saves_enabled(session_id, false);
    core.launch_program(session_id, manifest);

    lobby.program = GuestProgramState::Launching {
        start,
        previous_machine,
    };
}
