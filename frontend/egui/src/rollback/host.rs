use std::collections::{BTreeMap, BTreeSet};

use egui::{Grid, RichText, TextureHandle, Ui, vec2};
use fluxemu_identity::{PlayerId, Profile};
use fluxemu_netplay::{GuestInfo, HostView, PeerAddress};
use fluxemu_runtime::ResourcePath;
use rust_i18n::t;

use super::{
    LobbyAction, format_unavailable,
    widgets::{
        show_avatar, show_device_combo, show_peer_avatar, show_player, show_session_status,
        show_waiting,
    },
};
use crate::icon;

pub(super) struct HostLobby<'a> {
    pub(super) profile: &'a Profile,
    pub(super) avatar_cache: &'a mut Option<Option<TextureHandle>>,
    pub(super) player_id: Option<PlayerId>,
    pub(super) host: &'a HostView<'a>,
    pub(super) guest_limit: Option<usize>,
    pub(super) devices: &'a [ResourcePath],
    pub(super) allowlist: &'a BTreeSet<PlayerId>,
    pub(super) peer_avatars: &'a mut BTreeMap<PlayerId, Option<TextureHandle>>,
    pub(super) actions: &'a mut Vec<LobbyAction>,
}

impl HostLobby<'_> {
    pub(super) fn show(self, ui: &mut Ui) {
        let Self {
            profile,
            avatar_cache,
            player_id,
            host,
            guest_limit,
            devices,
            allowlist,
            peer_avatars,
            actions,
        } = self;

        ui.horizontal_top(|ui| {
            if host.has_program {
                if ui
                    .button((icon::PLAY, t!("rollback.return_to_game").into_owned()))
                    .clicked()
                {
                    actions.push(LobbyAction::ReturnToGame);
                }
            } else if ui
                .button((icon::LIBRARY, t!("rollback.open_library").into_owned()))
                .clicked()
            {
                actions.push(LobbyAction::OpenLibrary);
            }

            if ui
                .button((icon::CIRCLE_X, t!("rollback.stop_hosting").into_owned()))
                .clicked()
            {
                actions.push(LobbyAction::Disconnect);
            }

            let guest_count = match (guest_limit, host.guests.len()) {
                (Some(limit), count) => Some(t!(
                    "rollback.guest_count_limited",
                    count = count,
                    limit = limit
                )),
                (None, 0) => None,
                (None, 1) => Some(t!("rollback.guest_count_one")),
                (None, count) => Some(t!("rollback.guest_count", count = count)),
            };

            if let Some(guest_count) = guest_count {
                ui.weak(guest_count);
            }

            if !host.endpoints.is_empty() {
                ui.weak(format_endpoints(host.endpoints));
            }
        });

        ui.separator();

        Grid::new("rollback_players")
            .num_columns(4)
            .spacing(vec2(16.0, 10.0))
            .show(ui, |ui| {
                show_avatar(
                    ui,
                    "rollback-local-avatar",
                    profile.avatar.as_ref(),
                    avatar_cache,
                );
                show_player(
                    ui,
                    profile.name.as_str(),
                    Some(&format!(
                        "{} ({})",
                        t!("rollback.role_host"),
                        t!("rollback.you")
                    )),
                    None,
                    player_id,
                );

                let mut selected = host.host_device.cloned();
                if show_device_combo(ui, "rollback_host_device", &mut selected, devices) {
                    actions.push(LobbyAction::AssignHostDevice(selected));
                }

                ui.end_row();

                for guest in &host.guests {
                    show_guest_row(ui, guest, devices, allowlist, peer_avatars, actions);
                    ui.end_row();
                }
            });

        if host.guests.is_empty() {
            show_waiting(ui, &t!("rollback.waiting_for_peer"));
        }

        ui.separator();

        match host.status {
            Some(status) => show_session_status(ui, status),
            None => {
                ui.weak(t!("rollback.launch_game_hint"));
            }
        }
    }
}

fn show_guest_row(
    ui: &mut Ui,
    guest: &GuestInfo<'_>,
    devices: &[ResourcePath],
    allowlist: &BTreeSet<PlayerId>,
    peer_avatars: &mut BTreeMap<PlayerId, Option<TextureHandle>>,
    actions: &mut Vec<LobbyAction>,
) {
    let status = if let Some(missing) = guest.missing_program {
        Some(RichText::new(format_unavailable(missing)).color(ui.visuals().error_fg_color))
    } else {
        match guest.ready {
            Some(true) => Some(RichText::new(t!("rollback.status_synced"))),
            Some(false) => Some(
                RichText::new(t!("rollback.status_starting")).color(ui.visuals().warn_fg_color),
            ),
            None => None,
        }
    };

    show_peer_avatar(ui, guest.id, guest.profile.avatar.as_ref(), peer_avatars);
    show_player(
        ui,
        guest.profile.name.as_str(),
        Some(&t!("rollback.role_guest")),
        status,
        Some(guest.id),
    );

    let mut selected = guest.assigned_device.cloned();
    if show_device_combo(
        ui,
        ("rollback_guest_device", guest.id),
        &mut selected,
        devices,
    ) {
        actions.push(LobbyAction::AssignGuestDevice(guest.id, selected));
    }

    ui.horizontal(|ui| {
        if !allowlist.contains(&guest.id) && ui.button(t!("rollback.allowlist_allow")).clicked() {
            actions.push(LobbyAction::AllowlistAdd(guest.id));
        }

        if ui.button(t!("rollback.kick")).clicked() {
            actions.push(LobbyAction::KickGuest(guest.id));
        }
    });
}

fn format_endpoints(endpoints: &[PeerAddress]) -> String {
    endpoints
        .iter()
        .map(PeerAddress::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
