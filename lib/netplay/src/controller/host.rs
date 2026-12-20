use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use fluxemu_frontend::{FrontendCore, Platform, SessionId};
use fluxemu_identity::{PlayerId, Profile};
use fluxemu_runtime::{ResourcePath, machine::Machine};
use tokio::sync::{Semaphore, mpsc};

use super::{AbortOnDrop, Lobby, LobbyNotice, Phase, finish_rollback, sorted_devices_for};
use crate::{
    frontend::{attach, machine_identity, program_descriptor},
    lobby::{
        DeviceOwner, LobbyCommand, LobbyEvent, ProgramRun, ProgramStart, RejectReason,
        UnavailableReason, serve_lobby,
    },
    machine_identity::ProgramDescriptor,
    session::{Desynced, Role, RollbackError, Session, Settings, capture_snapshot},
    stream::{StreamConnection, StreamError, accept_connection},
    transport::{
        BoxedConnection, BoxedListener, FrameLimit, MAX_HANDSHAKE_FRAME_LENGTH, PeerAddress,
    },
};

pub(super) struct HostProgram {
    pub(super) run: ProgramRun,
    pub(super) machine: Arc<Machine>,
    pub(super) descriptor: ProgramDescriptor,
    pub(super) session: Arc<Mutex<Session>>,
}

pub(super) struct GuestEntry {
    pub(super) peer_address: PeerAddress,
    pub(super) profile: Profile,
    pub(super) commands: mpsc::UnboundedSender<LobbyCommand>,
    pub(super) events: mpsc::UnboundedReceiver<LobbyEvent>,
    pub(super) task: AbortOnDrop,
    pub(super) assigned_device: Option<ResourcePath>,
    pub(super) missing_program: Option<UnavailableReason>,
}

const MAX_PENDING_HANDSHAKES: usize = 8;
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(100);

pub(super) type IncomingPeer =
    Result<(PeerAddress, StreamConnection<BoxedConnection>), StreamError>;

pub(super) struct HostLobby {
    pub(super) endpoints: Vec<PeerAddress>,
    pub(super) incoming_sender: mpsc::UnboundedSender<IncomingPeer>,
    pub(super) incoming: mpsc::UnboundedReceiver<IncomingPeer>,
    pub(super) accept_tasks: Vec<AbortOnDrop>,
    pub(super) guests: BTreeMap<PlayerId, GuestEntry>,
    pub(super) last_run: ProgramRun,
    pub(super) host_device: Option<ResourcePath>,
    pub(super) program: Option<HostProgram>,
    pub(super) rejected_machine: Option<Arc<Machine>>,
}

impl HostLobby {
    fn first_free_device(&self, devices: Vec<ResourcePath>) -> Option<ResourcePath> {
        let taken: BTreeSet<_> = self
            .host_device
            .iter()
            .chain(
                self.guests
                    .values()
                    .filter_map(|guest| guest.assigned_device.as_ref()),
            )
            .collect();

        devices.into_iter().find(|device| !taken.contains(device))
    }
}

impl Lobby {
    pub fn guest_by_address(&self, address: &PeerAddress) -> Option<PlayerId> {
        let Phase::Hosting(lobby) = &self.phase else {
            return None;
        };

        lobby
            .guests
            .iter()
            .find(|(_, guest)| &guest.peer_address == address)
            .map(|(&id, _)| id)
    }

    pub fn assign_host_device<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        device: Option<ResourcePath>,
    ) {
        let Phase::Hosting(lobby) = &mut self.phase else {
            return;
        };

        if let Some(target) = &device {
            let run = lobby.program.as_ref().map(|program| program.run);

            for guest in lobby.guests.values_mut() {
                if guest.assigned_device.as_ref() == Some(target) {
                    guest.assigned_device = None;

                    if let Some(run) = run {
                        let _ = guest
                            .commands
                            .send(LobbyCommand::AssignDevice { run, device: None });
                    }
                }
            }
        }

        lobby.host_device = device.clone();
        core.control_guest_input_device(session_id, device.clone());

        if let Some(program) = &lobby.program {
            program.session.lock().unwrap().set_local_devices(device);
        }

        broadcast_device_assignments(lobby);
    }

    pub fn assign_guest_device<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        target_guest: PlayerId,
        device: Option<ResourcePath>,
    ) {
        let Phase::Hosting(lobby) = &mut self.phase else {
            return;
        };

        let run = lobby.program.as_ref().map(|program| program.run);

        if let Some(target_device) = &device {
            if lobby.host_device.as_ref() == Some(target_device) {
                lobby.host_device = None;
                core.control_guest_input_device(session_id, None);

                if let Some(program) = &lobby.program {
                    program.session.lock().unwrap().set_local_devices(None);
                }
            }

            for (other_id, other_guest) in &mut lobby.guests {
                if *other_id != target_guest
                    && other_guest.assigned_device.as_ref() == Some(target_device)
                {
                    other_guest.assigned_device = None;

                    if let Some(run) = run {
                        let _ = other_guest
                            .commands
                            .send(LobbyCommand::AssignDevice { run, device: None });
                    }
                }
            }
        }

        if let Some(guest) = lobby.guests.get_mut(&target_guest) {
            guest.assigned_device = device.clone();

            if let Some(run) = run {
                let _ = guest
                    .commands
                    .send(LobbyCommand::AssignDevice { run, device });
            }
        }

        broadcast_device_assignments(lobby);
    }

    pub fn kick_guest(&mut self, guest_id: PlayerId) {
        let Phase::Hosting(lobby) = &mut self.phase else {
            return;
        };

        if let Some(guest) = lobby.guests.remove(&guest_id) {
            let _ = guest
                .commands
                .send(LobbyCommand::Reject(RejectReason::Kicked));
            guest.task.detach();
        }

        if let Some(program) = &lobby.program {
            program.session.lock().unwrap().remove_peer(guest_id);
        }

        broadcast_device_assignments(lobby);
    }

    pub fn remove_guest(&mut self, guest_id: PlayerId) {
        let Phase::Hosting(lobby) = &mut self.phase else {
            return;
        };

        if lobby.guests.remove(&guest_id).is_some() {
            if let Some(program) = &lobby.program {
                program.session.lock().unwrap().remove_peer(guest_id);
            }

            broadcast_device_assignments(lobby);
        }
    }

    pub(super) fn enter_host_lobby<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        listeners: Vec<BoxedListener>,
    ) {
        let (incoming_sender, incoming) = mpsc::unbounded_channel();

        let mut lobby = Box::new(HostLobby {
            endpoints: Vec::new(),
            incoming_sender,
            incoming,
            accept_tasks: Vec::with_capacity(listeners.len()),
            guests: BTreeMap::new(),
            last_run: ProgramRun::default(),
            host_device: None,
            program: None,
            rejected_machine: None,
        });

        for listener in listeners {
            attach_listener(core, &self.on_wake, &mut lobby, listener);
        }

        self.sync_host_machine(core, session_id, &mut lobby);
        self.phase = Phase::Hosting(lobby);
    }

    pub(super) fn poll_host_lobby<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        lobby: &mut HostLobby,
    ) {
        while let Ok(incoming) = lobby.incoming.try_recv() {
            match incoming {
                Ok((peer_address, connection)) => {
                    self.accept_guest_connection(core, session_id, lobby, peer_address, connection);
                }
                Err(error) => {
                    self.notice = Some(LobbyNotice::Error(error.to_string()));
                }
            }
        }

        let mut disconnected = Vec::new();
        let mut stopped = Vec::new();
        let mut devices_released = false;
        let guest_ids: Vec<_> = lobby.guests.keys().copied().collect();

        for guest_id in guest_ids {
            let Some(guest) = lobby.guests.get_mut(&guest_id) else {
                continue;
            };

            while let Ok(event) = guest.events.try_recv() {
                match event {
                    LobbyEvent::ProgramUnavailable { run, reason } => {
                        if let Some(program) = &lobby.program
                            && program.run == run
                        {
                            guest.assigned_device = None;
                            program
                                .session
                                .lock()
                                .unwrap()
                                .set_peer_devices(guest_id, None);
                            devices_released = true;
                        }

                        guest.missing_program = Some(reason.clone());
                        self.notice = Some(LobbyNotice::PeerMissingProgram {
                            peer: guest.profile.name.to_string(),
                            reason,
                        });
                    }
                    LobbyEvent::StopProgram { run } => {
                        if lobby
                            .program
                            .as_ref()
                            .is_some_and(|program| program.run == run)
                        {
                            guest.assigned_device = None;
                            devices_released = true;
                            stopped.push(guest_id);
                            self.notice = Some(LobbyNotice::PeerStoppedProgram {
                                peer: guest.profile.name.to_string(),
                            });
                        }
                    }
                    LobbyEvent::Disconnected(result) => {
                        disconnected.push((guest_id, result));
                        break;
                    }
                    _ => {}
                }
            }
        }

        let desynced = lobby
            .program
            .as_ref()
            .map(|program| (program.run, program.session.lock().unwrap().take_desynced()));

        if let Some((run, desynced)) = desynced {
            for Desynced { peer_id, timestamp } in desynced {
                let Some(guest) = lobby.guests.get_mut(&peer_id) else {
                    continue;
                };

                let reason = RollbackError::ChecksumMismatch { timestamp }.to_string();
                guest.assigned_device = None;
                guest.missing_program = Some(UnavailableReason::Desynced(reason.clone()));
                devices_released = true;
                let _ = guest.commands.send(LobbyCommand::StopProgram { run });
                self.notice = Some(LobbyNotice::PeerMissingProgram {
                    peer: guest.profile.name.to_string(),
                    reason: UnavailableReason::Desynced(reason),
                });
            }
        }

        let assignments_changed = devices_released || !disconnected.is_empty();

        for (guest_id, result) in disconnected {
            lobby.guests.remove(&guest_id);

            if let Some(program) = &lobby.program {
                program.session.lock().unwrap().remove_peer(guest_id);
            }

            if let Err(error) = result {
                self.notice = Some(LobbyNotice::Error(error.to_string()));
            }
        }

        for guest_id in stopped {
            if lobby.guests.contains_key(&guest_id) {
                let device = self.initial_guest_device(core, session_id, lobby);

                if let Some(guest) = lobby.guests.get_mut(&guest_id) {
                    guest.assigned_device = device;
                }

                self.offer_program(lobby, guest_id);
            }
        }

        if assignments_changed {
            broadcast_device_assignments(lobby);
        }

        let session_failure = lobby.program.as_ref().and_then(|program| {
            program.session.try_lock().ok().and_then(|guard| {
                guard.failure().map(|failure| {
                    (
                        program.run,
                        matches!(failure, RollbackError::StateReplaced),
                        failure.to_string(),
                    )
                })
            })
        });

        if let Some((_, true, _)) = session_failure
            && let Some(program) = lobby.program.take()
        {
            self.start_host_program(core, session_id, lobby, program.machine, true);
        } else if let Some((run, _, reason)) = session_failure {
            finish_rollback(core, session_id);
            for guest in lobby.guests.values() {
                let _ = guest.commands.send(LobbyCommand::StopProgram { run });
            }
            lobby.program = None;
            self.notice = Some(LobbyNotice::Error(reason));
        }

        self.sync_host_machine(core, session_id, lobby);
    }

    fn accept_guest_connection<P: Platform>(
        &mut self,
        core: &FrontendCore<P>,
        session_id: SessionId,
        lobby: &mut HostLobby,
        peer_address: PeerAddress,
        connection: StreamConnection<BoxedConnection>,
    ) {
        let peer = connection.peer;
        let netplay = &core.environment().netplay;

        let reject_reason = if self.use_allowlist
            && netplay.allowlist_enabled
            && !netplay.allowlist.contains(&peer)
        {
            Some(RejectReason::NotAllowlisted)
        } else if self
            .guest_limit
            .is_some_and(|limit| lobby.guests.len() >= limit)
        {
            Some(RejectReason::LobbyFull)
        } else if lobby.guests.contains_key(&peer) {
            Some(RejectReason::AlreadyConnected)
        } else {
            None
        };

        if let Some(reason) = reject_reason {
            let (commands, command_receiver) = mpsc::unbounded_channel();
            let (event_sender, _event_receiver) = mpsc::unbounded_channel();
            let _ = commands.send(LobbyCommand::Reject(reason));

            core.runtime().spawn(async move {
                serve_lobby(peer, connection.stream, command_receiver, event_sender).await;
            });

            return;
        }

        let (commands, events, task) = self.spawn_lobby_stream(core, peer, connection.stream);
        let assigned_device = self.initial_guest_device(core, session_id, lobby);

        let entry = GuestEntry {
            peer_address,
            profile: connection.peer_profile,
            commands,
            events,
            task,
            assigned_device,
            missing_program: None,
        };

        lobby.guests.insert(peer, entry);
        self.offer_program(lobby, peer);
        broadcast_device_assignments(lobby);
    }

    fn offer_program(&mut self, lobby: &mut HostLobby, guest_id: PlayerId) {
        let (Some(program), Some(guest)) = (&lobby.program, lobby.guests.get_mut(&guest_id)) else {
            return;
        };

        guest.missing_program = None;

        let assigned_set: BTreeSet<_> = guest.assigned_device.iter().cloned().collect();
        let snapshot_result = program.session.lock().unwrap().add_peer_with_snapshot(
            guest_id,
            &program.machine,
            assigned_set,
        );

        match snapshot_result {
            Ok((confirmed, snapshot)) => {
                let _ = guest.commands.send(LobbyCommand::StartProgram {
                    start: ProgramStart {
                        run: program.run,
                        program: program.descriptor.clone(),
                        assigned_device: guest.assigned_device.clone(),
                        initial_snapshot: snapshot,
                        confirmed,
                    },
                    session: program.session.clone(),
                });
            }
            Err(error) => {
                self.notice = Some(LobbyNotice::Error(error.to_string()));
            }
        }
    }

    fn initial_guest_device<P: Platform>(
        &self,
        core: &FrontendCore<P>,
        session_id: SessionId,
        lobby: &HostLobby,
    ) -> Option<ResourcePath> {
        if self.read_only_by_default {
            return None;
        }

        let devices = core
            .machine(session_id)
            .map(sorted_devices_for)
            .unwrap_or_default();

        lobby.first_free_device(devices)
    }

    fn sync_host_machine<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        lobby: &mut HostLobby,
    ) {
        let current_machine = core.machine(session_id).cloned();

        match current_machine {
            Some(machine) => {
                if lobby
                    .rejected_machine
                    .as_ref()
                    .is_some_and(|rejected| Arc::ptr_eq(rejected, &machine))
                {
                    return;
                }

                let already_running = lobby
                    .program
                    .as_ref()
                    .is_some_and(|program| Arc::ptr_eq(&program.machine, &machine));

                if already_running {
                    return;
                }

                lobby.rejected_machine = None;
                self.start_host_program(core, session_id, lobby, machine, false);
            }
            None => {
                lobby.rejected_machine = None;

                if let Some(program) = lobby.program.take() {
                    finish_rollback(core, session_id);
                    for guest in lobby.guests.values_mut() {
                        guest.assigned_device = None;
                        guest.missing_program = None;
                        let _ = guest
                            .commands
                            .send(LobbyCommand::StopProgram { run: program.run });
                    }
                    lobby.host_device = None;
                }
            }
        }
    }

    fn start_host_program<P: Platform>(
        &mut self,
        core: &mut FrontendCore<P>,
        session_id: SessionId,
        lobby: &mut HostLobby,
        machine: Arc<Machine>,
        keep_assignments: bool,
    ) {
        finish_rollback(core, session_id);

        let Some(descriptor) = program_descriptor(&machine) else {
            self.notice = Some(LobbyNotice::NoProgram);
            lobby.rejected_machine = Some(machine);
            lobby.program = None;

            return;
        };

        let snapshot = match capture_snapshot(&machine) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.notice = Some(LobbyNotice::Error(error.to_string()));
                lobby.rejected_machine = Some(machine);
                lobby.program = None;

                return;
            }
        };

        let Some(identity) = machine_identity(&machine) else {
            self.notice = Some(LobbyNotice::NoProgram);
            lobby.rejected_machine = Some(machine);
            lobby.program = None;

            return;
        };

        let devices = sorted_devices_for(&machine);
        let host_device = if keep_assignments {
            lobby.host_device.clone()
        } else {
            devices.first().cloned()
        };
        lobby.host_device = host_device.clone();

        core.control_guest_input_device(session_id, host_device.clone());

        let mut rollback_session = Session::new_at(
            Settings::default(),
            identity,
            Role::Host,
            host_device,
            Some(snapshot.clone()),
        );

        let start_timestamp = snapshot.timestamp;
        let mut remaining_devices = devices.into_iter().skip(1);

        for (&guest_id, guest) in &mut lobby.guests {
            guest.missing_program = None;

            if !keep_assignments {
                guest.assigned_device = if self.read_only_by_default {
                    None
                } else {
                    remaining_devices.next()
                };
            }

            rollback_session.add_peer_at(
                guest_id,
                start_timestamp,
                guest.assigned_device.iter().cloned().collect(),
            );
        }

        let session = Arc::new(Mutex::new(rollback_session));

        if let Err(error) = attach(core, session_id, Role::Host, session.clone()) {
            finish_rollback(core, session_id);
            self.notice = Some(LobbyNotice::Error(error.to_string()));
            lobby.program = None;

            return;
        }

        lobby.last_run = lobby.last_run.next();
        let run = lobby.last_run;

        for guest in lobby.guests.values() {
            let _ = guest.commands.send(LobbyCommand::StartProgram {
                start: ProgramStart {
                    run,
                    program: descriptor.clone(),
                    assigned_device: guest.assigned_device.clone(),
                    initial_snapshot: snapshot.clone(),
                    confirmed: start_timestamp,
                },
                session: session.clone(),
            });
        }

        self.notice = None;
        lobby.program = Some(HostProgram {
            run,
            machine,
            descriptor,
            session,
        });
        broadcast_device_assignments(lobby);
    }
}

fn broadcast_device_assignments(lobby: &HostLobby) {
    let Some(program) = &lobby.program else {
        return;
    };

    let mut assignments = BTreeMap::new();

    if let Some(device) = &lobby.host_device {
        assignments.insert(device.clone(), DeviceOwner::Host);
    }

    for (&id, guest) in &lobby.guests {
        if let Some(device) = &guest.assigned_device {
            assignments.insert(
                device.clone(),
                DeviceOwner::Guest {
                    id,
                    name: guest.profile.name.to_string(),
                },
            );
        }
    }

    for guest in lobby.guests.values() {
        let _ = guest.commands.send(LobbyCommand::DeviceAssignments {
            run: program.run,
            assignments: assignments.clone(),
        });
    }
}

fn attach_listener<P: Platform>(
    core: &FrontendCore<P>,
    on_wake: &Arc<dyn Fn() + Send + Sync>,
    lobby: &mut HostLobby,
    listener: BoxedListener,
) {
    lobby.endpoints.extend(listener.local_addresses());

    let identity = core.load_identity();
    let profile = core.profile();
    let on_wake = on_wake.clone();
    let runtime = core.runtime().clone();
    let incoming_sender = lobby.incoming_sender.clone();
    let pending_handshakes = Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES));

    let accept_task = core.runtime().spawn(async move {
        let identity = identity.await;

        loop {
            let frame_limit = FrameLimit::new(MAX_HANDSHAKE_FRAME_LENGTH);

            match listener.accept(frame_limit.clone()).await {
                Ok((connection, peer_address)) => {
                    let Ok(permit) = pending_handshakes.clone().try_acquire_owned() else {
                        tracing::warn!(
                            "Dropping connection from {}, too many handshakes in progress",
                            peer_address
                        );

                        continue;
                    };

                    let identity = identity.clone();
                    let profile = profile.clone();
                    let incoming_sender = incoming_sender.clone();
                    let on_wake = on_wake.clone();

                    runtime.spawn(async move {
                        let connection =
                            accept_connection(connection, frame_limit, &identity, &profile)
                                .await
                                .map(|connection| (peer_address, connection));
                        drop(permit);
                        let _ = incoming_sender.send(connection);
                        on_wake();
                    });
                }
                Err(error) => {
                    let closed = incoming_sender
                        .send(Err(StreamError::Transport(error)))
                        .is_err();
                    on_wake();

                    if closed {
                        break;
                    }

                    tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
                }
            }
        }
    });

    lobby.accept_tasks.push(AbortOnDrop::new(accept_task));
}
