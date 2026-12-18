//! `layout.jsonl`'s records of a room's file (`OracleOnRoomLoaded`,
//! `oracle_mode.cpp`): after `RoomData::load` in `LoadLocationBase`, a
//! `room` head with the room's own fields and counts, then a record per
//! camera, light, prop, setpoint, character and ship placement, hotspot,
//! flashlight set and scene, in that order.

use super::json::OracleJson;
use crate::base::room_data::{Frame, NamedLight, RoomData};

/// The room as `BaseData` names it (`RoomData::init`).
#[derive(Clone, Copy, Debug)]
pub struct RoomName<'a> {
    pub room: u32,
    pub base: u32,
    pub nickname: Option<&'a [u8]>,
    pub file: Option<&'a [u8]>,
}

fn head(frame: u32, rec: &str) -> OracleJson {
    let mut j = OracleJson::new();
    j.uint("frame", frame).str("rec", rec);
    j
}

fn index(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

fn floats(j: &mut OracleJson, name: &str, values: &[f32]) {
    j.begin_array(name);
    for &v in values {
        j.item_float(v);
    }
    j.end_array();
}

fn csys(j: &mut OracleJson, frame: &Frame) {
    floats(j, "csys", &frame.words());
}

fn text(j: &mut OracleJson, name: &str, value: Option<&[u8]>) {
    match value {
        Some(v) => j.str_bytes(name, v),
        None => j.null(name),
    };
}

fn item_text(j: &mut OracleJson, value: Option<&[u8]>) {
    match value {
        Some(v) => j.item_str_bytes(v),
        None => j.item_null(),
    };
}

fn named_light(j: &mut OracleJson, name: &str, l: &NamedLight) {
    j.begin_object(name)
        .bool("on", l.on)
        .bool("dir_on", l.world_dir);
    floats(j, "pos", &l.position);
    floats(j, "dir", &l.direction);
    floats(j, "color", &l.color);
    j.end_object();
}

fn record(frame: u32, rec: &str, room: u32, i: usize) -> OracleJson {
    let mut j = head(frame, rec);
    j.uint("room", room).uint("i", index(i));
    j
}

/// The lines `OracleOnRoomLoaded` writes at `frame` for `room`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn room_lines(data: &RoomData, name: RoomName<'_>, frame: u32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut j = head(frame, "room");
    j.uint("room", name.room).uint("base", name.base);
    text(&mut j, "nickname", name.nickname);
    text(&mut j, "file", name.file);
    j.begin_array("animations");
    for (anim, looping) in data.animations.iter().take(0x20) {
        j.begin_object_item()
            .str_bytes("name", anim)
            .bool("loop", *looping)
            .end_object();
    }
    j.end_array();
    text(&mut j, "goodscart", data.goodscart_script.as_deref());
    j.uint("goodscart_priority", data.goodscart_priority)
        .bool("cutoff_on", data.cutoff_shadow.is_some())
        .float("cutoff", data.cutoff_shadow.unwrap_or(0.0))
        .float("extra_shadow", data.extra_shadow_height)
        .uint("music", data.music)
        .bool("music_loop", data.music_loop)
        .uint("ambient", data.ambient)
        .bool("ambient_loop", data.ambient_loop);
    floats(&mut j, "ambient_color", &data.ambient_color);
    named_light(&mut j, "shadow", &data.shadow_light);
    named_light(&mut j, "glare", &data.glare_light);
    text(&mut j, "camera", data.camera_name.as_deref());
    j.uint("cameras", index(data.cameras.len()))
        .uint("lights", index(data.lights.len()))
        .uint("props", index(data.props.len()))
        .uint("setpoints", index(data.setpoints.len()))
        .uint("chars", index(data.characters.len()))
        .uint("ships", index(data.ships.len()))
        .uint("hotspots", index(data.hotspots.len()))
        .uint("flashlights", index(data.flashlights.len()))
        .uint("scenes", index(data.scenes.len()));
    lines.push(j.finish());

    let room = name.room;
    for (i, c) in data.cameras.iter().enumerate() {
        let mut j = record(frame, "roomcam", room, i);
        text(&mut j, "name", c.name.as_deref());
        csys(&mut j, &c.frame);
        j.float("fov", c.fov)
            .float("near", c.near)
            .float("far", c.far);
        lines.push(j.finish());
    }
    for (i, l) in data.lights.iter().enumerate() {
        let mut j = record(frame, "roomlight", room, i);
        csys(&mut j, &l.frame);
        floats(&mut j, "dir", &l.direction);
        let bytes: Vec<u8> = l.d3d.iter().flat_map(|w| w.to_le_bytes()).collect();
        j.bytes("d3d", &bytes)
            .uint("type", u32::from(l.light_group));
        lines.push(j.finish());
    }
    for (i, p) in data.props.iter().enumerate() {
        let mut j = record(frame, "roomprop", room, i);
        text(&mut j, "template", p.template.as_deref());
        text(&mut j, "name", p.name.as_deref());
        j.int("category", p.category);
        csys(&mut j, &p.frame);
        j.bool("visible", p.visible)
            .bool("lit", p.lit)
            .bool("fog", p.fog)
            .bool("main", p.room_main)
            .uint("light_group", u32::from(p.light_group))
            .uint("layer", u32::from(p.layer))
            .uint("render", p.render_type)
            .str_bytes("loadout", &p.loadout)
            .uint("priority", p.priority)
            .bool("running_lights", p.running_lights);
        lines.push(j.finish());
    }
    for (i, s) in data.setpoints.iter().enumerate() {
        let mut j = record(frame, "roomsetpoint", room, i);
        text(&mut j, "name", s.name.as_deref());
        csys(&mut j, &s.frame);
        let p = &s.props;
        j.bool("valid", p.valid)
            .bool("zs", p.zone_script)
            .int("char_type", p.char_type);
        // The reference's segment is null for an invalid name.
        text(&mut j, "segment", p.valid.then_some(p.segment.as_slice()));
        j.int("zone", p.zone)
            .str_bytes("pname", &p.name_buffer)
            .int("posture", p.posture);
        lines.push(j.finish());
    }
    for (i, c) in data.characters.iter().enumerate() {
        let mut j = record(frame, "roomchar", room, i);
        text(&mut j, "name", c.name.as_deref());
        csys(&mut j, &c.frame);
        j.int("char_type", c.char_type)
            .int("posture", c.posture)
            .bool("zs", c.zone_script);
        text(&mut j, "start_script", c.start_script.as_deref());
        lines.push(j.finish());
    }
    for (i, s) in data.ships.iter().enumerate() {
        let mut j = record(frame, "roomship", room, i);
        text(&mut j, "name", s.nickname.as_deref());
        csys(&mut j, &s.frame);
        j.bool("player", s.player_ship).bool("for_sale", s.for_sale);
        text(&mut j, "landing", s.landing_script.as_deref());
        text(&mut j, "launching", s.launching_script.as_deref());
        lines.push(j.finish());
    }
    for (i, h) in data.hotspots.iter().enumerate() {
        let mut j = record(frame, "roomhotspot", room, i);
        text(&mut j, "name", h.name.as_deref());
        text(&mut j, "room_switch", h.room_switch.as_deref());
        text(&mut j, "virtual_room", h.virtual_room.as_deref());
        text(&mut j, "set_virtual_room", h.set_virtual_room.as_deref());
        j.int("behavior", h.behavior)
            .uint("state_send", h.state_send)
            .uint("state_read", h.state_read)
            .begin_array("transitions");
        for t in &h.state_transitions {
            item_text(&mut j, t.as_deref());
        }
        j.end_array();
        lines.push(j.finish());
    }
    for (i, f) in data.flashlights.iter().enumerate() {
        let mut j = record(frame, "roomflash", room, i);
        floats(&mut j, "params", &f.params);
        let count = f.hardpoints.len();
        j.int("mode", f.mode)
            .int("numlights", i32::try_from(count).unwrap_or(i32::MAX))
            .int("numlights_alt", f.num_lights_alt)
            .begin_array("hardpoints");
        for h in f.hardpoints.iter().take(64) {
            item_text(&mut j, h.as_deref());
        }
        j.end_array().begin_array("setpoints");
        for s in f.setpoints.iter().take(64) {
            item_text(&mut j, s.as_deref());
        }
        j.end_array();
        lines.push(j.finish());
    }
    for (i, s) in data.scenes.iter().enumerate() {
        let mut j = record(frame, "roomscene", room, i);
        j.int("type", s.kind)
            .str_bytes("path", &s.path)
            .uint("priority", s.priority);
        lines.push(j.finish());
    }
    lines
}

/// The `roompropload` record `FObjectProp::Load` writes for a room prop:
/// its template's resolution.
#[must_use]
pub fn room_prop_load_line(frame: u32, prop: &crate::base::room_runtime::RuntimeProp) -> String {
    let mut j = head(frame, "roompropload");
    j.str_bytes("name", &prop.name)
        .str_bytes("template", &prop.template)
        .int("type", prop.category)
        .uint("id", prop.id)
        .bool("found", prop.found);
    text(&mut j, "mesh", prop.mesh.as_deref());
    j.finish()
}

/// A prop's `FObjectProp::Load` records: a PetalDB prop's (category 0,
/// 5 or 6) `engineinst` before its `roompropload`, an archetype's after.
#[must_use]
pub fn prop_load_lines(frame: u32, prop: &crate::base::room_runtime::RuntimeProp) -> Vec<String> {
    let instance = prop.loaded.as_ref().map(|l| {
        let mesh = prop.mesh.as_deref().unwrap_or_default();
        crate::oracle::engine::engine_instance_line(frame, mesh, l, Some(&prop.scripts), true)
    });
    let petal = matches!(prop.category, 0 | 5 | 6);
    let mut out = Vec::new();
    if petal && let Some(l) = &instance {
        out.push(l.clone());
    }
    out.push(room_prop_load_line(frame, prop));
    if !petal && let Some(l) = instance {
        out.push(l);
    }
    out
}

/// The port-only `roomdrawprop` trace (o1's grey shield generator): a
/// room object the opaque pass draws on a dump frame, with its name,
/// template, category, order and the flags `ApplyObjectLighting` reads.
#[must_use]
pub fn room_draw_prop_line(
    frame: u32,
    room: u32,
    prop: &crate::base::room_runtime::RuntimeProp,
    pos: [f32; 3],
) -> String {
    let mut j = head(frame, "roomdrawprop");
    j.uint("room", room)
        .str_bytes("name", &prop.name)
        .str_bytes("template", &prop.template)
        .int("category", prop.category)
        .uint("order", u32::try_from(prop.order).unwrap_or(u32::MAX))
        .bool("visible", prop.visible)
        .bool("lit", prop.lit)
        .bool("fog", prop.fog)
        .uint("group", u32::from(prop.light_group))
        .uint("layer", u32::from(prop.layer));
    floats(&mut j, "pos", &pos);
    j.finish()
}

/// The port-only `roomwrite` trace (o1's grey shield generator): a
/// compound's write to its room object as the frame applies it: the
/// room, the instance, the flags (`null` for `Stop`'s reset), and the
/// object it reached (its name and template), or none.
#[must_use]
pub fn room_write_line(
    frame: u32,
    room: u32,
    instance: u32,
    flags: Option<&crate::base::scene_components::RoomObjectFlags>,
    target: Option<(&[u8], &[u8])>,
) -> String {
    let mut j = head(frame, "roomwrite");
    j.uint("room", room).uint("instance", instance);
    match flags {
        Some(f) => {
            j.begin_object("flags")
                .uint("group", u32::from(f.light_group))
                .uint("layer", u32::from(f.layer))
                .int("render", f.render)
                .bool("visible", f.visible)
                .bool("lit", f.lit)
                .bool("fog", f.fog)
                .bool("running_lights", f.running_lights)
                .end_object();
        }
        None => {
            j.null("flags");
        }
    }
    match target {
        Some((name, template)) => {
            j.str_bytes("name", name).str_bytes("template", template);
        }
        None => {
            j.null("name");
        }
    }
    j.finish()
}

/// The `roompads` record `FRoomShipPadTable::Build` writes: the player's
/// pad and each pad's ships.
#[must_use]
pub fn room_pads_line(frame: u32, runtime: &crate::base::room_runtime::RoomRuntime) -> String {
    let mut j = head(frame, "roompads");
    j.uint("room", runtime.room)
        .int("player_pad", runtime.pads.player_pad)
        .begin_array("pads");
    for pad in &runtime.pads.pads {
        j.begin_object_item()
            .bool("player", pad.player)
            .uint("sale", pad.sale)
            .end_object();
    }
    j.end_array();
    j.finish()
}

/// The `roomruntime` record `CreateRoomRuntime` writes at its end: the
/// props, the buttons, the character placements, the camera (without its
/// viewport's parts) and the lights.
#[must_use]
pub fn room_runtime_line(frame: u32, runtime: &crate::base::room_runtime::RoomRuntime) -> String {
    let mut j = head(frame, "roomruntime");
    j.uint("room", runtime.room)
        .uint("base", runtime.base)
        .begin_array("props");
    for p in &runtime.props {
        j.begin_object_item()
            .str_bytes("name", &p.name)
            .int("type", p.category)
            .bool("main", p.main)
            .bool("visible", p.visible)
            .bool("lit", p.lit)
            .bool("fog", p.fog)
            .bool("running_lights", p.running_lights)
            .uint("light_group", u32::from(p.light_group))
            .uint("layer", u32::from(p.layer))
            .int("render", p.render)
            .end_object();
    }
    j.end_array().begin_array("buttons");
    for b in &runtime.buttons {
        j.begin_object_item()
            .int("behavior", b.behavior)
            .uint("location", b.location)
            .end_object();
    }
    j.end_array().begin_array("placements");
    for placement in &runtime.placements {
        j.begin_object_item();
        text(&mut j, "name", placement.name.as_deref());
        j.end_object();
    }
    j.end_array().begin_object("camera");
    let cam = &runtime.camera;
    floats(&mut j, "pos", &cam.position);
    floats(&mut j, "orient", &cam.orientation);
    j.float("half_fov_x", cam.half_fov_x_deg)
        .float("z_near", cam.z_near)
        .float("z_far", cam.z_far)
        .end_object()
        .begin_array("lights");
    for w in &runtime.lights {
        let l = &w.light;
        j.begin_object_item()
            .uint("group", u32::from(w.group))
            .int("type", l.kind)
            .uint("flags", u32::from(l.flags));
        floats(&mut j, "d3d", &l.d3d.map(f32::from_bits));
        floats(&mut j, "orient", &l.orient);
        floats(&mut j, "position", &l.position);
        j.end_object();
    }
    j.end_array();
    j.finish()
}

/// The `roomflashlights` record `OracleOnRoomFlashlights` writes after
/// the runtime's: each flashlight's colour, rate, phase, sizes, lit
/// fraction and frame.
#[must_use]
pub fn room_flashlights_line(
    frame: u32,
    runtime: &crate::base::room_runtime::RoomRuntime,
) -> String {
    let mut j = head(frame, "roomflashlights");
    j.uint("room", runtime.room);
    j.begin_array("lights");
    for l in &runtime.flashlights {
        j.begin_object_item();
        floats(&mut j, "color", &[l.color.x, l.color.y, l.color.z]);
        j.float("rate", l.rate)
            .float("phase", l.phase)
            .float("bulb", l.bulb_size)
            .float("glow", l.glow_size)
            .float("blink", l.blink_fraction);
        let m = l.orient.m;
        floats(
            &mut j,
            "orient",
            &[
                m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
            ],
        );
        floats(&mut j, "pos", &[l.pos.x, l.pos.y, l.pos.z]);
        j.end_object();
    }
    j.end_array();
    j.finish()
}

/// The `roomanims` record `OracleOnRoomAnimations` writes: the room
/// script set's names, and per room animation its index in the set (-1
/// when missing) and whether it plays.
#[must_use]
pub fn room_animations_line(
    frame: u32,
    runtime: &crate::base::room_runtime::RoomRuntime,
    room: &RoomData,
) -> String {
    let mut j = head(frame, "roomanims");
    j.uint("room", runtime.room)
        .bool("script", runtime.scripts.script.is_some());
    j.begin_array("names");
    for n in &runtime.scripts.names {
        j.item_str_bytes(n);
    }
    j.end_array();
    j.begin_array("anims");
    for (i, (name, _)) in room.animations.iter().enumerate() {
        let index = runtime
            .scripts
            .find(name)
            .map_or(-1, |x| i32::try_from(x).unwrap_or(-1));
        j.begin_object_item();
        j.str_bytes("name", name).int("index", index).bool(
            "playback",
            runtime.animations.get(i).copied().flatten().is_some(),
        );
        j.end_object();
    }
    j.end_array();
    j.finish()
}

/// The `roomcharupd` record `RoomControlUpdateCharacter` writes for a record
/// it takes.
#[must_use]
pub fn room_char_line(
    frame: u32,
    room: u32,
    key: u32,
    update: crate::base::room_runtime::CharacterUpdate,
) -> String {
    use crate::base::room_runtime::CharacterUpdate;
    let slot = |s: Option<usize>| s.map_or(-1, |s| i32::try_from(s).unwrap_or(-1));
    let mut j = head(frame, "roomcharupd");
    j.uint("room", room).uint("key", key);
    match update {
        CharacterUpdate::Updated { slot: s } => {
            j.str("action", "update").int("slot", slot(Some(s)));
        }
        CharacterUpdate::New {
            slot: s,
            created,
            placement,
        } => {
            j.str("action", "new")
                .int("slot", slot(s))
                .bool("created", created)
                .int("placement", slot(placement));
        }
    }
    j.finish()
}

/// The `charobj` record `FCharacterObject::Load` writes before its own
/// script starts: the role, the shared body, each part's switch
/// distances, the root bone's pose (`pose`, none without one), the body's
/// hardpoints, each accessory (made, and its hardpoint count), the hotspot
/// and the idle script.
#[must_use]
pub fn char_object_line(
    frame: u32,
    object: &crate::base::character_object::CharacterObject,
    pose: Option<&neuron_core::math::Transform>,
) -> String {
    let mut j = head(frame, "charobj");
    j.uint("room", object.room)
        .uint("key", object.props.key)
        .int("role", object.role)
        .bool("shared", object.shared);
    for part in 0..4 {
        let count = usize::try_from(object.lod.counts[part])
            .unwrap_or(0)
            .min(16);
        floats(
            &mut j,
            &format!("switch{part}"),
            &object.lod.switch[part][..count],
        );
    }
    j.bool("bone", pose.is_some());
    if let Some(t) = pose {
        let m = &t.rotation.m;
        floats(
            &mut j,
            "pos",
            &[t.translation.x, t.translation.y, t.translation.z],
        );
        floats(
            &mut j,
            "orient",
            &[
                m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
            ],
        );
    }
    let names: Vec<&[u8]> = object
        .hardpoints
        .entries
        .iter()
        .map(|h| h.name.as_slice())
        .collect();
    j.str_bytes("hardpoints", &names.join(&b';'));
    let accessories: Vec<String> = object
        .accessories
        .iter()
        .map(|a| {
            format!(
                "{}:{}",
                u8::from(a.instance.is_some()),
                a.hardpoints.entries.len()
            )
        })
        .collect();
    j.str("accessories", &accessories.join(";"))
        .bool("hotspot", object.hotspot_enabled)
        .str_bytes(
            "script",
            neuron_core::hash::c_str(object.props.script.as_deref().unwrap_or_default()),
        );
    j.finish()
}

/// The `roomscenes` record `RoomControlStartScenes` writes: the three
/// scene lists, each path with its flag.
#[must_use]
pub fn room_scenes_line(
    frame: u32,
    room: u32,
    lists: &crate::base::room_scenes::SceneLists,
) -> String {
    let mut j = head(frame, "roomscenes");
    j.uint("room", room);
    for (name, list) in [
        ("ambient", &lists.ambient),
        ("traffic", &lists.traffic),
        ("once", &lists.once),
    ] {
        j.begin_array(name);
        for (path, flag) in list {
            j.begin_object_item()
                .str_bytes("path", path)
                .uint("flag", u32::from(*flag))
                .end_object();
        }
        j.end_array();
    }
    j.finish()
}

/// The `roomseq` record of a sequence `RoomControlStartScenes` made and
/// played: its list, its current entry and its flags.
#[must_use]
pub fn room_sequence_line(
    frame: u32,
    room: u32,
    list: &str,
    s: &crate::base::script_sequence::ScriptSequence,
) -> String {
    let mut j = head(frame, "roomseq");
    j.uint("room", room)
        .str("list", list)
        .int("count", s.count())
        .int("current", s.current);
    if let Some(entry) = s.current_entry() {
        j.str_bytes("file", entry.file.as_deref().unwrap_or_default())
            .int("kind", entry.kind)
            .bool("engine", entry.engine.is_some())
            .int("duration", entry.script.as_ref().map_or(-1, |x| x.duration))
            .bool("fade", entry.script.as_ref().is_some_and(|x| x.fade));
    }
    j.bool("findable", s.findable)
        .int("bind", s.bind_mode)
        .bool("loop", s.looping)
        .bool("letterbox", s.letterbox)
        .bool("spatial", s.apply_spatial)
        .bool("camera", s.restore_camera)
        .bool("player", s.restore_player)
        .int("priority", s.priority)
        .bool("propsroom", s.props_to_room)
        .bool("soundfade", s.sounds_use_fade)
        .bool("active", s.active)
        .bool("skip", s.skip);
    j.finish()
}

/// `OracleOnScriptSpawn`'s records of one spawn: a `charobj` per
/// character the script made, then the `gfspawn` records `FGfScript::Spawn`
/// writes for its SCENE, MARKER, CAMERA, MONITOR, COMPOUND and DEFORMABLE
/// entities, from the state the spawn left (before the script starts).
#[must_use]
pub fn spawn_note_lines(
    frame: u32,
    script: &crate::base::script_sequence::SpawnNote,
) -> Vec<String> {
    use crate::base::scene_components::SpawnDetail;
    let mut out = Vec::new();
    // The spawn's prop loads come before its records (`FObjectProp::Load`
    // inside `Spawn`).
    for prop in &script.prop_loads {
        out.extend(prop_load_lines(frame, prop));
    }
    for (object, pose) in &script.made_characters {
        let pose = pose.map(|f| neuron_core::math::Transform {
            rotation: neuron_core::math::Matrix {
                m: [
                    [f.orient[0], f.orient[1], f.orient[2]],
                    [f.orient[3], f.orient[4], f.orient[5]],
                    [f.orient[6], f.orient[7], f.orient[8]],
                ],
            },
            translation: neuron_core::math::Vector {
                x: f.pos[0],
                y: f.pos[1],
                z: f.pos[2],
            },
        });
        out.push(char_object_line(frame, object, pose.as_ref()));
    }
    for r in &script.records {
        let mut j = head(frame, "gfspawn");
        j.str_bytes("file", script.script_file.as_deref().unwrap_or_default())
            .int("index", r.index)
            .int("type", r.entity_type)
            .str_bytes("name", &r.name)
            .bool("ref", r.reference)
            .bool("made", r.made);
        match &r.detail {
            SpawnDetail::Compound {
                instance,
                script,
                category,
                use_scene,
                local,
                instance_pose,
            } => {
                j.bool("instance", *instance)
                    .bool("script", *script)
                    .int("category", *category)
                    .bool("usescene", *use_scene)
                    .float_array("lpos", &local.pos)
                    .float_array("lorient", &local.orient);
                if let Some((p, o)) = instance_pose {
                    j.float_array("ipos", p).float_array("iorient", o);
                }
            }
            SpawnDetail::Camera { slot, state } => {
                j.int("slot", *slot);
                if let Some(s) = state {
                    j.float_array("pos", &s.pos)
                        .float_array("orient", &s.orient)
                        .float("fov", s.half_fov_x)
                        .float("near", s.z_near)
                        .float("far", s.z_far);
                }
            }
            SpawnDetail::Marker(world) => {
                j.float_array("pos", &world.pos)
                    .float_array("orient", &world.orient);
            }
            SpawnDetail::Scene(ambient) => {
                j.float_array("ambient", ambient);
            }
            SpawnDetail::Deformable { key, placement } => {
                j.uint("key", *key).int("placement", *placement);
            }
            SpawnDetail::None => {}
        }
        out.push(j.finish());
    }
    out
}

/// `DoCharPos`'s `charpos` record (`oracle_mode.cpp`) for a character of
/// the current room `room` at `frame`: its record key, idle script and
/// placement name, its engine instance's position and orientation, its
/// hotspot's rectangle and its costume (PT6, PT7).
#[must_use]
pub fn char_pos_line(frame: u32, room: u32, entry: &crate::base::hotspot::HotspotEntry) -> String {
    let mut j = head(frame, "charpos");
    j.uint("room", room).uint("key", entry.character_key);
    text(
        &mut j,
        "script",
        (!entry.script.is_empty()).then_some(entry.script.as_slice()),
    );
    text(&mut j, "name", entry.name.as_deref());
    j.bool("instance", entry.pose.is_some());
    if let Some((pos, orient)) = &entry.pose {
        floats(&mut j, "pos", pos);
        floats(&mut j, "orient", orient);
    }
    j.int("left", entry.rect.left)
        .int("top", entry.rect.top)
        .int("width", entry.rect.width)
        .int("height", entry.rect.height)
        .bool("offscreen", entry.offscreen);
    j.begin_array("parts");
    for &part in &entry.costume.parts {
        j.item_uint(part);
    }
    j.end_array();
    j.begin_array("accessories");
    for &a in entry.costume.accessories.iter().take(8) {
        j.item_uint(a);
    }
    j.end_array();
    j.finish()
}

/// What the room pass's `roomobjlight` record names of one object
/// (PT49).
#[derive(Clone, Copy, Debug)]
pub struct RoomLightNote<'a> {
    /// `"draw"` (`RoomControlDrawObject`) or `"light"`
    /// (`RoomControlLightObject`, a character's).
    pub call: &'static str,
    pub room: u32,
    pub layer: u8,
    /// Its engine instance's name (`GetInstanceName`), empty for none.
    pub name: &'a [u8],
    /// Its engine instance's position.
    pub pos: [f32; 3],
    /// The `D3DRS_FOGENABLE` the apply left.
    pub fog: bool,
    pub lit: bool,
    pub group: u8,
    /// The ambient and lights the apply left.
    pub lighting: &'a neuron_client::engine::light::ModelLighting,
}

/// The `roomobjlight` record (PT49) `OracleOnRoomLighting` writes after
/// `ApplyObjectLighting` in `RoomControlDrawObject` and
/// `RoomControlLightObject`: the call, the room, the object's layer and
/// position, the fog enable, the packed ambient, the lit flag and light
/// group, and each light as the device gets it in the room camera's
/// `view`.
#[must_use]
pub fn room_object_light_line(
    frame: u32,
    note: &RoomLightNote<'_>,
    view: &neuron_core::math::Transform,
) -> String {
    let mut j = head(frame, "roomobjlight");
    j.str("call", note.call)
        .uint("room", note.room)
        .uint("layer", u32::from(note.layer))
        .str("name", &String::from_utf8_lossy(note.name));
    floats(&mut j, "pos", &note.pos);
    j.bool("fog", note.fog)
        .uint("ambient", note.lighting.ambient)
        .bool("lit", note.lit)
        .uint("group", u32::from(note.group));
    super::environment::device_lights(&mut j, note.lighting, view);
    j.finish()
}
/// The `charload` record (`FCharacterObject::Load`, PT6b) of a shared
/// body: the record's key, the body's animation list count and its root
/// bone's world position before `Load` poses it.
#[must_use]
pub fn char_load_line(frame: u32, key: u32, list: usize, pos: [f32; 3]) -> String {
    let mut j = head(frame, "charload");
    j.uint("key", key)
        .int("list", i32::try_from(list).unwrap_or(i32::MAX));
    floats(&mut j, "pos", &pos);
    j.finish()
}

/// `OracleOnPlayerPose`'s `playerpose` record (`gf_scenescript_deformable.cpp`,
/// PT6b) for a pose write, motion start or advance (`AdvanceTime`) of a
/// script on its room's player character, or a sequence's `restore` of it
/// (`StopPlayback`, script and actor empty): the script file and entity,
/// the call (`pos`, `orient`, `transform`, `floor`, `motion`, `advance` or
/// `restore`), a motion's animation, the value written (a motion's start
/// time and heading, an advance's seconds) and
/// the body's root pose after it, `None` without a root.
#[must_use]
pub fn player_pose_line(
    frame: u32,
    script: &[u8],
    actor: &[u8],
    call: &str,
    anim: Option<&[u8]>,
    value: &[f32],
    root: Option<([f32; 3], [f32; 9])>,
) -> String {
    let mut j = head(frame, "playerpose");
    j.str_bytes("script", script)
        .str_bytes("actor", actor)
        .str("call", call);
    if let Some(a) = anim {
        j.str_bytes("anim", a);
    }
    floats(&mut j, "value", value);
    if let Some((pos, orient)) = root {
        floats(&mut j, "pos", &pos);
        floats(&mut j, "orient", &orient);
    }
    j.finish()
}

#[cfg(test)]
mod tests {
    /// PT49: `roomobjlight` names the call, room, layer and position, the
    /// fog, ambient, lit flag and group, and each light in the room
    /// camera's view (an identity view leaves a light as it is).
    #[test]
    fn a_room_object_light_line_writes_the_lighting() {
        let lighting = neuron_client::engine::light::ModelLighting {
            ambient: 0x0010_2030,
            lights: Vec::new(),
            fog: None,
        };
        let line = room_object_light_line(
            7,
            &RoomLightNote {
                call: "draw",
                room: 2_695_128_518,
                layer: 2,
                name: b"li_booth",
                pos: [1.0, 2.0, 3.0],
                fog: true,
                lit: true,
                group: 1,
                lighting: &lighting,
            },
            &neuron_core::math::Transform::IDENTITY,
        );
        assert!(
            line.starts_with(
                r#"{"frame":7,"rec":"roomobjlight","call":"draw","room":2695128518,"layer":2,"name":"li_booth","pos":["#
            ),
            "{line}"
        );
        assert!(
            line.ends_with(r#""fog":true,"ambient":1056816,"lit":true,"group":1,"lights":[]}"#),
            "{line}"
        );
    }

    use super::*;

    /// `charload`: the key, the list count, the root before the pose.
    #[test]
    fn a_char_load_record_is_written_in_the_references_order() {
        assert_eq!(
            char_load_line(8739, 15, 0, [1.0, 0.5, 2.0]),
            r#"{"frame":8739,"rec":"charload","key":15,"list":0,"pos":["3f800000","3f000000","40000000"]}"#
        );
    }

    /// `FObjectProp::Load`'s records: a PetalDB prop's instance before its
    /// `roompropload`, an archetype's after it; none without an instance.
    #[test]
    fn a_prop_load_writes_its_instance_on_the_side_of_its_kind() {
        let game = game_sim::data::config::GameData::default();
        let frame = crate::base::room_data::Frame::IDENTITY;
        let mut reports = game_sim::data::Reports::default();
        let mut prop = crate::base::room_runtime::load_prop(
            b"li_cart",
            b"Cart_Li_Gun",
            5,
            &frame,
            0,
            &game,
            None,
            &mut reports,
        );
        assert_eq!(prop_load_lines(7, &prop).len(), 1);
        prop.mesh = Some(b"cart.cmp".to_vec());
        prop.loaded = Some(crate::engine_instance::LoadedInstance::default());
        let recs = |p: &crate::base::room_runtime::RuntimeProp| -> Vec<String> {
            prop_load_lines(7, p)
                .iter()
                .map(|l| {
                    l.split("\"rec\":\"")
                        .nth(1)
                        .unwrap()
                        .split('"')
                        .next()
                        .unwrap()
                        .to_owned()
                })
                .collect()
        };
        assert_eq!(recs(&prop), ["engineinst", "roompropload"]);
        prop.category = 2;
        assert_eq!(recs(&prop), ["roompropload", "engineinst"]);
    }

    /// `playerpose`: the reference's field order, its root pose after.
    #[test]
    fn a_player_pose_record_is_written_in_the_references_order() {
        let mut orient = [0.0; 9];
        orient[0] = 1.0;
        assert_eq!(
            player_pose_line(
                524,
                b"scripts\\extras\\player_fidget.thn",
                b"Char_Trent",
                "motion",
                Some(b"WLKG"),
                &[0.0, -1.0],
                Some(([1.0, 0.5, 2.0], orient))
            ),
            r#"{"frame":524,"rec":"playerpose","script":"scripts\\extras\\player_fidget.thn","actor":"Char_Trent","call":"motion","anim":"WLKG","value":["00000000","bf800000"],"pos":["3f800000","3f000000","40000000"],"orient":["3f800000","00000000","00000000","00000000","00000000","00000000","00000000","00000000","00000000"]}"#
        );
    }

    /// A `charpos` record carries `DoCharPos`'s fields in its order, the
    /// orientation after the position and the costume last.
    #[test]
    fn a_charpos_record_is_written_in_the_references_order() {
        let entry = crate::base::hotspot::HotspotEntry {
            key: 1,
            rect: neuron_core::util::rect::Rect {
                left: 1,
                top: 2,
                width: 3,
                height: 4,
            },
            enabled: true,
            character_key: 11,
            room: 7,
            script: b"extras\\fidget_stand_male_04.thn".to_vec(),
            root: None,
            name: None,
            offscreen: false,
            pose: Some((
                [0.5, 0.0, 2.0],
                [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            )),
            costume: game_sim::protocol::costume::Costume {
                parts: [5, 6, 7, 8],
                accessories: vec![9],
            },
        };
        let line = char_pos_line(40, 7, &entry);
        let order = [
            "\"frame\":40",
            "\"rec\":\"charpos\"",
            "\"room\":7",
            "\"key\":11",
            "\"script\":",
            "\"name\":null",
            "\"instance\":true",
            "\"pos\":[",
            "\"orient\":[",
            "\"left\":1",
            "\"offscreen\":false",
            "\"parts\":[5,6,7,8]",
            "\"accessories\":[9]",
        ];
        let mut at = 0;
        for field in order {
            let found = line[at..]
                .find(field)
                .unwrap_or_else(|| panic!("{field} after {at} in {line}"));
            at += found + field.len();
        }
    }

    /// `roomwrite`: a spawn's flags with the object reached, and a
    /// reset that reached nothing.
    #[test]
    fn a_room_write_names_its_flags_and_target() {
        let flags = crate::base::scene_components::RoomObjectFlags {
            light_group: 3,
            layer: 0,
            render: 0,
            visible: false,
            lit: true,
            fog: true,
            running_lights: false,
        };
        let line = room_write_line(
            9,
            7,
            42,
            Some(&flags),
            Some((b"Equip".as_slice(), b"t".as_slice())),
        );
        assert_eq!(
            line,
            r#"{"frame":9,"rec":"roomwrite","room":7,"instance":42,"flags":{"group":3,"layer":0,"render":0,"visible":false,"lit":true,"fog":true,"running_lights":false},"name":"Equip","template":"t"}"#
        );
        let reset = room_write_line(9, 7, 42, None, None);
        assert!(reset.ends_with(r#""flags":null,"name":null}"#), "{reset}");
    }
}
