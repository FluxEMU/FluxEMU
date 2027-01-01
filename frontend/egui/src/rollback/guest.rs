use std::collections::BTreeMap;

use egui::{Grid, TextureHandle, Ui, vec2};
use fluxemu_identity::{PlayerId, Profile};
use fluxemu_netplay::{GuestProgramView, GuestView};
use rust_i18n::t;

use super::{
    LobbyAction,
    widgets::{
        format_device, show_avatar, show_peer_avatar, show_player, show_session_status,
        show_waiting,
    },
};
use crate::icon;

pub(super) struct GuestLobby<'a> {
    pub(super) profile: &'a Profile,
    pub(super) avatar_cache: &'a mut Option<Option<TextureHandle>>,
    pub(super) player_id: Option<PlayerId>,
    pub(super) guest: &'a GuestView<'a>,
    pub(super) peer_avatars: &'a mut BTreeMap<PlayerId, Option<TextureHandle>>,
    pub(super) actions: &'a mut Vec<LobbyAction>,
}

impl GuestLobby<'_> {
    pub(super) fn show(self, ui: &mut Ui) {
        let Self {
            profile,
            avatar_cache,
            player_id,
            guest,
            peer_avatars,
            actions,
        } = self;

        let local_device = match guest.program {
            GuestProgramView::Running {
                assigned_device, ..
            } => Some(assigned_device),
            _ => None,
        };

        ui.horizontal_top(|ui| {
            if matches!(guest.program, GuestProgramView::Running { .. })
                && ui
                    .button((icon::PLAY, t!("rollback.return_to_game").into_owned()))
                    .clicked()
            {
                actions.push(LobbyAction::ReturnToGame);
            }

            if ui
                .button((icon::CIRCLE_X, t!("rollback.stop").into_owned()))
                .clicked()
            {
                actions.push(LobbyAction::Disconnect);
            }
        });

        ui.separator();

        Grid::new("rollback_players")
            .num_columns(3)
            .spacing(vec2(16.0, 10.0))
            .show(ui, |ui| {
                show_peer_avatar(
                    ui,
                    guest.host_id,
                    guest.host_profile.avatar.as_ref(),
                    peer_avatars,
                );
                show_player(
                    ui,
                    guest.host_profile.name.as_str(),
                    Some(&t!("rollback.role_host")),
                    None,
                    Some(guest.host_id),
                );
                ui.end_row();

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
                        t!("rollback.role_guest"),
                        t!("rollback.you")
                    )),
                    None,
                    player_id,
                );
                if let Some(device) = local_device {
                    ui.weak(format!("{} {}", icon::GAMEPAD_2, format_device(device)));
                }
                ui.end_row();
            });

        ui.separator();

        match guest.program {
            GuestProgramView::WaitingForHost => show_waiting(
                ui,
                &t!(
                    "rollback.waiting_for_host_game",
                    peer = guest.host_profile.name
                ),
            ),
            GuestProgramView::ScanningLibrary { title } => {
                show_waiting(ui, &t!("rollback.scanning_library", game = title));
            }
            GuestProgramView::Launching { title } => {
                show_waiting(ui, &t!("rollback.loading_game", game = title));
            }
            GuestProgramView::Running { status, .. } => show_session_status(ui, status),
        }
    }
}
