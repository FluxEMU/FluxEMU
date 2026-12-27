use egui::{Align2, CornerRadius, FontId, Frame, Image, RichText, Sense, TextureHandle, Ui, vec2};
use fluxemu_identity::{Avatar, PlayerId};
use rust_i18n::t;

use crate::{icon, profile::avatar_texture};

const AVATAR_SIDE: f32 = 40.0;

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
