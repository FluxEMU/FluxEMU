use egui::{ComboBox, ScrollArea, Ui};
use fluxemu_frontend::Platform;
use fluxemu_identity::PlayerId;
use fluxemu_input::host::{HostInputDeviceInstanceId, HostInputDeviceKind};
use fluxemu_netplay::{DeviceOwner, GuestProgramView, LobbyView};
use fluxemu_runtime::ResourcePath;
use rust_i18n::t;

// TODO: This is an extremely bare-bones implementation, I need to flesh it out and make it look nice
use crate::{Frontend, icon, settings::settings_grid};

const SECTION_SPACING: f32 = 6.0;

struct HostDeviceRow {
    id: HostInputDeviceInstanceId,
    name: String,
    kind: HostInputDeviceKind,
    controlled: Vec<ResourcePath>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnerKind {
    Local,
    Remote,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NetplayPortTarget {
    Unassigned,
    Host,
    Guest(PlayerId),
}

enum ControllerAction {
    AssignNetplayPort {
        device: ResourcePath,
        previous: NetplayPortTarget,
        target: NetplayPortTarget,
    },
    AssignPhysicalDevice {
        host_device: HostInputDeviceInstanceId,
        target: Option<ResourcePath>,
    },
}

impl<P: Platform> Frontend<P> {
    pub fn handle_controllers(&mut self, ui: &mut Ui) {
        let machine_devices = self.sorted_machine_input_devices();

        let mut host_devices: Vec<_> = self
            .core
            .host_input_devices()
            .map(|device| {
                let controlled: Vec<_> = self
                    .core
                    .controlled_guest_devices(self.session, device.id)
                    .cloned()
                    .collect();

                HostDeviceRow {
                    id: device.id,
                    name: device.name.to_owned(),
                    kind: device.kind,
                    controlled,
                }
            })
            .collect();

        host_devices.sort_by(|a, b| {
            (a.kind as u8, a.name.as_str(), a.id).cmp(&(b.kind as u8, b.name.as_str(), b.id))
        });

        let mut actions = Vec::new();

        {
            let lobby_view = self.rollback_state.lobby.view();

            let host_guests: Vec<_> = match &lobby_view {
                LobbyView::Hosting(host) if host.has_program => host
                    .guests
                    .iter()
                    .map(|guest| (guest.id, guest.profile.name.to_string()))
                    .collect(),
                _ => Vec::new(),
            };

            let assignable_local_ports: Vec<_> = match &lobby_view {
                LobbyView::Hosting(host) if host.has_program => {
                    host.host_device.cloned().into_iter().collect()
                }
                LobbyView::Joined(guest) => match guest.program {
                    GuestProgramView::Running {
                        assigned_device: Some(device),
                        ..
                    } => vec![device.clone()],
                    _ => Vec::new(),
                },
                _ => machine_devices.clone(),
            };

            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                show_section_heading(ui, &t!("controllers.guest_heading"));

                if machine_devices.is_empty() {
                    ui.weak(t!("controllers.no_machine"));
                } else {
                    settings_grid("guest_controllers")
                        .num_columns(3)
                        .show(ui, |ui| {
                            for device in &machine_devices {
                                let local_names: Vec<_> = self
                                    .core
                                    .controlling_host_devices(self.session, device)
                                    .map(|host_device| host_device.name.to_owned())
                                    .collect();

                                let (owner, subtitle, owner_kind) =
                                    virtual_input_device_owner(device, &local_names, &lobby_view);

                                VirtualControllerRow {
                                    device,
                                    owner: &owner,
                                    subtitle: subtitle.as_deref(),
                                    owner_kind,
                                    host_port_owner: host_port_owner(device, &lobby_view),
                                    host_guests: &host_guests,
                                    actions: &mut actions,
                                }
                                .show(ui);
                                ui.end_row();
                            }
                        });
                }

                ui.add_space(SECTION_SPACING);
                show_section_heading(ui, &t!("controllers.host_heading"));

                if host_devices.is_empty() {
                    ui.weak(t!("controllers.no_host"));
                } else {
                    settings_grid("host_controllers").show(ui, |ui| {
                        for row in &host_devices {
                            show_physical_controller_row(
                                ui,
                                row,
                                &assignable_local_ports,
                                &mut actions,
                            );
                            ui.end_row();
                        }
                    });
                }
            });
        }

        for action in actions {
            self.apply_controller_action(action);
        }
    }

    fn apply_controller_action(&mut self, action: ControllerAction) {
        match action {
            ControllerAction::AssignNetplayPort {
                device,
                previous,
                target,
            } => match target {
                NetplayPortTarget::Unassigned => match previous {
                    NetplayPortTarget::Host => {
                        self.rollback_state.lobby.assign_host_device(
                            &mut self.core,
                            self.session,
                            None,
                        );
                    }
                    NetplayPortTarget::Guest(guest_id) => {
                        self.rollback_state.lobby.assign_guest_device(
                            &mut self.core,
                            self.session,
                            guest_id,
                            None,
                        );
                    }
                    NetplayPortTarget::Unassigned => {}
                },
                NetplayPortTarget::Host => {
                    self.rollback_state.lobby.assign_host_device(
                        &mut self.core,
                        self.session,
                        Some(device),
                    );
                }
                NetplayPortTarget::Guest(guest_id) => {
                    self.rollback_state.lobby.assign_guest_device(
                        &mut self.core,
                        self.session,
                        guest_id,
                        Some(device),
                    );
                }
            },
            ControllerAction::AssignPhysicalDevice {
                host_device,
                target,
            } => {
                self.core
                    .assign_host_input_device(self.session, host_device, target);
            }
        }
    }
}

fn show_section_heading(ui: &mut Ui, heading: &str) {
    ui.heading(heading);
    ui.separator();
    ui.add_space(SECTION_SPACING);
}

/// Returns `None` unless the local player is hosting and can reassign ports
fn host_port_owner(device: &ResourcePath, lobby_view: &LobbyView<'_>) -> Option<NetplayPortTarget> {
    let LobbyView::Hosting(host) = lobby_view else {
        return None;
    };

    if !host.has_program {
        return None;
    }

    if host.host_device == Some(device) {
        return Some(NetplayPortTarget::Host);
    }

    let owner = host
        .guests
        .iter()
        .find(|guest| guest.assigned_device == Some(device))
        .map_or(NetplayPortTarget::Unassigned, |guest| {
            NetplayPortTarget::Guest(guest.id)
        });

    Some(owner)
}

fn virtual_input_device_owner(
    device: &ResourcePath,
    local_names: &[String],
    lobby_view: &LobbyView<'_>,
) -> (String, Option<String>, Option<OwnerKind>) {
    let local_summary = (!local_names.is_empty()).then(|| local_names.join(", "));

    match lobby_view {
        LobbyView::Hosting(host) if host.has_program => {
            if host.host_device == Some(device) {
                (
                    t!("controllers.you_host").into_owned(),
                    local_summary,
                    Some(OwnerKind::Local),
                )
            } else if let Some(guest) = host
                .guests
                .iter()
                .find(|guest| guest.assigned_device == Some(device))
            {
                (
                    t!(
                        "controllers.remote_player",
                        name = guest.profile.name.as_str()
                    )
                    .into_owned(),
                    None,
                    Some(OwnerKind::Remote),
                )
            } else {
                (t!("controllers.unassigned").into_owned(), None, None)
            }
        }
        LobbyView::Joined(guest) => {
            let is_mine = matches!(
                guest.program,
                GuestProgramView::Running {
                    assigned_device: Some(assigned),
                    ..
                } if assigned == device
            );

            if is_mine {
                (
                    t!("controllers.you").into_owned(),
                    local_summary,
                    Some(OwnerKind::Local),
                )
            } else if let Some(owner) = guest.device_assignments.get(device) {
                let label = match owner {
                    DeviceOwner::Host => {
                        let name = if guest.host_profile.name.is_empty() {
                            t!("rollback.role_host").into_owned()
                        } else {
                            guest.host_profile.name.to_string()
                        };
                        t!("controllers.remote_host", name = name).into_owned()
                    }
                    DeviceOwner::Guest { name, .. } => {
                        t!("controllers.remote_player", name = name).into_owned()
                    }
                };
                (label, None, Some(OwnerKind::Remote))
            } else {
                (t!("controllers.unassigned").into_owned(), None, None)
            }
        }
        _ => match local_summary {
            Some(local) => (
                t!("controllers.status_local").into_owned(),
                Some(local),
                Some(OwnerKind::Local),
            ),
            None => (t!("controllers.unassigned").into_owned(), None, None),
        },
    }
}

struct VirtualControllerRow<'a> {
    device: &'a ResourcePath,
    owner: &'a str,
    subtitle: Option<&'a str>,
    owner_kind: Option<OwnerKind>,
    host_port_owner: Option<NetplayPortTarget>,
    host_guests: &'a [(PlayerId, String)],
    actions: &'a mut Vec<ControllerAction>,
}

impl VirtualControllerRow<'_> {
    fn show(self, ui: &mut Ui) {
        let Self {
            device,
            owner,
            subtitle,
            owner_kind,
            host_port_owner,
            host_guests,
            actions,
        } = self;

        ui.label(format!("{} {}", icon::GAMEPAD_2, device));

        if let Some(current_owner) = host_port_owner {
            let mut selected = current_owner;

            ComboBox::from_id_salt(("controller_port_owner", device))
                .selected_text(owner)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut selected,
                        NetplayPortTarget::Unassigned,
                        t!("controllers.unassigned"),
                    );
                    ui.selectable_value(
                        &mut selected,
                        NetplayPortTarget::Host,
                        t!("controllers.you_host"),
                    );

                    for (guest_id, guest_name) in host_guests {
                        ui.selectable_value(
                            &mut selected,
                            NetplayPortTarget::Guest(*guest_id),
                            t!("controllers.remote_player", name = guest_name),
                        );
                    }
                });

            if selected != current_owner {
                actions.push(ControllerAction::AssignNetplayPort {
                    device: device.clone(),
                    previous: current_owner,
                    target: selected,
                });
            }
        } else {
            match owner_kind {
                Some(OwnerKind::Local) => ui.strong(owner),
                Some(OwnerKind::Remote) => ui.label(owner),
                None => ui.weak(owner),
            };
        }

        if let Some(subtitle) = subtitle {
            ui.weak(subtitle);
        }
    }
}

fn show_physical_controller_row(
    ui: &mut Ui,
    row: &HostDeviceRow,
    assignable_ports: &[ResourcePath],
    actions: &mut Vec<ControllerAction>,
) {
    let (device_icon, kind_label) = match row.kind {
        HostInputDeviceKind::Keyboard => (icon::KEYBOARD, t!("controllers.kind_keyboard")),
        HostInputDeviceKind::Gamepad => (icon::GAMEPAD_2, t!("controllers.kind_gamepad")),
    };

    ui.label(format!("{} {}", device_icon, row.name))
        .on_hover_text(kind_label);

    if assignable_ports.is_empty() {
        if row.controlled.is_empty() {
            ui.weak(t!("controllers.not_bound"));
        } else {
            let targets = row
                .controlled
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");

            ui.label(targets);
        }

        return;
    }

    let current = row.controlled.first();
    let mut selected = current.cloned();
    let selected_text = current.map_or_else(
        || t!("controllers.not_bound").into_owned(),
        ToString::to_string,
    );

    ComboBox::from_id_salt(("physical_controller_port", row.id))
        .selected_text(selected_text)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut selected, None, t!("controllers.not_bound"));

            for port in assignable_ports {
                ui.selectable_value(&mut selected, Some(port.clone()), port.to_string());
            }
        });

    if selected.as_ref() != current {
        actions.push(ControllerAction::AssignPhysicalDevice {
            host_device: row.id,
            target: selected,
        });
    }
}
