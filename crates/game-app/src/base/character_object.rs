//! A room's character (`gf_character_object.cpp`'s `FCharacterObject`, work
//! package P5.9): the person a character record of the room is, made by
//! `RoomControlUpdateCharacter` (`CreateCharacterObject`).
//!
//! - The role from its placement's setpoint segment.
//! - Its body (`BuildCharacterDeformable`): one deformable part per body
//!   part of its costume with a mesh, and each part's levels with their
//!   switch distances; a pc character (type 1) shares one body, made the
//!   first time.
//! - The body put at the character's frame, its hardpoints, and its
//!   accessories hung on them.
//! - The hotspot, which answers the mouse only with a behaviour or a role.
//! - Its own script (`CreateOwnScript`): the record's idle script as a
//!   looping sequence of the room, framed by the placement, played and run
//!   on by a full step and by a random fraction.
//!
//! The drawing (the levels picked, the shadow, the lighting), the name
//! tooltip, the mouse's cursors and clicks, the script binding (`Mirror`)
//! and the per-frame update are the next increments (D1712).

use game_sim::data::Reports;
use std::cell::RefCell;
use std::rc::Rc;

use game_sim::data::config::GameData;
use game_sim::data::costume::Bodypart;
use game_sim::object::bounds::HardpointSummary;
use game_sim::protocol::base_props::CharacterProperties;
use neuron_client::engine::{DeformableId, MaterialEntry};
use neuron_core::hash::eq_ignore_case;
use neuron_core::rng::CrtRand;
use neuron_core::scene::InstanceId;

use super::room_data::Frame;
use super::room_runtime::RoomPlacement;
use super::room_scenes::character_role;
use super::script_sequence::{SceneProgram, ScriptCx, ScriptManager, SequenceId};
use crate::engine_instance::InstanceEngine;

/// A character as its room, the sequences and the scripts' DEFORMABLE
/// entities share it.
pub type SharedCharacter = Rc<RefCell<CharacterObject>>;

/// A character's body and its level tables (`FCharacterLodSet`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterLod {
    /// `+0x000`: the deformable model, none for the reference's null.
    pub body: Option<DeformableId>,
    /// `+0x004`: the levels of each body part (body, head, left hand, right
    /// hand); 0 for a part without a mesh.
    pub counts: [i32; 4],
    /// `+0x014`: each level's switch distance.
    pub switch: [[f32; 16]; 4],
    /// `+0x114`: each part's detail switch table, by index.
    pub tables: [Option<usize>; 4],
}

impl CharacterLod {
    /// `BuildCharacterDeformable`: the body of the four parts and, per part
    /// with a mesh, the levels it came back with and each one's switch
    /// distance (`get_switch_distance(fraction * 100)`), the last one the
    /// table's distance at 0. Without an engine (or a body it can make) the
    /// counts stay 0.
    #[must_use]
    pub fn build(
        parts: &[Option<&Bodypart>; 4],
        game: &GameData,
        engine: Option<&mut (dyn InstanceEngine + '_)>,
        reports: &mut Reports,
    ) -> CharacterLod {
        let low_lod = game.rtc_slider.is_enabled(b"low_character_lod", reports);
        let meshes = parts.map(|p| p.filter(|p| !p.mesh.is_empty()).map(|p| p.mesh.clone()));
        let mut lod = CharacterLod::default();
        let Some(body) = engine.and_then(|e| e.create_character(&meshes, low_lod)) else {
            return lod;
        };
        lod.body = Some(body.id);
        for (index, part) in parts.iter().enumerate() {
            let Some(part) = part.filter(|p| !p.mesh.is_empty()) else {
                continue;
            };
            let table = part
                .switch
                .and_then(|t| game.costumes.detail_switch_tables.get(t));
            let distance = |x: f32| {
                table
                    .and_then(|t| t.switch_distance(x))
                    .map_or(0.0, |d| d as f32)
            };
            let count = body.counts[index].clamp(0, 16);
            lod.counts[index] = count;
            lod.tables[index] = part.switch;
            for level in 0..count as usize {
                let fraction = (f64::from(body.fractions[index][level]) * 100.0) as f32;
                lod.switch[index][level] = distance(fraction);
            }
            if count > 0 {
                lod.switch[index][count as usize - 1] = distance(0.0);
            }
        }
        lod
    }
}

/// An accessory hung on the body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterAccessory {
    /// `+0x1d0`: its instance, -1 (`None`) for none.
    pub instance: Option<InstanceId>,
    /// `+0x1f0`: its hardpoints.
    pub hardpoints: HardpointSummary,
}

/// What a character is made from (`FCharacterDesc`).
pub struct CharacterDesc<'a> {
    /// The server's record.
    pub props: &'a CharacterProperties,
    /// The placement it stands on and its index, if any.
    pub placement: Option<(usize, &'a RoomPlacement)>,
    /// `+0x6c`: handed to the own script's sequence.
    pub script_spatial: bool,
    /// The frame it starts at.
    pub frame: Frame,
}

/// A room's character (`FCharacterObject`).
#[derive(Clone, Debug, PartialEq)]
pub struct CharacterObject {
    /// Its room (`Owner`).
    pub room: u32,
    /// `+0x154`: the server's record.
    pub props: CharacterProperties,
    /// `+0x1bc`: the placement it stands on, `None` for -1.
    pub placement: Option<usize>,
    /// Its placement's name, the own script's sequence's name.
    pub placement_name: Option<Vec<u8>>,
    /// Its placement's frame, which frames the own script.
    pub placement_frame: Option<Frame>,
    /// `+0x300`: 0, 1 bartender, 2 trader, 3 shipdealer, 4 equipment.
    pub role: i32,
    /// `+0x030`: the body and its levels.
    pub lod: CharacterLod,
    /// `+0x3ad`: the body is the pc characters' shared one.
    pub shared: bool,
    /// `+0x304`: the body's hardpoints.
    pub hardpoints: HardpointSummary,
    /// `+0x1d0`, `+0x1f0`, `+0x2f0`: the accessories, one per costume
    /// accessory.
    pub accessories: Vec<CharacterAccessory>,
    /// `RoomObject +0x20`: the accessories' material entries.
    pub material_entries: Vec<Option<MaterialEntry>>,
    /// The hotspot answers the mouse (`+0x2f4`'s enabled byte).
    pub hotspot_enabled: bool,
    /// `+0x360`: the own script's sequence.
    pub own_script: Option<SequenceId>,
    /// `+0x364`.
    pub own_script_name: Option<Vec<u8>>,
    /// `+0x368`: the own script was played.
    pub own_script_playing: bool,
    /// `+0x36c`: 0 own, 1 taken over by a script, 2 released.
    pub script_state: i32,
    /// `RoomObject +0x04`: no self-update.
    pub no_update: bool,
    /// The body's root bone instance (`GetEngineInstance`), -1 (`None`)
    /// for none.
    pub root: Option<InstanceId>,
    /// `RoomObject +0x1c` (`SetFloat1C`): the height the body was given.
    pub height: f32,
    /// `RoomObject`'s light group, layer and render mode.
    pub light_group: u8,
    pub layer: u8,
    pub render_mode: i32,
}

/// The shared parts a character is made with.
pub struct CharacterCx<'a, 'e> {
    /// The game data: the costumes, the RtcSlider.
    pub game: &'a GameData,
    /// The engine the body and accessories are made in.
    pub engine: Option<&'a mut (dyn InstanceEngine + 'e)>,
    /// The reports.
    pub reports: &'a mut Reports,
    /// `G_SharedCharacterLod`: the body every pc character shares.
    pub shared: &'a mut CharacterLod,
}

impl CharacterObject {
    /// `FCharacterObject::Load` up to the own script: the record, the role,
    /// the body (its own, or the shared one made the first time), the body
    /// at the frame (the position, the height, the orientation) when it
    /// has a root bone, its hardpoints, the accessories with a mesh made
    /// and joined to the body's hardpoint, and the hotspot.
    #[must_use]
    pub fn load(room: u32, desc: &CharacterDesc<'_>, cx: &mut CharacterCx<'_, '_>) -> Self {
        let props = desc.props.clone();
        let shared = props.char_type == 1;
        let placement_name = desc.placement.and_then(|(_, p)| p.name.clone());
        let role = character_role(placement_name.as_deref(), cx.reports);
        let costumes = &cx.game.costumes;
        let ids = props.costume.parts;
        let parts = [
            costumes.find_bodypart(0, ids[1]),
            costumes.find_bodypart(1, ids[0]),
            costumes.find_bodypart(2, ids[2]),
            costumes.find_bodypart(3, ids[3]),
        ];
        let lod = if shared {
            if cx.shared.body.is_none() {
                *cx.shared =
                    CharacterLod::build(&parts, cx.game, cx.engine.as_deref_mut(), cx.reports);
            }
            cx.shared.clone()
        } else {
            CharacterLod::build(&parts, cx.game, cx.engine.as_deref_mut(), cx.reports)
        };
        let mut object = CharacterObject {
            room,
            placement: desc.placement.map(|(i, _)| i),
            placement_frame: desc.placement.map(|(_, p)| p.frame),
            placement_name,
            role,
            lod,
            shared,
            hardpoints: HardpointSummary::default(),
            accessories: Vec::new(),
            material_entries: Vec::new(),
            hotspot_enabled: false,
            own_script: None,
            own_script_name: None,
            own_script_playing: false,
            script_state: 0,
            no_update: true,
            root: None,
            height: 0.0,
            light_group: 0,
            layer: 0,
            render_mode: 0,
            props,
        };
        let root = object.root(cx.engine.as_deref());
        object.root = root;
        if let (Some(engine), Some(body), Some(_)) =
            (cx.engine.as_deref_mut(), object.lod.body, root)
        {
            engine.set_character_pose(body, Some(&desc.frame.pos), None, None);
            engine.set_character_pose(body, None, None, Some(desc.frame.pos[1]));
            object.height = desc.frame.pos[1];
            engine.set_character_pose(body, None, Some(&desc.frame.orient), None);
        }
        if let Some(engine) = cx.engine.as_deref_mut() {
            object.hardpoints = engine.hardpoints(root);
        }
        object.load_accessories(cx);
        object.update_hotspot_enabled();
        object
    }

    /// The accessories: each one with a mesh loaded with its material
    /// libraries, its hardpoints analysed, and its accessory hardpoint
    /// joined to the body's character hardpoint when both exist.
    fn load_accessories(&mut self, cx: &mut CharacterCx<'_, '_>) {
        let ids = self.props.costume.accessories.clone();
        self.accessories = vec![CharacterAccessory::default(); ids.len()];
        for (index, id) in ids.iter().enumerate() {
            let Some(found) = cx.game.costumes.accessories.get(id) else {
                continue;
            };
            if found.mesh.is_empty() {
                continue;
            }
            let Some(engine) = cx.engine.as_deref_mut() else {
                continue;
            };
            let loaded = engine.load_instance(
                &found.mesh,
                None,
                &found.materials,
                Some(&mut self.material_entries),
                cx.reports,
            );
            let accessory = &mut self.accessories[index];
            accessory.instance = loaded.instance;
            accessory.hardpoints = engine.hardpoints(loaded.instance);
            if loaded.instance.is_none() {
                continue;
            }
            let body = self.hardpoints.find_name(&found.character_hardpoint);
            let own = accessory.hardpoints.find_name(&found.accessory_hardpoint);
            if let (Some(b), Some(a)) = (body, own) {
                let parent = self.hardpoints.entries[b].instance;
                let child = accessory.hardpoints.entries[a].instance;
                engine.connect_hardpoints(
                    parent,
                    &found.character_hardpoint,
                    child,
                    &found.accessory_hardpoint,
                );
            }
        }
    }

    /// `GetEngineInstance` (`IDeformable::GetFirstBone`): the body's root
    /// bone, -1 (`None`) without one.
    #[must_use]
    pub fn root(&self, engine: Option<&(dyn InstanceEngine + '_)>) -> Option<InstanceId> {
        engine
            .zip(self.lod.body)
            .and_then(|(e, b)| e.character_root(b))
    }

    /// `UpdateHotspotEnabled`: the hotspot answers only with a behaviour
    /// or a role.
    pub fn update_hotspot_enabled(&mut self) {
        self.hotspot_enabled = self.props.behavior_id != u32::MAX || self.role != 0;
    }

    /// `ResolveBgcsContextToken(template)`: one of the six `$BGCS_*`
    /// context tokens as the voice-message name `voices.ini` carries: the
    /// costume's gender prefix (`gcs_ml_`, `gcs_fm_`, or none, reported),
    /// then for the base name `W02aF_` and the base's nickname without a
    /// trailing `_base`, for the run-by the base's `BGCS_base_run_by`
    /// (reported when empty), for the faction lines `D06aG_` or `A03aG_`
    /// and the faction's nickname; any other token is reported.
    #[must_use]
    pub fn resolve_bgcs_token(
        &self,
        template: &[u8],
        base: u32,
        game: &GameData,
        reports: &mut Reports,
    ) -> Vec<u8> {
        let mut out = match costume_gender(game, &self.props.costume.parts, reports) {
            1 => b"gcs_ml_".to_vec(),
            2 => b"gcs_fm_".to_vec(),
            _ => {
                reports.push(
                    OBJECT_DEFORMABLE,
                    0x51f,
                    "*** ERROR: Invalid gender for character, cannot find GCS voice profile message name",
                );
                Vec::new()
            }
        };
        let is = |name: &[u8]| eq_ignore_case(template, name);
        let record = game.universe.bases.get(&base);
        let nickname = record.map_or(&[][..], |b| game.strings.get(b.nickname));
        if is(b"$BGCS_Base_Name") {
            out.extend_from_slice(b"W02aF_");
            out.extend_from_slice(nickname);
            let suffix = b"_base".len();
            if out.len() > suffix && eq_ignore_case(&out[out.len() - suffix..], b"_base") {
                out.truncate(out.len() - suffix);
            }
            return out;
        }
        if is(b"$BGCS_Base_Run_By") {
            let run_by = record.map_or(&[][..], |b| b.bgcs_base_run_by.as_slice());
            out.extend_from_slice(run_by);
            if run_by.is_empty() {
                reports.push(
                    OBJECT_DEFORMABLE,
                    0x54a,
                    format!(
                        "*** ERROR: No BGCS_base_run_by specified for base {}, cannot resolve voice profile message {}",
                        String::from_utf8_lossy(nickname),
                        String::from_utf8_lossy(template)
                    ),
                );
            }
            return out;
        }
        let prefix: &[u8] = if is(b"$BGCS_My_Faction_ML") || is(b"$BGCS_My_Faction_FM") {
            b"D06aG_"
        } else if is(b"$BGCS_Faction_Rebuff_ML") || is(b"$BGCS_Faction_Rebuff_FM") {
            b"A03aG_"
        } else {
            reports.push(
                OBJECT_DEFORMABLE,
                0x571,
                format!(
                    "*** ERROR: Unknown GCS generic voice profile message {}",
                    String::from_utf8_lossy(template)
                ),
            );
            return out;
        };
        out.extend_from_slice(prefix);
        out.extend_from_slice(
            game.reputation
                .get_nickname(self.props.faction_id)
                .unwrap_or_default(),
        );
        out
    }

    /// `TakeOverForScript(keep_own)`: a script takes the character over
    /// (no more self-update); without `keep_own` the own script is let go
    /// (its sequence, returned, is for the manager to destroy) and the
    /// state is 1.
    pub fn take_over_for_script(&mut self, keep_own: bool) -> Option<SequenceId> {
        let mut doomed = None;
        if !keep_own {
            if let Some(id) = self.own_script.take() {
                doomed = Some(id);
                self.own_script_playing = false;
                self.own_script_name = None;
            }
            self.script_state = 1;
        }
        self.no_update = true;
        doomed
    }

    /// `ResetScriptState(release)`: self-update again; with `release` the
    /// own script forgotten (its sequence left to run), otherwise the
    /// state is 2 (the next update restarts the own script).
    pub fn reset_script_state(&mut self, release: bool) {
        self.no_update = false;
        if !release {
            self.script_state = 2;
            return;
        }
        self.own_script = None;
        self.own_script_playing = false;
        self.own_script_name = None;
    }

    /// `~FCharacterObject`'s engine side: the accessories' instances
    /// destroyed, the material entries given back, and an own body
    /// destroyed (the shared one is left).
    pub fn destroy(&mut self, engine: &mut (dyn InstanceEngine + '_)) {
        for accessory in &mut self.accessories {
            if let Some(instance) = accessory.instance.take() {
                engine.destroy_instance(instance);
            }
        }
        for entry in self.material_entries.drain(..).flatten() {
            engine.release_material_entry(entry);
        }
        if !self.shared
            && let Some(body) = self.lod.body.take()
        {
            engine.destroy_character(body);
        }
    }
}

/// `FCharacterObject::Update`'s script part, for a character that updates
/// itself: with the OBJECTS and CHARACTERS options on, a character a script
/// let go (state 2) has its own script again (`RestartOwnScript`) and no
/// more self-update. The pose's walk of the mixer, the tooltip and the
/// cursor are D1712's.
pub fn update_character(
    character: &SharedCharacter,
    options_on: bool,
    sequences: &mut ScriptManager,
    cx: &mut ScriptCx<'_>,
) {
    if !options_on {
        return;
    }
    if character.borrow().script_state == 2 {
        character.borrow_mut().script_state = 0;
        restart_own_script(character, sequences, cx);
        character.borrow_mut().no_update = true;
    }
}

/// `RestartOwnScript`: a live own script restarts (`RestartCurrent`) when it
/// played before, else plays; without one the idle script, unless it
/// already is the own one, is made (not spatial) and, unless a script has
/// the character, played.
pub fn restart_own_script(
    character: &SharedCharacter,
    sequences: &mut ScriptManager,
    cx: &mut ScriptCx<'_>,
) {
    let (own, playing) = {
        let c = character.borrow();
        (c.own_script, c.own_script_playing)
    };
    if let Some(id) = own {
        if let Some(sequence) = sequences.sequence_mut(id) {
            if playing {
                sequence.restart_current();
            } else {
                sequence.play(cx);
                character.borrow_mut().own_script_playing = true;
            }
        }
        sequences.reap(cx.host);
        return;
    }
    let idle = character.borrow().props.script.clone();
    {
        let c = character.borrow();
        if let (Some(i), Some(n)) = (idle.as_deref(), c.own_script_name.as_deref())
            && eq_ignore_case(c_text(i), c_text(n))
        {
            return;
        }
    }
    character.borrow_mut().own_script_name = idle.clone();
    let made = create_own_script(character, idle.as_deref(), false, sequences, cx);
    character.borrow_mut().own_script = made;
    if character.borrow().script_state != 0 {
        return;
    }
    if let Some(id) = made
        && let Some(sequence) = sequences.sequence_mut(id)
    {
        sequence.play(cx);
        character.borrow_mut().own_script_playing = true;
    }
    sequences.reap(cx.host);
}

/// The rest of `Load`: no self-update; the idle script made the own one
/// unless it already is (`SetOwnScript` with the description's spatial
/// flag); then the own script run on by one full step and, when above 0,
/// by a random fraction (`rand() / 32768`).
pub fn start_own_script(
    character: &SharedCharacter,
    spatial: bool,
    sequences: &mut ScriptManager,
    cx: &mut ScriptCx<'_>,
) {
    character.borrow_mut().no_update = true;
    let idle = character.borrow().props.script.clone();
    set_own_script(character, idle.as_deref(), spatial, sequences, cx);
    let own = character.borrow().own_script;
    if let Some(id) = own
        && let Some(sequence) = sequences.sequence_mut(id)
    {
        sequence.advance_current(1.0, cx.host);
    }
    let drawn = cx.rand.as_deref_mut().map_or(0, CrtRand::rand);
    let random = (f64::from(drawn) * 3.051_757_812_5e-5) as f32;
    let own = character.borrow().own_script;
    if let Some(id) = own
        && random > 0.0
        && let Some(sequence) = sequences.sequence_mut(id)
    {
        sequence.advance_current(random, cx.host);
    }
    sequences.reap(cx.host);
}

/// `SetOwnScript(name, spatial)`: nothing when it already is the own
/// script; otherwise the old one destroyed and the new one made and, unless
/// a script has taken the character over, played.
pub fn set_own_script(
    character: &SharedCharacter,
    name: Option<&[u8]>,
    spatial: bool,
    sequences: &mut ScriptManager,
    cx: &mut ScriptCx<'_>,
) {
    let old = {
        let mut c = character.borrow_mut();
        if let (Some(n), Some(own)) = (name, c.own_script_name.as_deref())
            && eq_ignore_case(c_text(n), c_text(own))
        {
            return;
        }
        let old = c.own_script.take();
        if old.is_some() {
            c.own_script_playing = false;
            c.own_script_name = None;
        }
        c.own_script_name = name.map(<[u8]>::to_vec);
        old
    };
    if let Some(id) = old {
        sequences.destroy_sequence(id, cx.host);
    }
    let made = create_own_script(character, name, spatial, sequences, cx);
    character.borrow_mut().own_script = made;
    if character.borrow().script_state != 0 {
        return;
    }
    if let Some(id) = made
        && let Some(sequence) = sequences.sequence_mut(id)
    {
        sequence.play(cx);
        character.borrow_mut().own_script_playing = true;
    }
    sequences.reap(cx.host);
}

/// `CreateOwnScript(name, spatial)`: none for no name; otherwise a sequence
/// of the room playing the script, framed by the placement's frame taken
/// back through the script's own (`SceneProgramGetCsys`), binding this
/// character as its mirror's first, looping, without letterbox, camera
/// restore or held time, and named after the placement.
pub fn create_own_script(
    character: &SharedCharacter,
    name: Option<&[u8]>,
    spatial: bool,
    sequences: &mut ScriptManager,
    cx: &mut ScriptCx<'_>,
) -> Option<SequenceId> {
    let name = name.filter(|n| !c_text(n).is_empty())?;
    let (room, placement_frame, placement_name) = {
        let c = character.borrow();
        (c.room, c.placement_frame, c.placement_name.clone())
    };
    let id = sequences.create_sequence(Some(room), false);
    let engine = SceneProgram::load(cx.source, name, cx.module, cx.reports);
    let script_frame = engine.as_ref().map_or(Frame::IDENTITY, |e| e.csys(None));
    let frame = placement_frame.map_or(Frame::IDENTITY, |p| p.from_frame(&script_frame.inverse()));
    let sequence = sequences.sequence_mut(id)?;
    sequence.add_script(name, 0, frame, engine, cx);
    sequence
        .characters
        .borrow_mut()
        .mirror
        .push((Some(character.clone()), Vec::new()));
    sequence.bind_mode = 1;
    sequence.field_05 = true;
    sequence.looping = true;
    sequence.letterbox = false;
    sequence.apply_spatial = spatial;
    sequence.restore_camera = false;
    sequence.hold_time = false;
    sequence.priority = 0;
    if let Some(n) = placement_name.as_deref() {
        sequence.set_name(Some(n));
    }
    Some(id)
}

/// The source file the character's reports name (`kObjectDeformableCpp`).
const OBJECT_DEFORMABLE: &str = "Client\\gf\\ObjectDeformable.cpp";

/// `CostumeDescriptions::get_costume_gender(costume)`: the first non-zero
/// sex of the parts (body, head, left hand, right hand), a part of
/// another sex reported.
fn costume_gender(game: &GameData, parts: &[u32; 4], reports: &mut Reports) -> i32 {
    let ids = [parts[1], parts[0], parts[2], parts[3]];
    let mut gender = 0;
    for (slot, &id) in ids.iter().enumerate() {
        if id == 0 {
            continue;
        }
        let Some(part) = game.costumes.find_bodypart(slot, id) else {
            continue;
        };
        if part.sex == 0 {
            continue;
        }
        if gender == 0 {
            gender = part.sex;
            continue;
        }
        if gender != part.sex {
            reports.push(
                "Common\\CharDescrip.cpp",
                0x2a1,
                format!(
                    "*** ERROR: Costume body/head/lhand/rhand values {}/{}/{}/{} have inconsistent gender",
                    ids[0], ids[1], ids[2], ids[3]
                ),
            );
        }
    }
    gender
}

/// The bytes before a terminator.
fn c_text(text: &[u8]) -> &[u8] {
    neuron_core::hash::c_str(text)
}

/// `ReleaseSharedCharacterLod`: the shared body destroyed and its tables
/// cleared.
pub fn release_shared_lod(
    shared: &mut CharacterLod,
    engine: Option<&mut (dyn InstanceEngine + '_)>,
) {
    if let (Some(body), Some(engine)) = (shared.body, engine) {
        engine.destroy_character(body);
    }
    *shared = CharacterLod::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_takes_its_role_from_its_placement_and_gates_its_hotspot() {
        let game = GameData::default();
        let mut reports = Reports::default();
        let mut shared = CharacterLod::default();
        let placement = RoomPlacement {
            name: Some(b"zs/npc/trader/ground/stand".to_vec()),
            frame: Frame::IDENTITY,
            char_type: 0,
            posture: 0,
            character: None,
            start_script: None,
        };
        let mut props = CharacterProperties {
            key: 7,
            char_type: 1,
            ..CharacterProperties::default()
        };
        props.costume.parts = [1, 0, 0, 0];
        props.costume.accessories = vec![3];
        let desc = CharacterDesc {
            props: &props,
            placement: Some((2, &placement)),
            script_spatial: false,
            frame: Frame::IDENTITY,
        };
        let mut cx = CharacterCx {
            game: &game,
            engine: None,
            reports: &mut reports,
            shared: &mut shared,
        };
        let trader = CharacterObject::load(70, &desc, &mut cx);
        assert_eq!(trader.role, 2);
        assert!(trader.shared);
        assert!(trader.hotspot_enabled);
        assert_eq!(trader.placement, Some(2));
        assert_eq!(trader.accessories.len(), 1);
        assert_eq!(trader.lod.body, None);

        // No role and no behaviour: the hotspot does not answer.
        let bare = CharacterDesc {
            props: &props,
            placement: None,
            script_spatial: true,
            frame: Frame::IDENTITY,
        };
        let mut idle = CharacterObject::load(70, &bare, &mut cx);
        assert_eq!(idle.role, 0);
        assert!(!idle.hotspot_enabled);
        idle.props.behavior_id = 4;
        idle.update_hotspot_enabled();
        assert!(idle.hotspot_enabled);
    }

    #[test]
    fn a_script_takes_a_character_over_and_lets_it_go() {
        let game = GameData::default();
        let mut reports = Reports::default();
        let mut shared = CharacterLod::default();
        let props = CharacterProperties::default();
        let desc = CharacterDesc {
            props: &props,
            placement: None,
            script_spatial: true,
            frame: Frame::IDENTITY,
        };
        let mut cx = CharacterCx {
            game: &game,
            engine: None,
            reports: &mut reports,
            shared: &mut shared,
        };
        let mut c = CharacterObject::load(1, &desc, &mut cx);
        let mut manager = ScriptManager::default();
        let own = manager.create_sequence(Some(1), false);
        c.own_script = Some(own);
        c.own_script_name = Some(b"idle.thn".to_vec());
        // Keeping the own script: only the self-update stops.
        c.no_update = false;
        assert_eq!(c.take_over_for_script(true), None);
        assert!(c.no_update);
        assert_eq!(c.script_state, 0);
        // Otherwise the own script is handed back to be destroyed.
        assert_eq!(c.take_over_for_script(false), Some(own));
        assert_eq!((c.own_script, c.script_state), (None, 1));
        // Released without the flag, the next update restarts it.
        c.reset_script_state(false);
        assert_eq!((c.no_update, c.script_state), (false, 2));
    }
}
