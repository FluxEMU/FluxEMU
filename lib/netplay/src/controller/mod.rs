use std::sync::Arc;

use fluxemu_frontend::{FrontendCore, Platform, SessionId};
use fluxemu_identity::PlayerId;
use fluxemu_runtime::{ResourcePath, machine::Machine};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

pub use self::view::{GuestInfo, GuestProgramView, GuestView, HostView, LobbyNotice, LobbyView};
use self::{guest::GuestLobby, host::HostLobby};
use crate::{
    frontend::detach,
    lobby::{LobbyCommand, LobbyEvent, serve_lobby},
    stream::{PeerStream, StreamConnection, StreamError, connect_connection},
    transport::{
        BoxedConnection, BoxedListener, FrameLimit, MAX_HANDSHAKE_FRAME_LENGTH, PeerAddress,
        TransportRegistry,
    },
};

mod guest;
mod host;
mod view;

struct AbortOnDrop(Option<JoinHandle<()>>);

impl AbortOnDrop {
    fn new(task: JoinHandle<()>) -> Self {
        Self(Some(task))
    }

    fn detach(mut self) {
        self.0 = None;
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(task) = &self.0 {
            task.abort();
        }
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Binding {
        targets: Vec<PeerAddress>,
        _task: AbortOnDrop,
        result: oneshot::Receiver<Result<Vec<BoxedListener>, StreamError>>,
    },
    Hosting(Box<HostLobby>),
    Connecting {
        target: String,
        _task: AbortOnDrop,
        result: oneshot::Receiver<Result<StreamConnection<BoxedConnection>, StreamError>>,
    },
    Joined(Box<GuestLobby>),
}

pub struct Lobby {
    transports: TransportRegistry,
    guest_limit: Option<usize>,
    read_only_by_default: bool,
    use_allowlist: bool,
    notice: Option<LobbyNotice>,
    phase: Phase,
    on_wake: Arc<dyn Fn() + Send + Sync>,
}

impl Default for Lobby {
    fn default() -> Self {
        Self::new(|| {})
    }
}

impl Lobby {
    pub fn new(on_wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_transports(TransportRegistry::new(), on_wake)
    }

    pub fn with_transports(
        transports: TransportRegistry,
        on_wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            transports,
            guest_limit: None,
            read_only_by_default: false,
            use_allowlist: true,
            notice: None,
            phase: Phase::default(),
            on_wake: Arc::new(on_wake),
        }
    }

    pub fn transports(&self) -> &TransportRegistry {
        &self.transports
    }

    pub fn set_transports(&mut self, transports: TransportRegistry) {
        self.transports = transports;
    }

    pub fn set_use_allowlist(&mut self, use_allowlist: bool) {
        self.use_allowlist = use_allowlist;
    }

    pub fn set_waker(&mut self, on_wake: impl Fn() + Send + Sync + 'static) {
        self.on_wake = Arc::new(on_wake);
    }

    pub fn guest_limit(&self) -> Option<usize> {
        self.guest_limit
    }

    pub fn set_guest_limit(&mut self, limit: Option<usize>) {
        self.guest_limit = limit;
    }

    pub fn read_only_by_default(&self) -> bool {
        self.read_only_by_default
    }

    pub fn set_read_only_by_default(&mut self, read_only: bool) {
        self.read_only_by_default = read_only;
    }

    pub fn notice(&self) -> Option<&LobbyNotice> {
        self.notice.as_ref()
    }

    pub fn set_notice(&mut self, notice: LobbyNotice) {
        self.notice = Some(notice);
    }

    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    pub fn start_hosting<P: Platform>(
        &mut self,
        core: &FrontendCore<P>,
        targets: Vec<PeerAddress>,
    ) {
        self.notice = None;

        let (sender, result) = oneshot::channel();
        let transports = self.transports.clone();
        let bind_targets = targets.clone();
        let on_wake = self.on_wake.clone();

        let task = core.runtime().spawn(async move {
            let mut listeners = Vec::with_capacity(bind_targets.len());
            let mut last_error = None;

            for address in bind_targets {
                match transports.bind(&address).await {
                    Ok(listener) => listeners.push(listener),
                    Err(error) => {
                        tracing::warn!("Could not bind netplay listener on {}: {}", address, error);
                        last_error = Some(error);
                    }
                }
            }

            let outcome = if listeners.is_empty() {
                Err(StreamError::Transport(last_error.unwrap_or_else(|| {
                    crate::transport::TransportError::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "No bind addresses were provided",
                    ))
                })))
            } else {
                Ok(listeners)
            };

            let _ = sender.send(outcome);
            on_wake();
        });

        self.phase = Phase::Binding {
            targets,
            _task: AbortOnDrop::new(task),
            result,
        };
    }

    pub fn start_joining<P: Platform>(&mut self, core: &FrontendCore<P>, peer: PeerAddress) {
        self.notice = None;

        let (sender, result) = oneshot::channel();
        let transports = self.transports.clone();
        let identity = core.load_identity();
        let profile = core.profile();
        let target = peer.to_string();
        let on_wake = self.on_wake.clone();

        let task = core.runtime().spawn(async move {
            let identity = identity.await;
            let frame_limit = FrameLimit::new(MAX_HANDSHAKE_FRAME_LENGTH);
            let connection = match transports.connect(&peer, frame_limit.clone()).await {
                Ok(connection) => {
                    connect_connection(connection, frame_limit, &identity, &profile).await
                }
                Err(error) => Err(StreamError::Transport(error)),
            };
            let _ = sender.send(connection);
            on_wake();
        });

        self.phase = Phase::Connecting {
            target,
            _task: AbortOnDrop::new(task),
            result,
        };
    }

    pub fn disconnect<P: Platform>(&mut self, core: &mut FrontendCore<P>, session_id: SessionId) {
        self.phase = Phase::Idle;
        finish_rollback(core, session_id);
    }

    pub fn poll<P: Platform>(&mut self, core: &mut FrontendCore<P>, session_id: SessionId) {
        match std::mem::take(&mut self.phase) {
            Phase::Binding {
                targets,
                _task,
                mut result,
            } => match result.try_recv() {
                Ok(Ok(listeners)) => {
                    self.enter_host_lobby(core, session_id, listeners);
                }
                Ok(Err(error)) => {
                    self.notice = Some(LobbyNotice::Error(error.to_string()));
                }
                Err(oneshot::error::TryRecvError::Empty) => {
                    self.phase = Phase::Binding {
                        targets,
                        _task,
                        result,
                    };
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.notice = Some(LobbyNotice::ConnectionLost);
                }
            },
            Phase::Hosting(mut lobby) => {
                self.poll_host_lobby(core, session_id, &mut lobby);
                self.phase = Phase::Hosting(lobby);
            }
            Phase::Connecting {
                target,
                _task,
                mut result,
            } => match result.try_recv() {
                Ok(Ok(connection)) => {
                    self.enter_guest_lobby(core, connection);
                }
                Ok(Err(error)) => {
                    self.notice = Some(LobbyNotice::Error(error.to_string()));
                }
                Err(oneshot::error::TryRecvError::Empty) => {
                    self.phase = Phase::Connecting {
                        target,
                        _task,
                        result,
                    };
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.notice = Some(LobbyNotice::ConnectionLost);
                }
            },
            Phase::Joined(mut lobby) => {
                if self.poll_guest_lobby(core, session_id, &mut lobby) {
                    self.phase = Phase::Joined(lobby);
                }
            }
            Phase::Idle => {}
        }
    }

    fn spawn_lobby_stream<P: Platform>(
        &self,
        core: &FrontendCore<P>,
        peer: PlayerId,
        stream: PeerStream<BoxedConnection>,
    ) -> (
        mpsc::UnboundedSender<LobbyCommand>,
        mpsc::UnboundedReceiver<LobbyEvent>,
        AbortOnDrop,
    ) {
        let (commands, command_receiver) = mpsc::unbounded_channel();
        let (lobby_event_sender, mut lobby_event_receiver) = mpsc::unbounded_channel();
        let (event_sender, events) = mpsc::unbounded_channel();
        let on_wake = self.on_wake.clone();

        let task = core.runtime().spawn(async move {
            let lobby_task = serve_lobby(peer, stream, command_receiver, lobby_event_sender);
            let relay_task = async move {
                while let Some(event) = lobby_event_receiver.recv().await {
                    let _ = event_sender.send(event);
                    on_wake();
                }
            };

            tokio::join!(lobby_task, relay_task);
        });

        (commands, events, AbortOnDrop::new(task))
    }
}

fn finish_rollback<P: Platform>(core: &mut FrontendCore<P>, session_id: SessionId) {
    detach(core, session_id);
    reset_session_settings(core, session_id);
    core.reset_guest_input_device(session_id);
}

fn reset_session_settings<P: Platform>(core: &mut FrontendCore<P>, session_id: SessionId) {
    core.set_start_paused(session_id, false);
    core.set_saves_enabled(session_id, true);
}

fn sorted_devices_for(machine: &Arc<Machine>) -> Vec<ResourcePath> {
    let mut devices: Vec<_> = machine
        .enter_runtime()
        .input_devices()
        .keys()
        .cloned()
        .collect();
    devices.sort();
    devices
}
