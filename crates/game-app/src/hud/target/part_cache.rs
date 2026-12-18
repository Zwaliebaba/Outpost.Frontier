//! The target view's coloured wireframe (`FPartCache`, `part_cache.cpp`;
//! `HUD_Target_Base::SetViewObject`'s build, `HideGroupAndEquipParts` and
//! `ColourViewParts`): one record per part of the view object's model and
//! of its mounted items' models, each a welded line list in the object's
//! space with a packed colour, drawn by `PartCacheDraw`.
//!
//! The reference's records are its engine instances, the mounted items'
//! instances children of the object's tree. Here the object's model and
//! each item's model are separate engine models
//! ([`crate::space_scene::SpaceScene::view_wires`]), so a record is named
//! by its part's name CRC ([`PartKey::Part`]), by its item
//! ([`PartKey::Equip`]) or by its part under an item
//! ([`PartKey::EquipPart`]).

use std::sync::Arc;

use neuron_core::math::Vector;
use neuron_core::num::trunc_to_i32;

/// What names a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartKey {
    /// A part of the object's model, by its name CRC.
    Part(u32),
    /// A mounted item's root, by its sub-object id.
    Equip(u16),
    /// A part under a mounted item's root: the item and the part's CRC.
    EquipPart(u16, u32),
}

/// One record of the source ([`ViewWires`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SourcePart {
    pub key: PartKey,
    /// The record of its parent instance (`None` for the root).
    pub parent: Option<usize>,
    /// The welded vertices in the object's space.
    pub vertices: Vec<Vector>,
    /// The line list's indices into them.
    pub indices: Vec<u16>,
}

/// The wireframes of the object `id`, read once from the engine by the
/// client when the view object changes: the object's model's parts (root
/// first, depth first), then each mounted item's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewWires {
    pub id: u32,
    pub parts: Vec<SourcePart>,
}

/// A collision group's colour inputs (`ColourGroupParts`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupColour {
    pub sub_id: u16,
    /// Its root instance's part name CRC.
    pub part_crc: u32,
    /// `GetRelativeHealth`.
    pub health: f32,
}

/// A mounted item's colour inputs (`ColourEquipParts`, mask 0x1fe0, the
/// items with a root instance).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EquipColour {
    pub sub_id: u16,
    /// `GetRelativeHealth`.
    pub health: f32,
    /// A gun without `auto_turret`: whether it is active.
    pub gun_active: Option<bool>,
}

/// `kViewWireDim`.
const WIRE_DIM: f32 = 0.7;
/// The cache's limit (`TotalIndices > 16000` empties it).
const MAX_INDICES: usize = 16_000;
/// `G_NnPaletteArgb_679b98`, the items' colour.
const EQUIP_ARGB: u32 = neuron_client::ui::pulse::palette::BLUE;
/// `G_NnPaletteArgb_679ba4`, an active gun's.
const ACTIVE_GUN_ARGB: u32 = neuron_client::ui::pulse::palette::AMBER;

/// The chrome colour's four memory bytes as a dword (`ChromeColourArgb`).
#[must_use]
pub fn chrome_argb(chrome: [u8; 4]) -> u32 {
    u32::from_le_bytes(chrome)
}

/// `PackPartTag`: a colour's memory bytes `b0 b1 b2 b3` as the vertex
/// colour `b3 << 24 | b0 << 16 | b1 << 8 | b2`.
#[must_use]
pub fn pack_tag(colour: u32) -> u32 {
    let [b0, b1, b2, b3] = colour.to_le_bytes();
    u32::from_be_bytes([b3, b0, b1, b2])
}

/// Each byte times 0.7, truncated and clamped (`DimChromeByte`,
/// `ClampByte`).
#[must_use]
pub fn dim(colour: u32) -> u32 {
    u32::from_le_bytes(colour.to_le_bytes().map(|b| {
        let v = trunc_to_i32(f64::from(b) * f64::from(WIRE_DIM));
        u8::try_from(v.clamp(0, 0xff)).unwrap_or(0xff)
    }))
}

/// `HudDamageColorArgb(damage)`: the chrome below a quarter, then orange,
/// red, and above three quarters the pulse's red.
#[must_use]
pub fn damage_argb(damage: f32, chrome: [u8; 4], pulse: &neuron_client::ui::pulse::Pulse) -> u32 {
    if damage < 0.25 {
        return chrome_argb(chrome);
    }
    if damage < 0.5 {
        return 0xff40_80ff;
    }
    // "Below, equal or unordered" takes the third band.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(damage > 0.75) {
        return 0xff40_40ff;
    }
    let phase = f64::from(pulse.phase_norm());
    let level = if pulse.direction != 0 {
        1.0 - phase
    } else {
        phase
    };
    let red = (trunc_to_i32(255.0 * level) & 0xff).cast_unsigned();
    let green = (trunc_to_i32(f64::from(red) * level) & 0xff).cast_unsigned();
    0xff00_0000 | (green << 16) | (green << 8) | red
}

/// One record (`FPartCacheEntry`).
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    key: PartKey,
    parent: Option<usize>,
    vertices: Vec<Vector>,
    indices: Vec<u16>,
    tag: u32,
    hidden: bool,
    active: bool,
}

/// The cache (`FPartCache`) and the source it was built from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartCache {
    entries: Vec<Entry>,
    source: Option<Arc<ViewWires>>,
}

impl PartCache {
    /// `PartCacheClear`.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.source = None;
    }

    /// Whether the cache was built from `wires`.
    #[must_use]
    pub fn built_from(&self, wires: &Arc<ViewWires>) -> bool {
        self.source.as_ref().is_some_and(|s| Arc::ptr_eq(s, wires))
    }

    /// `PartCacheBuild(cache, instance, tag)`: a record per part, each
    /// active, shown and of colour `tag`; more than 16000 indices empty
    /// the cache (the reference's "way too many indicies" trace).
    pub fn build(&mut self, wires: &Arc<ViewWires>, tag: u32) -> bool {
        self.entries = wires
            .parts
            .iter()
            .map(|p| Entry {
                key: p.key,
                parent: p.parent,
                vertices: p.vertices.clone(),
                indices: p.indices.clone(),
                tag,
                hidden: false,
                active: true,
            })
            .collect();
        self.source = Some(Arc::clone(wires));
        let total: usize = self.entries.iter().map(|e| e.indices.len()).sum();
        if total > MAX_INDICES {
            self.entries.clear();
            return false;
        }
        true
    }

    /// The first record named `key`.
    fn find(&self, key: PartKey) -> Option<usize> {
        self.entries.iter().position(|e| e.key == key)
    }

    /// The records under `at`, depth first.
    fn descendants(&self, at: usize) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, e) in self.entries.iter().enumerate().skip(at + 1) {
            let mut p = e.parent;
            while let Some(q) = p {
                if q == at {
                    out.push(i);
                    break;
                }
                p = self.entries[q].parent;
            }
        }
        out
    }

    /// `PartCacheMarkHidden(cache, instance, recurse)`.
    pub fn mark_hidden(&mut self, key: PartKey, recurse: bool) {
        let Some(at) = self.find(key) else {
            return;
        };
        self.entries[at].hidden = true;
        if recurse {
            for i in self.descendants(at) {
                self.entries[i].hidden = true;
            }
        }
    }

    /// `PartCacheClearHiddenActive`: from the second record on, a hidden
    /// record is no longer drawn.
    pub fn clear_hidden_active(&mut self) {
        for e in self.entries.iter_mut().skip(1) {
            if e.hidden {
                e.active = false;
            }
        }
    }

    /// `PartCacheActivatePart(cache, instance, recurse, tag)`: drawn again
    /// with colour `tag`; whether the record was found.
    pub fn activate(&mut self, key: PartKey, recurse: bool, tag: u32) -> bool {
        let Some(at) = self.find(key) else {
            return false;
        };
        let mut all = vec![at];
        if recurse {
            all.extend(self.descendants(at));
        }
        for i in all {
            self.entries[i].active = true;
            self.entries[i].tag = tag;
        }
        true
    }

    /// `PartCacheDraw`'s merged line list: every active record's vertices
    /// with its colour, its indices rebased by the vertices before it.
    #[must_use]
    pub fn lines(&self) -> (Vec<(Vector, u32)>, Vec<u16>) {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for e in self.entries.iter().filter(|e| e.active) {
            let base = u16::try_from(vertices.len()).unwrap_or(u16::MAX);
            indices.extend(e.indices.iter().map(|&i| i.wrapping_add(base)));
            vertices.extend(e.vertices.iter().map(|&v| (v, e.tag)));
        }
        (vertices, indices)
    }

    /// Whether any record has a vertex (`TotalVertices`).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.iter().all(|e| e.vertices.is_empty())
    }
}

/// `SetViewObject`'s build: the chrome dimmed to 70 % as every record's
/// colour, then `HideGroupAndEquipParts` (each collision group's root
/// without its children, each mounted item's root with them).
pub fn build_view_cache(
    cache: &mut PartCache,
    wires: &Arc<ViewWires>,
    chrome: [u8; 4],
    groups: &[GroupColour],
    equipment: &[EquipColour],
) {
    cache.build(wires, pack_tag(dim(chrome_argb(chrome))));
    for g in groups {
        cache.mark_hidden(PartKey::Part(g.part_crc), false);
    }
    for q in equipment {
        cache.mark_hidden(PartKey::Equip(q.sub_id), true);
    }
}

/// `ColourViewParts`: the hidden records dropped, then each collision
/// group's root shown again in the chrome (or its damage colour) dimmed
/// to 70 %, and each mounted item's tree in the items' colour (or its
/// damage colour; a gun without `auto_turret` amber while active, else the
/// chrome); the part under the mouse (`sub_target`) pulses unless the
/// mouse may not pick.
#[allow(clippy::too_many_arguments)]
pub fn colour_view_parts(
    cache: &mut PartCache,
    chrome: [u8; 4],
    groups: &[GroupColour],
    equipment: &[EquipColour],
    sub_target: u16,
    pick_blocked: bool,
    pulse: &neuron_client::ui::pulse::Pulse,
) {
    cache.clear_hidden_active();
    let damage = |health: f32| (1.0f64 - f64::from(health)) as f32;
    for g in groups {
        let mut colour = chrome_argb(chrome);
        let d = damage(g.health);
        if d > 0.0 {
            colour = damage_argb(d, chrome, pulse);
        }
        colour = dim(colour);
        if sub_target == g.sub_id && !pick_blocked {
            colour = pulse.blend_from(colour);
        }
        cache.activate(PartKey::Part(g.part_crc), false, pack_tag(colour));
    }
    for q in equipment {
        let mut colour = EQUIP_ARGB;
        let d = damage(q.health);
        if d > 0.0 {
            colour = damage_argb(d, chrome, pulse);
        }
        if let Some(active) = q.gun_active {
            colour = if active {
                ACTIVE_GUN_ARGB
            } else {
                chrome_argb(chrome)
            };
        }
        if sub_target == q.sub_id && !pick_blocked {
            colour = pulse.blend_from(colour);
        }
        cache.activate(PartKey::Equip(q.sub_id), true, pack_tag(colour));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(key: PartKey, parent: Option<usize>, n: usize) -> SourcePart {
        #[allow(clippy::cast_precision_loss)]
        let vertices = (0..n).map(|i| Vector::new(i as f32, 0.0, 0.0)).collect();
        let indices = (0..n).map(|i| u16::try_from(i).unwrap()).collect();
        SourcePart {
            key,
            parent,
            vertices,
            indices,
        }
    }

    /// A root, a group part under it, an item and its barrel.
    fn wires() -> Arc<ViewWires> {
        Arc::new(ViewWires {
            id: 7,
            parts: vec![
                part(PartKey::Part(0), None, 2),
                part(PartKey::Part(0xabc), Some(0), 2),
                part(PartKey::Equip(0x22), None, 2),
                part(PartKey::EquipPart(0x22, 0x99), Some(2), 2),
            ],
        })
    }

    const CHROME: [u8; 4] = [0x87, 0xc3, 0xe0, 0xc0];

    #[test]
    fn the_tag_packs_the_bytes_as_argb() {
        assert_eq!(pack_tag(chrome_argb(CHROME)), 0xc087_c3e0);
        assert_eq!(
            dim(chrome_argb(CHROME)),
            u32::from_le_bytes([94, 136, 156, 134])
        );
    }

    #[test]
    fn the_damage_bands() {
        let pulse = neuron_client::ui::pulse::Pulse::default();
        assert_eq!(damage_argb(0.1, CHROME, &pulse), chrome_argb(CHROME));
        assert_eq!(damage_argb(0.3, CHROME, &pulse), 0xff40_80ff);
        assert_eq!(damage_argb(0.75, CHROME, &pulse), 0xff40_40ff);
        assert_eq!(damage_argb(0.9, CHROME, &pulse) & 0xff00_0000, 0xff00_0000);
    }

    #[test]
    fn hidden_parts_draw_only_when_coloured_again() {
        let w = wires();
        let mut cache = PartCache::default();
        let groups = [GroupColour {
            sub_id: 5,
            part_crc: 0xabc,
            health: 1.0,
        }];
        let equipment = [EquipColour {
            sub_id: 0x22,
            health: 0.5,
            gun_active: None,
        }];
        build_view_cache(&mut cache, &w, CHROME, &groups, &equipment);
        assert!(cache.built_from(&w));
        // Coloured: everything drawn, the item in its damage colour.
        let pulse = neuron_client::ui::pulse::Pulse::default();
        colour_view_parts(&mut cache, CHROME, &groups, &equipment, 0, false, &pulse);
        let (v, i) = cache.lines();
        assert_eq!(v.len(), 8);
        assert_eq!(&i[..], &[0, 1, 2, 3, 4, 5, 6, 7]);
        let chrome_tag = pack_tag(dim(chrome_argb(CHROME)));
        assert_eq!(v[0].1, chrome_tag);
        assert_eq!(v[2].1, chrome_tag);
        assert_eq!(v[4].1, pack_tag(0xff40_40ff));
        assert_eq!(v[6].1, pack_tag(0xff40_40ff));
        // Without the colouring's entries the hidden records drop out; the
        // root never does.
        colour_view_parts(&mut cache, CHROME, &[], &[], 0, false, &pulse);
        assert_eq!(cache.lines().0.len(), 2);
    }

    #[test]
    fn an_active_gun_is_amber_and_the_sub_target_pulses() {
        let w = wires();
        let mut cache = PartCache::default();
        let equipment = [EquipColour {
            sub_id: 0x22,
            health: 1.0,
            gun_active: Some(true),
        }];
        build_view_cache(&mut cache, &w, CHROME, &[], &equipment);
        let pulse = neuron_client::ui::pulse::Pulse::default();
        colour_view_parts(&mut cache, CHROME, &[], &equipment, 0, false, &pulse);
        assert_eq!(cache.lines().0[4].1, pack_tag(ACTIVE_GUN_ARGB));
        colour_view_parts(&mut cache, CHROME, &[], &equipment, 0x22, false, &pulse);
        assert_eq!(
            cache.lines().0[4].1,
            pack_tag(pulse.blend_from(ACTIVE_GUN_ARGB))
        );
        colour_view_parts(&mut cache, CHROME, &[], &equipment, 0x22, true, &pulse);
        assert_eq!(cache.lines().0[4].1, pack_tag(ACTIVE_GUN_ARGB));
    }

    #[test]
    fn too_many_indices_empty_the_cache() {
        let w = Arc::new(ViewWires {
            id: 1,
            parts: vec![SourcePart {
                key: PartKey::Part(0),
                parent: None,
                vertices: vec![Vector::ZERO],
                indices: vec![0; 16_002],
            }],
        });
        let mut cache = PartCache::default();
        assert!(!cache.build(&w, 0));
        assert!(cache.is_empty());
    }
}
