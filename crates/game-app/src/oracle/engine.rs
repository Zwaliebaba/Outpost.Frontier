//! The oracle's `engineinst` record: one `MiscUtilLoadEngineInstance`
//! (`misc_util.cpp`'s `OracleOnEngineInstance`), as
//! [`crate::engine_instance::load_engine_instance`] made it.

use super::json::OracleJson;
use crate::engine_instance::{LoadedInstance, ScriptSet};

/// The `engineinst` line at `frame` for a load of `file` into `scripts`
/// (none without a script set), whose material entries the caller kept
/// or not.
#[must_use]
pub fn engine_instance_line(
    frame: u32,
    file: &[u8],
    loaded: &LoadedInstance,
    scripts: Option<&ScriptSet>,
    kept: bool,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "engineinst")
        .str_bytes("file", file)
        .bool("found", loaded.found)
        .bool("missing", loaded.missing)
        .bool("instance", loaded.instance.is_some());
    match scripts.filter(|_| !loaded.missing) {
        None => {
            j.null("names").null("durations");
        }
        Some(s) => {
            j.begin_array("names");
            for n in &s.names {
                j.item_str_bytes(n);
            }
            j.end_array();
            j.begin_array("durations");
            for &d in &s.durations {
                j.item_float(d);
            }
            j.end_array();
        }
    }
    match &loaded.materials {
        None => {
            j.null("materials");
        }
        Some(m) => {
            j.begin_array("materials");
            for &ok in m {
                j.item_bool(ok);
            }
            j.end_array();
        }
    }
    j.bool("kept", kept && loaded.materials.is_some());
    j.finish()
}
