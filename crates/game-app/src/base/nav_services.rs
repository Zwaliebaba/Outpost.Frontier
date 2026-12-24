//! The navigation bar's service tabs (`nav_bar.cpp`; work package P5.9):
//! the news (type 2), the mission vendor (3), the ship dealer (7) and the
//! repair (0xc). A tab opens by sliding from its place to its type's target
//! (`OpenService`), where a background grows from the type's scale to full
//! size (`OnMoveFinished`) and the service's window comes up
//! (`OnScaleFinished`); it closes the other way (`CloseService`: the
//! background shrinks, then the tab slides home and is enabled again). An
//! open or close asked while the bar animates waits for it to end
//! (`QueuedOpen`, `QueuedClose`). `NavBarCloseService` is the windows'
//! close of the open service.
//!
//! The finishes' calls on the rest of the client (the NeuroNet bar's modal
//! open, the room's buttons told, the base's visit flag) are kept for the
//! base frame, which runs them after the bar's update
//! ([`NavBar::run_update_actions`], D1710).

use neuron_client::ui::tree::{NodeId, Property, Ui};
use neuron_core::id::make_location_id;
use neuron_core::math::{Matrix, Transform, Vector};

use super::nav_bar::{ANIM_SECONDS, NavBar, NavBarCalls, NavRoom, create_frame_mesh};
use crate::neuronet;

/// A service tab's type (`IsServiceType`).
#[must_use]
pub fn is_service_type(kind: u32) -> bool {
    matches!(kind, 2 | 3 | 7 | 0xc)
}

/// The service windows `NotifyServiceWindows` tells, in its order.
pub const SERVICE_WINDOWS: [&[u8]; 4] = [
    neuronet::repair::CLASS,
    neuronet::ship_trader::CLASS,
    neuronet::news::CLASS,
    neuronet::mission_vendor::CLASS,
];

/// `G_NavBarRepairTarget` and `G_NavBarShipTarget`: (0, -0.35, 0).
const SHIP_TARGET: Vector = Vector::new(0.0, f32::from_bits(0xbeb3_3333), 0.0);
/// `G_NavBarNewsTarget` and `G_NavBarMissionTarget`: (0, -0.4, 0).
const NEWS_TARGET: Vector = Vector::new(0.0, f32::from_bits(0xbecc_cccd), 0.0);

/// A service tab's target (`OpenService`'s switch); none for another type.
fn target(kind: u32) -> Option<Vector> {
    match kind {
        0xc | 7 => Some(SHIP_TARGET),
        2 | 3 => Some(NEWS_TARGET),
        _ => None,
    }
}

/// `NavBar::ServiceScale`: 0.08 for the news, missions and repair, 0.05
/// for the ship dealer, 1 for any other type.
#[must_use]
pub fn service_scale(kind: u32) -> f32 {
    match kind {
        2 | 3 | 0xc => f32::from_bits(0x3da3_d70a),
        7 => f32::from_bits(0x3d4c_cccd),
        _ => 1.0,
    }
}

/// `MakeServiceBackground`'s mesh and place for a service type.
fn background(kind: u32) -> Option<(&'static [u8], Vector)> {
    match kind {
        0xc => Some((
            b"Interface\\NeuroNet\\Inventory\\repair_bakgrnd.cmp",
            Vector::new(0.0, 0.0, f32::from_bits(0xbf8c_cccd)),
        )),
        7 => Some((
            b"Interface\\NeuroNet\\Inventory\\INV_biginforcard_center.cmp",
            Vector::new(
                0.0,
                f32::from_bits(0xbdb0_20c5),
                f32::from_bits(0xbfa4_dd2f),
            ),
        )),
        2 | 3 => Some((
            b"Interface\\NeuroNet\\NewsVendor\\NEWS_background.cmp",
            Vector::new(
                0.0,
                f32::from_bits(0xbdcc_cccd),
                f32::from_bits(0xbfbf_be77),
            ),
        )),
        _ => None,
    }
}

/// `NNRepair`'s place: (0, 0, -1.1).
const REPAIR_AT: Vector = Vector::new(0.0, 0.0, f32::from_bits(0xbf8c_cccd));

/// A call a service finish makes outside the bar, run by the base frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceCall {
    /// `NnMainButtonOnModalOpen`.
    ModalOpen,
    /// `RoomControlNotifyControllers(room, -1, 3, value)`.
    NotifyRoom(i32),
    /// The base's solar marked in the player's visit flags with the flag.
    MarkVisit(u8),
}

/// `NotifyServiceWindow(name)`: the window of that name, when one exists,
/// told to close (property 0x4e).
pub fn notify_service_window(ui: &mut Ui, name: &[u8]) {
    if let Some(window) = ui.find_by_name(name) {
        ui.property(window, Property::Other(0x4e, 0, 0));
    }
}

/// `NavBar::NotifyServiceWindows`: the repair, ship dealer, news and
/// mission vendor windows told, in that order.
pub fn notify_service_windows(ui: &mut Ui) {
    for name in SERVICE_WINDOWS {
        notify_service_window(ui, name);
    }
}

impl NavBar {
    /// `IsAnimating`: the mover or the scaler runs.
    #[must_use]
    pub fn is_animating(&self) -> bool {
        self.mover.is_active() || self.scaler.is_active()
    }

    /// `ButtonMover::Finish`: a running slide ends at once, with its finish
    /// handler (`OnMoveFinished`).
    pub fn finish_slide(&mut self, ui: &mut Ui) {
        if self.mover.finish(ui) {
            self.on_move_finished(ui);
        }
    }

    /// The first open service tab (`bRoomSwitch == 0`, `bOpen`).
    fn open_tab(&self) -> Option<usize> {
        self.buttons.iter().position(|b| !b.room_switch && b.open)
    }

    /// `NavBar::OpenService(button)`: queued while the bar animates; else
    /// the modal open (kept for the base frame), the sound, the tab slid
    /// from where it is to its type's target and open (the repair tab
    /// asks for the desk after). Another type does nothing.
    pub fn open_service(&mut self, ui: &mut Ui, index: usize) {
        if self.is_animating() {
            self.queued_open = Some(index);
            return;
        }
        self.service_calls.push(ServiceCall::ModalOpen);
        ui.services.play_or_rewind_ui_sound_slot(0x1b);
        let Some(button) = self.buttons.get(index) else {
            return;
        };
        let Some(end) = target(button.kind) else {
            return;
        };
        let (control, kind) = (button.control, button.kind);
        let mut at = Vector::ZERO;
        ui.property(control, Property::GetOffset(&mut at));
        self.buttons[index].open = true;
        self.buttons[index].position = [at.x, at.y, at.z];
        if kind == 0xc {
            self.return_to_desk = true;
        }
        self.mover.start(f32::from_bits(ANIM_SECONDS));
        self.mover.add_button(Some(control), at, end);
    }

    /// `NavBar::CloseService(button)`: queued while the bar animates; else
    /// the sound and the type's background shrunk from full size to its
    /// scale, the tab the closing one.
    pub fn close_service(&mut self, ui: &mut Ui, index: usize) {
        if self.is_animating() {
            self.queued_close = Some(index);
            return;
        }
        self.start_close(ui, index);
    }

    /// The close's body (`CloseService` past its queue, inlined in
    /// `Update`'s queued close).
    fn start_close(&mut self, ui: &mut Ui, index: usize) {
        self.closing = Some(index);
        ui.services.play_or_rewind_ui_sound_slot(0x1b);
        let kind = self.buttons.get(index).map_or(0, |b| b.kind);
        self.make_service_background(ui, kind, 1.0);
        self.scaler.start(f32::from_bits(ANIM_SECONDS));
        self.scaler
            .add_button(self.scaled_background, 1.0, service_scale(kind));
    }

    /// The scaled background deleted (`Win3DDeleteTree`).
    fn delete_background(&mut self, ui: &mut Ui) {
        if let Some(bg) = self.scaled_background.take() {
            ui.delete_tree(bg);
        }
    }

    /// `MakeServiceBackground(type, scale)` through `MakeScaledBackground`:
    /// the old background deleted, the type's mesh made at its place as
    /// "ScaledBackground" under the bar, its instance's rotation the
    /// identity times `scale` at its translation. Another type makes none.
    fn make_service_background(&mut self, ui: &mut Ui, kind: u32, scale: f32) {
        let Some((mesh, at)) = background(kind) else {
            return;
        };
        self.delete_background(ui);
        let Some(bar) = self.node else {
            return;
        };
        self.scaled_background = create_frame_mesh(ui, bar, b"ScaledBackground", mesh, at);
        let Some(bg) = self.scaled_background else {
            return;
        };
        if let Some(m) = ui.win_control_mut(bg).and_then(|c| c.mesh.as_mut()) {
            let translation = m.transform().translation;
            let rotation = Matrix::from_rows(
                Matrix::IDENTITY
                    .m
                    .map(|row| row.map(|v| (f64::from(v) * f64::from(scale)) as f32)),
            );
            m.set_transform(Transform {
                rotation,
                translation,
            });
        }
    }

    /// `NavBar::OnMoveFinished`: a closed tab is home (the dealer tabs
    /// swapped back for the ship dealer, the repair tab refreshed); else
    /// the open tab's background grows from its type's scale to full size
    /// and the tab is disabled.
    pub fn on_move_finished(&mut self, ui: &mut Ui) {
        if let Some(closing) = self.closing.take() {
            if self.buttons.get(closing).is_some_and(|b| b.kind == 7) {
                self.toggle_dealer_tabs(ui, false);
            }
            self.refresh_repair_tab(ui, false);
            return;
        }
        self.delete_background(ui);
        let Some(index) = self.open_tab() else {
            return;
        };
        let kind = self.buttons[index].kind;
        let scale = service_scale(kind);
        self.make_service_background(ui, kind, scale);
        self.scaler.start(f32::from_bits(ANIM_SECONDS));
        self.scaler.add_button(self.scaled_background, scale, 1.0);
        self.buttons[index].disabled = true;
        ui.property(self.buttons[index].control, Property::Inactive(true));
    }

    /// `NavBar::OnScaleFinished`: a closing tab's background deleted and
    /// the tab slid home from its target, enabled and closed; else the
    /// grown background deleted and the open tab's window brought up: the
    /// news and mission vendor through the room's buttons (after the modal
    /// open), the repair window placed at (0, 0, -1.1), the ship dealer's
    /// (the base marked visited for it, the desk tab back).
    pub fn on_scale_finished(&mut self, ui: &mut Ui) {
        if let Some(closing) = self.closing {
            self.delete_background(ui);
            let Some(button) = self.buttons.get(closing) else {
                return;
            };
            let Some(from) = target(button.kind) else {
                return;
            };
            let (control, home) = (button.control, button.position);
            self.mover.start(f32::from_bits(ANIM_SECONDS));
            self.buttons[closing].open = false;
            self.mover
                .add_button(Some(control), from, Vector::new(home[0], home[1], home[2]));
            self.buttons[closing].disabled = false;
            ui.property(control, Property::Inactive(false));
            return;
        }
        self.delete_background(ui);
        let Some(index) = self.open_tab() else {
            return;
        };
        match self.buttons[index].kind {
            kind @ (2 | 3) => {
                self.service_calls.push(ServiceCall::ModalOpen);
                self.service_calls
                    .push(ServiceCall::NotifyRoom(kind.cast_signed()));
            }
            0xc => {
                if let Some(window) = neuronet::repair::open(ui) {
                    neuronet::repair::place(ui, window, REPAIR_AT);
                }
            }
            7 => {
                self.service_calls.push(ServiceCall::MarkVisit(0x10));
                // `WinFactoryCreate("NN_ShipTrader")`: its `Create` reads
                // the client's state, so the client makes it (decision O70).
                ui.request(crate::client::ClientRequest::OpenShipTrader);
                self.toggle_dealer_tabs(ui, true);
            }
            _ => {}
        }
    }

    /// `NavBar::RefreshRepairTab(force)`: the first repair tab disabled
    /// unless the ship needs repair and `force` is clear; a changed state
    /// lays the tabs out again without sliding.
    pub fn refresh_repair_tab(&mut self, ui: &mut Ui, force: bool) {
        let Some(index) = self
            .buttons
            .iter()
            .position(|b| !b.room_switch && b.kind == 0xc)
        else {
            return;
        };
        let disable = !(self.needs_repair && !force);
        ui.property(self.buttons[index].control, Property::Inactive(disable));
        let old = self.buttons[index].disabled;
        self.buttons[index].disabled = disable;
        if old != disable {
            self.layout_tabs(ui, false);
        }
    }

    /// `Update`'s animations with the bar up past the layout delay: the
    /// mover, then the scaler, each running its finish when it ends this
    /// frame.
    pub(super) fn update_animations(&mut self, ui: &mut Ui) {
        if self.mover.update(ui, ui.frame_time) {
            self.on_move_finished(ui);
        }
        if self.scaler.update(ui, ui.frame_time) {
            self.on_scale_finished(ui);
        }
    }

    /// `Update`'s repair redirect: armed and the bar idle and up, in the
    /// equipment room, the repair tab opens.
    pub(super) fn update_repair_redirect(&mut self, ui: &mut Ui) {
        if !(self.repair_redirect
            && !self.fading()
            && self.layout_delay <= 0.0
            && !self.is_animating()
            && ui.cursor_drawn
            && !ui.services.nn_screen_up())
        {
            return;
        }
        let in_equipment = if self.virtual_room.is_empty() {
            self.location == make_location_id(self.base, b"Equipment")
        } else {
            neuron_core::hash::eq_ignore_case(&self.virtual_room, b"Equipment")
        };
        if !in_equipment {
            return;
        }
        self.repair_redirect = false;
        if let Some(index) = self
            .buttons
            .iter()
            .position(|b| !b.room_switch && b.kind == 0xc)
        {
            self.open_service(ui, index);
        }
    }

    /// `Update`'s queued close, once idle (the windows told first; a close
    /// that finds the bar animating after them is dropped), else its
    /// queued open.
    pub(super) fn update_queued_services(&mut self, ui: &mut Ui) {
        if !self.is_animating()
            && let Some(index) = self.queued_close
        {
            notify_service_windows(ui);
            if self.is_animating() {
                self.queued_close = None;
                return;
            }
            self.start_close(ui, index);
            self.queued_close = None;
            return;
        }
        if !self.is_animating()
            && let Some(index) = self.queued_open.take()
        {
            self.open_service(ui, index);
        }
    }

    /// `OnButtonClicked`'s service tabs. The news and mission vendor: a
    /// closed tab closes the open service first (the windows told) and
    /// opens; an open one tells its window and closes. The ship dealer:
    /// opens, or tells its window and closes. The repair: an open tab
    /// tells its window and closes; else (the modal open) in the equipment
    /// room it opens, elsewhere the equipment room's button is clicked and
    /// the redirect armed. True when the type was a service's.
    pub(super) fn click_service(
        &mut self,
        ui: &mut Ui,
        index: usize,
        room: &NavRoom<'_>,
        calls: &mut dyn NavBarCalls,
    ) -> bool {
        let Some(button) = self.buttons.get(index) else {
            return false;
        };
        let (kind, open) = (button.kind, button.open);
        match kind {
            2 | 3 => {
                if !open {
                    notify_service_windows(ui);
                    if let Some(other) = self.open_tab()
                        && is_service_type(self.buttons[other].kind)
                    {
                        self.close_service(ui, other);
                    }
                    self.open_service(ui, index);
                } else {
                    notify_service_window(
                        ui,
                        if kind == 2 {
                            neuronet::news::CLASS
                        } else {
                            neuronet::mission_vendor::CLASS
                        },
                    );
                    self.close_service(ui, index);
                }
                true
            }
            7 => {
                if open {
                    notify_service_window(ui, neuronet::ship_trader::CLASS);
                    self.close_service(ui, index);
                } else {
                    self.open_service(ui, index);
                }
                true
            }
            0xc => {
                if open {
                    notify_service_window(ui, neuronet::repair::CLASS);
                    self.close_service(ui, index);
                    return true;
                }
                calls.main_button_on_modal_open(ui);
                let equipment = make_location_id(self.base, b"Equipment");
                if self.virtual_room.is_empty() && equipment != 0 {
                    if room.location == equipment {
                        self.open_service(ui, index);
                        return true;
                    }
                    if let Some(door) = self
                        .buttons
                        .iter()
                        .position(|b| b.room_switch && b.kind == equipment)
                    {
                        self.on_button_clicked(ui, door, room, calls);
                        self.repair_redirect = true;
                    }
                } else {
                    if neuron_core::hash::eq_ignore_case(&self.virtual_room, b"Equipment") {
                        self.open_service(ui, index);
                        return true;
                    }
                    // The room button switching to the equipment room.
                    let door = (0..self.buttons.len()).find(|&i| {
                        self.buttons[i].room_switch
                            && self
                                .hotspot(i, room)
                                .and_then(|h| h.room_switch.as_deref())
                                .is_some_and(|r| super::nav_bar::c_str(r) == b"Equipment")
                    });
                    if let Some(door) = door {
                        self.select_room_button(ui, door, room, calls);
                        self.repair_redirect = true;
                    }
                }
                if self.repair_redirect {
                    return true;
                }
                // Else the room button that sets the "Equipment" virtual
                // room, after the layout delay.
                let setter = (0..self.buttons.len()).find(|&i| {
                    self.buttons[i].room_switch
                        && self
                            .hotspot(i, room)
                            .and_then(|h| h.set_virtual_room.as_deref())
                            .is_some_and(|r| super::nav_bar::c_str(r) == b"Equipment")
                });
                if let Some(setter) = setter {
                    self.layout_delay = f32::from_bits(super::nav_bar::LAYOUT_DELAY);
                    self.on_button_clicked(ui, setter, room, calls);
                    self.repair_redirect = true;
                }
                true
            }
            _ => false,
        }
    }

    /// The service calls the bar's update kept, in order, made through
    /// `calls` (the base frame, after the bar's update).
    pub(super) fn run_service_calls(&mut self, ui: &mut Ui, calls: &mut dyn NavBarCalls) {
        for call in std::mem::take(&mut self.service_calls) {
            match call {
                ServiceCall::ModalOpen => calls.main_button_on_modal_open(ui),
                ServiceCall::NotifyRoom(value) => calls.notify_room_buttons(value),
                ServiceCall::MarkVisit(flag) => calls.mark_base_visit(flag),
            }
        }
    }
}

/// `NavBarCloseService(notify)`: on the NavBar, the windows told when
/// `notify`, then the first open tab closed when it is a service's.
pub fn close_open_service(ui: &mut Ui, notify: bool) {
    let Some(bar) = ui.find_by_name(b"NavBar") else {
        return;
    };
    if notify {
        notify_service_windows(ui);
    }
    ui.with_widget(bar, (), |w, ui| {
        if let Some(nav) = w.as_any_mut().downcast_mut::<NavBar>()
            && let Some(index) = nav.open_tab()
            && is_service_type(nav.buttons[index].kind)
        {
            nav.close_service(ui, index);
        }
    });
}

/// `NavBarShowDealerTab`: on the NavBar, `ToggleDealerTabs(false)`.
pub fn show_dealer_tab(ui: &mut Ui) {
    let Some(bar) = ui.find_by_name(b"NavBar") else {
        return;
    };
    ui.with_widget(bar, (), |w, ui| {
        if let Some(nav) = w.as_any_mut().downcast_mut::<NavBar>() {
            nav.toggle_dealer_tabs(ui, false);
        }
    });
}

/// `NavBarOpenDealer(index)`: with the NavBar, its slide finished, the
/// dealer tabs shown and the desk asked for on the return
/// (`bReturnToDesk`); then `NnInventoryOpenShipDealer(index)`: the base
/// market's ship packages in stock (`ClientMarketCollectCategory(market,
/// 3)`), the `index`-th else the first, opened in the ship dealer
/// (`NnInventoryOpenDealer(2, ..., package)`) under the bar's inventory
/// button; no package, nothing opens.
pub fn open_ship_dealer(ui: &mut Ui, index: i32, input: &neuronet::inventory::InventoryInput) {
    let Some(bar) = ui.find_by_name(b"NavBar") else {
        return;
    };
    ui.with_widget(bar, (), |w, ui| {
        if let Some(nav) = w.as_any_mut().downcast_mut::<NavBar>() {
            nav.finish_slide(ui);
            nav.toggle_dealer_tabs(ui, true);
            nav.return_to_desk = true;
        }
    });
    let package = input
        .market
        .as_deref()
        .and_then(|m| ship_package_at(m, index));
    let (Some(package), Some(button)) = (package, ui.find_by_name(b"NNInventoryButton")) else {
        return;
    };
    let _ = neuronet::inventory::open_dealer(ui, button, 2, package, input);
}

/// `NnInventoryOpenShipDealer`'s package: of the market's ship packages
/// in stock (category 3, in key order), the `index`-th, else the first;
/// `None` without one.
#[must_use]
pub fn ship_package_at(market: &neuronet::market::MarketView, index: i32) -> Option<u32> {
    let first = market.collect_category(3).next().map(|g| g.good_id);
    usize::try_from(index)
        .ok()
        .and_then(|i| market.collect_category(3).nth(i))
        .map(|g| g.good_id)
        .or(first)
}

/// `NavBarHasServiceWindow`: with the NavBar, whether a base-service
/// window (repair, ship dealer, news or mission vendor) is open.
#[must_use]
pub fn has_service_window(ui: &Ui) -> bool {
    ui.find_by_name(b"NavBar").is_some()
        && SERVICE_WINDOWS.iter().any(|w| ui.find_by_name(w).is_some())
}

/// `NavBarIsAnimating`: with the NavBar, whether its mover or its scaler
/// runs.
#[must_use]
pub fn bar_is_animating(ui: &Ui) -> bool {
    ui.find_by_name(b"NavBar")
        .and_then(|bar| ui.widget::<NavBar>(bar))
        .is_some_and(NavBar::is_animating)
}

/// `NavBarRefreshRepairTab(force)`: the NavBar's repair tab refreshed.
pub fn refresh_bar_repair_tab(ui: &mut Ui, force: bool) {
    let Some(bar) = ui.find_by_name(b"NavBar") else {
        return;
    };
    ui.with_widget(bar, (), |w, ui| {
        if let Some(nav) = w.as_any_mut().downcast_mut::<NavBar>() {
            nav.refresh_repair_tab(ui, force);
        }
    });
}

/// A window's `NavBarOpenButton(kind)`: kept on the NavBar for the base
/// frame, which has the room the bar's open needs
/// ([`NavBar::run_update_actions`]); nothing without a bar.
pub fn request_open_button(ui: &mut Ui, kind: u32) {
    let Some(bar) = ui.find_by_name(b"NavBar") else {
        return;
    };
    ui.with_widget(bar, (), |w, _| {
        if let Some(nav) = w.as_any_mut().downcast_mut::<NavBar>() {
            nav.open_button_due = Some(kind);
        }
    });
}

/// The window of `name`, when one exists, closed through the bar
/// (`NavBarCloseService(false)`) and deleted with its children (the news
/// vendor button's close before it opens the news).
pub fn close_window(ui: &mut Ui, name: &[u8]) -> Option<NodeId> {
    let window = ui.find_by_name(name)?;
    close_open_service(ui, false);
    ui.delete_tree(window);
    Some(window)
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::tree::Payload;
    use neuron_client::ui::widescreen::Surface;

    use super::*;
    use crate::base::nav_bar::{self, NavBarButton};

    fn ui() -> Ui {
        let mut ui = Ui::new(Surface::new(1024, 768));
        neuron_client::ui::controls::register(&mut ui.factory);
        crate::neuronet::register(&mut ui.factory);
        nav_bar::register(&mut ui.factory);
        ui.cursor_drawn = true;
        ui.frame_time = 0.05;
        ui
    }

    fn button(ui: &mut Ui, name: &[u8], kind: u32, room_switch: bool) -> NavBarButton {
        let control = ui
            .create_by_class(Some(name), b"ButtonControl", None, &mut Payload::None)
            .expect("the control");
        ui.property(control, Property::Offset(Vector::new(0.1, 0.2, -1.0)));
        NavBarButton {
            ids_name: name.to_vec(),
            name: name.to_vec(),
            room_switch,
            kind,
            control,
            hotspot: None,
            disabled: false,
            open: false,
            position: [0.0; 3],
        }
    }

    /// The NavBar made in the tree with `buttons`.
    fn bar(ui: &mut Ui, buttons: Vec<NavBarButton>) -> NodeId {
        let id = nav_bar::ensure(ui).expect("the bar");
        ui.with_widget(id, (), |w, _| {
            let nav = w.as_any_mut().downcast_mut::<NavBar>().expect("a NavBar");
            nav.buttons = buttons;
            nav.base = 0x1234;
            nav.location = 0x99;
        });
        id
    }

    fn with_bar<R>(ui: &mut Ui, id: NodeId, f: impl FnOnce(&mut NavBar, &mut Ui) -> R) -> R {
        let mut f = Some(f);
        let mut out = None;
        ui.with_widget(id, (), |w, ui| {
            let nav = w.as_any_mut().downcast_mut::<NavBar>().expect("a NavBar");
            out = Some((f.take().expect("once"))(nav, ui));
        });
        out.expect("the bar ran")
    }

    /// The bar's animations run until both have ended.
    fn settle(ui: &mut Ui, id: NodeId) {
        for _ in 0..100 {
            let busy = with_bar(ui, id, |nav, ui| {
                nav.update_animations(ui);
                nav.is_animating()
            });
            if !busy {
                return;
            }
        }
        panic!("the bar never settled");
    }

    #[derive(Default)]
    struct Calls {
        log: Vec<String>,
    }

    impl NavBarCalls for Calls {
        fn main_button_on_modal_open(&mut self, _ui: &mut Ui) {
            self.log.push("modal".into());
        }
        fn notify_room_buttons(&mut self, value: i32) {
            self.log.push(format!("notify {value}"));
        }
        fn mark_base_visit(&mut self, flag: u8) {
            self.log.push(format!("visit {flag:#x}"));
        }
    }

    fn room() -> NavRoom<'static> {
        NavRoom {
            hotspots: &[],
            location: 0x99,
        }
    }

    #[test]
    fn the_news_tab_opens_its_service_and_closes_back_home() {
        let mut ui = ui();
        let news = button(&mut ui, b"News", 2, false);
        let id = bar(&mut ui, vec![news]);
        let mut calls = Calls::default();
        with_bar(&mut ui, id, |nav, ui| {
            nav.on_button_clicked(ui, 0, &room(), &mut calls);
            assert!(nav.buttons[0].open);
            assert_eq!(nav.buttons[0].position, [0.1, 0.2, -1.0], "from its place");
            assert!(nav.mover.is_active());
        });
        settle(&mut ui, id);
        let control = with_bar(&mut ui, id, |nav, ui| {
            assert!(nav.buttons[0].disabled, "the open tab is disabled");
            assert!(nav.scaled_background.is_none(), "the grown one is gone");
            nav.run_service_calls(ui, &mut calls);
            let mut at = Vector::ZERO;
            ui.property(nav.buttons[0].control, Property::GetOffset(&mut at));
            // The mover's last step, `start + (end - start) * 1`.
            assert!((at.y - NEWS_TARGET.y).abs() < 1e-6 && at.x == 0.0 && at.z == 0.0);
            nav.buttons[0].control
        });
        assert_eq!(calls.log, ["modal", "modal", "notify 2"]);

        // The open tab clicked again: its window told and the service closed.
        with_bar(&mut ui, id, |nav, ui| {
            nav.on_button_clicked(ui, 0, &room(), &mut calls);
            assert_eq!(nav.closing, Some(0));
            assert!(nav.scaled_background.is_some(), "the background shrinks");
        });
        settle(&mut ui, id);
        with_bar(&mut ui, id, |nav, ui| {
            assert!(!nav.buttons[0].open && !nav.buttons[0].disabled);
            assert_eq!(nav.closing, None);
            let mut at = Vector::ZERO;
            ui.property(control, Property::GetOffset(&mut at));
            assert!(
                (at.x - 0.1).abs() < 1e-6 && (at.y - 0.2).abs() < 1e-6 && at.z == -1.0,
                "home again: {at:?}"
            );
        });
    }

    /// PT176: a slide cut short ends as a slide does: the open tab gets its
    /// background and then its window; a click while the background grows
    /// is swallowed; each open and close restarts its sound.
    #[test]
    fn a_slide_cut_short_still_opens_the_tab() {
        #[derive(Default)]
        struct Slots(std::rc::Rc<std::cell::RefCell<Vec<u32>>>);
        impl neuron_client::ui::services::UiServices for Slots {
            fn play_or_rewind_ui_sound_slot(&mut self, slot: u32) {
                self.0.borrow_mut().push(slot);
            }
        }
        let mut ui = ui();
        let slots = Slots::default();
        let played = slots.0.clone();
        ui.services = Box::new(slots);
        let news = button(&mut ui, b"News", 2, false);
        let id = bar(&mut ui, vec![news]);
        let mut calls = Calls::default();
        let control = with_bar(&mut ui, id, |nav, ui| {
            nav.on_button_clicked(ui, 0, &room(), &mut calls);
            assert!(nav.mover.is_active() && !nav.scaler.is_active());
            nav.finish_slide(ui);
            assert!(!nav.mover.is_active() && nav.scaler.is_active());
            nav.buttons[0].control
        });
        assert_eq!(*played.borrow(), [0x1b]);
        let click = Property::FromChild {
            msg: 0x26,
            from: control,
            value: 0,
        };
        assert_eq!(ui.property(id, click), 1);
        with_bar(&mut ui, id, |nav, _| {
            assert!(nav.take_click().is_none(), "the background still grows");
        });
        settle(&mut ui, id);
        with_bar(&mut ui, id, |nav, _| {
            assert!(nav.buttons[0].open && nav.buttons[0].disabled);
        });
    }

    /// PT306: a tab a window opens (`NavBarOpenButton`) takes its slide's
    /// first step in the same frame, as the reference's bar, which opens it
    /// at the click and then updates.
    #[test]
    fn a_windows_open_takes_the_slides_first_step() {
        let mut ui = ui();
        let ship = button(&mut ui, b"Ship", 7, false);
        let id = bar(&mut ui, vec![ship]);
        ui.frame_time = 1.0 / 30.0;
        ui.cursor_drawn = true;
        let mut calls = Calls::default();
        with_bar(&mut ui, id, |nav, ui| {
            nav.open_button_due = Some(7);
            nav.run_update_actions(ui, &room(), &mut calls);
            assert!(nav.buttons[0].open && nav.mover.is_active());
            let mut at = Vector::ZERO;
            ui.property(nav.buttons[0].control, Property::GetOffset(&mut at));
            assert_ne!([at.x, at.y, at.z], nav.buttons[0].position, "under way");
        });
    }

    #[test]
    fn an_open_asked_while_animating_waits_for_the_bar() {
        let mut ui = ui();
        let ship = button(&mut ui, b"Ship", 7, false);
        let id = bar(&mut ui, vec![ship]);
        with_bar(&mut ui, id, |nav, ui| {
            nav.mover.start(0.3);
            nav.open_service(ui, 0);
            assert_eq!(nav.queued_open, Some(0));
            assert!(!nav.buttons[0].open);
            nav.mover.active = false;
            nav.update_queued_services(ui);
            assert_eq!(nav.queued_open, None);
            assert!(nav.buttons[0].open);
        });
        settle(&mut ui, id);
        with_bar(&mut ui, id, |nav, _| {
            assert_eq!(
                nav.service_calls,
                [ServiceCall::ModalOpen, ServiceCall::MarkVisit(0x10)]
            );
        });
        // The dealer's window is the client's to make, with its input.
        assert!(ui.find_by_name(neuronet::ship_trader::CLASS).is_none());
        let mut asked = false;
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>() {
                asked |= matches!(*r, crate::client::ClientRequest::OpenShipTrader);
            }
        });
        assert!(asked, "the client asked to make the dealer's window");
    }

    #[test]
    fn the_repair_tab_goes_to_the_equipment_room_first() {
        let mut ui = ui();
        let equipment = make_location_id(0x1234, b"Equipment");
        let repair = button(&mut ui, b"Repair", 0xc, false);
        let door = button(&mut ui, b"Equip", equipment, true);
        let id = bar(&mut ui, vec![repair, door]);
        let mut calls = Calls::default();
        with_bar(&mut ui, id, |nav, ui| {
            nav.on_button_clicked(ui, 0, &room(), &mut calls);
            assert!(nav.repair_redirect, "the redirect waits for the room");
            assert!(!nav.buttons[0].open);
            // Not there yet: nothing opens.
            nav.update_repair_redirect(ui);
            assert!(!nav.buttons[0].open);
            nav.location = equipment;
            nav.update_repair_redirect(ui);
            assert!(!nav.repair_redirect && nav.buttons[0].open);
            assert!(nav.return_to_desk, "the repair asks for the desk");
        });
        assert_eq!(
            calls.log,
            ["modal", &format!("notify {}", equipment.cast_signed())]
        );
        settle(&mut ui, id);
        assert!(ui.find_by_name(neuronet::repair::CLASS).is_some());
    }

    #[test]
    fn the_windows_close_the_open_service_through_the_bar() {
        let mut ui = ui();
        let news = button(&mut ui, b"News", 2, false);
        let id = bar(&mut ui, vec![news]);
        with_bar(&mut ui, id, |nav, _| nav.buttons[0].open = true);
        close_open_service(&mut ui, false);
        with_bar(&mut ui, id, |nav, _| assert_eq!(nav.closing, Some(0)));
        // Another tab type is not a service's: nothing closes.
        with_bar(&mut ui, id, |nav, _| {
            nav.closing = None;
            nav.scaler.active = false;
            nav.buttons[0].kind = 6;
        });
        close_open_service(&mut ui, true);
        with_bar(&mut ui, id, |nav, _| assert_eq!(nav.closing, None));
    }

    #[test]
    fn the_service_windows_close_the_bar_s_open_tab() {
        // The news' and the mission vendor's cancel, the repair's cancel:
        // `NavBarCloseService(false)` before the window goes.
        for (kind, class, on_event) in [
            (
                2,
                neuronet::news::CLASS,
                neuronet::news::on_event as fn(&mut Ui, NodeId, u32) -> bool,
            ),
            (
                3,
                neuronet::mission_vendor::CLASS,
                neuronet::mission_vendor::on_event,
            ),
            (0xc, neuronet::repair::CLASS, neuronet::repair::on_event),
        ] {
            let mut ui = ui();
            let tab = button(&mut ui, b"Service", kind, false);
            let id = bar(&mut ui, vec![tab]);
            with_bar(&mut ui, id, |nav, _| nav.buttons[0].open = true);
            let window = ui
                .create_by_class(Some(class), class, None, &mut Payload::None)
                .expect("the window");
            assert!(on_event(&mut ui, window, 0x10));
            with_bar(&mut ui, id, |nav, _| {
                assert_eq!(nav.closing, Some(0), "{kind:#x}")
            });
            assert!(ui.find_by_name(class).is_none());
        }
    }

    /// `NnInventoryOpenShipDealer`: the index-th ship package in stock,
    /// else the first; none without a package.
    #[test]
    fn the_ship_dealer_opens_on_the_index_th_package() {
        use crate::neuronet::market::{MarketView, StockedGood};
        let good = |good_id: u32, category: u32| StockedGood {
            good_id,
            category,
            ..StockedGood::default()
        };
        let market = MarketView {
            stocked: vec![good(10, 3), good(11, 1), good(12, 3), good(13, 3)],
            ..MarketView::default()
        };
        assert_eq!(ship_package_at(&market, 0), Some(10));
        assert_eq!(ship_package_at(&market, 2), Some(13), "packages only");
        assert_eq!(ship_package_at(&market, 7), Some(10), "else the first");
        assert_eq!(ship_package_at(&market, -1), Some(10));
        assert_eq!(ship_package_at(&MarketView::default(), 0), None);
    }
}
