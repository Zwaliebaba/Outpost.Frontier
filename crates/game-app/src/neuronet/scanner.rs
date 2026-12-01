//! The cargo scanner (`nn_scanner.cpp`, the factory class "NN_Scanner"):
//! the target panel's `USER_SCAN_CARGO` (`HudTarget::OpenScanner`) scans
//! the player's ship's target ([`scan_target`]) and opens the window over
//! the scanned items ([`open`], `OpenNnScanner`); the same command, the
//! close button or the window's own event 0xF closes it ([`close`]).
//!
//! The window is a NeuroNet inventory (`NN_Scanner : NN_Inventory`) in the
//! commodity filter's mode, one row per scanned item.

use game_sim::equip::types;
use game_sim::object::world::{ScanResult, ScannedEquip};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::ClientMessage;
use game_sim::protocol::to_server::CargoScan;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Scanner";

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

/// `OpenNnScanner(cargo, archetype)`: the window over the scanned items.
/// WIP: the window follows (P5.11's first increment).
pub fn open(_ui: &mut neuron_client::ui::tree::Ui, _cargo: &[ScannedEquip], _archetype: u32) {}

/// Slot 23's 0xEF02: sound 0xE and the close.
/// WIP: the window follows (P5.11's first increment).
pub fn close(_ui: &mut neuron_client::ui::tree::Ui, _window: neuron_client::ui::tree::NodeId) {}
