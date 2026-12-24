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
//! - Its click ([`slot12`]), which the NavBar makes: the bar may take it,
//!   else its behaviour script or its role's dealer.
//!
//! The drawing (the levels picked, the shadow, the lighting), the name
//! tooltip, the mouse's own hover, cursors and clicks, the script binding
//! (`Mirror`) and the per-frame update are the next increments (D1712).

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
        Self::build_from(parts, game, engine, low_lod)
    }

    /// [`Self::build`] with the files' finest level (`low_lod` false) or
    /// from the second on: a room's character asks the slider, a portrait
    /// (`FEngineCharacterBodyDesc::SetPart`) always takes the finest.
    #[must_use]
    pub fn build_from(
        parts: &[Option<&Bodypart>; 4],
        game: &GameData,
        engine: Option<&mut (dyn InstanceEngine + '_)>,
        low_lod: bool,
    ) -> CharacterLod {
        let meshes = parts.map(|p| p.filter(|p| !p.mesh.is_empty()).map(|p| p.mesh.clone()));
        let mut lod = CharacterLod::default();
        let Some(engine) = engine else {
            return lod;
        };
        // A material-library reference per bodypart mesh while the body
        // loads (its face groups find their materials by CRC), released
        // after it.
        let entries: Vec<_> = meshes
            .iter()
            .flatten()
            .filter_map(|mesh| engine.resolve_material_entry(mesh))
            .collect();
        let made = engine.create_character(&meshes, low_lod);
        for entry in entries {
            engine.release_material_entry(entry);
        }
        let Some(body) = made else {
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
    /// Its place in `G_RoomObjects`
    /// ([`super::room_runtime::next_room_object`]).
    pub order: u64,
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
    /// The oracle's `charload` of a shared body: its list count and root
    /// bone's world position before `Load` posed it.
    pub load_note: Option<(usize, [f32; 3])>,
    /// `+0x304`: the body's hardpoints.
    pub hardpoints: HardpointSummary,
    /// `+0x1d0`, `+0x1f0`, `+0x2f0`: the accessories, one per costume
    /// accessory.
    pub accessories: Vec<CharacterAccessory>,
    /// `RoomObject +0x20`: the accessories' material entries.
    pub material_entries: Vec<Option<MaterialEntry>>,
    /// The hotspot answers the mouse (`+0x2f4`'s enabled byte).
    pub hotspot_enabled: bool,
    /// The hotspot's screen rectangle (`FHotspot::ScreenRect`), as the
    /// last draw left it ([`super::hotspot::character_screen_rect`]).
    pub hotspot_rect: neuron_core::util::rect::Rect,
    /// `FCharacterHotspot::bOffscreen`.
    pub hotspot_offscreen: bool,
    /// The root bone's world position the rectangle was made from.
    pub hotspot_root: Option<[f32; 3]>,
    /// `bHovered`: the cursor is over the character (`Slot10`).
    pub hovered: bool,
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
    /// `RoomObject +0x10..+0x12` (`bVisible`, `bLit`, `bFog`): what a
    /// script's DEFORMABLE sets (`SetFlags`, its entity's flag bits 1 and 2
    /// and no `nofog`) and `ApplyObjectLighting` reads. All on at the start.
    pub visible: bool,
    pub lit: bool,
    pub fog: bool,
    /// `RoomObject +0x0c` (`AmbientSource`): the script scene a DEFORMABLE
    /// gave it (`SetScene`), whose ambient overrides the room's.
    pub ambient_source: Option<AmbientSource>,
    /// `+0x324`: `FindPart`'s cache of the parts found by name.
    pub part_cache: [PartCacheEntry; PART_CACHE_ENTRIES],
}

/// `kPartCacheEntries`: the entries of a character's part cache.
pub const PART_CACHE_ENTRIES: usize = 5;

/// An entry of a character's part cache (`FPartCacheEntry`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartCacheEntry {
    /// `+0x00`: the name it was found by.
    pub name: Option<Vec<u8>>,
    /// `+0x04`: the part, -1 (`None`) not resolved.
    pub part: Option<InstanceId>,
    /// The entry is used.
    pub used: bool,
}

/// A room object's ambient source (`FRoomObject::AmbientSource`): the
/// script scene whose ambient words (`+0x6c`) `GetAmbientOverride` hands
/// `ApplyObjectLighting`, which reads them as ints. The scene's spawn
/// stores the script's ints there, and the script's teardown takes the
/// source away (`SetScene(0)`). A script deleted without a teardown
/// (`FGfScriptEntry::Create` over an old one) leaves the words its scene
/// last had, where the reference reads the freed scene.
#[derive(Clone, Debug)]
pub struct AmbientSource {
    scene: std::rc::Weak<std::cell::RefCell<super::scene_components::Component>>,
    last: std::cell::Cell<[i32; 3]>,
}

impl PartialEq for AmbientSource {
    fn eq(&self, other: &Self) -> bool {
        self.scene.ptr_eq(&other.scene)
    }
}

impl AmbientSource {
    /// The scene component `scene`.
    #[must_use]
    pub fn new(scene: &super::scene_components::SharedComponent) -> Self {
        let source = Self {
            scene: std::rc::Rc::downgrade(scene),
            last: std::cell::Cell::new([0; 3]),
        };
        source.words();
        source
    }

    /// The scene's three ambient words, as ints.
    pub fn words(&self) -> [i32; 3] {
        if let Some(scene) = self.scene.upgrade()
            && let super::scene_components::ComponentKind::Scene { ambient } = &scene.borrow().kind
        {
            self.last.set(ambient.map(|a| a.to_bits().cast_signed()));
        }
        self.last.get()
    }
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
    /// `FindPart(name)`: a used cache entry with the name (ignoring ASCII
    /// case) and a part gives its part; else the first of the body's root
    /// bone and its descendants with the part name
    /// (`CompoundInstanceFindFirstName`), which a hit caches in the first
    /// unused entry (entry 0 when all are used); `None` (-1) for none.
    pub fn find_part(
        &mut self,
        scene: &neuron_core::scene::Engine,
        name: &[u8],
    ) -> Option<InstanceId> {
        let mut unused = None;
        for (index, entry) in self.part_cache.iter().enumerate() {
            if entry.used
                && entry.part.is_some()
                && entry
                    .name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            {
                return entry.part;
            }
            if unused.is_none() && !entry.used {
                unused = Some(index);
            }
        }
        let part = scene.find_first_name(self.root, name)?;
        self.part_cache[unused.unwrap_or(0)] = PartCacheEntry {
            name: Some(name.to_vec()),
            part: Some(part),
            used: true,
        };
        Some(part)
    }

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
            order: super::room_runtime::next_room_object(),
            room,
            placement: desc.placement.map(|(i, _)| i),
            placement_frame: desc.placement.map(|(_, p)| p.frame),
            placement_name,
            role,
            lod,
            shared,
            load_note: None,
            hardpoints: HardpointSummary::default(),
            accessories: Vec::new(),
            material_entries: Vec::new(),
            hotspot_enabled: false,
            hotspot_rect: neuron_core::util::rect::Rect::default(),
            hotspot_offscreen: false,
            hotspot_root: None,
            hovered: false,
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
            visible: true,
            lit: true,
            fog: true,
            ambient_source: None,
            part_cache: Default::default(),
            props,
        };
        let root = object.root(cx.engine.as_deref());
        object.root = root;
        if let (Some(engine), Some(body), Some(_)) =
            (cx.engine.as_deref_mut(), object.lod.body, root)
        {
            if object.shared {
                let count = engine.character_list_count(body).unwrap_or(0);
                let p = engine.instance_transform(root).translation;
                object.load_note = Some((count, [p.x, p.y, p.z]));
            }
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
/// more self-update. The body's walk follows (the room's update queues it
/// with the frame's time, the scripts' `AdvanceTime` with theirs); the
/// tooltip and the cursor are [`update_hover`]'s (D1712).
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

/// `FCharacterObject::Update`'s tail (`gf_character_object.cpp:745-788`):
/// over a 3D window (`Win3DGetHover`) the arrow cursor and the character no
/// longer hovered; a hovered character with a name (`DisplayName`: the
/// record's string id, else its wide name) feeds the tooltip its name,
/// keyed on the character, anchored on the view ray through its
/// hotspot's top-left corner 30 pixels up (`Win3DScreenToNearPlane`, the
/// interface camera's orientation, `1 / sqrt(z z + x x + y y)`).
pub fn update_hover(character: &SharedCharacter, ui: &mut neuron_client::ui::tree::Ui) {
    if ui.hover().is_some() {
        ui.set_mouse_cursor(b"arrow", false);
        character.borrow_mut().hovered = false;
    }
    let c = character.borrow();
    if !c.hovered {
        return;
    }
    let name: Vec<u16> = if c.props.name_ids != 0 {
        let mut name = ui.ids_string(c.props.name_ids);
        if let Some(end) = name.iter().position(|&u| u == 0) {
            name.truncate(end);
        }
        name
    } else {
        match c.props.name_wide.as_deref() {
            Some(w) => w.iter().copied().take_while(|&u| u != 0).collect(),
            None => return,
        }
    };
    let cam = &ui.camera;
    let local = cam.screen_to_near_plane(
        c.hotspot_rect.left as f32,
        (c.hotspot_rect.top - 0x1e) as f32,
    );
    let world = neuron_core::math::transform_matrix(&cam.world, local);
    let (x, y, z) = (f64::from(world.x), f64::from(world.y), f64::from(world.z));
    let inv = 1.0 / (z * z + x * x + y * y).sqrt();
    let hover = neuron_client::ui::services::ToolTipHover {
        key: neuron_client::ui::services::HoverKey::Ids(c.props.key.cast_signed()),
        caption: Some(name),
        world_pos: neuron_core::math::Vector::new(
            (x * inv) as f32,
            (y * inv) as f32,
            (z * inv) as f32,
        ),
        live: true,
        ..Default::default()
    };
    drop(c);
    ui.feed_tooltip_hover(&hover);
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
/// by a random fraction (`rand() / 32768`); last the render mode, light
/// group and layer the script's spawn gave the character taken back.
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
    {
        let mut c = character.borrow_mut();
        c.render_mode = 0;
        c.light_group = 0;
        c.layer = 0;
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
pub(crate) fn costume_gender(game: &GameData, parts: &[u32; 4], reports: &mut Reports) -> i32 {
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

/// `FCharacterObject::PickLods`: per body part with levels, the first level
/// whose switch distance is not below the distance the part's table adjusts
/// (`adjust_distance(distance, half_fov)`), none (-1) past the last; with
/// `low_character_lod` and the adjusted distance beyond the table's 100%
/// switch distance, one level coarser, or past the last: the body keeps
/// its last level, the other parts none. The picks are packed, the rest -1.
#[must_use]
pub fn pick_lods(
    lod: &CharacterLod,
    tables: &[game_sim::data::costume::DetailSwitchTable],
    distance: f32,
    half_fov: f32,
    low_lod: bool,
) -> [i32; 4] {
    let mut picks = [-1; 4];
    let mut written = 0;
    for part in 0..4 {
        let count = lod.counts[part];
        if count <= 0 {
            continue;
        }
        let table = lod.tables[part].and_then(|t| tables.get(t));
        let adjusted = table.map_or(distance, |t| t.adjust_distance(distance, half_fov));
        let mut pick = -1;
        // Not less (`TEST AH,1`): a NaN is a hit.
        let index = (0..count).find(|&i| {
            lod.switch[part][i as usize].partial_cmp(&adjusted) != Some(std::cmp::Ordering::Less)
        });
        if let Some(index) = index {
            pick = index;
            if low_lod {
                let full = table
                    .and_then(|t| t.switch_distance(100.0))
                    .map_or(0.0, |d| d as f32);
                if full < adjusted {
                    pick = if index + 1 < count {
                        index + 1
                    } else if part == 0 {
                        lod.counts[0] - 1
                    } else {
                        -1
                    };
                }
            }
        }
        picks[written] = pick;
        written += 1;
    }
    picks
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

/// What a character's click (`FCharacterObject::Slot11` and `Slot12`)
/// calls outside the character. The NavBar's clicks are the port's only
/// callers: the mouse's own hover and click of a character's hotspot
/// (`FHotspot::SendEvent`) are not ported (D1712).
pub trait CharacterClickHost {
    /// `BaseWalkBeforeInteraction` (walk mode): the walking player let go
    /// before the click.
    fn before_interaction(&mut self) {}
    /// `Win3DAnyCaptured`.
    fn any_captured(&self) -> bool;
    /// `MouseSetCursor(name, false)`.
    fn set_mouse_cursor(&mut self, name: &[u8]);
    /// `NnToolTipHideGlobal`.
    fn tool_tip_hide_global(&mut self);
    /// The faction marked met in the player's visit flags unless bit 0 is
    /// set (`GetPlayerVisitFlagsbaseline`, then
    /// `SetPlayerVisitFlagsbaseline(faction, flags | 0x41, true)`; D1721).
    fn mark_faction_met(&mut self, faction: u32);
    /// `NavBarCharacterClicked(character, role)`: whether the bar took the
    /// click (false without a bar).
    fn nav_bar_character_clicked(&mut self, character: &SharedCharacter, role: i32) -> bool;
    /// `NavBarOpenButton(type)`.
    fn nav_bar_open_button(&mut self, kind: u32);
    /// `StartCharacterBehaviorScript(character, Owner, Placement,
    /// behavior, &OnBehaviorScriptStopped, character)`: the behaviour's
    /// sequence on the character's room, whose stop opens the role's
    /// dealer ([`super::room_camera::CameraDone::CharacterBehaviorStopped`]).
    fn start_behavior_script(&mut self, character: &SharedCharacter, behavior: u32);
    /// `IServer::GFObjSelect(key, GetPlayerConnectionId())`.
    fn select_object(&mut self, key: u32);
    /// `FindBehaviorNode(GetClientLocationRoomScriptBehaviors(room),
    /// behavior)`: the room's behaviour's `+0x0a` flag and its kind
    /// (`+0x220`), `None` when the room has no such behaviour.
    fn behavior_kind(&mut self, behavior: u32) -> Option<(bool, u32)> {
        let _ = behavior;
        None
    }
}

/// `FCharacterObject::Slot10` (`gf_character_object.cpp`), the mouse's
/// enter: unless a window holds the mouse, the character is hovered and
/// the cursor is its role's (`talk_blowoff`, or the commodity, ship or
/// equipment dealer's), or with a behaviour the room knows its kind's:
/// `talk_story` for a hidden one (`+0x0a` clear), else blowoff, bribe,
/// rumor, mission, info or story, another kind keeping the role's.
pub fn slot10(character: &SharedCharacter, host: &mut dyn CharacterClickHost) {
    if host.any_captured() {
        return;
    }
    let (role, behavior) = {
        let mut c = character.borrow_mut();
        c.hovered = true;
        (c.role, c.props.behavior_id)
    };
    let mut cursor: &[u8] = match role {
        2 => b"talk_commodity_dealer",
        3 => b"talk_ship_dealer",
        4 => b"talk_equip_dealer",
        _ => b"talk_blowoff",
    };
    if behavior != u32::MAX
        && let Some((shown, kind)) = host.behavior_kind(behavior)
    {
        cursor = if shown {
            match kind {
                0 => b"talk_blowoff",
                1 => b"talk_bribe",
                2 => b"talk_rumor",
                3 => b"talk_mission",
                4 => b"talk_info",
                5 => b"talk_story",
                _ => cursor,
            }
        } else {
            b"talk_story"
        };
    }
    host.set_mouse_cursor(cursor);
}

/// `FCharacterObject::Slot11` (`gf_character_object.cpp:1095-1104`), the
/// mouse's leave: unless a window holds the mouse, the arrow cursor, the
/// character no longer hovered and the tooltip hidden.
pub fn slot11(character: &SharedCharacter, host: &mut dyn CharacterClickHost) {
    if host.any_captured() {
        return;
    }
    host.set_mouse_cursor(b"arrow");
    character.borrow_mut().hovered = false;
    host.tool_tip_hide_global();
}

/// `FCharacterObject::Slot12` (`gf_character_object.cpp:1106-1147`), the
/// character's click: a walking player let go first
/// (`BaseWalkBeforeInteraction`); nothing while a window holds the mouse; the leave
/// (`Slot11`); the faction marked met; then the NavBar may take the click
/// (`NavBarCharacterClicked`); a character a script holds does nothing;
/// one with a behaviour plays its behaviour script (the role's dealer
/// opened at its stop) and selects itself on the server; else the role's
/// dealer opens (`OpenRoleDealer`).
pub fn slot12(character: &SharedCharacter, host: &mut dyn CharacterClickHost) {
    host.before_interaction();
    if host.any_captured() {
        return;
    }
    // The oracle's `navclick` record of the character's click (seq 51).
    crate::oracle::trace::note(crate::oracle::trace::Trace::NavClick {
        call: "slot12",
        kind: i64::from(character.borrow().role),
    });
    slot11(character, host);
    let faction = character.borrow().props.faction_id;
    if faction != u32::MAX {
        host.mark_faction_met(faction);
    }
    let role = character.borrow().role;
    if host.nav_bar_character_clicked(character, role) {
        return;
    }
    let (script_state, behavior, key) = {
        let c = character.borrow();
        (c.script_state, c.props.behavior_id, c.props.key)
    };
    if script_state != 0 {
        return;
    }
    if behavior != u32::MAX {
        host.start_behavior_script(character, behavior);
        host.select_object(key);
        return;
    }
    open_role_dealer(role, host);
}

/// `OpenRoleDealer(role)` (`gf_character_object.cpp:191-201`), also the
/// behaviour script's stop (`OnBehaviorScriptStopped`, `:205-208`): the
/// trader (2) the commodity dealer's tab (type 5), the ship dealer (3) its
/// tab (7), the equipment dealer (4) its tab (8), through
/// `NavBarOpenButton`; the bartender (1) and no role nothing.
pub fn open_role_dealer(role: i32, host: &mut dyn CharacterClickHost) {
    match role {
        2 => host.nav_bar_open_button(5),
        3 => host.nav_bar_open_button(7),
        4 => host.nav_bar_open_button(8),
        _ => {}
    }
}

/// A character of `room` with the key, role, behaviour and faction, as
/// the bar's and the click's tests click it.
#[cfg(test)]
pub(crate) fn test_character(
    room: u32,
    key: u32,
    role: i32,
    behavior: u32,
    faction: u32,
) -> SharedCharacter {
    let game = GameData::default();
    let mut reports = Reports::default();
    let mut shared = CharacterLod::default();
    let props = CharacterProperties {
        key,
        behavior_id: behavior,
        faction_id: faction,
        ..CharacterProperties::default()
    };
    let desc = CharacterDesc {
        props: &props,
        placement: None,
        script_spatial: false,
        frame: Frame::IDENTITY,
    };
    let mut cx = CharacterCx {
        game: &game,
        engine: None,
        reports: &mut reports,
        shared: &mut shared,
    };
    let mut c = CharacterObject::load(room, &desc, &mut cx);
    c.role = role;
    c.update_hotspot_enabled();
    Rc::new(RefCell::new(c))
}

#[cfg(test)]
mod tests {

    /// `FindPart`: the body's part by name, ignoring case, cached in the
    /// first unused entry, and a cached entry answers without the walk.
    #[test]
    fn find_part_finds_and_caches_the_bodys_parts() {
        use neuron_core::scene::Engine;
        use neuron_core::vfs::UtfFileSystem;
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../neuron-core/tests/fixtures/oracle/scene/nested.cmp"
        );
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mut fs =
            UtfFileSystem::from_bytes(bytes, b"nested.cmp").unwrap_or_else(|e| panic!("{e:?}"));
        let mut scene = Engine::new();
        let top = scene
            .create_archetype_handle(b"nested.cmp", Some(&mut fs))
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|| panic!("no archetype"));
        let root = scene.create_instance(top);
        let child = scene.related_instance(root, 0, None);
        let name = scene
            .instance_name(child)
            .0
            .unwrap_or_else(|| panic!("the child is no part"))
            .to_vec();

        let character = test_character(1, 77, 0, 0, u32::MAX);
        let mut c = character.borrow_mut();
        assert_eq!(c.find_part(&scene, &name), None, "no body");
        assert!(c.part_cache.iter().all(|e| !e.used), "a miss is not cached");
        c.root = root;
        assert_eq!(c.find_part(&scene, &name.to_ascii_uppercase()), child);
        assert_eq!(c.part_cache[0].part, child);
        assert!(c.part_cache[0].used);
        assert_eq!(c.find_part(&scene, b"Body_Head"), None);
        assert!(!c.part_cache[1].used);
        // A cached entry answers by name without the walk.
        c.root = None;
        assert_eq!(c.find_part(&scene, &name), child);
        // All used: a new hit replaces entry 0.
        for entry in &mut c.part_cache[1..] {
            entry.used = true;
        }
        c.root = root;
        let root_name = scene.instance_name(root).0.unwrap_or_default().to_vec();
        assert_eq!(c.find_part(&scene, &root_name), root);
        assert_eq!(c.part_cache[0].part, root);
        assert_eq!(c.part_cache[0].name.as_deref(), Some(root_name.as_slice()));
    }

    /// `Update`'s tail: a character feeds the tooltip only while hovered,
    /// then its name keyed on itself.
    #[test]
    fn a_hovered_character_shows_its_name() {
        use neuron_client::ui::services::{HoverKey, ToolTipHover};
        use neuron_client::ui::tree::{NodeId, Ui, Widget};
        use neuron_client::ui::widescreen::Surface;
        #[derive(Default)]
        struct Tip(Vec<ToolTipHover>);
        impl Widget for Tip {
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
                self
            }
            fn tooltip_hover(&mut self, _: &mut Ui, _: NodeId, hover: &ToolTipHover) {
                self.0.push(hover.clone());
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        let tip = ui.alloc(Some(Box::new(Tip::default())));
        ui.tooltip = Some(tip);
        let character = test_character(1, 77, 0, 0, u32::MAX);
        character.borrow_mut().props.name_wide = Some("Juni\0".encode_utf16().collect());
        update_hover(&character, &mut ui);
        assert!(ui.widget::<Tip>(tip).unwrap().0.is_empty(), "not hovered");
        character.borrow_mut().hovered = true;
        update_hover(&character, &mut ui);
        let fed = &ui.widget::<Tip>(tip).unwrap().0;
        assert_eq!(fed.len(), 1);
        assert_eq!(fed[0].key, HoverKey::Ids(77));
        assert_eq!(
            fed[0].caption.as_deref(),
            Some(&"Juni".encode_utf16().collect::<Vec<_>>()[..])
        );
        assert!(fed[0].live);
    }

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

    /// The click's calls, recorded.
    #[derive(Default)]
    struct Click {
        captured: bool,
        bar_takes: bool,
        /// The walking player's releases (`BaseWalkBeforeInteraction`).
        let_go: u32,
        log: Vec<String>,
    }

    impl CharacterClickHost for Click {
        fn before_interaction(&mut self) {
            assert!(self.log.is_empty(), "before the click does anything");
            self.let_go += 1;
        }
        fn any_captured(&self) -> bool {
            self.captured
        }
        fn set_mouse_cursor(&mut self, name: &[u8]) {
            self.log
                .push(format!("cursor {}", String::from_utf8_lossy(name)));
        }
        fn tool_tip_hide_global(&mut self) {
            self.log.push("tooltip".into());
        }
        fn mark_faction_met(&mut self, faction: u32) {
            self.log.push(format!("met {faction}"));
        }
        fn nav_bar_character_clicked(&mut self, _c: &SharedCharacter, role: i32) -> bool {
            self.log.push(format!("bar {role}"));
            self.bar_takes
        }
        fn nav_bar_open_button(&mut self, kind: u32) {
            self.log.push(format!("open {kind}"));
        }
        fn start_behavior_script(&mut self, _c: &SharedCharacter, behavior: u32) {
            self.log.push(format!("behaviour {behavior}"));
        }
        fn select_object(&mut self, key: u32) {
            self.log.push(format!("select {key}"));
        }
    }

    /// `Slot12`: the leave, the faction, the bar's chance; then the
    /// behaviour script and the server's selection, or the role's dealer;
    /// nothing while a window holds the mouse, after the bar took it, or
    /// for a character a script holds.
    #[test]
    fn a_click_plays_the_behaviour_or_opens_the_roles_dealer() {
        let trader = test_character(70, 9, 2, 77, 5);
        let mut host = Click::default();
        slot12(&trader, &mut host);
        assert_eq!(
            host.log,
            [
                "cursor arrow",
                "tooltip",
                "met 5",
                "bar 2",
                "behaviour 77",
                "select 9"
            ]
        );

        // No behaviour, no faction: the role's tab.
        let dealer = test_character(70, 10, 4, u32::MAX, u32::MAX);
        let mut host = Click::default();
        slot12(&dealer, &mut host);
        assert_eq!(host.log, ["cursor arrow", "tooltip", "bar 4", "open 8"]);

        let mut host = Click {
            captured: true,
            ..Click::default()
        };
        slot12(&trader, &mut host);
        assert!(host.log.is_empty(), "a window holds the mouse");
        assert_eq!(host.let_go, 1, "walk mode lets the player go all the same");

        let mut host = Click {
            bar_takes: true,
            ..Click::default()
        };
        slot12(&trader, &mut host);
        assert_eq!(host.log.last().map(String::as_str), Some("bar 2"));

        trader.borrow_mut().script_state = 1;
        let mut host = Click::default();
        slot12(&trader, &mut host);
        assert_eq!(host.log.last().map(String::as_str), Some("bar 2"));

        // `OpenRoleDealer`: 2, 3 and 4 their tabs, the bartender nothing.
        let mut host = Click::default();
        for role in [1, 2, 3, 4, 0] {
            open_role_dealer(role, &mut host);
        }
        assert_eq!(host.log, ["open 5", "open 7", "open 8"]);
    }
}
