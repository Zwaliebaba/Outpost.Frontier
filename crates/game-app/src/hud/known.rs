//! What the client keeps of an object beside the shared world: the
//! player's visit flags (`SetPlayerVisitFlags`) and the client objects'
//! watch-list byte (`bWatchListed`, +0xa8: a mission's `Act_MarkObj`, a
//! create's marker), as the HUD's captions, brackets and lists read them.

use std::collections::BTreeMap;

use game_sim::object::{KindData, Object, class};

use crate::objects::ClientObjects;

/// The type bits whose client object the HUD asks for the byte: ships
/// (0x7f0000), the other simples (0xfdff) and loot (0x10000000).
const WATCHED_TYPES: u32 = 0x107f_fdff;

/// The visit map and the client objects; either may be missing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Known<'a> {
    pub visited: Option<&'a BTreeMap<u32, u8>>,
    pub objects: Option<&'a ClientObjects>,
}

impl Known<'_> {
    /// `GetPlayerVisitFlags(id)`: 0 without an entry.
    #[must_use]
    pub fn visit_flags(&self, id: u32) -> u8 {
        self.visited.and_then(|v| v.get(&id).copied()).unwrap_or(0)
    }

    /// The watch-list byte of the client object `id`; false without one.
    #[must_use]
    pub fn watch_listed(&self, id: u32) -> bool {
        self.objects.is_some_and(|o| o.watch_listed.contains(&id))
    }

    /// `HudIsUnvisitedSolar` (`hud_target.cpp:600`): a solar whose visit
    /// flags (the map's and its own) lack bit 0, unless its client object
    /// is watch-listed.
    #[must_use]
    pub fn is_unvisited_solar(&self, o: &Object) -> bool {
        let id = o.simple.id;
        if is_watched_type(o.simple.type_bits) && self.watch_listed(id) {
            return false;
        }
        o.is(class::SOLAR)
            && matches!(&o.data, KindData::Solar(s)
                if (self.visit_flags(id) | s.visit_value) & 1 == 0)
    }
}

/// Whether the HUD reads the watch-list byte of an object of `type_bits`.
#[must_use]
pub fn is_watched_type(type_bits: u32) -> bool {
    type_bits & WATCHED_TYPES != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marked_solar_is_known_unless_its_type_is_not_read() {
        let mut world = crate::player_behavior::formation_tests::world();
        let h = crate::player_behavior::formation_tests::ship(&mut world, 9);
        let o = world.get_mut(h).unwrap();
        o.kind = game_sim::object::ObjectKind::Solar;
        o.data = KindData::Solar(Box::default());
        o.simple.type_bits = 0x100;
        let mut objects = ClientObjects::default();
        let visited = BTreeMap::from([(9, 1)]);
        let none = Known::default();
        assert!(none.is_unvisited_solar(o));
        let seen = Known {
            visited: Some(&visited),
            objects: Some(&objects),
        };
        assert!(!seen.is_unvisited_solar(o));
        objects.set_watch_listed(9, 1);
        let marked = Known {
            visited: None,
            objects: Some(&objects),
        };
        assert!(!marked.is_unvisited_solar(o));
        // A waypoint's type is not among those the test asks for.
        o.simple.type_bits = 0x200;
        assert!(marked.is_unvisited_solar(o));
        o.simple.type_bits = 0x100;
        objects.set_watch_listed(9, 0);
        let unmarked = Known {
            visited: None,
            objects: Some(&objects),
        };
        assert!(unmarked.is_unvisited_solar(o));
    }
}
