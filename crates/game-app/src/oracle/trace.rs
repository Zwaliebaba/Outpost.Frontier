//! The base's click and sequence trace (seq 51's oracle instrumentation):
//! `layout.jsonl`'s `gfseq` records (a Gf script sequence's start, at the
//! end of `FGfScriptSequence::Play`, and its stop, in `StopPlayback` before
//! its calls: the sequence's name and whether it skips) and `navclick`
//! records (the NavBar's click, `SetProperty(0x26)`, with the button's
//! type; a character's click, `FCharacterObject::Slot12`, with its role).
//! Reported, not judged. The base's code notes them as they happen, with
//! the oracle's frame then (0 before the first); the client writes them at
//! the frame's end, and drops them without the oracle.

use std::cell::{Cell, RefCell};

use super::json::OracleJson;

/// One noted record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trace {
    /// A sequence's start or stop, its name and its skip.
    GfSeq {
        start: bool,
        name: Vec<u8>,
        skip: bool,
    },
    /// The NavBar's click (`call` "click", the button's type) or a
    /// character's (`call` "slot12", its role).
    NavClick { call: &'static str, kind: i64 },
}

thread_local! {
    static PENDING: RefCell<Vec<(u32, Trace)>> = const { RefCell::new(Vec::new()) };
    static FRAME: Cell<u32> = const { Cell::new(0) };
    /// How many records the client has taken so far.
    static TAKEN: Cell<u64> = const { Cell::new(0) };
}

/// The oracle's frame from now on (`OracleFrameNumber`), which the records
/// noted take.
pub fn set_frame(frame: u32) {
    FRAME.with(|f| f.set(frame));
}

/// Notes `trace` with the current frame.
pub fn note(trace: Trace) {
    let frame = FRAME.with(Cell::get);
    PENDING.with(|p| p.borrow_mut().push((frame, trace)));
}

/// How many records have been noted so far: a place in the trace that
/// [`move_since`] can move later records back to.
#[must_use]
pub fn mark() -> u64 {
    TAKEN.with(Cell::get) + PENDING.with(|p| p.borrow().len()) as u64
}

/// Moves the records noted since `from` back to the place `to`
/// (`to <= from`, both from [`mark`]), keeping their order and frames:
/// for an effect the port runs later than the reference does. A place
/// already taken leaves them where they are.
pub fn move_since(from: u64, to: u64) {
    let taken = TAKEN.with(Cell::get);
    let (Some(from), Some(to)) = (from.checked_sub(taken), to.checked_sub(taken)) else {
        return;
    };
    PENDING.with(|p| {
        let mut p = p.borrow_mut();
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
            return;
        };
        if to < from && from <= p.len() {
            let later = p.len() - from;
            p[to..].rotate_right(later);
        }
    });
}

/// The records noted since the last call, as `layout.jsonl` lines.
#[must_use]
pub fn take_lines() -> Vec<String> {
    let taken = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    TAKEN.with(|t| t.set(t.get() + taken.len() as u64));
    taken
        .into_iter()
        .map(|(frame, t)| line(frame, &t))
        .collect()
}

fn line(frame: u32, trace: &Trace) -> String {
    let mut j = OracleJson::new();
    match trace {
        Trace::GfSeq { start, name, skip } => {
            j.uint("frame", frame)
                .str("rec", "gfseq")
                .str("call", if *start { "start" } else { "stop" })
                .str_bytes("name", name)
                .uint("skip", u32::from(*skip));
        }
        Trace::NavClick { call, kind } => {
            j.uint("frame", frame)
                .str("rec", "navclick")
                .str("call", call);
            match u32::try_from(*kind) {
                Ok(v) => j.uint("type", v),
                Err(_) => j.int("type", i32::try_from(*kind).unwrap_or(i32::MIN)),
            };
        }
    }
    j.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The records as the C++ writes them (`OracleWriteRecord(kOracleLayout,
    /// ...)` in `FGfScriptSequence::Play`, `StopPlayback`,
    /// `NavBar::SetProperty` and `FCharacterObject::Slot12`), in the order
    /// noted, then nothing.
    #[test]
    fn the_records_are_written_with_their_frame() {
        set_frame(2743);
        note(Trace::NavClick {
            call: "click",
            kind: 5,
        });
        note(Trace::NavClick {
            call: "slot12",
            kind: 2,
        });
        set_frame(2744);
        note(Trace::GfSeq {
            start: true,
            name: b"Zs/NPC/Trader".to_vec(),
            skip: true,
        });
        assert_eq!(
            take_lines(),
            [
                r#"{"frame":2743,"rec":"navclick","call":"click","type":5}"#,
                r#"{"frame":2743,"rec":"navclick","call":"slot12","type":2}"#,
                r#"{"frame":2744,"rec":"gfseq","call":"start","name":"Zs/NPC/Trader","skip":1}"#,
            ]
        );
        assert!(take_lines().is_empty());
    }

    fn start(name: &[u8]) -> Trace {
        Trace::GfSeq {
            start: true,
            name: name.to_vec(),
            skip: false,
        }
    }

    /// The records noted since a mark go back to an earlier mark, in their
    /// order; a mark the client already took moves nothing.
    #[test]
    fn later_records_move_back_to_a_mark() {
        let _ = take_lines();
        set_frame(7);
        note(start(b"a"));
        let to = mark();
        note(start(b"b"));
        let from = mark();
        note(start(b"c"));
        note(start(b"d"));
        move_since(from, to);
        let lines = take_lines();
        let order: Vec<&str> = lines
            .iter()
            .filter_map(|l| {
                ["a", "b", "c", "d"]
                    .into_iter()
                    .find(|n| l.contains(&format!(r#""name":"{n}""#)))
            })
            .collect();
        assert_eq!(order, ["a", "c", "d", "b"], "{lines:?}");
        note(start(b"e"));
        move_since(mark(), from);
        assert_eq!(take_lines().len(), 1);
    }
}
