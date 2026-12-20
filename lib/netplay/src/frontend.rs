use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use fluxemu_frontend::{FrontendCore, LiveInputChange, LiveInputTarget, Platform, SessionId};
use fluxemu_program::{Manifest, RomId};
use fluxemu_runtime::{machine::Machine, persistence::SnapshotError};
use thiserror::Error;

use crate::{
    machine_identity::{MachineIdentity, ProgramDescriptor},
    session::{Role, Session},
};

#[derive(Debug, Error)]
#[non_exhaustive]
pub(crate) enum AttachError {
    #[error("The session has no running machine")]
    NoMachine,
}

fn program_roms(specification: &Manifest) -> BTreeMap<String, RomId> {
    specification
        .files
        .iter()
        .map(|(slot, file_match)| (slot.clone(), file_match.rom_id))
        .collect()
}

pub(crate) fn program_descriptor(machine: &Machine) -> Option<ProgramDescriptor> {
    let specification = machine.program_specification()?;

    Some(ProgramDescriptor {
        system: specification.id.system,
        roms: program_roms(specification),
        title: specification.info.title().text.clone(),
    })
}

pub(crate) fn load_snapshot(machine: &Arc<Machine>, snapshot: &[u8]) -> Result<(), SnapshotError> {
    let runtime_guard = machine.enter_runtime_exclusive();
    runtime_guard.load_snapshot(snapshot, false)
}

pub(crate) fn runs_program(machine: &Machine, program: &ProgramDescriptor) -> bool {
    machine
        .program_specification()
        .is_some_and(|specification| {
            specification.id.system == program.system && program_roms(specification) == program.roms
        })
}

pub(crate) fn machine_identity(machine: &Machine) -> Option<MachineIdentity> {
    let specification = machine.program_specification()?;

    Some(MachineIdentity {
        system: specification.id.system,
        roms: program_roms(specification),
    })
}

pub(crate) fn attach<P: Platform>(
    core: &mut FrontendCore<P>,
    session_id: SessionId,
    role: Role,
    rollback: Arc<Mutex<Session>>,
) -> Result<(), AttachError> {
    let local_inputs: Arc<Mutex<Vec<LiveInputChange>>> = Arc::default();

    let controller = core.controller(session_id).ok_or(AttachError::NoMachine)?;
    let state_generation = controller.state_generation();

    let hold_waker = controller.hold_waker();
    rollback
        .lock()
        .unwrap()
        .set_hold_waker(move || hold_waker.wake());

    controller.set_between_runs(Some(Box::new({
        let local_inputs = local_inputs.clone();

        move |between_runs| {
            let mut rollback = rollback.lock().unwrap();

            if between_runs.state_generation() != state_generation {
                rollback.mark_state_replaced();
                between_runs.hold();

                return;
            }

            for change in std::mem::take(&mut *local_inputs.lock().unwrap()) {
                rollback.local_input(change.timestamp, change.path, change.inputs);
            }

            let outcome = rollback.drive(between_runs.machine());
            between_runs.set_speed_adjustment(outcome.speed_adjustment);

            if outcome.rolled_back {
                between_runs.discard_machine_samples();
            }

            if let Some(limit) = outcome.run_limit {
                between_runs.limit_run(limit);
            }

            if outcome.hold {
                between_runs.hold();
            }
        }
    })));

    core.set_live_input_target(
        session_id,
        LiveInputTarget::Sink(Arc::new(move |change| {
            local_inputs.lock().unwrap().push(change);
        })),
    );
    core.set_speed_locked(session_id, true);
    core.set_snapshot_loading_locked(session_id, role == Role::Guest);

    Ok(())
}

pub(crate) fn detach<P: Platform>(core: &mut FrontendCore<P>, session_id: SessionId) {
    if let Some(controller) = core.controller(session_id) {
        controller.set_between_runs(None);
    }

    core.set_live_input_target(session_id, LiveInputTarget::Machine);
    core.set_speed_locked(session_id, false);
    core.set_snapshot_loading_locked(session_id, false);
}
