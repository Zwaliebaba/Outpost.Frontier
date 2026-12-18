//! Outpost:Frontier simulation shared by the client and the server: game
//! data, the space object model, equipment, flight AI and the message
//! protocol.
//!
//! * [`data`]: the game databases of `Common` (work package P2.1):
//!   constants, the `[Data]` list, goods, factions, the universe with its
//!   bases and rooms, zones, asteroid ids, loadouts, archetypes, fuses, the
//!   spatial partition and the string cache.
//! * [`protocol`]: the message catalog and the `Common` encodings it
//!   carries (work package P2.2).
//! * [`object`]: the space object model, the world with its arena,
//!   handles, update loop and damage (work package P2.4).
//! * [`equip`]: equipment and the flight controllers (work package P2.4).
//! * [`ai`]: the flight AI (work package P2.5); so far the parts that need
//!   no object world and the world interface the behaviours will use.
//! * [`scenario`]: the oracle scenarios run through the object world and
//!   judged against the oracle's records (decision O45), with any server
//!   hooks.
#![forbid(unsafe_code)]

pub mod ai;
pub mod data;
pub mod equip;
pub mod object;
pub mod protocol;
pub mod scenario;

pub use neuron_core::ENGINE_VERSION;

/// TEMP (PT10 o1 f11385, never merged): the oracle frame and a line per
/// removal of objects 0x16 and 0x17.
pub static PT10_FRAME: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// TEMP (PT10): prints `what` for ids 0x16 and 0x17.
pub fn pt10_trace(what: &str, id: u32) {
    if id == 0x16 || id == 0x17 || id == 0x19 || (0x12..=0x15).contains(&id) {
        println!(
            "pt10-obj frame={} id={id} {what}",
            PT10_FRAME.load(core::sync::atomic::Ordering::Relaxed)
        );
    }
}

/// TEMP (PT10 o1 f11990): prints `what` for the frames around o1's f11989
/// shatter, whatever the object.
pub fn pt10_window(what: &str) {
    let frame = PT10_FRAME.load(core::sync::atomic::Ordering::Relaxed);
    if (11985..=11992).contains(&frame) {
        println!("pt10-obj frame={frame} {what}");
    }
}

/// TEMP (PT48 o1): prints `what` for frames `lo..=hi`.
pub fn pt10_range(lo: u32, hi: u32, what: &str) {
    let frame = PT10_FRAME.load(core::sync::atomic::Ordering::Relaxed);
    if (lo..=hi).contains(&frame) {
        println!("pt10-obj frame={frame} {what}");
    }
}
