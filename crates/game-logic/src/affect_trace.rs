//! The client oracle's `affect` rows (oracle instrumentation, o1d's lane
//! exit at f2893): the server's `Ship::slot_60` (a request's cancel),
//! `go_tradelane` and `stop_tradelane` as they begin, which the reference
//! reports through `GOracleSimHooks.OnAffect` (slots 24, 25 and 26,
//! `include/oracle_sim_hooks.h`). Each row has the ship's id, the slot,
//! the int argument and the values as the reference passes them (the ids
//! as float bit patterns). Off until the client's oracle starts it;
//! reported in `layout.jsonl`, not judged.

use game_sim::object::ObjHandle;

use crate::server::{Cx, Logic};

/// `OracleSimAffectCancelRequest`: `slot_60`, the int the request type,
/// the values the target id and the third argument.
pub const CANCEL_REQUEST: i32 = 24;
/// `OracleSimAffectGoTradeLane`: the int `bFastExit`, the values the
/// entrance and exit ids and the speed.
pub const GO_TRADELANE: i32 = 25;
/// `OracleSimAffectStopTradeLane`: no values.
pub const STOP_TRADELANE: i32 = 26;

/// One noted call.
#[derive(Clone, Debug, PartialEq)]
pub struct AffectNote {
    pub id: u32,
    pub slot: i32,
    pub int: i32,
    /// None for a call that passes no values (`v` null).
    pub values: Option<Vec<f32>>,
}

/// Starts the notes (the client oracle's `OnAffect` installed).
pub fn start(logic: &mut Logic) {
    logic.affect_trace.get_or_insert_with(Vec::new);
}

/// The notes since the last call; none while they are off.
pub fn take(logic: &mut Logic) -> Vec<AffectNote> {
    logic
        .affect_trace
        .as_mut()
        .map(std::mem::take)
        .unwrap_or_default()
}

/// Notes a call on `ship` when the notes are on.
pub(crate) fn note(
    cx: &mut Cx<'_>,
    ship: ObjHandle,
    slot: i32,
    int: i32,
    values: Option<Vec<f32>>,
) {
    if cx.logic.affect_trace.is_none() {
        return;
    }
    let id = cx.world.get(ship).map_or(0, |o| o.simple.id);
    if let Some(notes) = cx.logic.affect_trace.as_mut() {
        notes.push(AffectNote {
            id,
            slot,
            int,
            values,
        });
    }
}

/// An id as the float bit pattern the reference's `memcpy` passes.
#[must_use]
pub fn id_value(id: u32) -> f32 {
    f32::from_bits(id)
}
