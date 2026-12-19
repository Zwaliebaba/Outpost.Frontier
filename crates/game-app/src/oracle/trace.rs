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

/// The records noted since the last call, as `layout.jsonl` lines.
#[must_use]
pub fn take_lines() -> Vec<String> {
    PENDING
        .with(|p| std::mem::take(&mut *p.borrow_mut()))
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
}
