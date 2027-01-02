use std::{collections::BTreeMap, time::Duration};

use egui::{ScrollArea, TextureHandle, Ui};
use fluxemu_frontend::Platform;
use fluxemu_identity::PlayerId;
use fluxemu_netplay::{
    GuestProgramView, Lobby, LobbyNotice, LobbyView, RejectReason, TransportInfo,
    TransportRegistry, UnavailableReason,
};
use fluxemu_runtime::ResourcePath;
use rust_i18n::t;
use tokio::sync::oneshot;
use url::Url;

use self::{
    connect::ConnectForm,
    guest::GuestLobby,
    host::HostLobby,
    widgets::{LobbyOptions, show_notice, show_progress},
};
use crate::{Frontend, menu_panel::TabId};

mod connect;
mod guest;
mod host;
mod widgets;

const DEFAULT_GUEST_LIMIT: usize = 4;
const STATUS_REFRESH_INTERVAL: Duration = Duration::from_millis(250);

pub(super) struct HostTransportInput {
    pub(super) info: TransportInfo,
    pub(super) enabled: bool,
    pub(super) bind: String,
}

#[derive(Default)]
enum LocalIdentity {
    #[default]
    Unloaded,
    Loading(oneshot::Receiver<PlayerId>),
    Ready(PlayerId),
}

pub struct State {
    pub(crate) lobby: Lobby,
    waker_registered: bool,
    host_transports: Vec<HostTransportInput>,
    join_address: String,
    limit_guests: bool,
    max_guests: usize,
    allowlist_input: String,
    allowlist_error: Option<String>,
    local_identity: LocalIdentity,
    local_avatar: Option<Option<TextureHandle>>,
    peer_avatars: BTreeMap<PlayerId, Option<TextureHandle>>,
    ui_error: Option<String>,
}

impl State {
    pub fn new(transports: TransportRegistry, configured_binds: &[Url]) -> Self {
        let host_transports = transports
            .listenable()
            .map(|info| {
                let configured = configured_binds
                    .iter()
                    .find(|url| info.schemes.contains(&url.scheme()));

                HostTransportInput {
                    info,
                    enabled: configured_binds.is_empty() || configured.is_some(),
                    bind: configured
                        .map(Url::to_string)
                        .unwrap_or_else(|| info.default_bind.to_owned()),
                }
            })
            .collect();

        Self {
            lobby: Lobby::with_transports(transports, || {}),
            waker_registered: false,
            host_transports,
            join_address: String::new(),
            limit_guests: false,
            max_guests: DEFAULT_GUEST_LIMIT,
            allowlist_input: String::new(),
            allowlist_error: None,
            local_identity: LocalIdentity::default(),
            local_avatar: None,
            peer_avatars: BTreeMap::new(),
            ui_error: None,
        }
    }

    pub fn reset_egui_context(&mut self) {
        self.waker_registered = false;
        self.local_avatar = None;
        self.peer_avatars.clear();
    }

    fn local_player_id(&self) -> Option<PlayerId> {
        match self.local_identity {
            LocalIdentity::Ready(player_id) => Some(player_id),
            _ => None,
        }
    }
}

enum LobbyAction {
    Host,
    Join,
    Disconnect,
    ReturnToGame,
    OpenLibrary,
    DismissNotice,
    SetGuestLimit(Option<usize>),
    SetReadOnlyByDefault(bool),
    AssignHostDevice(Option<ResourcePath>),
    AssignGuestDevice(PlayerId, Option<ResourcePath>),
    KickGuest(PlayerId),
    AllowlistAdd(PlayerId),
    AllowlistRemove(PlayerId),
    AllowlistToggle(bool),
}

impl<P: Platform> Frontend<P> {
    pub fn update_rollback(&mut self) {
        if !self.rollback_state.waker_registered {
            let context = self.egui_context.clone();
            self.rollback_state
                .lobby
                .set_waker(move || context.request_repaint());
            self.rollback_state.waker_registered = true;
        }

        if let LocalIdentity::Loading(receiver) = &mut self.rollback_state.local_identity {
            match receiver.try_recv() {
                Ok(player_id) => {
                    self.rollback_state.local_identity = LocalIdentity::Ready(player_id);
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.rollback_state.local_identity = LocalIdentity::Unloaded;
                }
            }
        }

        self.rollback_state.lobby.poll(&mut self.core, self.session);
    }

    pub fn handle_rollback(&mut self, ui: &mut Ui) {
        self.ensure_local_identity_loading();

        let profile = self.core.profile();
        let player_id = self.rollback_state.local_player_id();
        let devices = self.sorted_machine_input_devices();
        let allowlist_enabled = self.core.environment().netplay.allowlist_enabled;
        let allowlist = self.core.environment().netplay.allowlist.clone();

        if profile.avatar.is_some()
            != self
                .rollback_state
                .local_avatar
                .as_ref()
                .is_some_and(Option::is_some)
        {
            self.rollback_state.local_avatar = None;
        }

        let State {
            lobby,
            host_transports,
            join_address,
            limit_guests,
            max_guests,
            allowlist_input,
            allowlist_error,
            local_avatar,
            peer_avatars,
            ui_error,
            ..
        } = &mut self.rollback_state;

        let notice = ui_error
            .clone()
            .or_else(|| lobby.notice().map(format_notice));
        let guest_limit = lobby.guest_limit();
        let read_only_by_default = lobby.read_only_by_default();
        let can_join = !lobby.transports().is_empty();
        let view = lobby.view();
        let mut actions = Vec::new();

        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if let Some(notice) = &notice
                && show_notice(ui, notice)
            {
                actions.push(LobbyAction::DismissNotice);
            }

            match &view {
                LobbyView::Idle => {
                    let form = ConnectForm {
                        profile: &profile,
                        avatar_cache: local_avatar,
                        player_id,
                        host_transports,
                        join_address,
                        can_join,
                        options: LobbyOptions {
                            limit_guests,
                            max_guests,
                            read_only_by_default,
                            allowlist_enabled,
                            allowlist: &allowlist,
                            allowlist_input,
                            allowlist_error,
                            actions: &mut actions,
                        },
                    };
                    let action = form.show(ui);

                    actions.extend(action);
                }
                LobbyView::Binding { .. } => {
                    if show_progress(ui, &t!("rollback.binding")) {
                        actions.push(LobbyAction::Disconnect);
                    }
                }
                LobbyView::Connecting { target } => {
                    if show_progress(ui, &t!("rollback.connecting_to", address = target)) {
                        actions.push(LobbyAction::Disconnect);
                    }
                }
                LobbyView::Hosting(host) => {
                    if host.has_program {
                        ui.ctx().request_repaint_after(STATUS_REFRESH_INTERVAL);
                    }

                    HostLobby {
                        profile: &profile,
                        avatar_cache: local_avatar,
                        player_id,
                        host,
                        guest_limit,
                        devices: &devices,
                        allowlist: &allowlist,
                        peer_avatars,
                        actions: &mut actions,
                    }
                    .show(ui);

                    ui.separator();
                    ui.add(LobbyOptions {
                        limit_guests,
                        max_guests,
                        read_only_by_default,
                        allowlist_enabled,
                        allowlist: &allowlist,
                        allowlist_input,
                        allowlist_error,
                        actions: &mut actions,
                    });
                }
                LobbyView::Joined(guest) => {
                    if matches!(guest.program, GuestProgramView::Running { .. }) {
                        ui.ctx().request_repaint_after(STATUS_REFRESH_INTERVAL);
                    }

                    GuestLobby {
                        profile: &profile,
                        avatar_cache: local_avatar,
                        player_id,
                        guest,
                        peer_avatars,
                        actions: &mut actions,
                    }
                    .show(ui);
                }
            }
        });

        for action in actions {
            self.apply_lobby_action(action);
        }
    }

    fn apply_lobby_action(&mut self, action: LobbyAction) {
        match action {
            LobbyAction::Host => {
                self.rollback_state.ui_error = None;
                let multi_transport = self.rollback_state.host_transports.len() > 1;
                let mut targets = Vec::new();

                for entry in self
                    .rollback_state
                    .host_transports
                    .iter()
                    .filter(|entry| !multi_transport || entry.enabled)
                {
                    match self
                        .rollback_state
                        .lobby
                        .transports()
                        .parse_address(&entry.bind)
                    {
                        Ok(address) => targets.push(address),
                        Err(error) => {
                            self.rollback_state.ui_error = Some(error.to_string());
                            return;
                        }
                    }
                }

                if targets.is_empty() {
                    self.rollback_state.ui_error =
                        Some(t!("rollback.no_transports_selected").into_owned());
                    return;
                }

                self.core.environment_mut().netplay.bind_addresses = targets
                    .iter()
                    .map(|address| address.as_url().clone())
                    .collect();
                self.core.save_environment();

                self.rollback_state.lobby.set_guest_limit(
                    self.rollback_state
                        .limit_guests
                        .then_some(self.rollback_state.max_guests),
                );
                self.rollback_state.lobby.start_hosting(&self.core, targets);
            }
            LobbyAction::Join => {
                self.rollback_state.ui_error = None;
                match self
                    .rollback_state
                    .lobby
                    .transports()
                    .parse_address(&self.rollback_state.join_address)
                {
                    Ok(peer) => {
                        self.rollback_state.lobby.start_joining(&self.core, peer);
                    }
                    Err(error) => {
                        self.rollback_state.ui_error = Some(error.to_string());
                    }
                }
            }
            LobbyAction::Disconnect => {
                self.rollback_state
                    .lobby
                    .disconnect(&mut self.core, self.session);
                self.rollback_state.peer_avatars.clear();
            }
            LobbyAction::ReturnToGame => {
                self.menu_panel.current_tab = TabId::Machine;
                self.menu_panel.is_expanded = false;
                self.set_machine_focus(true);
            }
            LobbyAction::OpenLibrary => {
                self.menu_panel.current_tab = TabId::Library;
            }
            LobbyAction::DismissNotice => {
                self.rollback_state.ui_error = None;
                self.rollback_state.lobby.dismiss_notice();
            }
            LobbyAction::SetGuestLimit(limit) => {
                self.rollback_state.lobby.set_guest_limit(limit);
            }
            LobbyAction::SetReadOnlyByDefault(read_only) => {
                self.rollback_state
                    .lobby
                    .set_read_only_by_default(read_only);
            }
            LobbyAction::AssignHostDevice(device) => {
                self.rollback_state
                    .lobby
                    .assign_host_device(&mut self.core, self.session, device);
            }
            LobbyAction::AssignGuestDevice(guest_id, device) => {
                self.rollback_state.lobby.assign_guest_device(
                    &mut self.core,
                    self.session,
                    guest_id,
                    device,
                );
            }
            LobbyAction::KickGuest(guest_id) => {
                self.rollback_state.lobby.kick_guest(guest_id);
                self.rollback_state.peer_avatars.remove(&guest_id);
            }
            LobbyAction::AllowlistAdd(player_id) => {
                self.core
                    .environment_mut()
                    .netplay
                    .allowlist
                    .insert(player_id);
                self.core.save_environment();
            }
            LobbyAction::AllowlistRemove(player_id) => {
                self.core
                    .environment_mut()
                    .netplay
                    .allowlist
                    .remove(&player_id);
                self.core.save_environment();
            }
            LobbyAction::AllowlistToggle(enabled) => {
                self.core.environment_mut().netplay.allowlist_enabled = enabled;
                self.core.save_environment();
            }
        }
    }

    fn ensure_local_identity_loading(&mut self) {
        if !matches!(self.rollback_state.local_identity, LocalIdentity::Unloaded) {
            return;
        }

        let (sender, receiver) = oneshot::channel();
        let identity = self.core.load_identity();
        let context = self.egui_context.clone();

        self.core.runtime().spawn(async move {
            let identity = identity.await;
            let _ = sender.send(identity.id());
            context.request_repaint();
        });

        self.rollback_state.local_identity = LocalIdentity::Loading(receiver);
    }

    pub(crate) fn sorted_machine_input_devices(&self) -> Vec<ResourcePath> {
        let Some(machine) = self.core.machine(self.session) else {
            return Vec::new();
        };

        let mut devices: Vec<_> = machine
            .enter_runtime()
            .input_devices()
            .keys()
            .cloned()
            .collect();
        devices.sort();
        devices
    }
}

fn format_notice(notice: &LobbyNotice) -> String {
    match notice {
        LobbyNotice::NoProgram => t!("rollback.no_program").into_owned(),
        LobbyNotice::ConnectionLost => t!("rollback.connection_lost").into_owned(),
        LobbyNotice::PeerLeft => t!("rollback.peer_left").into_owned(),
        LobbyNotice::MachineReplaced => t!("rollback.machine_replaced").into_owned(),
        LobbyNotice::PeerStoppedProgram { peer } => {
            t!("rollback.peer_stopped_game", peer = peer).into_owned()
        }
        LobbyNotice::ProgramNotInLibrary(game) => {
            t!("rollback.game_not_in_library", game = game).into_owned()
        }
        LobbyNotice::PeerMissingProgram { peer, reason } => {
            let reason = format_unavailable(reason);

            t!("rollback.peer_missing_game", peer = peer, reason = reason).into_owned()
        }
        LobbyNotice::Rejected(reason) => format_reject(*reason),
        LobbyNotice::Error(reason) => reason.clone(),
        _ => t!("rollback.connection_lost").into_owned(),
    }
}

fn format_reject(reason: RejectReason) -> String {
    match reason {
        RejectReason::NotAllowlisted => t!("rollback.not_allowlisted").into_owned(),
        RejectReason::LobbyFull => t!("rollback.lobby_full").into_owned(),
        RejectReason::AlreadyConnected => t!("rollback.already_connected").into_owned(),
        RejectReason::Kicked => t!("rollback.kicked").into_owned(),
        _ => t!("rollback.connection_lost").into_owned(),
    }
}

pub(super) fn format_unavailable(reason: &UnavailableReason) -> String {
    match reason {
        UnavailableReason::NotInLibrary => t!("rollback.unavailable_not_in_library").into_owned(),
        UnavailableReason::LaunchFailed => t!("rollback.unavailable_launch_failed").into_owned(),
        UnavailableReason::NoProgram => t!("rollback.unavailable_no_program").into_owned(),
        UnavailableReason::LoadFailed(message) => message.clone(),
        UnavailableReason::Desynced(reason) => {
            t!("rollback.unavailable_desynced", reason = reason).into_owned()
        }
        _ => t!("rollback.connection_lost").into_owned(),
    }
}
