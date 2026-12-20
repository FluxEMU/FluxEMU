use std::collections::BTreeMap;

use fluxemu_identity::{PlayerId, Profile};
use fluxemu_runtime::ResourcePath;

use super::{Lobby, Phase, guest::GuestProgramState};
use crate::{
    lobby::{DeviceOwner, RejectReason, UnavailableReason},
    session::SessionStatus,
    transport::PeerAddress,
};

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LobbyNotice {
    NoProgram,
    ConnectionLost,
    PeerLeft,
    MachineReplaced,
    PeerStoppedProgram {
        peer: String,
    },
    ProgramNotInLibrary(String),
    PeerMissingProgram {
        peer: String,
        reason: UnavailableReason,
    },
    Rejected(RejectReason),
    Error(String),
}

pub enum LobbyView<'a> {
    Idle,
    Binding { targets: &'a [PeerAddress] },
    Hosting(HostView<'a>),
    Connecting { target: &'a str },
    Joined(GuestView<'a>),
}

pub struct HostView<'a> {
    pub endpoints: &'a [PeerAddress],
    pub host_device: Option<&'a ResourcePath>,
    pub status: Option<SessionStatus>,
    pub has_program: bool,
    pub guests: Vec<GuestInfo<'a>>,
}

pub struct GuestInfo<'a> {
    pub id: PlayerId,
    pub peer_address: &'a PeerAddress,
    pub profile: &'a Profile,
    pub assigned_device: Option<&'a ResourcePath>,
    pub ready: Option<bool>,
    pub missing_program: Option<&'a UnavailableReason>,
}

pub struct GuestView<'a> {
    pub host_id: PlayerId,
    pub host_profile: &'a Profile,
    pub program: GuestProgramView<'a>,
    pub device_assignments: &'a BTreeMap<ResourcePath, DeviceOwner>,
}

pub enum GuestProgramView<'a> {
    WaitingForHost,
    ScanningLibrary {
        title: &'a str,
    },
    Launching {
        title: &'a str,
    },
    Running {
        assigned_device: Option<&'a ResourcePath>,
        status: SessionStatus,
    },
}

impl Lobby {
    pub fn view(&self) -> LobbyView<'_> {
        match &self.phase {
            Phase::Idle => LobbyView::Idle,
            Phase::Binding { targets, .. } => LobbyView::Binding { targets },
            Phase::Hosting(lobby) => {
                let session = lobby.program.as_ref().map(|program| &program.session);
                let status =
                    session.and_then(|session| session.try_lock().ok().map(|guard| guard.status()));
                let guests = lobby
                    .guests
                    .iter()
                    .map(|(&id, guest)| {
                        let ready = session.and_then(|session| {
                            session.try_lock().ok().map(|guard| guard.peer_ready(id))
                        });

                        GuestInfo {
                            id,
                            peer_address: &guest.peer_address,
                            profile: &guest.profile,
                            assigned_device: guest.assigned_device.as_ref(),
                            ready,
                            missing_program: guest.missing_program.as_ref(),
                        }
                    })
                    .collect();

                LobbyView::Hosting(HostView {
                    endpoints: &lobby.endpoints,
                    host_device: lobby.host_device.as_ref(),
                    status,
                    has_program: lobby.program.is_some(),
                    guests,
                })
            }
            Phase::Connecting { target, .. } => LobbyView::Connecting { target },
            Phase::Joined(lobby) => {
                let program = match &lobby.program {
                    GuestProgramState::None => GuestProgramView::WaitingForHost,
                    GuestProgramState::WaitingLibrary(start) => GuestProgramView::ScanningLibrary {
                        title: &start.program.title,
                    },
                    GuestProgramState::Launching { start, .. } => GuestProgramView::Launching {
                        title: &start.program.title,
                    },
                    GuestProgramState::Running {
                        assigned_device,
                        session,
                        ..
                    } => {
                        let status = session
                            .try_lock()
                            .ok()
                            .map(|guard| guard.status())
                            .unwrap_or_default();

                        GuestProgramView::Running {
                            assigned_device: assigned_device.as_ref(),
                            status,
                        }
                    }
                };

                LobbyView::Joined(GuestView {
                    host_id: lobby.peer,
                    host_profile: &lobby.peer_profile,
                    program,
                    device_assignments: &lobby.device_assignments,
                })
            }
        }
    }
}
