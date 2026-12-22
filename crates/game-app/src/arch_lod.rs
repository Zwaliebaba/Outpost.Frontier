//! The archetypes' levels of detail (`ArchLod.cpp`, the LOD parts of
//! `client_cliobj.cpp`; P5.4c): each solar and ship archetype's client
//! companion (`FCliObj`) keeps its `LODranges` (a list of nodes, the head
//! for the whole model or one per named part from an `[LOD]` section),
//! `MinSpecLOD` and `distance_render`. When the model is set up the ranges
//! become its mesh parts' level switches (`ApplyArchLodRanges`, through the
//! renderer's `SetArchetypeLodRange`), and the largest of them is the
//! companion's `LodPick`: the distance beyond which the object is not drawn
//! (`GameobjPickLod`).
//!
//! Arithmetic follows the reference's x87 code (decision T11).

use std::collections::BTreeMap;

use game_sim::data::DataSource;
use game_sim::data::config::DataConfig;
use neuron_core::hash::name_crc32;
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;

/// `kArchLodRangeScale`: the ranges are handed to the renderer this much
/// shorter.
const RANGE_SCALE: f64 = 0.700_208;

/// `kArchLodFarCutoff`.
const FAR_CUTOFF: f32 = 15_000.0;

/// The most levels a node holds.
const MAX_LEVELS: usize = 8;

/// `FLodNode`: the ranges, -1 after the last, of the whole model (`obj_crc`
/// 0) or of one part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodNode {
    /// `Ranges[8]` and the terminator slot after them.
    pub ranges: [f32; MAX_LEVELS + 1],
    /// `ObjCrc`: the part's name CRC, 0 for any part.
    pub obj_crc: u32,
    /// `MinSpecLod`.
    pub min_spec_lod: i32,
}

impl Default for LodNode {
    /// `MakeLodNode`: zeroed, the first range -1 and `MinSpecLod` 1.
    fn default() -> Self {
        let mut ranges = [0.0; MAX_LEVELS + 1];
        ranges[0] = -1.0;
        Self {
            ranges,
            obj_crc: 0,
            min_spec_lod: 1,
        }
    }
}

/// `ReadLodValue`: `LODranges` (at most eight, then -1; fewer than three
/// clear `MinSpecLod`) and `MinSpecLOD`; false for any other key.
pub fn read_lod_value(reader: &mut IniReader, slot: &mut Option<LodNode>) -> bool {
    if reader.is_value(b"LODranges") {
        let node = slot.get_or_insert_with(LodNode::default);
        let mut index = 0;
        while index < MAX_LEVELS && !reader.is_value_empty(u32::try_from(index).unwrap_or(0)) {
            #[allow(clippy::cast_possible_truncation)]
            let v = reader.value_float(u32::try_from(index).unwrap_or(0)) as f32;
            node.ranges[index] = v;
            index += 1;
        }
        node.ranges[index] = -1.0;
        if index < 3 {
            node.min_spec_lod = 0;
        }
        return true;
    }
    if reader.is_value(b"MinSpecLOD") {
        if let Some(node) = slot.as_mut() {
            node.min_spec_lod = neuron_core::num::trunc_to_i32(reader.value_float(0));
        }
        return true;
    }
    false
}

/// An archetype's LOD companion: the parts of `FCliObj` the scene reads.
#[derive(Clone, Debug, PartialEq)]
pub struct CliObjLod {
    /// `LodHead`: the nodes, head first.
    pub nodes: Vec<LodNode>,
    /// `DistanceRender`, -1 without one.
    pub distance_render: f32,
}

impl Default for CliObjLod {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            distance_render: -1.0,
        }
    }
}

/// The LOD context (`FArchLodContext`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodContext {
    /// `MinSpecCap`: the head's `MinSpecLod` with the global mute on, else 0.
    pub min_spec_cap: i32,
    /// `DistanceScale` (`GArchLodScale`).
    pub distance_scale: f32,
}

impl Default for LodContext {
    fn default() -> Self {
        Self {
            min_spec_cap: 0,
            distance_scale: 1.0,
        }
    }
}

impl LodContext {
    /// `ApplyLevelOfDetail(value)` (the `level_of_detail` performance
    /// option) as `SetArchLodGlobals` keeps it: below 0.75 the low setting
    /// (the min-spec cap on), with a scale of `v * 4/3 * 0.5 + 0.5`, else
    /// `(v - 0.75) * 4 + 1`. The cap is the head node's `MinSpecLod`, read
    /// per archetype ([`CliObjLod::context`]).
    #[must_use]
    pub fn level_of_detail(value: f32) -> (bool, f32) {
        let v = f64::from(value);
        let low = v < 0.75;
        let scale = if low {
            v * (4.0 / 3.0) * 0.5 + 0.5
        } else {
            (v - 0.75) * 4.0 + 1.0
        };
        (low, narrow(scale))
    }
}

/// What `ApplyArchLodRanges` does to one mesh part: each level's switch
/// distances (`SetArchetypeLodRange(mesh, level, near, far)`), in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartLod {
    /// `(level, near, far)`.
    pub ranges: Vec<(i32, f32, f32)>,
}

impl CliObjLod {
    /// The context of `ComputeLodPickThis` under the globals `(mute, scale)`.
    #[must_use]
    pub fn context(&self, globals: (bool, f32)) -> LodContext {
        LodContext {
            min_spec_cap: if globals.0 {
                self.nodes.first().map_or(0, |n| n.min_spec_lod)
            } else {
                0
            },
            distance_scale: globals.1,
        }
    }

    /// `ApplyArchLodRanges(parent, mesh, 0, &context)` for one part of
    /// `level_count` levels named `part` ("Root" for a single part): the
    /// node for the part (the first whose CRC is 0 or the part's), its
    /// levels below the min-spec cap off, then each remaining level's range
    /// from the next (scaled by 0.700208; with the far clamp a range past
    /// 15000 becomes the level plus 15000). `max` (the context's
    /// `MaxDistance`) takes the largest range. `None` without levels or a
    /// node.
    pub fn apply_part(
        &self,
        part: &[u8],
        level_count: i32,
        context: LodContext,
        max: &mut f32,
    ) -> Option<PartLod> {
        if level_count <= 0 {
            return None;
        }
        let crc = name_crc32(part);
        let node = self
            .nodes
            .iter()
            .find(|n| n.obj_crc == 0 || n.obj_crc == crc)?;
        let raw = &node.ranges;
        let level = |i: i32| usize::try_from(i).ok().filter(|&i| i <= MAX_LEVELS);
        let at = |i: i32| level(i).map_or(-1.0, |i| raw[i]);
        let mut prior = narrow(f64::from(raw[0]) * f64::from(context.distance_scale) * RANGE_SCALE);
        let cap = context.min_spec_cap.min(level_count);
        let far = at(level_count);
        let far_clamp = f64::from(far) < f64::from(FAR_CUTOFF)
            && f64::from(context.distance_scale) * f64::from(far) > f64::from(FAR_CUTOFF);
        let mut out = PartLod::default();
        let mut applied = 0;
        if cap > 0 {
            while applied < cap {
                if f64::from(at(applied + 1)) < 0.0 {
                    break;
                }
                out.ranges.push((applied, 0.0, 0.0));
                applied += 1;
            }
        }
        if applied >= level_count {
            return Some(out);
        }
        if f64::from(at(applied)) > f64::from(*max) {
            *max = at(applied);
        }
        let mut index = applied;
        loop {
            let mut range = f64::from(at(index + 1));
            // A negative or unordered range ends the walk.
            if range.is_nan() || range < 0.0 {
                break;
            }
            if far_clamp && range * f64::from(context.distance_scale) > f64::from(FAR_CUTOFF) {
                range = f64::from(index) + f64::from(FAR_CUTOFF);
            }
            let current = narrow(RANGE_SCALE * range);
            if range > f64::from(*max) {
                *max = narrow(range);
            }
            out.ranges.push((index, prior, current));
            prior = current;
            index += 1;
            if index >= level_count {
                break;
            }
        }
        Some(out)
    }
}

/// The companions with the `level_of_detail` option's globals
/// (`SetArchLodGlobals`): what a base's objects take their ranges from.
#[derive(Clone, Debug)]
pub struct ArchLods {
    pub db: std::rc::Rc<ArchLodDb>,
    /// `(GArchLodMute, GArchLodScale)`.
    pub globals: (bool, f32),
}

impl ArchLods {
    /// `CliObjRecomputeLodPickExplicit(companion, archetype, null, false)`:
    /// the companion's ranges onto the loaded archetype's parts, their level
    /// picked by each part's own distance. Nothing for a model that did not
    /// load or a companion without ranges, whose parts keep the distances of
    /// their model file.
    pub fn apply(
        &self,
        engine: &mut (dyn crate::engine_instance::InstanceEngine + '_),
        archetype: Option<neuron_core::scene::ArchetypeId>,
        nickname: u32,
    ) {
        let (Some(archetype), Some(lod)) = (archetype, self.db.archetypes.get(&nickname)) else {
            return;
        };
        if lod.nodes.is_empty() {
            return;
        }
        let context = lod.context(self.globals);
        let mut max = -1.0;
        for (part, handle, count) in engine.archetype_lod_parts(archetype) {
            let Some(applied) = lod.apply_part(&part, count, context, &mut max) else {
                continue;
            };
            for (level, near, far) in applied.ranges {
                engine.set_archetype_lod_range(handle, level, near, far, 0);
            }
        }
    }
}

fn narrow(v: f64) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    let f = v as f32;
    f
}

/// The solar, asteroid, ship and equipment archetypes' LOD companions by
/// nickname (every companion's `FCliObj::ReadValue` reads `LODranges`).
#[derive(Clone, Debug, Default)]
pub struct ArchLodDb {
    /// By archetype nickname id.
    pub archetypes: BTreeMap<u32, CliObjLod>,
}

impl ArchLodDb {
    /// Every `[Data] solar`, `asteroids`, `ships` and `equipment` file of
    /// `config` (the mounted items' models take their archetype's ranges,
    /// D1418, PT14).
    #[must_use]
    pub fn from_config(source: &dyn DataSource, config: &DataConfig) -> Self {
        let mut db = Self::default();
        for entry in &config.entries {
            let key = &entry.key;
            if (key.eq_ignore_ascii_case(b"solar")
                || key.eq_ignore_ascii_case(b"asteroids")
                || key.eq_ignore_ascii_case(b"ships")
                || key.eq_ignore_ascii_case(b"equipment"))
                && let Some(mut reader) = game_sim::data::open_ini(source, &entry.value)
            {
                db.read(&mut reader);
            }
        }
        db
    }

    /// The sections of an open reader: an archetype section's `LODranges`,
    /// `MinSpecLOD` and `distance_render`; an `[LOD]` section adds a node
    /// to the archetype before it (`ApplyLodSection`). The first definition
    /// of a nickname wins.
    pub fn read(&mut self, reader: &mut IniReader) {
        let mut last: Option<u32> = None;
        while reader.read_header() {
            if reader.is_header(b"LOD") {
                let mut node: Option<LodNode> = None;
                while reader.read_value() {
                    if reader.is_value(b"obj") {
                        node = Some(LodNode {
                            obj_crc: name_crc32(&reader.value_string()),
                            ..LodNode::default()
                        });
                    } else {
                        read_lod_value(reader, &mut node);
                    }
                }
                if let (Some(node), Some(arch)) = (node, last)
                    && node.ranges[0] >= 0.0
                    && let Some(lod) = self.archetypes.get_mut(&arch)
                {
                    lod.nodes.insert(0, node);
                }
                continue;
            }
            let mut nickname = 0;
            let mut head: Option<LodNode> = None;
            let mut lod = CliObjLod::default();
            while reader.read_value() {
                if reader.is_value(b"nickname") {
                    nickname = create_id(&reader.value_string());
                } else if read_lod_value(reader, &mut head) {
                } else if reader.is_value(b"distance_render") {
                    #[allow(clippy::cast_possible_truncation)]
                    let d = reader.value_float(0) as f32;
                    lod.distance_render = d;
                }
            }
            if nickname == 0 || self.archetypes.contains_key(&nickname) {
                last = None;
                continue;
            }
            lod.nodes.extend(head);
            self.archetypes.insert(nickname, lod);
            last = Some(nickname);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(text: &[u8]) -> ArchLodDb {
        let mut reader = IniReader::new();
        assert!(reader.open(b"arch.ini", text.to_vec()));
        let mut db = ArchLodDb::default();
        db.read(&mut reader);
        db
    }

    #[test]
    fn the_ranges_become_level_switches_and_a_cull_distance() {
        let db = db(b"[Solar]\nnickname = station\nLODranges = 0, 5000, 15000\n\
distance_render = 30000\n[Ship]\nnickname = fighter\nLODranges = 0, 1800\n");
        let station = &db.archetypes[&create_id(b"station")];
        assert_eq!(station.distance_render, 30000.0);
        assert_eq!(station.nodes[0].min_spec_lod, 1);
        let mut max = -1.0;
        let part = station
            .apply_part(b"Root", 2, LodContext::default(), &mut max)
            .expect("levels");
        // Level 0 from 0 to 5000, level 1 from 5000 to 15000, each scaled.
        assert_eq!(part.ranges.len(), 2);
        assert_eq!(part.ranges[0].0, 0);
        assert!((part.ranges[0].2 - 3501.04).abs() < 0.01);
        assert!((part.ranges[1].2 - 10503.12).abs() < 0.01);
        assert_eq!(max, 15000.0);
        // Two ranges: MinSpecLOD cleared.
        let fighter = &db.archetypes[&create_id(b"fighter")];
        assert_eq!(fighter.nodes[0].min_spec_lod, 0);
        let mut max = -1.0;
        let part = fighter
            .apply_part(b"Root", 1, LodContext::default(), &mut max)
            .expect("one level");
        assert_eq!(part.ranges.len(), 1);
        assert_eq!(max, 1800.0);
        // No levels: nothing.
        assert!(
            fighter
                .apply_part(b"Root", 0, LodContext::default(), &mut max)
                .is_none()
        );
    }

    #[test]
    fn a_lod_section_names_a_part() {
        let db = db(b"[Solar]\nnickname = ring\nLODranges = 0, 900\n[LOD]\nobj = Rings\nLODranges = 0, 40000\n");
        let ring = &db.archetypes[&create_id(b"ring")];
        assert_eq!(ring.nodes.len(), 2);
        let mut max = -1.0;
        ring.apply_part(b"Rings", 1, LodContext::default(), &mut max);
        assert_eq!(max, 40000.0, "the part's node");
        let mut max = -1.0;
        ring.apply_part(b"Root", 1, LodContext::default(), &mut max);
        assert_eq!(max, 900.0, "the whole model's node");
    }

    #[test]
    fn the_min_spec_cap_turns_the_top_levels_off() {
        let db =
            db(b"[Ship]\nnickname = cruiser\nLODranges = 0, 1000, 3000, 9000\nMinSpecLOD = 1\n");
        let cruiser = &db.archetypes[&create_id(b"cruiser")];
        let mut max = -1.0;
        let context = LodContext {
            min_spec_cap: 1,
            distance_scale: 1.0,
        };
        let part = cruiser
            .apply_part(b"Root", 3, context, &mut max)
            .expect("levels");
        assert_eq!(part.ranges[0], (0, 0.0, 0.0));
        assert_eq!(part.ranges.len(), 3);
        assert_eq!(max, 9000.0);
    }
}
