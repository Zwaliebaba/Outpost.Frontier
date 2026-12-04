//! The KnowledgeMap (`knowledge_map.cpp`): `interface\KnowledgeMap.ini`'s
//! table from a text id to the visit-map entries it makes known.
//! `NnSystemInit` creates it (`KnowledgeMapCreate`) and `NnSystemShutdown`
//! frees it (`KnowledgeMapDestroy`); in between, a text the player reads
//! (`KnowledgeMapReveal` from a rollover, `KnowledgeMapRevealFmtStr` from
//! the news, the vendors and the story star, [`super::news::reveal`])
//! marks its entries in the player's visit map, each change told to the
//! server (`SetPlayerVisitFlagsbaseline` with the notice).
//!
//! The windows reveal through their services
//! (`UiServices::knowledge_map_reveal`), which queue the keys
//! (`ClientServiceState::reveals`); the client marks them against its map
//! and the player's visit map at its next drain, in the order they came.

use std::collections::BTreeMap;

use game_sim::data::reputation::Reputation;
use game_sim::protocol::fmtstr::{FmtStr, FmtValue};
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::num::trunc_to_i32;

use crate::hud::visits::set_visit_flags;

/// The table's file (`GetFileSysPath("interface\\KnowledgeMap.ini")`).
pub const KNOWLEDGE_MAP_INI: &[u8] = b"interface\\KnowledgeMap.ini";

/// A key's visit-map lines (`FKnowledgeMapEntry`): its first line, then
/// the later ones (`More`, each pushed at the front), in the order
/// `MarkKnown` walks them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnowledgeMap {
    pub entries: BTreeMap<u32, Vec<(u32, u8)>>,
}

impl KnowledgeMap {
    /// `FKnowledgeMap::Load` over the file's text: every `map` line of the
    /// `[KnowledgeMapTable]` sections, keyed by `ftol` of value 0; value 1
    /// a nickname's `CreateID` (a faction's `Reputation::get_id` when the
    /// flags have 0x40) and value 2's low byte the flags.
    #[must_use]
    pub fn load(text: &[u8], reputation: &Reputation) -> Self {
        let mut map = Self::default();
        let mut reader = IniReader::new();
        if !reader.open_memory(text) {
            return map;
        }
        // `get_value_float` answers a float; `ftol` truncates it.
        let int = |reader: &mut IniReader, index: u32| {
            trunc_to_i32(f64::from(reader.value_float(index) as f32))
        };
        while reader.read_header() {
            if !reader.is_header(b"KnowledgeMapTable") {
                continue;
            }
            while reader.read_value() {
                if !reader.is_value(b"map") {
                    continue;
                }
                let key = int(&mut reader, 0).cast_unsigned();
                let nickname = reader.value_string_at(1);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let flags = int(&mut reader, 2) as u8;
                let id = if flags & 0x40 != 0 {
                    reputation.get_id(&nickname)
                } else {
                    create_id(&nickname)
                };
                let lines = map.entries.entry(key).or_default();
                // A new key's first line; a later one at the front of the
                // links after it.
                let at = lines.len().min(1);
                lines.insert(at, (id, flags));
            }
        }
        map
    }

    /// `FKnowledgeMap::MarkKnown(key)`: each of the key's lines into the
    /// visit map `visited`. A known id that misses some of the line's
    /// flags gets them OR-ed in, an unknown one gets the line's flags, and
    /// each change adds its record for the server to `notices`.
    pub fn mark_known(
        &self,
        key: u32,
        visited: &mut BTreeMap<u32, u8>,
        notices: &mut Vec<Vec<u8>>,
    ) {
        let Some(lines) = self.entries.get(&key) else {
            return;
        };
        for &(id, flags) in lines {
            let known = visited.get(&id).copied();
            if known.is_some_and(|k| k & flags == flags) {
                continue;
            }
            set_visit_flags(visited, id, known.unwrap_or(0) | flags, notices);
        }
    }

    /// `FKnowledgeMap::Resolve` (`KnowledgeMapLookupFmtStr`): the first
    /// line of the mad-lib's key; else of the first value, in order, whose
    /// key has one: a text id (`%s`, which is marked known first), or a
    /// system's, base's or faction's name (`name_ids`).
    pub fn lookup(
        &self,
        text: &FmtStr,
        name_ids: impl Fn(u16, u32) -> Option<u32>,
        visited: &mut BTreeMap<u32, u8>,
        notices: &mut Vec<Vec<u8>>,
    ) -> Option<(u32, u8)> {
        if let Some(lines) = self.entries.get(&text.mad_lib_id) {
            return lines.first().copied();
        }
        for value in &text.values {
            let FmtValue::Value { tag, value, .. } = value else {
                continue;
            };
            let key = match *tag {
                0x73 => {
                    self.mark_known(*value, visited, notices);
                    *value
                }
                0x53 | 0x42 | 0x46 => match name_ids(*tag, *value) {
                    Some(key) => key,
                    None => continue,
                },
                _ => continue,
            };
            if let Some(lines) = self.entries.get(&key) {
                return lines.first().copied();
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[u8] = b"[KnowledgeMapTable]\n\
        map = 5037, fc03, 1\n\
        map = 5037, Sun_he01, 2\n\
        map = 5037, ve01, 4\n\
        map = 60081, fc03, 1\n\
        [Other]\n\
        map = 7, ve01, 1\n";

    #[test]
    fn a_keys_first_line_leads_and_later_ones_go_to_its_links_front() {
        let map = KnowledgeMap::load(TABLE, &Reputation::default());
        assert_eq!(
            map.entries.get(&5037),
            Some(&vec![
                (create_id(b"fc03"), 1),
                (create_id(b"ve01"), 4),
                (create_id(b"Sun_he01"), 2),
            ])
        );
        assert_eq!(map.entries.len(), 2);
        assert!(!map.entries.contains_key(&7));
    }

    #[test]
    fn marking_ors_in_missing_flags_and_tells_the_server_each_change() {
        let map = KnowledgeMap::load(TABLE, &Reputation::default());
        let fc03 = create_id(b"fc03");
        let ve01 = create_id(b"ve01");
        let sun = create_id(b"Sun_he01");
        let mut visited = BTreeMap::from([(fc03, 1_u8), (ve01, 0x10)]);
        let mut notices = Vec::new();
        map.mark_known(5037, &mut visited, &mut notices);
        assert_eq!(visited.get(&fc03), Some(&1));
        assert_eq!(visited.get(&ve01), Some(&0x14));
        assert_eq!(visited.get(&sun), Some(&2));
        let record = |id: u32, flags: u8| {
            let mut r = 1i32.to_le_bytes().to_vec();
            r.extend_from_slice(&id.to_le_bytes());
            r.push(flags);
            r
        };
        assert_eq!(notices, vec![record(ve01, 0x14), record(sun, 2)]);
        // Known now: nothing more to tell; an unknown key does nothing.
        notices.clear();
        map.mark_known(5037, &mut visited, &mut notices);
        map.mark_known(99, &mut visited, &mut notices);
        assert!(notices.is_empty());
    }

    #[test]
    fn a_lookup_takes_the_mad_lib_then_the_first_value_with_a_line() {
        let map = KnowledgeMap::load(TABLE, &Reputation::default());
        let mut visited = BTreeMap::new();
        let mut notices = Vec::new();
        let names = |tag: u16, id: u32| (tag == 0x53 && id == 3).then_some(60081);
        assert_eq!(
            map.lookup(&FmtStr::new(5037), names, &mut visited, &mut notices),
            Some((create_id(b"fc03"), 1))
        );
        let mut text = FmtStr::new(1);
        text.append_string(5037);
        assert_eq!(
            map.lookup(&text, names, &mut visited, &mut notices),
            Some((create_id(b"fc03"), 1))
        );
        // The text id was marked known on the way.
        assert_eq!(notices.len(), 3);
        let mut text = FmtStr::new(1);
        text.append_int(5);
        assert_eq!(map.lookup(&text, names, &mut visited, &mut notices), None);
    }
}
