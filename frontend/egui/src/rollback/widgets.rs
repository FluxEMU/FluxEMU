use std::collections::{BTreeMap, BTreeSet};

use egui::{
    Align2, ComboBox, CornerRadius, FontId, Frame, Image, Key, Response, RichText, Sense, Slider,
    TextureHandle, Ui, Widget, vec2,
};
use fluxemu_identity::{Avatar, PlayerId};
use fluxemu_netplay::SessionStatus;
use fluxemu_runtime::ResourcePath;
use jiff::{
    SignedDuration, Unit,
    fmt::friendly::{Designator, Direction, FractionalUnit, Spacing, SpanPrinter},
};
use rust_i18n::t;

use super::LobbyAction;
use crate::{icon, profile::avatar_texture, settings::settings_grid, utils::singleline_text_edit};

const AVATAR_SIDE: f32 = 40.0;

const DURATION_PRINTER: SpanPrinter = SpanPrinter::new()
    .designator(Designator::Compact)
    .spacing(Spacing::BetweenUnits)
    .zero_unit(Unit::Millisecond)
    .fractional(Some(FractionalUnit::Millisecond))
    .precision(Some(2));

pub(super) fn fingerprint_text(player_id: PlayerId) -> RichText {
    RichText::new(player_id.fingerprint()).monospace()
}

pub(super) fn show_avatar(
    ui: &mut Ui,
    texture_id: &str,
    avatar: Option<&Avatar>,
    cache: &mut Option<Option<TextureHandle>>,
) {
    let texture = cache.get_or_insert_with(|| {
        let avatar = avatar?;

        Some(avatar_texture(ui, texture_id, avatar))
    });

    show_avatar_texture(ui, texture.as_ref());
}

pub(super) fn show_peer_avatar(
    ui: &mut Ui,
    peer_id: PlayerId,
    avatar: Option<&Avatar>,
    peer_avatars: &mut BTreeMap<PlayerId, Option<TextureHandle>>,
) {
    let texture = peer_avatars.entry(peer_id).or_insert_with(|| {
        let avatar = avatar?;

        Some(avatar_texture(
            ui,
            &format!("rollback-peer-avatar-{peer_id}"),
            avatar,
        ))
    });

    show_avatar_texture(ui, texture.as_ref());
}

fn show_avatar_texture(ui: &mut Ui, texture: Option<&TextureHandle>) {
    let size = vec2(AVATAR_SIDE, AVATAR_SIDE);

    match texture {
        Some(texture) => {
            ui.add(
                Image::new(texture)
                    .fit_to_exact_size(size)
                    .corner_radius(CornerRadius::same(6)),
            );
        }
        None => {
            Frame::group(ui.style())
                .inner_margin(0.0)
                .corner_radius(CornerRadius::same(6))
                .show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        icon::USERS,
                        FontId::proportional(AVATAR_SIDE / 2.0),
                        ui.visuals().weak_text_color(),
                    );
                });
        }
    }
}

pub(super) fn show_player(
    ui: &mut Ui,
    name: &str,
    role: Option<&str>,
    status: Option<RichText>,
    player_id: Option<PlayerId>,
) {
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.strong(name);

            if let Some(role) = role {
                ui.weak(role);
            }

            if let Some(status) = status {
                ui.label(status);
            }
        });

        if let Some(player_id) = player_id {
            ui.horizontal(|ui| {
                ui.weak(fingerprint_text(player_id));

                if ui
                    .small_button(icon::COPY)
                    .on_hover_text(t!("rollback.copy_id"))
                    .clicked()
                {
                    ui.ctx().copy_text(player_id.to_string());
                }
            });
        }
    });
}

/// Returns true if the selection changed
pub(super) fn show_device_combo(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    selected: &mut Option<ResourcePath>,
    devices: &[ResourcePath],
) -> bool {
    // No machine means nothing to assign yet
    if devices.is_empty() {
        ui.label("");

        return false;
    }

    let mut changed = false;

    ComboBox::from_id_salt(id)
        .selected_text(format_device(selected.as_ref()))
        .show_ui(ui, |ui| {
            changed |= ui
                .selectable_value(selected, None, t!("rollback.spectating"))
                .changed();

            for device in devices {
                changed |= ui
                    .selectable_value(selected, Some(device.clone()), device.to_string())
                    .changed();
            }
        });

    changed
}

/// Returns true if the notice was dismissed
pub(super) fn show_notice(ui: &mut Ui, message: &str) -> bool {
    let color = ui.visuals().error_fg_color;

    ui.horizontal_wrapped(|ui| {
        ui.colored_label(color, icon::TRIANGLE_ALERT);
        ui.colored_label(color, message);

        ui.small_button(icon::CIRCLE_X)
            .on_hover_text(t!("rollback.dismiss"))
            .clicked()
    })
    .inner
}

/// Returns true if cancel was clicked
pub(super) fn show_progress(ui: &mut Ui, message: &str) -> bool {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(message);

        ui.button(t!("rollback.cancel")).clicked()
    })
    .inner
}

pub(super) fn show_waiting(ui: &mut Ui, message: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(message);
    });
}

pub(super) fn show_session_status(ui: &mut Ui, status: SessionStatus) {
    settings_grid("rollback_session_status").show(ui, |ui| {
        ui.label(t!("rollback.state"));
        if status.holding {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                t!("rollback.status_waiting_peer"),
            );
        } else {
            ui.label(t!("rollback.status_synced"));
        }
        ui.end_row();

        ui.label(t!("rollback.input_delay"));
        ui.label(format_duration(status.input_delay, Direction::Sign));
        ui.end_row();

        ui.label(t!("rollback.lead"));
        ui.label(format_duration(status.ahead, Direction::ForceSign));
        ui.end_row();

        ui.label(t!("rollback.rollbacks"));
        ui.label(status.rollbacks.to_string());
        ui.end_row();
    });
}

pub(super) struct LobbyOptions<'a> {
    pub(super) limit_guests: &'a mut bool,
    pub(super) max_guests: &'a mut usize,
    pub(super) read_only_by_default: bool,
    pub(super) allowlist_enabled: bool,
    pub(super) allowlist: &'a BTreeSet<PlayerId>,
    pub(super) allowlist_input: &'a mut String,
    pub(super) allowlist_error: &'a mut Option<String>,
    pub(super) actions: &'a mut Vec<LobbyAction>,
}

impl Widget for LobbyOptions<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        settings_grid("rollback_lobby_options")
            .show(ui, |ui| self.show_rows(ui))
            .response
    }
}

impl LobbyOptions<'_> {
    pub(super) fn show_rows(self, ui: &mut Ui) {
        let Self {
            limit_guests,
            max_guests,
            mut read_only_by_default,
            mut allowlist_enabled,
            allowlist,
            allowlist_input,
            allowlist_error,
            actions,
        } = self;

        ui.label(t!("rollback.lobby"));
        ui.horizontal(|ui| {
            let mut changed = ui
                .checkbox(limit_guests, t!("rollback.limit_guests"))
                .changed();

            if *limit_guests {
                changed |= ui.add(Slider::new(max_guests, 1..=16)).changed();
            }

            if changed {
                actions.push(LobbyAction::SetGuestLimit(
                    limit_guests.then_some(*max_guests),
                ));
            }
        });
        ui.end_row();

        ui.label("");
        if ui
            .checkbox(&mut read_only_by_default, t!("rollback.read_only_default"))
            .on_hover_text(t!("rollback.read_only_hint"))
            .changed()
        {
            actions.push(LobbyAction::SetReadOnlyByDefault(read_only_by_default));
        }
        ui.end_row();

        ui.label("");
        if ui
            .checkbox(&mut allowlist_enabled, t!("rollback.allowlist_only"))
            .changed()
        {
            actions.push(LobbyAction::AllowlistToggle(allowlist_enabled));
        }
        ui.end_row();

        ui.label(t!("rollback.allowlist"));
        ui.horizontal(|ui| {
            let response = ui.add(
                singleline_text_edit(allowlist_input).hint_text(t!("rollback.allowlist_hint")),
            );
            let submitted = ui.button(t!("rollback.allowlist_add")).clicked()
                || (response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)));

            if submitted {
                match allowlist_input.trim().parse::<PlayerId>() {
                    Ok(player_id) => {
                        actions.push(LobbyAction::AllowlistAdd(player_id));
                        allowlist_input.clear();
                        *allowlist_error = None;
                    }
                    Err(error) => *allowlist_error = Some(error.to_string()),
                }
            }
        });
        ui.end_row();

        if let Some(error) = allowlist_error.as_deref() {
            ui.label("");
            ui.colored_label(ui.visuals().error_fg_color, error);
            ui.end_row();
        }

        if allowlist.is_empty() {
            ui.label("");
            ui.weak(t!("rollback.allowlist_empty"));
            ui.end_row();
        }

        for &player_id in allowlist {
            ui.label("");
            ui.horizontal(|ui| {
                ui.label(fingerprint_text(player_id));

                if ui.button(t!("rollback.allowlist_remove")).clicked() {
                    actions.push(LobbyAction::AllowlistRemove(player_id));
                }
            });
            ui.end_row();
        }
    }
}

fn format_duration(seconds: f32, direction: Direction) -> String {
    let duration = SignedDuration::try_from_secs_f32(seconds).unwrap_or_default();

    DURATION_PRINTER
        .direction(direction)
        .duration_to_string(&duration)
}

pub(super) fn format_device(device: Option<&ResourcePath>) -> String {
    device.map_or_else(
        || t!("rollback.spectating").into_owned(),
        ToString::to_string,
    )
}
