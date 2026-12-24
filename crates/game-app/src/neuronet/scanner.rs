//! The cargo scanner (`nn_scanner.cpp`, the factory class "NN_Scanner"):
//! the target panel's `USER_SCAN_CARGO` (`HudTarget::OpenScanner`) scans
//! the player's ship's target ([`scan_target`]) and opens the window over
//! the scanned items ([`open`], `OpenNnScanner`); the same command, the
//! close button or the window's own event 0xF closes it ([`close`]).
//!
//! The window is a NeuroNet inventory (`NN_Scanner : NN_Inventory`) in the
//! commodity filter's mode, one row per scanned item.

use game_sim::data::config::GameData;
use game_sim::equip::types;
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_core::math::{Matrix, Vector};

use super::equip_stats;
use super::inventory::{InfoCardTexts, InventoryInput, NnInventory, RowArgs};
use super::market::{StockedGood, item_view};
use game_sim::object::world::{ScanResult, ScannedEquip};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::ClientMessage;
use game_sim::protocol::to_server::CargoScan;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Scanner";
const CLASS_NAME: &str = "NN_Scanner";

/// The event the window registers: 0xf (`USER_CANCEL`), which closes it.
pub const EVENT_CANCEL: u32 = 0xf;

/// The UI sound slots of the open (0xd) and the close (0xe).
const OPEN_SOUND: u32 = 0xd;
const CLOSE_SOUND: u32 = 0xe;

/// `OpenNnScanner`'s position: `{0, 0.076, -1.288}` (`0x3d9ba5e3`,
/// `0xbfa4dd2f`).
const POSITION: [u32; 3] = [0, 0x3d9b_a5e3, 0xbfa4_dd2f];

/// The commodity filter, the scanner's mode (`SetMode(4, 1)`).
const COMMODITY_MODE: i32 = 4;

/// The ship type bits a target needs to be scanned (`get_type & 0x7f0000`).
const SHIP_TYPES: u32 = 0x7f_0000;

/// What `OpenScanner` got from the scan.
#[derive(Clone, Debug, PartialEq)]
pub struct Scanned {
    /// `IServer::SPScanCargo(ship, target)`, which the player's ship's
    /// `scan_cargo` sends whatever the scan's answer.
    pub message: ClientMessage,
    /// A complete scan: the target's items and its archetype (0 for an
    /// object without one); `None` when the scan failed (no scanner, out
    /// of range, too little power).
    pub cargo: Option<(Vec<ScannedEquip>, u32)>,
}

/// `HudTarget::OpenScanner`'s scan: the player's ship's target when its
/// type bits have a ship type, scanned by the ship's first scanner
/// (`FClientEquippedObj::scan_cargo`: `IObjInspectImpl::scan_cargo`, then
/// `SPScanCargo` for the player's ship). `None` without a target, a
/// ship-type target or a ship.
pub fn scan_target(world: &mut World, ship: ObjHandle) -> Option<Scanned> {
    let target = world.inspect(ship)?.ship?.target?;
    let type_bits = world.inspect(target)?.type_bits;
    if type_bits & SHIP_TYPES == 0 {
        return None;
    }
    let ship_id = world.get(ship)?.simple.id;
    let target_id = world.get(target)?.simple.id;
    let both_equipped = world.get(ship).is_some_and(|o| o.as_equipped().is_some())
        && world.get(target).is_some_and(|o| o.as_equipped().is_some());
    let scanner = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| eq.equipment.first(types::SCANNER))
        .map(|e| e.id);
    let cargo = match scanner.filter(|_| both_equipped) {
        Some(scanner) => match world.scan_cargo(ship, scanner, Some(target)) {
            (ScanResult::Complete, list) => {
                let archetype = world.get(target).map_or(0, |o| o.archetype);
                Some((list, archetype))
            }
            _ => None,
        },
        None => None,
    };
    Some(Scanned {
        message: ClientMessage::CargoScan(CargoScan {
            field_00: ship_id,
            field_04: target_id,
        }),
        cargo,
    })
}

/// One scanned item as the window's rows read it: the archetype's view
/// (`GetEquipment`, `find_by_archetype`, `NnItemFilterMode`), the count
/// and the info card's texts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScannerItem {
    pub view: StockedGood,
    pub count: i32,
    pub texts: InfoCardTexts,
}

/// What the window reads of the client: the inventory's input (the
/// player's ship, out of a base) and the scanned ship's info-card texts.
#[derive(Clone, Debug, Default)]
pub struct ScannerInput {
    pub inventory: InventoryInput,
    pub ship_texts: InfoCardTexts,
    pub items: Vec<ScannerItem>,
    /// `SetProperty(0x49, cargo, arch)`'s archetype.
    pub ship_arch: u32,
}

/// The scanned items' views over the game data, out of a base: each item's
/// archetype view (`EquipDescList(Cargo)`: the items in scan order, the
/// count of each) and its info-card texts (the good's, else the
/// equipment's); the scanned archetype's ship texts.
#[must_use]
pub fn scanner_input(
    data: &GameData,
    inventory: InventoryInput,
    cargo: &[ScannedEquip],
    ship_arch: u32,
) -> ScannerInput {
    let items = cargo
        .iter()
        .map(|item| {
            let view = item_view(data, item.arch_id, None);
            let texts = match data.goods.find_by_archetype(item.arch_id) {
                Some(g) => InfoCardTexts {
                    ids_name: g.ids_name,
                    ids_first: g.ids_info,
                    ..InfoCardTexts::default()
                },
                None => data
                    .archetypes
                    .equipment
                    .get(&item.arch_id)
                    .map(|e| InfoCardTexts {
                        ids_name: e.root.ids_name,
                        ids_first: e.root.ids_info,
                        ..InfoCardTexts::default()
                    })
                    .unwrap_or_default(),
            };
            ScannerItem {
                view,
                count: item.count,
                texts: InfoCardTexts {
                    stats: equip_stats::equip_stats(data, item.arch_id),
                    ..texts
                },
            }
        })
        .collect();
    let ship_texts = data
        .archetypes
        .ships
        .get(&ship_arch)
        .map(|s| InfoCardTexts {
            ids_name: s.eq_obj.root.ids_name,
            ids_first: s.ids_info1,
            ids_second: s.eq_obj.root.ids_info,
            ship_panes: [s.ids_info2, s.ids_info3],
            ship: true,
            ..InfoCardTexts::default()
        })
        .unwrap_or_default();
    ScannerInput {
        inventory,
        ship_texts,
        items,
        ship_arch,
    }
}

/// The window (`NN_Scanner : NN_Inventory`).
#[derive(Default)]
pub struct NnScanner {
    pub inv: NnInventory,
    /// `ScannedCargo` (`+0x978`).
    pub items: Vec<ScannerItem>,
    /// The scanned ship's info-card texts (`Ship.ShipArchId`'s).
    pub ship_texts: InfoCardTexts,
    /// The open's archetype and items, applied by property 0x49.
    pending: Option<(Vec<ScannerItem>, u32)>,
}

impl NnScanner {
    /// The window as `OpenNnScanner` makes it: the inventory's input given
    /// before `Create` (the factory's windows take theirs at their first
    /// look; this one binds in `Create`).
    #[must_use]
    pub fn new(input: &ScannerInput) -> Self {
        let mut inv = NnInventory::new_inventory();
        inv.input = input.inventory.clone();
        inv.no_trade_route = true;
        Self {
            inv,
            items: Vec::new(),
            ship_texts: input.ship_texts.clone(),
            pending: Some((input.items.clone(), input.ship_arch)),
        }
    }

    /// `NnScannerMayStand`: a player ship, no mission message or trade
    /// window, no NeuroNet bar panel, no NeuroNet screen
    /// (`G_bNnScreenUp`), the server's tick not held, no letterbox.
    fn may_stand(ui: &mut Ui) -> bool {
        ui.services.player_ship()
            && ui.find_by_name(b"NeuroNetMissionMessage").is_none()
            && ui.find_by_name(b"NN_Trade").is_none()
            && !main_button_has_active_panel(ui)
            && !ui.services.nn_screen_up()
            && !ui.services.server_tick_paused()
            && !ui.services.letterbox_visible()
    }

    /// `Update`'s rows: one `FillItemRow` per scanned item (the commodity
    /// filter keeps the commodities), the first selected one remembered;
    /// the card shows the scanned ship until a row is picked.
    fn scanner_update(&mut self, ui: &mut Ui, id: NodeId) {
        if !Self::may_stand(ui) {
            close(ui, id);
            return;
        }
        ui.base_update(id);
        let mut counter = 0;
        let mut selected = None;
        let items = self.items.clone();
        for (index, item) in items.iter().enumerate() {
            let picked = self.inv.fill_item_row(
                ui,
                &mut counter,
                &item.view,
                item.view.filter_mode,
                item.count,
                RowArgs {
                    usable: true,
                    ..RowArgs::default()
                },
            );
            if selected.is_none() && picked {
                selected = Some(index);
            }
        }
        let (arch, texts) = if self.inv.field_4e0 {
            (self.inv.ship_arch_id, self.ship_texts.clone())
        } else {
            selected.map_or((0, InfoCardTexts::default()), |i| {
                (items[i].view.arch_id, items[i].texts.clone())
            })
        };
        self.inv.show_info_card(ui, arch, 0, texts);
        self.inv.update_row_visibility(ui, counter);
        if counter != self.inv.row_count {
            self.inv.selected_index = -1;
            if let Some(scroll) = self.inv.inventory_scroll {
                ui.property(scroll, Property::ScrollRange(0, counter - 1));
            }
            let rows = super::inventory::ROWS as i32;
            if self.inv.first_row != 0
                && (self.inv.first_row + rows).cast_unsigned() > counter.cast_unsigned()
            {
                self.inv.first_row = if counter.cast_unsigned() > rows.cast_unsigned() {
                    counter - rows
                } else {
                    0
                };
                if let Some(scroll) = self.inv.inventory_scroll {
                    ui.property(scroll, Property::ScrollValue(self.inv.first_row * 10));
                }
            }
            self.inv.row_count = counter;
            self.scanner_update(ui, id);
        }
        for row in self.inv.rows {
            if let Some(n) = row.damage.and_then(|d| ui.node_mut(d)) {
                n.flags &= 0xfc;
            }
        }
        if self.inv.selected_index == -1 {
            self.inv.field_4e0 = true;
        }
    }
}

/// `NnMainButtonHasActivePanel`: the NeuroNet bar has an open button.
fn main_button_has_active_panel(ui: &Ui) -> bool {
    ui.find_by_name(super::main_button::CLASS)
        .and_then(|bar| ui.widget::<super::main_button::NnMainButton>(bar))
        .is_some_and(|bar| bar.open_button.is_some())
}

impl Widget for NnScanner {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&WinControl> {
        Some(&self.inv.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut WinControl> {
        Some(&mut self.inv.control)
    }
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.inv.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        self.inv.set_position(ui, id, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        self.inv.set_orientation(ui, id, orientation);
    }
    /// `NN_Scanner::Create`: the inventory's, then on success its controls
    /// bound, the title 0xbcb, the jettison button, the credits, the
    /// ship's toggle, the hold's label and full bar hidden (the bar's
    /// pointer dropped), the commodity filter; the event 0xf registered
    /// whatever the inventory's answer.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        payload: &mut Payload<'_>,
    ) -> bool {
        let ok = self.inv.create(ui, id, parent, payload);
        if ok {
            ui.lend(id, &mut self.inv, |_| {});
            self.inv.bind_controls(ui, id);
            if let Some(title) = self.inv.player_title {
                ui.property(title, Property::Other(0x1e, 0xbcb, 0));
            }
            for c in [
                self.inv.jettison_button,
                self.inv.player_cash,
                self.inv.cargo_label,
                self.inv.cargo_bars[1],
            ]
            .into_iter()
            .flatten()
            {
                ui.property(c, Property::Hidden(true));
            }
            self.inv.cargo_bars[1] = None;
            self.inv.set_mode(ui, id, COMMODITY_MODE, true);
        }
        ui.services.register_event(id, EVENT_CANCEL);
        ok
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.unregister_event(id, EVENT_CANCEL);
        self.inv.destroy(ui, id);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        self.inv.on_delete(ui, id);
    }
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        self.scanner_update(ui, id);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.inv.draw(ui, id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `NN_Scanner::Slot23`: 0xEF02 (the scan command again) plays the
    /// close's sound and deletes the window; the rest is the inventory's,
    /// whose 0xEF01 updates the window.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        if msg == 0xef02 {
            ui.lend(id, self, |ui| close(ui, id));
            return true;
        }
        let answer = base::broadcast(ui, id, self, msg);
        if msg == 0xef01 {
            self.scanner_update(ui, id);
            return true;
        }
        answer
    }
    /// `NN_Scanner::SetProperty`: the close button's click closes;
    /// 0x49 takes the scanned archetype and items (replacing the list) and
    /// updates; 0x4a shows and activates the window; then the inventory's.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.inv.close_button => {
                // The window's own destructor runs: it is back in its node.
                ui.lend(id, self, |ui| close(ui, id));
                return 1;
            }
            Property::Other(0x49, _, _) => {
                if let Some((items, arch)) = self.pending.take() {
                    self.inv.ship_arch_id = arch;
                    self.items = items;
                }
                self.scanner_update(ui, id);
            }
            Property::Other(0x4a, _, _) => {
                if let Some(n) = ui.node_mut(id) {
                    n.flags |= ACTIVE | VISIBLE;
                }
            }
            _ => {}
        }
        self.inv.property(ui, id, property)
    }
}

/// `WINFACTORY<NN_Scanner>`: a window without input (the open gives it).
pub fn register(factory: &mut neuron_client::ui::factory::Factory) {
    factory.register(CLASS_NAME, || Box::new(NnScanner::default()));
}

/// `OpenNnScanner(cargo, archetype)`: the bar's modal open, then unless the
/// scan cannot stand the window made, placed, given the scanned archetype
/// and items (property 0x49), shown (0x4a), with the open's sound.
pub fn open(ui: &mut Ui, input: &ScannerInput) -> Option<NodeId> {
    // `NnMainButtonOnModalOpen`, before any test.
    super::main_button::on_modal_open(ui);
    if !NnScanner::may_stand(ui) {
        return None;
    }
    let id = ui.create(
        Box::new(NnScanner::new(input)),
        Some(CLASS_NAME),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    let [x, y, z] = POSITION.map(f32::from_bits);
    ui.set_position(id, Vector::new(x, y, z));
    ui.property(id, Property::Other(0x49, 0, input.ship_arch as usize));
    ui.property(id, Property::Other(0x4a, 0, 0));
    ui.services.play_or_rewind_ui_sound_slot(OPEN_SOUND);
    Some(id)
}

/// Slot 23's 0xEF02 (the command again, the close button, the update's
/// gate): sound 0xe and the inventory's `Close`, which deletes the window.
pub fn close(ui: &mut Ui, window: NodeId) {
    ui.services.play_or_rewind_ui_sound_slot(CLOSE_SOUND);
    ui.destroy(window);
    ui.delete(window);
}

/// `NN_Scanner::OnEvent`: nothing while the pick is blocked; 0xf closes.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32, pick_blocked: bool) -> bool {
    if pick_blocked || msg != EVENT_CANCEL {
        return false;
    }
    close(ui, id);
    true
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::services::UiServices;
    use neuron_client::ui::widescreen::Surface;

    use super::*;

    /// A client in flight, with or without a NeuroNet screen up.
    struct InFlight(bool);
    impl UiServices for InFlight {
        fn player_ship(&mut self) -> bool {
            true
        }
        fn nn_screen_up(&mut self) -> bool {
            self.0
        }
    }

    /// `NnScannerMayStand`'s NeuroNet screen (`G_bNnScreenUp`): the
    /// scanner does not open over one (D2013).
    #[test]
    fn the_scanner_does_not_open_over_a_neuronet_screen() {
        for (screen_up, opens) in [(true, false), (false, true)] {
            let mut ui = Ui::new(Surface::new(1024, 768));
            ui.services = Box::new(InFlight(screen_up));
            let opened = open(&mut ui, &ScannerInput::default());
            assert_eq!(opened.is_some(), opens, "screen up: {screen_up}");
        }
    }

    /// The scan command again closes the window with the close's sound, not
    /// only hides it, and the scanner offers no trade route for a picked
    /// commodity (PT194).
    #[test]
    fn the_command_again_closes_the_scanner() {
        use std::cell::RefCell;
        use std::rc::Rc;
        struct Heard(Rc<RefCell<Vec<u32>>>);
        impl UiServices for Heard {
            fn player_ship(&mut self) -> bool {
                true
            }
            fn play_or_rewind_ui_sound_slot(&mut self, slot: u32) {
                self.0.borrow_mut().push(slot);
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let heard = Rc::new(RefCell::new(Vec::new()));
        ui.services = Box::new(Heard(Rc::clone(&heard)));
        let id = open(&mut ui, &ScannerInput::default()).expect("the scanner");
        let route = {
            let w = ui.widget_mut::<NnScanner>(id).unwrap();
            w.inv.selected_index = 0;
            w.inv.trade_route_button.expect("the trade route's button")
        };
        ui.with_widget(id, (), |w, ui| {
            let w = w.as_any_mut().downcast_mut::<NnScanner>().unwrap();
            w.inv.update_row_visibility(ui, 1);
        });
        let shown = |ui: &Ui| ui.node(route).unwrap().flags & VISIBLE != 0;
        assert!(!shown(&ui), "no trade route");
        heard.borrow_mut().clear();
        let _ = ui.send_broadcast(id, 0xef02, 0, 0);
        assert!(!ui.contains(id), "gone");
        assert_eq!(*heard.borrow(), [CLOSE_SOUND]);
    }
}
