//! The Tier B mission trace (decision record 0008, question 9 and the
//! Verification section; work package P3.5c1): what the trigger engine
//! did, record by record, in the order it did it.
//!
//! The C++ side writes the same records through the oracle hook of
//! `Content/MissionScript.cpp` (`GOracleMissionTraceHook`), which
//! `Content.dll`'s `OracleDumpMissionTrace` (`Content/oracle_mission_trace.cpp`)
//! sets for the session `CppSource/Oracle/mission_trace.txt`. Both sides
//! write one JSON object per line (`mission.jsonl`):
//!
//! | `rec` | fields | where |
//! | --- | --- | --- |
//! | `message` | `tick`, `msg` | the session hands the mission a message |
//! | `activate` | `tick`, `trigger` | `ActivateMissionTrigger` sets a trigger active |
//! | `fire` | `tick`, `trigger`, `event` | a condition matched (`event` 4294967295 for the activation probe) |
//! | `action` | `tick`, `trigger`, `index` | an action of the firing trigger runs |
//! | `timer` | `tick`, `trigger`, `index` | a delayed action runs from the timer list |
//! | `rearm` | `tick`, `trigger` | a repeatable trigger is armed again |
//! | `deactivate` | `tick`, `trigger` | `DeactivateMissionTrigger` drops an active trigger |
//! | `state` | `tick`, `from`, `to` | `ApplyDesiredMissionState` applies a new state |
//! | `final` | `tick`, `active`, `pending` | the session's end: the active triggers in order and the pending activations |
//! | `gone` | `tick` | the session's end when the bus has torn the mission down (P3.5c2's session) |
//!
//! Ids are the `CreateID` values, written as unsigned decimal numbers; an
//! action is named by its trigger and its place in the trigger's list.
//! The comparison is exact, record by record, up to the first difference
//! (record 0008 question 9: the dispatch order to the first difference; the
//! session spawns nothing whose position an envelope would judge).

use std::fmt::Write as _;

/// One record of the trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TraceRecord {
    /// The session handed the mission message `msg`.
    Message {
        /// The session's tick.
        tick: u32,
        /// The message id.
        msg: u32,
    },
    /// A trigger became active.
    Activate {
        /// The session's tick.
        tick: u32,
        /// The trigger.
        trigger: u32,
    },
    /// A trigger's condition matched `event`.
    Fire {
        /// The session's tick.
        tick: u32,
        /// The trigger.
        trigger: u32,
        /// The event id (`u32::MAX` for the activation probe).
        event: u32,
    },
    /// The action at `index` of `trigger` ran in the trigger's pass.
    Action {
        /// The session's tick.
        tick: u32,
        /// The trigger.
        trigger: u32,
        /// The action's place in the trigger's list.
        index: u32,
    },
    /// The action at `index` of `trigger` ran from the timer list.
    Timer {
        /// The session's tick.
        tick: u32,
        /// The trigger.
        trigger: u32,
        /// The action's place in the trigger's list.
        index: u32,
    },
    /// A repeatable trigger was armed again.
    Rearm {
        /// The session's tick.
        tick: u32,
        /// The trigger.
        trigger: u32,
    },
    /// An active trigger was deactivated.
    Deactivate {
        /// The session's tick.
        tick: u32,
        /// The trigger.
        trigger: u32,
    },
    /// The mission's state changed.
    State {
        /// The session's tick.
        tick: u32,
        /// The previous state.
        from: i32,
        /// The new state.
        to: i32,
    },
    /// The session's end when the bus has torn the mission down (P3.5c2).
    Gone {
        /// The session's tick.
        tick: u32,
    },
    /// The session's end.
    Final {
        /// The session's tick.
        tick: u32,
        /// The active triggers, in list order.
        active: Vec<u32>,
        /// The pending activations' targets, in key order.
        pending: Vec<u32>,
    },
}

impl TraceRecord {
    /// The record as one `mission.jsonl` line, without the newline, in the
    /// export's field order.
    #[must_use]
    pub fn to_json(&self) -> String {
        match self {
            Self::Message { tick, msg } => {
                format!(r#"{{"rec":"message","tick":{tick},"msg":{msg}}}"#)
            }
            Self::Activate { tick, trigger } => {
                format!(r#"{{"rec":"activate","tick":{tick},"trigger":{trigger}}}"#)
            }
            Self::Fire {
                tick,
                trigger,
                event,
            } => format!(r#"{{"rec":"fire","tick":{tick},"trigger":{trigger},"event":{event}}}"#),
            Self::Action {
                tick,
                trigger,
                index,
            } => format!(r#"{{"rec":"action","tick":{tick},"trigger":{trigger},"index":{index}}}"#),
            Self::Timer {
                tick,
                trigger,
                index,
            } => format!(r#"{{"rec":"timer","tick":{tick},"trigger":{trigger},"index":{index}}}"#),
            Self::Rearm { tick, trigger } => {
                format!(r#"{{"rec":"rearm","tick":{tick},"trigger":{trigger}}}"#)
            }
            Self::Deactivate { tick, trigger } => {
                format!(r#"{{"rec":"deactivate","tick":{tick},"trigger":{trigger}}}"#)
            }
            Self::State { tick, from, to } => {
                format!(r#"{{"rec":"state","tick":{tick},"from":{from},"to":{to}}}"#)
            }
            Self::Gone { tick } => format!(r#"{{"rec":"gone","tick":{tick}}}"#),
            Self::Final {
                tick,
                active,
                pending,
            } => {
                let mut line = format!(r#"{{"rec":"final","tick":{tick},"active":["#);
                list(&mut line, active);
                line.push_str(r#"],"pending":["#);
                list(&mut line, pending);
                line.push_str("]}");
                line
            }
        }
    }
}

impl TraceRecord {
    /// The record as one line of a `+oracle` run's `mission.jsonl`, with
    /// the client oracle's `frame` first in place of the tick (the C++'s
    /// `OracleMissionTraceLive`); none for the session records
    /// (`message`, `final`, `gone`), which the live trace does not write.
    #[must_use]
    pub fn to_live_json(&self, frame: u32) -> Option<String> {
        Some(match self {
            Self::Activate { trigger, .. } => {
                format!(r#"{{"frame":{frame},"rec":"activate","trigger":{trigger}}}"#)
            }
            Self::Fire { trigger, event, .. } => {
                format!(r#"{{"frame":{frame},"rec":"fire","trigger":{trigger},"event":{event}}}"#)
            }
            Self::Action { trigger, index, .. } => {
                format!(r#"{{"frame":{frame},"rec":"action","trigger":{trigger},"index":{index}}}"#)
            }
            Self::Timer { trigger, index, .. } => {
                format!(r#"{{"frame":{frame},"rec":"timer","trigger":{trigger},"index":{index}}}"#)
            }
            Self::Rearm { trigger, .. } => {
                format!(r#"{{"frame":{frame},"rec":"rearm","trigger":{trigger}}}"#)
            }
            Self::Deactivate { trigger, .. } => {
                format!(r#"{{"frame":{frame},"rec":"deactivate","trigger":{trigger}}}"#)
            }
            Self::State { from, to, .. } => {
                format!(r#"{{"frame":{frame},"rec":"state","from":{from},"to":{to}}}"#)
            }
            Self::Message { .. } | Self::Final { .. } | Self::Gone { .. } => return None,
        })
    }
}

/// Turns the live trace of a `+oracle` run on (nothing when it is on):
/// every script mission's records from now on are kept for
/// [`take_live`].
pub fn start_live(logic: &mut crate::server::Logic) {
    logic
        .content
        .state
        .mission_live
        .get_or_insert_with(Vec::new);
}

/// The live trace's records since the last call as `mission.jsonl` lines
/// at the client oracle's `frame`; none while the trace is off.
pub fn take_live(logic: &mut crate::server::Logic, frame: u32) -> Vec<String> {
    logic
        .content
        .state
        .mission_live
        .as_mut()
        .map(std::mem::take)
        .unwrap_or_default()
        .iter()
        .filter_map(|r| r.to_live_json(frame))
        .collect()
}

fn list(line: &mut String, ids: &[u32]) {
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            line.push(',');
        }
        let _ = write!(line, "{id}");
    }
}

/// A mission's trace: off unless a session turns it on, so a game run
/// records nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trace {
    /// The session's tick, which every record carries.
    pub tick: u32,
    /// The records so far.
    pub records: Vec<TraceRecord>,
}

impl Trace {
    /// A trace from tick 0.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The trace as `mission.jsonl`'s text.
    #[must_use]
    pub fn to_jsonl(&self) -> String {
        let mut text = String::new();
        for record in &self.records {
            text.push_str(&record.to_json());
            text.push('\n');
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_print_as_the_export_writes_them() {
        assert_eq!(
            TraceRecord::Fire {
                tick: 3,
                trigger: 7,
                event: u32::MAX
            }
            .to_json(),
            r#"{"rec":"fire","tick":3,"trigger":7,"event":4294967295}"#
        );
        assert_eq!(
            TraceRecord::Final {
                tick: 9,
                active: vec![1, 2],
                pending: vec![]
            }
            .to_json(),
            r#"{"rec":"final","tick":9,"active":[1,2],"pending":[]}"#
        );
        assert_eq!(
            TraceRecord::State {
                tick: 1,
                from: 2,
                to: 0
            }
            .to_json(),
            r#"{"rec":"state","tick":1,"from":2,"to":0}"#
        );
    }

    #[test]
    fn live_records_put_the_frame_first() {
        assert_eq!(
            TraceRecord::Fire {
                tick: 3,
                trigger: 7,
                event: u32::MAX
            }
            .to_live_json(12)
            .as_deref(),
            Some(r#"{"frame":12,"rec":"fire","trigger":7,"event":4294967295}"#)
        );
        assert_eq!(
            TraceRecord::State {
                tick: 1,
                from: -1,
                to: 3
            }
            .to_live_json(5)
            .as_deref(),
            Some(r#"{"frame":5,"rec":"state","from":-1,"to":3}"#)
        );
        assert_eq!(TraceRecord::Gone { tick: 1 }.to_live_json(5), None);
    }
}
