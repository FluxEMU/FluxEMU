use egui::{Button, Frame, Id, Key, Panel, Rect, Response, RichText, Ui, Widget};
use strum::{AsRefStr, EnumIter, IntoEnumIterator};

use crate::icon;

// Window to bar height ratio below which the bar collapses while the page is in use
const COMPACT_HEIGHT_RATIO: f32 = 7.0;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, EnumIter, AsRefStr)]
pub enum TabId {
    Machine,
    #[default]
    Library,
    Snapshots,
    Saves,
    Controllers,
    FileBrowser,
    Rollback,
    Settings,
}

impl TabId {
    fn needs_machine(self) -> bool {
        matches!(self, Self::Snapshots | Self::Saves | Self::Machine)
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Machine => icon::PLAY,
            Self::Library => icon::LIBRARY,
            Self::Snapshots => icon::CAMERA,
            Self::Saves => icon::SAVE,
            Self::Controllers => icon::GAMEPAD_2,
            Self::FileBrowser => icon::FOLDER_OPEN,
            Self::Rollback => icon::USERS,
            Self::Settings => icon::SETTINGS,
        }
    }
}

pub struct MenuPanel {
    pub current_tab: TabId,
    pub is_expanded: bool,
    pub machine_running: bool,
    tab_button_ids: Vec<Id>,
    bar_rect: Option<Rect>,
    focus_current_tab: bool,
}

impl Default for MenuPanel {
    fn default() -> Self {
        Self {
            current_tab: TabId::default(),
            is_expanded: true,
            machine_running: false,
            tab_button_ids: Vec::new(),
            bar_rect: None,
            focus_current_tab: false,
        }
    }
}

impl Widget for &mut MenuPanel {
    fn ui(self, ui: &mut Ui) -> Response {
        if self.current_tab.needs_machine() && !self.machine_running {
            self.current_tab = TabId::default();
        }

        let compact = self.bar_rect.is_some_and(|bar_rect| {
            ui.ctx().content_rect().height() < COMPACT_HEIGHT_RATIO * bar_rect.height()
        });

        if !compact || self.current_tab == TabId::Machine {
            let mut is_expanded = self.is_expanded;
            let response = Panel::top("menu_selection")
                .show_collapsible(ui, &mut is_expanded, |ui| self.show_tabs(ui))
                .map(|inner| inner.response)
                .unwrap_or_else(|| ui.response());
            self.is_expanded = is_expanded;

            return response;
        }

        self.auto_collapse(ui);

        let mut is_expanded = self.is_expanded;
        let inner = Panel::show_switched(
            ui,
            &mut is_expanded,
            Panel::top("menu_handle"),
            Panel::top("menu_selection"),
            |ui, expanded| {
                if expanded {
                    self.show_tabs(ui);

                    false
                } else {
                    let nothing_focused = ui.memory(|memory| memory.focused().is_none());
                    let handle = ui
                        .vertical_centered(|ui| {
                            ui.add(
                                Button::new(icon::ARROW_DOWN)
                                    .frame(false)
                                    .min_size(egui::vec2(ui.available_width(), 0.0)),
                            )
                        })
                        .inner;

                    // Full width so up from anywhere along the top of the page lands on it
                    handle.clicked()
                        || handle.has_focus()
                        || (nothing_focused && ui.input(|input| input.key_pressed(Key::ArrowUp)))
                }
            },
        );
        self.is_expanded = is_expanded;

        if inner.inner {
            self.expand(ui);
        }

        inner.response
    }
}

impl MenuPanel {
    fn show_tabs(&mut self, ui: &mut Ui) {
        let machine_running = self.machine_running;
        let visible_tabs =
            move || TabId::iter().filter(move |tab| machine_running || !tab.needs_machine());

        let response = Frame::default()
            .inner_margin(ui.spacing().menu_margin)
            .show(ui, |ui| {
                let button_size = egui::vec2(48.0, 48.0);
                let count = visible_tabs().count() as f32;

                let spacing = ui.spacing().item_spacing.x;
                let total_width = count * button_size.x + (count - 1.0) * spacing;

                self.tab_button_ids.clear();

                ui.horizontal(|ui| {
                    ui.add_space(((ui.available_width() - total_width) / 2.0).max(0.0));

                    for tab in visible_tabs() {
                        let mut icon = RichText::new(tab.icon()).size(32.0);

                        if self.current_tab == tab {
                            icon = icon.strong();
                        }

                        let response = ui.add_sized(button_size, Button::new(icon));
                        self.tab_button_ids.push(response.id);

                        if self.focus_current_tab && self.current_tab == tab {
                            response.request_focus();
                            self.focus_current_tab = false;
                        }

                        if response.clicked() {
                            self.current_tab = tab;
                        }

                        // If nothing is focused, focus on the default button
                        if tab == TabId::default() && ui.memory(|memory| memory.focused().is_none())
                        {
                            response.request_focus();
                        }
                    }
                });
            })
            .response;

        self.bar_rect = Some(response.rect);
    }

    fn auto_collapse(&mut self, ui: &mut Ui) {
        if !self.is_expanded {
            return;
        }

        let focus_left_bar = ui.memory(|memory| {
            memory
                .focused()
                .is_some_and(|id| !self.tab_button_ids.contains(&id))
        });
        let pressed_outside_bar = ui.input(|input| {
            input.pointer.any_pressed()
                && input
                    .pointer
                    .press_origin()
                    .zip(self.bar_rect)
                    .is_some_and(|(origin, bar_rect)| !bar_rect.contains(origin))
        });

        if focus_left_bar || pressed_outside_bar {
            self.is_expanded = false;
        }
    }

    fn expand(&mut self, ui: &mut Ui) {
        self.is_expanded = true;
        self.focus_current_tab = true;
        ui.ctx().request_repaint();
    }
}
