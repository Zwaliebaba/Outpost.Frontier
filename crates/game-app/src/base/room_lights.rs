//! A room's lights as `RoomControlDraw` sets them (work package P5.9):
//! the frame's lights (`CollectRoomLights`, `room_control.cpp`) and each
//! room object's (`ApplyObjectLighting`): its fog enable, its ambient
//! (`GfSetSceneAmbient`) and, for a lit object, the best four frame lights
//! of its light group (`GfLightsApplyNearest`, `GfLightsSelectNearest`,
//! `GfLightScore` in `gf_script.cpp`) applied as `EngineLightApplyList`
//! applies them.
//!
//! The lights the frame sets are [`ModelLighting`]s, the form the engine's
//! room pass sets before each object's draw.
//!
//! The negated comparisons keep the reference's x87 branches, which a NaN
//! takes the other way.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use neuron_client::engine::light::{ModelLighting, ambient_bytes, ambient_fractions, pack_ambient};
use neuron_client::render::ff::lights::LightData;
use neuron_core::num::trunc_to_i32;

use super::room_runtime::{RoomRuntime, RuntimeProp};
use crate::gf_light::{D3dLight8, EngineLight, GfLightRegistry, GfLightWrapper};

/// `kGameOptLighting`, "LIGHTING".
pub const OPT_LIGHTING: u32 = 0x18;
/// `kGameOptBackgroundGroup`, "[BACKGROUND]".
pub const OPT_BACKGROUND: u32 = 0x19;
/// `kGameOptObjectsGroup`, "[OBJECTS]".
pub const OPT_OBJECTS: u32 = 0x1b;
/// `kGameOptShips`, "SHIPS".
pub const OPT_SHIPS: u32 = 0x1d;
/// The `SHADOWS` game option (`kGameOptShadows`, 0x2b, default on), which
/// `RoomControlDrawShadow` asks.
pub const OPT_SHADOWS: u32 = 0x2b;

/// The most lights a frame keeps (`FrameLights`' 0x80 slots).
const MAX_FRAME_LIGHTS: usize = 0x80;

/// The most lights `GfLightsApplyNearest` applies to an object.
const MAX_OBJECT_LIGHTS: usize = 4;

/// The pipeline keys of a room's lights start here; the reference keys a
/// pipeline light by its address (D205), the port by the room light's
/// index.
const ROOM_LIGHT_KEY_BASE: u64 = 0x524f_4f4d_0000_0000;

/// The pipeline keys of the script lights, by registry slot.
const SCRIPT_LIGHT_KEY_BASE: u64 = 0x4746_4c54_0000_0000;

/// The `D3DLIGHT8` words `GfLightScore` reads.
const D3D_TYPE: usize = 0;
const D3D_RANGE: usize = 19;
const D3D_PHI: usize = 25;

/// A store to a `float`.
#[allow(clippy::cast_possible_truncation)]
fn narrow(value: f64) -> f32 {
    value as f32
}

/// One of the frame's lights (`FrameLights`' wrapper pointer): the
/// wrapper as the frame collected it and its pipeline key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameLight {
    pub key: u64,
    pub wrapper: GfLightWrapper,
}

/// `CollectRoomLights(runtime, camera)` (`room_control.cpp:2473-2521`): with
/// `LIGHTING` on, the frame's ambient and lights: in single-light mode no
/// ambient and that room light alone; otherwise the room's ambient colour,
/// every room light that holds an engine light, then every enabled script
/// light of the registry (`GfLightRegistryGet`), up to 0x80 in all. With
/// `LIGHTING` off the frame keeps what it had.
pub fn collect_room_lights(runtime: &mut RoomRuntime, lighting: bool, registry: &GfLightRegistry) {
    if !lighting {
        return;
    }
    let room_light = |index: usize, wrapper: &GfLightWrapper| FrameLight {
        key: ROOM_LIGHT_KEY_BASE + index as u64,
        wrapper: *wrapper,
    };
    if let Some(index) = runtime.single_light {
        runtime.frame_ambient = [0.0; 3];
        runtime.frame_lights = runtime
            .lights
            .get(index)
            .map(|w| room_light(index, w))
            .into_iter()
            .collect();
        return;
    }
    runtime.frame_ambient = runtime.room_ambient;
    let mut frame = Vec::new();
    // Each room wrapper of the port holds its engine light.
    for (index, wrapper) in runtime.lights.iter().enumerate() {
        if frame.len() >= MAX_FRAME_LIGHTS {
            continue;
        }
        frame.push(room_light(index, wrapper));
    }
    for index in 0..registry.count() {
        let Some(wrapper) = registry.get(index) else {
            continue;
        };
        if frame.len() >= MAX_FRAME_LIGHTS {
            continue;
        }
        frame.push(FrameLight {
            key: SCRIPT_LIGHT_KEY_BASE + index as u64,
            wrapper: *wrapper.borrow(),
        });
    }
    runtime.frame_lights = frame;
}

/// `GfSetSceneAmbient(r, g, b)` (`gf_script.cpp:231-251`): the packed
/// `AMBIENT` it sets: white with `LIGHTING` off, else each channel times
/// 255 plus 0.5, floored, its low byte kept.
#[must_use]
pub fn scene_ambient(rgb: [f32; 3], lighting: bool) -> u32 {
    if !lighting {
        return ambient_bytes([0xff; 3]);
    }
    ambient_bytes(rgb.map(|c| {
        let [low, ..] = trunc_to_i32((f64::from(c) * 255.0 + 0.5).floor()).to_le_bytes();
        low
    }))
}

/// `EngineLightComputeDirection(light, out, null, null)`: the
/// orientation's third column negated.
fn light_direction(light: &EngineLight) -> [f32; 3] {
    [-light.orient[2], -light.orient[5], -light.orient[8]]
}

/// `GfLightScore(d3d, light_pos, dir, pos, radius, &score)`
/// (`gf_script.cpp:253-308`): `None` for a light that is not taken (no
/// range). A directional light scores 3; any other `2 - dist² / range²`,
/// where a cone light outside its half cone (`phi / 2`) takes the cosine
/// of its angle for the 2.
#[must_use]
pub fn light_score(
    d3d: &D3dLight8,
    light_pos: [f32; 3],
    dir: [f32; 3],
    pos: [f32; 3],
) -> Option<f32> {
    let kind = d3d[D3D_TYPE];
    if kind == 3 {
        return Some(3.0);
    }
    let range = f64::from(f32::from_bits(d3d[D3D_RANGE]));
    let range_sq = range * range;
    if range_sq == 0.0 {
        return None;
    }
    let dx = narrow(f64::from(pos[0]) - f64::from(light_pos[0]));
    let dy = narrow(f64::from(pos[1]) - f64::from(light_pos[1]));
    let dz_wide = f64::from(pos[2]) - f64::from(light_pos[2]);
    let dz = narrow(dz_wide);
    let dist_sq =
        (dz_wide * f64::from(dz) + f64::from(dx) * f64::from(dx)) + f64::from(dy) * f64::from(dy);
    let mut base = 2.0;
    if kind != 1 && !(dist_sq < 1e-5) {
        let dot = (f64::from(dir[2]) * f64::from(dz) + f64::from(dir[1]) * f64::from(dy))
            + f64::from(dx) * f64::from(dir[0]);
        let cos_angle = dot / dist_sq.sqrt();
        let stored = narrow(cos_angle);
        let cos_half_phi = (f64::from(f32::from_bits(d3d[D3D_PHI])) * 0.5).cos();
        if !(cos_angle > cos_half_phi) {
            base = f64::from(stored);
        }
    }
    Some(narrow(base - dist_sq / range_sq))
}

/// `GfLightsSelectNearest(list, count, pos, radius, group, max, ...)`
/// (`gf_script.cpp:310-368`): the listed lights of `group` that score
/// (`light_score`), highest score first (a light ties ahead of an equal
/// score already kept), cut to `max` at the end; the indices into `list`.
#[must_use]
pub fn select_nearest(list: &[FrameLight], pos: [f32; 3], group: u8, max: usize) -> Vec<usize> {
    let mut chosen: Vec<(usize, f32)> = Vec::new();
    for (index, entry) in list.iter().enumerate() {
        if entry.wrapper.group != group {
            continue;
        }
        let light = &entry.wrapper.light;
        let Some(score) = light_score(&light.d3d, light.position, light_direction(light), pos)
        else {
            continue;
        };
        let slot = chosen
            .iter()
            .position(|&(_, s)| !(score < s))
            .unwrap_or(chosen.len());
        chosen.insert(slot, (index, score));
    }
    chosen.truncate(max);
    chosen.into_iter().map(|(index, _)| index).collect()
}

/// `IsPropTypeShown(type)` (`object_prop.cpp:57-64`), which the prop's
/// `DrawOpaque` tests first: a background prop with `[BACKGROUND]` at 1 or
/// more, a ship with `[OBJECTS]` and `SHIPS`, any other with `[OBJECTS]`.
#[must_use]
pub fn prop_type_shown(category: i32, option: &mut dyn FnMut(u32) -> i32) -> bool {
    match category {
        0 => option(OPT_BACKGROUND) >= 1,
        1 => option(OPT_OBJECTS) != 0 && option(OPT_SHIPS) != 0,
        _ => option(OPT_OBJECTS) != 0,
    }
}

/// What `ApplyObjectLighting` leaves for one object's draw.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectLighting {
    /// `D3DRS_FOGENABLE`: the room's fog is active and the object is fogged.
    pub fog: bool,
    /// The `AMBIENT` state and the lights linked.
    pub lighting: ModelLighting,
}

/// `ApplyObjectLighting(room, object)` (`room_control.cpp:2652-2694`) for a
/// room prop at `pos` (its engine instance's position): the fog enable;
/// the ambient (`GfSetSceneAmbient`: black for a prop whose `IsVisible`
/// answers false, else its ambient source's words, the scene of the
/// script whose compound made it, or the frame's ambient); then a lit prop's lights (`GfLightsApplyNearest`: the best four
/// frame lights of its group, scored at `pos`, applied by
/// `EngineLightApplyList`), an unlit one's list cleared.
///
/// `EngineLightApplyList` with `LIGHTING` off clears the list and turns the
/// `LIGHTING` state off ([`ModelLighting::unlit`]), under the white ambient.
#[must_use]
pub fn object_lighting(
    runtime: &RoomRuntime,
    prop: &RuntimeProp,
    pos: [f32; 3],
    lighting: bool,
    fog_active: bool,
) -> ObjectLighting {
    apply_object_lighting(runtime, &prop_lit_object(prop), pos, lighting, fog_active)
}

/// What `ApplyObjectLighting` reads of a room prop: its flags and its
/// ambient source's words.
#[must_use]
pub fn prop_lit_object(prop: &RuntimeProp) -> LitObject {
    LitObject {
        visible: prop.visible,
        lit: prop.lit,
        fog: prop.fog,
        light_group: prop.light_group,
        ambient_override: prop
            .ambient_source
            .as_ref()
            .map(super::character_object::AmbientSource::words),
    }
}

/// What `ApplyObjectLighting` reads of a room object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LitObject {
    /// `IsVisible` (`bVisible`): false gives a black ambient.
    pub visible: bool,
    /// `bLit`: the best four frame lights of its group, else none.
    pub lit: bool,
    /// `bFog`.
    pub fog: bool,
    pub light_group: u8,
    /// `GetAmbientOverride`: its ambient source's three words, read as
    /// ints and scaled by 1/255; `None` for the room's frame ambient.
    pub ambient_override: Option<[i32; 3]>,
}

/// `ApplyObjectLighting(room, character)` (`RoomControlLightObject`, which
/// `FCharacterObject::DrawOpaque` calls before the body's draw) at `pos`,
/// its body's first bone (`GetEngineInstance`): the flags a script's
/// DEFORMABLE set and its scene's ambient.
#[must_use]
pub fn character_lighting(
    runtime: &RoomRuntime,
    character: &super::character_object::CharacterObject,
    pos: [f32; 3],
    lighting: bool,
    fog_active: bool,
) -> ObjectLighting {
    apply_object_lighting(
        runtime,
        &LitObject {
            visible: character.visible,
            lit: character.lit,
            fog: character.fog,
            light_group: character.light_group,
            ambient_override: character
                .ambient_source
                .as_ref()
                .map(super::character_object::AmbientSource::words),
        },
        pos,
        lighting,
        fog_active,
    )
}

/// `ApplyObjectLighting`'s `GfSetSceneAmbient` colour: black for an object
/// whose `IsVisible` answers false, else its ambient source's words read as
/// ints, each `(float)((double)word * (1.0 / 255.0))`, else the room's
/// frame ambient.
#[must_use]
pub fn object_ambient(object: &LitObject, frame_ambient: [f32; 3]) -> [f32; 3] {
    if !object.visible {
        [0.0; 3]
    } else if let Some(words) = object.ambient_override {
        words.map(|w| (f64::from(w) * (1.0 / 255.0)) as f32)
    } else {
        frame_ambient
    }
}

/// `ApplyObjectLighting(room, object)` (`room_control.cpp:2686-2724`).
#[must_use]
pub fn apply_object_lighting(
    runtime: &RoomRuntime,
    object: &LitObject,
    pos: [f32; 3],
    lighting: bool,
    fog_active: bool,
) -> ObjectLighting {
    let fog = fog_active && object.fog;
    let ambient = scene_ambient(object_ambient(object, runtime.frame_ambient), lighting);
    if !object.lit || !lighting {
        return ObjectLighting {
            fog,
            lighting: ModelLighting {
                ambient,
                lights: Vec::new(),
                fog: None,
                unlit: object.lit && !lighting,
            },
        };
    }
    let selected = select_nearest(
        &runtime.frame_lights,
        pos,
        object.light_group,
        MAX_OBJECT_LIGHTS,
    );
    // `EngineLightApplyList(lights, n, camera, null)`: the ambient read
    // back as fractions, each light applied (`EngineLightApplyNearby`: an
    // enabled light whose `D3DLIGHT8` was set, as every Gf light's was, is
    // lit as it is and linked), the ambient packed again.
    let fractions = ambient_fractions(ambient);
    let lights = selected
        .into_iter()
        .map(|index| &runtime.frame_lights[index])
        .filter(|entry| entry.wrapper.light.flags & 8 != 0)
        .map(|entry| (entry.key, LightData(entry.wrapper.light.d3d)))
        .collect();
    ObjectLighting {
        fog,
        lighting: ModelLighting {
            ambient: pack_ambient(fractions),
            lights,
            fog: None,
            unlit: false,
        },
    }
}

/// `RoomControlDrawObject`'s glare for an object at `pos`: the glare
/// light's world direction as it is, else the direction from the light's
/// position to the object (`RoomVec3Normalize`); and its colour.
#[must_use]
pub fn glare(light: &super::room_data::NamedLight, pos: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let direction = if light.world_dir {
        light.direction
    } else {
        let d = [
            (f64::from(pos[0]) - f64::from(light.position[0])) as f32,
            (f64::from(pos[1]) - f64::from(light.position[1])) as f32,
            (f64::from(pos[2]) - f64::from(light.position[2])) as f32,
        ];
        let (x, y, z) = (f64::from(d[0]), f64::from(d[1]), f64::from(d[2]));
        let inv = 1.0 / ((x * x + y * y) + z * z).sqrt();
        [(inv * x) as f32, (inv * y) as f32, (inv * z) as f32]
    };
    (direction, light.color)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d3d(kind: u32, range: f32, phi: f32) -> D3dLight8 {
        let mut d = [0; 26];
        d[D3D_TYPE] = kind;
        d[1..4].fill(0.5f32.to_bits());
        d[21] = 1.0f32.to_bits();
        d[D3D_RANGE] = range.to_bits();
        d[24] = (phi / 2.0).to_bits();
        d[D3D_PHI] = phi.to_bits();
        d
    }

    const IDENTITY: [f32; 12] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

    fn at(pos: [f32; 3], source: &D3dLight8, group: u8) -> FrameLight {
        let mut frame = IDENTITY;
        frame[..3].copy_from_slice(&pos);
        FrameLight {
            key: 0,
            wrapper: GfLightWrapper::create(&frame, source, [0.0, 0.0, -1.0], group),
        }
    }

    #[test]
    fn an_objects_ambient_is_black_hidden_else_its_source_or_the_rooms() {
        let room = [0.25, 0.5, 0.75];
        let mut object = LitObject {
            visible: true,
            lit: true,
            fog: true,
            light_group: 0,
            ambient_override: None,
        };
        assert_eq!(object_ambient(&object, room), room);
        // A fidget script's scene, `ambient = { 128, 128, 128 }`.
        object.ambient_override = Some([128; 3]);
        assert_eq!(
            scene_ambient(object_ambient(&object, room), true),
            0xff80_8080
        );
        // `LIT_DYNAMIC` alone: lit, not "visible".
        object.visible = false;
        assert_eq!(object_ambient(&object, room), [0.0; 3]);
        assert_eq!(
            scene_ambient(object_ambient(&object, room), true),
            0xff00_0000
        );
    }

    #[test]
    fn a_script_props_scene_ambient_overrides_the_rooms() {
        use super::super::character_object::AmbientSource;
        use super::super::scene_components::{Component, ComponentKind};
        let scene = std::rc::Rc::new(std::cell::RefCell::new(Component {
            frame: super::super::scene_components::Frame::IDENTITY,
            name: None,
            entity_type: 9,
            reference: false,
            kind: ComponentKind::Scene { ambient: [0.0; 3] },
        }));
        let mut prop = RuntimeProp {
            order: 0,
            name: b"Equip_ge_gun02".to_vec(),
            template: Vec::new(),
            id: 0,
            found: false,
            mesh: None,
            materials: Vec::new(),
            category: 4,
            main: false,
            visible: true,
            lit: true,
            fog: true,
            running_lights: false,
            light_group: 3,
            layer: 0,
            render: 0,
            env_map: false,
            loaded: None,
            scripts: Default::default(),
            entries: Vec::new(),
            ambient_source: None,
            loadout: crate::base::equip_visuals::EquipVisuals::default(),
            loadout_loads: Vec::new(),
        };
        let room = [0.0588, 0.0588, 0.0588];
        // A room's own prop: the frame's ambient.
        assert_eq!(object_ambient(&prop_lit_object(&prop), room), room);
        // `li_01_equipment_ambi_s005_ship_01`'s gun, visible (flags 6) in a
        // scene of `ambient = { 0, 0, 0 }`: black, as the reference draws it.
        prop.ambient_source = Some(AmbientSource::new(&scene));
        let object = prop_lit_object(&prop);
        assert_eq!(object.ambient_override, Some([0; 3]));
        assert_eq!(
            scene_ambient(object_ambient(&object, room), true),
            0xff00_0000
        );
    }

    #[test]
    fn a_score_falls_with_the_square_of_the_distance() {
        let point = d3d(1, 10.0, 1.0);
        // 2 - 25 / 100.
        assert_eq!(
            light_score(&point, [0.0; 3], [0.0, 0.0, 1.0], [3.0, 4.0, 0.0]),
            Some(1.75)
        );
        // A directional light always scores 3, a light without range never.
        assert_eq!(
            light_score(&d3d(3, 0.0, 0.0), [9.0; 3], [0.0; 3], [0.0; 3]),
            Some(3.0)
        );
        assert_eq!(
            light_score(&d3d(1, 0.0, 1.0), [0.0; 3], [0.0; 3], [1.0; 3]),
            None
        );
    }

    #[test]
    fn a_cone_light_outside_its_cone_scores_by_the_angle() {
        let spot = d3d(2, 10.0, 0.5);
        // Straight ahead: inside the cone, 2 - 0.25.
        assert_eq!(
            light_score(&spot, [0.0; 3], [0.0, 0.0, 1.0], [0.0, 0.0, 5.0]),
            Some(1.75)
        );
        // At right angles: the cosine (0) for the 2.
        assert_eq!(
            light_score(&spot, [0.0; 3], [0.0, 0.0, 1.0], [5.0, 0.0, 0.0]),
            Some(-0.25)
        );
        // Behind: -1 - 0.25.
        assert_eq!(
            light_score(&spot, [0.0; 3], [0.0, 0.0, 1.0], [0.0, 0.0, -5.0]),
            Some(-1.25)
        );
    }

    #[test]
    fn the_nearest_lights_of_the_group_come_first_four_at_most() {
        let point = d3d(1, 100.0, 1.0);
        let lights: Vec<FrameLight> = [
            ([50.0, 0.0, 0.0], 0),
            ([10.0, 0.0, 0.0], 0),
            ([1.0, 0.0, 0.0], 1),
            ([30.0, 0.0, 0.0], 0),
            ([20.0, 0.0, 0.0], 0),
            ([40.0, 0.0, 0.0], 0),
        ]
        .into_iter()
        .map(|(p, g)| at(p, &point, g))
        .collect();
        assert_eq!(select_nearest(&lights, [0.0; 3], 0, 4), [1, 4, 3, 5]);
        assert_eq!(select_nearest(&lights, [0.0; 3], 1, 4), [2]);
        assert!(select_nearest(&lights, [0.0; 3], 2, 4).is_empty());
        // An equal score goes ahead of the one kept.
        let twins = [
            at([5.0, 0.0, 0.0], &point, 0),
            at([-5.0, 0.0, 0.0], &point, 0),
        ];
        assert_eq!(select_nearest(&twins, [0.0; 3], 0, 4), [1, 0]);
    }

    #[test]
    fn the_scene_ambient_rounds_each_channel() {
        assert_eq!(scene_ambient([1.0, 0.5, 0.0], true), 0xffff_8000);
        assert_eq!(scene_ambient([0.1, 0.2, 0.3], true), 0xff1a_334d);
        assert_eq!(scene_ambient([0.0; 3], false), 0xffff_ffff);
    }

    #[test]
    fn props_are_shown_by_their_option_groups() {
        let mut none = |_| 0;
        let mut all = |_| 1;
        for category in [0, 1, 4, 5] {
            assert!(!prop_type_shown(category, &mut none));
            assert!(prop_type_shown(category, &mut all));
        }
        let mut no_ships = |id| i32::from(id != OPT_SHIPS);
        assert!(!prop_type_shown(1, &mut no_ships));
        assert!(prop_type_shown(2, &mut no_ships));
    }
}

#[cfg(test)]
mod glare_tests {
    use super::*;

    #[test]
    fn the_glare_points_from_its_light_or_keeps_its_world_direction() {
        let mut light = crate::base::room_data::NamedLight {
            on: true,
            world_dir: true,
            position: [0.0, 10.0, 0.0],
            direction: [0.0, -1.0, 0.0],
            color: [0.5, 0.25, 1.0],
        };
        assert_eq!(
            glare(&light, [3.0, 0.0, 4.0]),
            ([0.0, -1.0, 0.0], [0.5, 0.25, 1.0])
        );
        light.world_dir = false;
        light.position = [0.0, 0.0, 0.0];
        let (d, c) = glare(&light, [3.0, 0.0, 4.0]);
        assert_eq!(c, [0.5, 0.25, 1.0]);
        assert_eq!(d, [0.6, 0.0, 0.8]);
    }
}
