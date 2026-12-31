use egui::{Button, Key, TextureHandle, Ui};
use fluxemu_identity::{PlayerId, Profile};
use rust_i18n::t;

use super::{
    HostTransportInput, LobbyAction,
    widgets::{LobbyOptions, show_avatar, show_player},
};
use crate::{icon, settings::settings_grid, utils::singleline_text_edit};

pub(super) struct ConnectForm<'a> {
    pub(super) profile: &'a Profile,
    pub(super) avatar_cache: &'a mut Option<Option<TextureHandle>>,
    pub(super) player_id: Option<PlayerId>,
    pub(super) host_transports: &'a mut [HostTransportInput],
    pub(super) join_address: &'a mut String,
    pub(super) can_join: bool,
    pub(super) options: LobbyOptions<'a>,
}

impl ConnectForm<'_> {
    pub(super) fn show(self, ui: &mut Ui) -> Option<LobbyAction> {
        let Self {
            profile,
            avatar_cache,
            player_id,
            host_transports,
            join_address,
            can_join,
            options,
        } = self;

        let mut action = None;

        ui.horizontal(|ui| {
            show_avatar(
                ui,
                "rollback-local-avatar",
                profile.avatar.as_ref(),
                avatar_cache,
            );
            show_player(ui, profile.name.as_str(), None, None, player_id);
        });

        ui.separator();

        settings_grid("rollback_connect").show(ui, |ui| {
            if show_host_rows(ui, host_transports) {
                action = Some(LobbyAction::Host);
            }

            ui.label(t!("rollback.join"))
                .on_hover_text(t!("rollback.join_description"));
            if can_join {
                ui.horizontal(|ui| {
                    let response = ui.add(
                        singleline_text_edit(join_address).hint_text(t!("rollback.address_hint")),
                    );
                    let submitted =
                        response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));

                    if ui
                        .button((icon::PLUG, t!("rollback.join").into_owned()))
                        .clicked()
                        || submitted
                    {
                        action = Some(LobbyAction::Join);
                    }
                });
            } else {
                ui.weak(t!("rollback.no_transports"));
            }
            ui.end_row();

            options.show_rows(ui);
        });

        action
    }
}

/// Returns `true` if hosting was requested
fn show_host_rows(ui: &mut Ui, host_transports: &mut [HostTransportInput]) -> bool {
    ui.label(t!("rollback.host"))
        .on_hover_text(t!("rollback.host_description"));

    if host_transports.is_empty() {
        ui.weak(t!("rollback.no_transports"));
        ui.end_row();

        return false;
    }

    let multi_transport = host_transports.len() > 1;
    let any_enabled = !multi_transport || host_transports.iter().any(|entry| entry.enabled);
    let last_index = host_transports.len() - 1;
    let mut requested = false;

    for (index, transport) in host_transports.iter_mut().enumerate() {
        if index != 0 {
            ui.label("");
        }

        ui.horizontal(|ui| {
            if multi_transport {
                ui.checkbox(&mut transport.enabled, transport.info.name);
            }

            let response = ui.add_enabled(
                !multi_transport || transport.enabled,
                singleline_text_edit(&mut transport.bind).hint_text(transport.info.default_bind),
            );
            requested |= response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));

            if index == last_index {
                requested |= ui
                    .add_enabled(
                        any_enabled,
                        Button::new((icon::RADIO, t!("rollback.host").into_owned())),
                    )
                    .clicked();
            }
        });
        ui.end_row();
    }

    requested
}
