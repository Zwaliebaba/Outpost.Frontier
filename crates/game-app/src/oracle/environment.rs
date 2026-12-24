//! `layout.jsonl`'s records of the environment's files (P5.8): an
//! `asteroidfield` record per asteroid field file the client reads
//! (`OracleOnAsteroidFieldRead`, `oracle_mode.cpp`): the path, whether it
//! opened, `[Field]`'s values, the band, the exclusion bands, the
//! billboards and the dynamic asteroid sets, as the sections left them;
//! and a `nebula` record per nebula file (`OracleOnNebulaRead`): the values
//! the constructor, `Load` or the section readers set.

use super::json::OracleJson;
use crate::environment::asteroid_field::{AsteroidFieldFile, Band};
use crate::environment::nebula::NebulaFile;

fn floats(j: &mut OracleJson, name: &str, values: &[f32]) {
    j.begin_array(name);
    for &v in values {
        j.item_float(v);
    }
    j.end_array();
}

fn band(j: &mut OracleJson, b: &Band) {
    j.float("texture_aspect", b.texture_aspect)
        .float("height", b.height)
        .bool("offset_percent", b.offset_percent)
        .float("offset", b.offset);
    floats(j, "color_shift", &b.color_shift);
    floats(j, "fade", &b.fade);
    j.uint("vert_increase", b.vert_increase)
        .uint("render_parts", b.render_parts)
        .uint("cull_mode", b.cull_mode)
        .float("ambient_intensity", b.ambient_intensity)
        .end_object();
}

/// The `asteroidfield` record of `file`, read from `path`, at `frame`. A
/// file that did not open has the defaults of a fresh field.
#[must_use]
pub fn asteroid_field_line(frame: u32, path: &[u8], file: &AsteroidFieldFile) -> String {
    let f = &file.field;
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "asteroidfield")
        .str_bytes("path", path)
        .bool("opened", file.opened)
        .int("cube_size", f.cube_size)
        .int("fill_dist", f.fill_dist)
        .int("lod", f.lod);
    floats(&mut j, "diffuse", &f.diffuse);
    floats(&mut j, "ambient", &f.ambient);
    j.begin_array("ambient_increase");
    for &v in &f.ambient_increase {
        j.item_uint(u32::from(v));
    }
    j.end_array()
        .float("empty_cube_frequency", f.empty_cube_frequency)
        .float("max_alpha", f.max_alpha)
        .bool("test_placement", f.test_asteroid_placement)
        .bool("fog_zone", f.contains_fog_zone);
    match &file.band {
        Some(b) => {
            j.begin_object("band");
            band(&mut j, b);
        }
        None => {
            j.null("band");
        }
    }
    j.begin_array("exclusion_bands");
    for b in &file.exclusion_bands {
        j.begin_object_item();
        band(&mut j, b);
    }
    j.end_array();
    match &file.billboards {
        Some(b) => {
            j.begin_object("billboards").int("count", b.count);
            floats(&mut j, "size", &b.size);
            j.float("start_dist", b.start_dist)
                .float("fade_dist_percent", b.fade_dist_percent)
                .float("ambient_intensity", b.ambient_intensity);
            floats(&mut j, "color_shift", &b.color_shift);
            j.end_object();
        }
        None => {
            j.null("billboards");
        }
    }
    j.begin_array("dynamic");
    for d in &file.dynamic {
        j.begin_object_item()
            .int("count", d.count)
            .float("placement_radius", d.placement_radius)
            .float("placement_radius_inner", d.placement_radius_inner)
            .float("max_velocity", d.max_velocity)
            .float("max_angular_velocity", d.max_angular_velocity);
        floats(&mut j, "color_shift", &d.color_shift);
        j.end_object();
    }
    j.end_array();
    j.finish()
}

fn len(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// The `nebula` record of `file`, read from `path`, at `frame`.
#[must_use]
pub fn nebula_line(frame: u32, path: &[u8], file: &NebulaFile) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "nebula")
        .str_bytes("path", path)
        .bool("opened", file.opened);
    let e = &file.exterior;
    j.begin_object("exterior").float("bit_radius", e.bit_radius);
    floats(&mut j, "color", &e.color);
    j.int("shapes", len(e.shapes.len()));
    floats(&mut j, "shape_weights", &e.shape_weights);
    j.int("plane_slices", e.plane_slices)
        .int("min_bits", e.min_bits)
        .int("max_bits", e.max_bits);
    floats(&mut j, "bit_radius_range", &e.bit_radius_range);
    j.float("equator_bias", e.equator_bias)
        .float("move_bit_percent", e.move_bit_percent)
        .float("opacity", e.opacity)
        .end_object();
    let f = &file.fog;
    j.begin_object("fog")
        .float("distance", f.distance)
        .float("near", f.near);
    floats(&mut j, "color", &f.color);
    j.end_object();
    let b = &file.background_lightning;
    j.begin_object("background_lightning")
        .float("gap", b.gap)
        .float("duration", b.duration);
    floats(&mut j, "color", &b.color);
    j.float("intensity", b.intensity).end_object();
    let d = &file.dynamic_lightning;
    j.begin_object("dynamic_lightning")
        .float("gap", d.gap)
        .float("duration", d.duration);
    floats(&mut j, "color", &d.color);
    j.float("ambient_intensity", d.ambient_intensity)
        .float("intensity_increase", d.intensity_increase)
        .end_object();
    let l = &file.light;
    j.begin_object("light");
    match l.ambient {
        Some(a) => {
            j.begin_array("ambient");
            for v in a {
                j.item_uint(u32::from(v));
            }
            j.end_array();
        }
        None => {
            j.null("ambient");
        }
    }
    j.float("sun_burnthrough_intensity", l.sun_burnthrough_intensity)
        .float("sun_burnthrough_scaler", l.sun_burnthrough_scaler)
        .end_object();
    j.begin_array("clouds");
    for c in &file.clouds {
        j.begin_object_item()
            .int("puff_count", c.puff_count)
            .float("puff_radius", c.puff_radius)
            .int("puff_shapes", len(c.puff_shapes.len()));
        floats(&mut j, "puff_weights", &c.puff_weights);
        j.float("puff_max_alpha", c.puff_max_alpha)
            .float("puff_drift", c.puff_drift)
            .float("lightning_duration", c.lightning_duration)
            .float("lightning_size", c.lightning_size)
            .float("lightning_intensity", c.lightning_intensity)
            .float("llight_range", c.llight_range)
            .float("max_distance", c.max_distance);
        floats(&mut j, "near_fade", &c.near_fade);
        j.int("no_cloud_blend", c.no_cloud_blend)
            .int("zwrite_clouds", c.zwrite_clouds)
            .int("disable_clouds", c.disable_clouds)
            .int("disable_lightning_flash", c.disable_lightning_flash)
            .int("disable_lightning_bolts", c.disable_lightning_bolts)
            .end_object();
    }
    j.end_array();
    j.finish()
}

/// The `nebulaupdate` record `OracleOnNebulaUpdate` writes as
/// `StarSysUpdate` updates the nebulae (both options on, nebulae listed):
/// the camera's position, its cut and `dt`.
#[must_use]
pub fn nebula_update_line(frame: u32, camera: [f32; 3], cut: bool, dt: f32) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame).str("rec", "nebulaupdate");
    floats(&mut j, "camera", &camera);
    j.bool("cut", cut).float("dt", dt);
    j.finish()
}

/// The `fogclear` record the end of `DrawScene` writes with a field
/// controller (D2037): its fog amount, the background lightning's timer
/// and flash as `FillFogRgb` left them, and the next frame's clear colour.
#[must_use]
pub fn fog_clear_line(frame: u32, note: &crate::space_state::FogClearNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame).str("rec", "fogclear");
    j.float("amount", note.amount)
        .float("timer", note.timer)
        .bool("flash", note.flash);
    j.begin_array("clear");
    for c in note.clear {
        j.item_int(i32::from(c));
    }
    j.end_array();
    j.finish()
}

/// The `spacefields` record `OracleOnSpaceFields` writes as the scene's
/// draw begins: the draw camera, the field controller (its index in the
/// nebula list, -1 for none), the enclosure and radius squared, and each
/// nebula's fog amount and near and far distances.
#[must_use]
pub fn space_fields_line(
    frame: u32,
    camera: [f32; 3],
    fields: &crate::environment::fields::SpaceFields,
    nebulae: &[crate::environment::fields::SpaceNebula],
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame).str("rec", "spacefields");
    j.begin_array("camera");
    for v in camera {
        j.item_float(v);
    }
    j.end_array();
    let controller = fields
        .controller
        .map_or(-1, |c| i32::try_from(c).unwrap_or(-1));
    j.int("controller", controller)
        .int("enclosure", fields.enclosure)
        .float("radius_sq", fields.radius_sq);
    j.begin_array("nebulae");
    for n in nebulae {
        j.begin_object_item();
        j.float("amount", n.fog_amount)
            .float("near", n.fog_near_now)
            .float("far", n.fog_far);
        j.end_object();
    }
    j.end_array();
    j.finish()
}

/// The `spacedust` record `SpaceDustUpdate` leaves: its inputs (the
/// camera transform, the dust detail, the background option), the dust
/// names and particle counts, which effects live (fading, zone, system)
/// and the intensities placed this update (null for none).
#[must_use]
pub fn space_dust_line<E>(
    frame: u32,
    camera: &neuron_core::math::Transform,
    detail: f32,
    background: bool,
    dust: &crate::environment::dust::SpaceDust<E>,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame).str("rec", "spacedust");
    j.begin_array("camera");
    for v in camera.rotation.to_words() {
        j.item_float(v);
    }
    for v in camera.translation.to_words() {
        j.item_float(v);
    }
    j.end_array();
    j.float("detail", detail)
        .bool("background", background)
        .str_bytes("system", &dust.system_dust)
        .str_bytes("zone", &dust.zone_dust)
        .int("zone_particles", dust.zone_particles)
        .int("fading_particles", dust.fading_particles);
    j.begin_array("live");
    for live in [
        dust.fading.is_some(),
        dust.zone.is_some(),
        dust.system.is_some(),
    ] {
        j.item_bool(live);
    }
    j.end_array();
    j.begin_array("levels");
    for level in dust.levels {
        match level {
            Some(l) => {
                j.item_float(l);
            }
            None => {
                j.item_null();
            }
        }
    }
    j.end_array();
    j.finish()
}

/// The `gatetunnel` record of tunnel `i` after `GateTunnelIniLoad`: its
/// id, the file's values and its layers (without the texture).
#[must_use]
pub fn gate_tunnel_line(
    frame: u32,
    i: usize,
    t: &crate::environment::gate_tunnel::GateTunnel,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "gatetunnel")
        .uint("i", u32::try_from(i).unwrap_or(u32::MAX))
        .uint("id", t.id)
        .bool("write_depth_buffer", t.write_depth_buffer)
        .int("control_points", t.num_spline_control_points);
    let floats = |j: &mut OracleJson, name: &str, values: &[f32]| {
        j.begin_array(name);
        for &v in values {
            j.item_float(v);
        }
        j.end_array();
    };
    floats(&mut j, "range", &t.range);
    floats(
        &mut j,
        "values",
        &[
            t.min_radius,
            t.max_radius,
            t.far_radius_factor,
            t.min_speed,
            t.max_speed,
            t.time_to_max_speed,
            t.num_t_steps,
            t.num_s_steps,
            t.min_rotation,
            t.max_rotation,
        ],
    );
    floats(&mut j, "min_rgb", &t.min_rgb);
    floats(&mut j, "max_rgb", &t.max_rgb);
    j.begin_array("layers");
    for l in &t.layers {
        j.begin_object_item();
        floats(&mut j, "color", &l.color);
        floats(
            &mut j,
            "values",
            &[
                l.near_alpha,
                l.far_alpha,
                l.radius_factor,
                l.u_offset,
                l.v_offset,
                l.du,
                l.dv,
                l.v_scale,
            ],
        );
        j.end_object();
    }
    j.end_array();
    j.finish()
}

/// The `spacecam` record `OracleOnSpaceCamera` writes as the scene's draw
/// begins (the escorts' draw, D1435): the camera's position, orientation
/// (its world matrix by rows), half field of view in x, near plane and the
/// draw range.
#[must_use]
pub fn space_camera_line(
    frame: u32,
    camera: &neuron_client::ui::camera::Camera,
    draw_range: f32,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame).str("rec", "spacecam");
    j.begin_array("pos");
    for v in [camera.world_pos.x, camera.world_pos.y, camera.world_pos.z] {
        j.item_float(v);
    }
    j.end_array();
    j.begin_array("orient");
    for row in camera.world.m {
        for v in row {
            j.item_float(v);
        }
    }
    j.end_array();
    j.float("half_fov_x", camera.half_fov_x_deg)
        .float("near", camera.z_near)
        .float("range", draw_range);
    j.finish()
}

/// The port-only `piecemodel` record (PT48): a piece split off an object
/// as the scene makes its entry: the piece's registration, its owner's world
/// object and part, whether the owner is still registered, its entry was
/// found and has a model, whether the part detached, and the LOD pick
/// (`arch`: the archetype's).
#[must_use]
pub fn piece_model_line(frame: u32, note: &crate::space_scene::PieceNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "piecemodel")
        .uint("key", note.key)
        .str("owner", &format!("{:x}", note.owner))
        .uint("part", note.part)
        .bool("registered", note.owner_registered)
        .bool("entry", note.owner_entry)
        .bool("owner_model", note.owner_model)
        .bool("detached", note.detached)
        .bool("arch", note.arch_pick)
        .str("lod", &format!("{:08x}", note.lod));
    j.finish()
}

/// The `spaceobj` record of an object the scene's object pass looked at
/// (`OracleOnEnqueue`): its id and kind, position, distance from the
/// camera, whether it is drawn, the render distance (-1: the port keeps
/// none) and its `LodPick`; `model` is the port's own (false: the object
/// has no model to draw).
#[must_use]
pub fn space_object_line(frame: u32, note: &crate::space_scene::SceneNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "spaceobj")
        .uint("id", note.id)
        .int("kind", note.kind);
    j.begin_array("pos");
    for v in note.pos {
        j.item_float(v);
    }
    j.end_array();
    j.begin_array("orient");
    for row in note.orient {
        for v in row {
            j.item_float(v);
        }
    }
    j.end_array();
    j.float("dist", note.dist)
        .bool("queued", note.queued)
        .float("render", -1.0)
        .float("lod", note.lod)
        .bool("model", note.model);
    // D1437: the cloak's instance value, as the C++ record's `ival`.
    if let Some(bits) = note.ival {
        j.uint("ival", bits);
    }
    j.finish()
}

/// The `objlight` record of a drawn object's lighting
/// (`OracleOnLighting`, PT15): its id, the radius its lights were
/// collected with, whether the effects' lights were among them, the
/// packed ambient and each light linked for it: type, diffuse colour,
/// position, direction, range and attenuation, as the device gets them:
/// taken into the camera's `view` (`SoftCameraRewriteLight`, which the
/// engine makes at the draw).
#[must_use]
pub fn object_light_line(
    frame: u32,
    id: u32,
    radius: f32,
    flag: bool,
    lighting: &neuron_client::engine::light::ModelLighting,
    view: &neuron_core::math::Transform,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "objlight")
        .uint("id", id)
        .float("radius", radius)
        .bool("flag", flag)
        .uint("ambient", lighting.ambient);
    device_lights(&mut j, lighting, view);
    j.finish()
}

/// The `lights` array of `objlight` and `roomobjlight`: each light linked
/// for the object as the device gets it, taken into the camera's `view`
/// (`SoftCameraRewriteLight`): type, diffuse colour, position, direction,
/// range and attenuation.
pub(crate) fn device_lights(
    j: &mut OracleJson,
    lighting: &neuron_client::engine::light::ModelLighting,
    view: &neuron_core::math::Transform,
) {
    j.begin_array("lights");
    for (_, data) in &lighting.lights {
        let w = neuron_client::engine::light::camera_rewrite(*data, view).0;
        let f = |i: usize| f32::from_bits(w[i]);
        j.begin_object_item();
        j.uint("type", w[0]);
        for (name, at) in [("diffuse", 1), ("pos", 13), ("dir", 16)] {
            j.begin_array(name);
            for i in at..at + 3 {
                j.item_float(f(i));
            }
            j.end_array();
        }
        j.float("range", f(19));
        j.begin_array("atten");
        for i in 21..24 {
            j.item_float(f(i));
        }
        j.end_array();
        j.end_object();
    }
    j.end_array();
}

/// The `band` record (D1724, PT42): one field's band after its update
/// ([`crate::environment::band::BandNote`]), as both clients write it.
#[must_use]
pub fn band_line(frame: u32, note: &crate::environment::band::BandNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "band")
        .uint("zone", note.zone)
        .uint(
            "points",
            u32::try_from(note.fades.len()).unwrap_or(u32::MAX),
        )
        .uint("parts", u32::try_from(note.parts).unwrap_or(u32::MAX))
        .bool("baked", note.baked)
        .float("half_height", note.half_height)
        .float_array("fade", &note.fade)
        .float_array("fades", &note.fades);
    j.begin_array("facing");
    for f in &note.facing {
        j.item_int(i32::from(*f));
    }
    j.end_array();
    j.float_array("side_a", &note.side_a)
        .float_array("side_b", &note.side_b)
        .float_array("bake", &note.bake)
        .uint("quads", note.quads);
    j.finish()
}

/// The `dynast` record (neb1 f364): one dynamic asteroid manager as its
/// update finds it ([`crate::environment::dynamic_asteroids::DynastNote`]),
/// as both clients write it; each rock is its flags, position, velocity,
/// pending speed change, rotation speed and pending rotation speed change,
/// an empty slot -1.
#[must_use]
pub fn dynast_line(frame: u32, note: &crate::environment::dynamic_asteroids::DynastNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "dynast")
        .uint("zone", note.zone)
        .float_array("centre", &note.centre)
        .bool("spawn", note.spawn)
        .float("dt", note.dt);
    j.begin_array("rocks");
    for rock in &note.rocks {
        match rock {
            None => {
                j.item_int(-1);
            }
            Some(rock) => {
                j.item_int(i32::from(rock.flags));
                for v in rock
                    .position
                    .iter()
                    .chain(&rock.velocity)
                    .chain(&rock.speed_change)
                    .chain(&rock.rot_speed)
                    .chain(&rock.rot_speed_change)
                {
                    j.item_float(*v);
                }
            }
        }
    }
    j.end_array();
    j.finish()
}

/// The port-only `dyncontact` trace (neb1 f296): one dynamic asteroid
/// manager's collision radii by slot and the contacts the last physics
/// step listed for its rocks (slot, other object's key, point, normal,
/// relative velocity).
#[must_use]
pub fn dyncontact_line(
    frame: u32,
    note: &crate::environment::dynamic_asteroids::DynastNote,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "dyncontact")
        .uint("zone", note.zone)
        .float_array("radii", &note.radii);
    j.begin_array("contacts");
    for c in &note.contacts {
        j.item_int(i32::try_from(c.slot).unwrap_or(i32::MAX));
        j.item_int(i32::try_from(c.other).unwrap_or(i32::MAX));
        for v in c.point.iter().chain(&c.normal).chain(&c.relative) {
            j.item_float(*v);
        }
    }
    j.end_array();
    // The other objects, in the contacts' order: kind, game id, archetype.
    j.begin_array("others");
    for c in &note.contacts {
        j.item_str_bytes(c.other_kind.as_bytes());
        j.item_uint(c.other_id);
        j.item_uint(c.other_archetype);
    }
    j.end_array();
    j.finish()
}

/// The `dynplace` record (neb1 f296): one `Place` of a dynamic asteroid
/// ([`crate::environment::dynamic_asteroids::DynplaceNote`]), as both
/// clients write it.
#[must_use]
pub fn dynplace_line(
    frame: u32,
    note: &crate::environment::dynamic_asteroids::DynplaceNote,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "dynplace")
        .float_array("at", &note.at)
        .float_array("target", &note.target)
        .float_array("current", &note.current)
        .float_array("ang_current", &note.ang_current)
        .float_array("ang_target", &note.ang_target);
    j.finish()
}

/// The `clouds` record (D1724): one `[Clouds]` of the field controller as
/// its draw leaves it ([`crate::environment::clouds::CloudsNote`]), as both
/// clients write it.
#[must_use]
pub fn clouds_line(frame: u32, note: &crate::environment::clouds::CloudsNote) -> String {
    let count = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "clouds")
        .uint("zone", note.zone)
        .int("index", count(note.index))
        .bool("built", true)
        .int("puffs", count(note.puffs))
        .int("budget", note.budget)
        .int("active", note.active)
        .float("fade", note.fade)
        .float("ahead", note.ahead)
        .float_array("centre", &note.centre)
        .float_array("pos", &note.pos)
        .float_array("keys", &note.keys)
        .int("hidden", count(note.hidden))
        .int("quads", count(note.quads));
    j.finish()
}

/// The port-only `bbdraw` record (D1724, PT42): one field's asteroid
/// billboards in the frame ([`crate::environment::billboard_draw::BillboardNote`]):
/// its zone, whether the block was placed, its texture (-1 before the
/// lookup, -2 for a shape not found), the rocks and the visible ones, the
/// triangles of each pass, `LIGHTING`, the lights taken and two colours.
#[must_use]
pub fn billboard_draw_line(
    frame: u32,
    note: &crate::environment::billboard_draw::BillboardNote,
) -> String {
    let mut j = OracleJson::new();
    let texture = match note.texture {
        None => -1,
        Some(None) => -2,
        Some(Some(t)) => i32::try_from(t).unwrap_or(i32::MAX),
    };
    j.uint("frame", frame)
        .str("rec", "bbdraw")
        .uint("zone", note.zone)
        .bool("placed", note.placed)
        .uint("gate", u32::from(note.gate))
        .float("distance", note.distance)
        .int("texture", texture)
        .uint("rocks", u32::try_from(note.rocks).unwrap_or(u32::MAX))
        .uint("visible", u32::try_from(note.visible).unwrap_or(u32::MAX))
        .uint("opaque", u32::try_from(note.opaque).unwrap_or(u32::MAX))
        .uint("blended", u32::try_from(note.blended).unwrap_or(u32::MAX))
        .bool("lit", note.lit)
        .uint("lights", u32::try_from(note.lights).unwrap_or(u32::MAX))
        .float_array("center", &note.center)
        .float_array("corner", &note.corner);
    j.finish()
}

/// The `bblight` record (D1724) `BillboardDraw` writes as a block's rocks
/// are drawn: its zone, `LIGHTING`, the five colours and the fog its
/// field's ambient pass set (`null` without one). None for a block that
/// draws nothing.
#[must_use]
pub fn billboard_light_line(
    frame: u32,
    note: &crate::environment::billboard_draw::BillboardNote,
) -> Option<String> {
    let (corners, fog) = note.light.as_ref()?;
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "bblight")
        .uint("zone", note.zone)
        .bool("lit", note.lit)
        .float_array("center", &note.center);
    for (name, corner) in ["corner0", "corner1", "corner2", "corner3"]
        .iter()
        .zip(corners)
    {
        j.float_array(name, corner);
    }
    match fog {
        Some(fog) => {
            j.begin_object("fog")
                .uint("color", fog.color)
                .float_array("range", &[fog.start, fog.end])
                .end_object();
        }
        None => {
            j.null("fog");
        }
    }
    Some(j.finish())
}

/// The `nebext` record (D1724) `OracleOnNebulaExterior` writes at the end
/// of each `FNebulaEffect::DrawBoltsPass`: the nebula's zone, its fade
/// (`+0x294`), the fill sheets' alphas (`null` when `DrawFogShell` drew
/// none: fully inside, or no fill shape), whether `NebulaDrawBolts` found
/// the zone in view, and each bolt it drew: its world position, radius and
/// alpha.
#[must_use]
pub fn nebula_exterior_line(
    frame: u32,
    note: &crate::environment::exterior::ExteriorNote,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "nebext")
        .uint("zone", note.zone)
        .float("fade", note.fade);
    match note.sheets {
        Some(faces) => {
            j.float_array("sheets", &faces);
        }
        None => {
            j.null("sheets");
        }
    }
    j.bool("in_view", note.in_view);
    j.begin_array("bolts");
    for (pos, radius, alpha) in &note.bolts {
        j.begin_object_item();
        j.float_array("pos", pos)
            .float("r", *radius)
            .float("a", *alpha);
        j.end_object();
    }
    j.end_array();
    j.finish()
}

/// The port-only `playership` record (no C++ counterpart; the comparison
/// skips it): what the space entry's player ship creation did, for
/// tracing a ship that has none of its mounted equipment (o1 at f10434).
#[must_use]
pub fn player_ship_line(frame: u32, note: &crate::receiver::PlayerShipNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "playership")
        .uint("id", note.id)
        .uint("arch", note.archetype)
        .bool("world", note.world)
        .str("error", note.error.as_deref().unwrap_or(""))
        .uint("items", u32::try_from(note.items).unwrap_or(u32::MAX))
        .uint("mounted", u32::try_from(note.mounted).unwrap_or(u32::MAX))
        .uint("lights", u32::try_from(note.lights).unwrap_or(u32::MAX));
    j.finish()
}

/// The `debrislife` record (PT48 remainder (1)), as the C++'s
/// `OracleOnDebrisLife` writes it: the event, the piece's make order,
/// `Slot178`'s radius and centre (not at the free), the death method, the
/// lifetimes, the countdown left and the +0xbc flag.
#[must_use]
pub fn debris_life_line(frame: u32, note: &crate::destruction::DebrisLifeNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "debrislife")
        .str("event", note.event)
        .uint("serial", note.serial);
    if let Some((radius, c)) = note.sphere {
        j.float("radius", radius)
            .float_array("center", &[c.x, c.y, c.z]);
    }
    j.int("method", note.method)
        .float("min", note.min)
        .float("max", note.max)
        .float("remaining", note.remaining)
        .bool("near", note.near);
    j.finish()
}

/// The `shatter` record of an `Action_Explode::Shatter`: the owner's id,
/// the pieces collected and, port-only, its items connected as it began
/// and the pieces with a radius above 0; then each piece's instance name,
/// archetype and radius, as the C++ writes them.
#[must_use]
pub fn shatter_line(frame: u32, note: &crate::explosion::ShatterNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "shatter")
        .uint("id", note.id)
        .uint(
            "connected",
            u32::try_from(note.connected).unwrap_or(u32::MAX),
        )
        .uint("pieces", u32::try_from(note.pieces).unwrap_or(u32::MAX))
        .uint(
            "with_radius",
            u32::try_from(note.with_radius).unwrap_or(u32::MAX),
        );
    j.begin_array("parts");
    for (name, arch, radius) in &note.parts {
        j.begin_object_item()
            .str_bytes("name", name)
            .uint("arch", *arch)
            .float("radius", *radius)
            .end_object();
    }
    j.end_array();
    j.finish()
}

/// The `eqflare` record (`CliEquipLightDrawFlare`, PT48) of a flare drawn:
/// its world position, the blink brightness and the cone's fade, the bulb
/// and glow colours and sizes.
#[must_use]
pub fn equip_flare_line(frame: u32, note: &crate::equip_light::FlareNote) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "eqflare")
        .float_array("pos", &note.pos)
        .float("brightness", note.brightness)
        .float("fade", note.fade)
        .float_array("bulb", &note.bulb)
        .float_array("glow", &note.glow)
        .float("bulb_size", note.bulb_size)
        .float("glow_size", note.glow_size);
    j.finish()
}

/// The `fxobj` record `OracleOnEffectWalk` writes for each particle effect
/// the effects' walk looks at (the combat scene's explosion, D2036): its
/// bucket and type, visual effect, local translation and engine index,
/// the visibility answer, the head's flags and the particle effect's
/// radius, run time left, flags and LOD blend.
#[must_use]
pub fn effect_walk_line(
    frame: u32,
    note: &neuron_client::render::effects::set::WalkNote,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "fxobj")
        .int("bucket", i32::try_from(note.bucket).unwrap_or(-1))
        .uint("type", u32::try_from(note.type_id).unwrap_or(u32::MAX))
        .str_bytes("vis", &note.vis);
    j.begin_array("pos");
    for v in note.pos {
        j.item_float(v);
    }
    j.end_array();
    j.int("instance", note.instance)
        .bool("visible", note.visible)
        .uint("flags", u32::from(note.flags))
        .float("radius", note.radius)
        .float("run_time", note.run_time)
        .uint("pflags", u32::from(note.pflags))
        .float("lod", note.lod);
    j.finish()
}

/// `OracleParticleDraw` (PT47): one `pfxdraw` record per particle draw of
/// a space scene or a room (D1716): the context, the primitive, the vertex and index counts,
/// the diffuse sums (alpha, red, green, blue), the positions' bounds and
/// the `SRCBLEND`, `DESTBLEND` and `ALPHABLENDENABLE` states.
#[must_use]
pub fn particle_draw_line(
    frame: u32,
    note: &neuron_client::render::particles::draw::DrawNote,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "pfxdraw")
        .uint("context", note.context)
        .uint("prim", note.prim)
        .uint("verts", note.verts)
        .uint("indices", note.indices);
    j.begin_array("sums");
    for v in note.sums {
        j.item_uint(v);
    }
    j.end_array();
    j.float_array("min", &note.min.map(f32::from_bits))
        .float_array("max", &note.max.map(f32::from_bits));
    j.begin_array("states");
    for v in note.states {
        j.item_int(v.cast_signed());
    }
    j.end_array();
    j.finish()
}

/// `OracleParticleRand`: the particle module's own random generator as
/// `frame` begins, a `pfxrand` record of `effects.jsonl` when it moved: the
/// numbers drawn since the run's start and the register. Every particle
/// draws from this one sequence, so the first frame whose count differs
/// between two runs is where their particles part.
#[must_use]
pub fn particle_rand_line(
    frame: u32,
    rand: &neuron_client::render::particles::rand::ParticleRand,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame)
        .str("rec", "pfxrand")
        .uint("draws", rand.counter)
        .uint("state", rand.state);
    j.finish()
}

#[cfg(test)]
mod tests {
    /// D1724: `nebext` names the zone, fade, sheets (or null), whether the
    /// zone was in view and each drawn bolt.
    #[test]
    fn a_nebula_exterior_line_writes_the_draw() {
        let note = crate::environment::exterior::ExteriorNote {
            zone: 5,
            fade: 0.0,
            sheets: None,
            in_view: true,
            bolts: vec![([1.0, 2.0, 3.0], 4.0, 0.5)],
        };
        let line = nebula_exterior_line(9, &note);
        assert!(
            line.starts_with(r#"{"frame":9,"rec":"nebext","zone":5,"fade":"#),
            "{line}"
        );
        assert!(
            line.contains(r#""sheets":null,"in_view":true,"bolts":[{"pos":["#),
            "{line}"
        );
    }

    /// D1724, PT42: `band` keeps the ring's state after its update, the
    /// facing flags as 0 and 1.
    #[test]
    fn a_band_line_writes_the_note() {
        let note = crate::environment::band::BandNote {
            zone: 4,
            parts: 2,
            baked: false,
            half_height: 3000.0,
            fade: [1.0, 2.0, 3.0, 4.0],
            fades: vec![1.0, 0.0],
            facing: vec![true, false],
            side_a: [1.0; 3],
            side_b: [0.2; 3],
            bake: Vec::new(),
            quads: 5,
        };
        let line = band_line(2, &note);
        assert!(
            line.starts_with(
                r#"{"frame":2,"rec":"band","zone":4,"points":2,"parts":2,"baked":false,"half_height":"453b8000","#
            ),
            "{line}"
        );
        assert!(line.contains(r#""facing":[1,0],"#), "{line}");
        assert!(line.ends_with(r#""bake":[],"quads":5}"#), "{line}");
    }

    /// `bblight` in the C++ writer's field order.
    #[test]
    fn a_billboard_light_line_writes_the_colours_and_the_fog() {
        let mut note = crate::environment::billboard_draw::BillboardNote {
            zone: 7,
            placed: true,
            gate: 0,
            distance: 10.0,
            texture: Some(Some(1)),
            rocks: 1,
            visible: 1,
            opaque: 1,
            blended: 0,
            lit: true,
            lights: 0,
            center: [1.0, 0.0, 0.5],
            corner: [0.0; 3],
            light: Some(([[0.0; 3]; 4], None)),
        };
        let zero = r#"["00000000","00000000","00000000"]"#;
        let head = format!(
            r#"{{"frame":3,"rec":"bblight","zone":7,"lit":true,"center":["3f800000","00000000","3f000000"],"corner0":{zero},"corner1":{zero},"corner2":{zero},"corner3":{zero},"fog":"#
        );
        assert_eq!(
            billboard_light_line(3, &note),
            Some(format!("{head}null}}"))
        );
        note.light = Some((
            [[0.0; 3]; 4],
            Some(neuron_client::engine::light::ModelFog {
                color: 0xff00_0001,
                start: 0.0,
                end: 1.0,
            }),
        ));
        assert_eq!(
            billboard_light_line(3, &note),
            Some(format!(
                r#"{head}{{"color":4278190081,"range":["00000000","3f800000"]}}}}"#
            ))
        );
    }

    /// D1724, PT42: `bbdraw` keeps the block's state, its texture (-2 for
    /// a shape not found) and the triangles of each pass.
    #[test]
    fn a_billboard_draw_line_writes_the_note() {
        let note = crate::environment::billboard_draw::BillboardNote {
            zone: 7,
            placed: true,
            gate: 0,
            distance: 10.0,
            texture: Some(None),
            rocks: 30,
            visible: 12,
            opaque: 0,
            blended: 0,
            lit: true,
            lights: 1,
            center: [0.5, 0.25, 1.0],
            corner: [0.0; 3],
            light: None,
        };
        assert_eq!(billboard_light_line(3, &note), None, "not drawn");
        let line = billboard_draw_line(3, &note);
        assert!(
            line.starts_with(
                r#"{"frame":3,"rec":"bbdraw","zone":7,"placed":true,"gate":0,"distance":"41200000","texture":-2,"rocks":30,"visible":12,"opaque":0,"blended":0,"lit":true,"lights":1,"center":["#
            ),
            "{line}"
        );
    }

    use super::*;

    /// PT47: a `pfxdraw` record carries the note's fields, the bounds as
    /// float bits and the states signed.
    #[test]
    fn a_particle_draw_line_writes_the_note() {
        let note = neuron_client::render::particles::draw::DrawNote {
            context: 0,
            prim: 4,
            verts: 8,
            indices: 12,
            sums: [510, 255, 0, 1],
            min: [1.0f32.to_bits(), 0, 0],
            max: [2.0f32.to_bits(), 0, 0],
            states: [5, 2, 1],
        };
        assert_eq!(
            particle_draw_line(7, &note),
            r#"{"frame":7,"rec":"pfxdraw","context":0,"prim":4,"verts":8,"indices":12,"sums":[510,255,0,1],"min":["3f800000","00000000","00000000"],"max":["40000000","00000000","00000000"],"states":[5,2,1]}"#
        );
    }
    /// `pfxrand` in the C++ writer's field order, after three draws.
    #[test]
    fn a_particle_rand_line_writes_the_draws_and_the_register() {
        let mut rand = neuron_client::render::particles::rand::ParticleRand::default();
        for _ in 0..3 {
            let _ = rand.next_unit();
        }
        assert_eq!(
            particle_rand_line(9, &rand),
            format!(
                r#"{{"frame":9,"rec":"pfxrand","draws":3,"state":{}}}"#,
                rand.state
            )
        );
    }
    use neuron_client::engine::light::{D3dLight, ModelLighting};

    /// The port-only `playership` record: the creation's outcome, counts
    /// and spawn error.
    #[test]
    fn a_player_ship_line_writes_the_creation() {
        let note = crate::receiver::PlayerShipNote {
            id: 11,
            archetype: 2_151_746_432,
            world: true,
            error: Some("Taken".into()),
            items: 18,
            mounted: 12,
            lights: 4,
        };
        assert_eq!(
            player_ship_line(10434, &note),
            r#"{"frame":10434,"rec":"playership","id":11,"arch":2151746432,"world":true,"error":"Taken","items":18,"mounted":12,"lights":4}"#
        );
    }

    /// The port-only `shatter` record: the owner, its connected items and
    /// the pieces with and without a radius.
    #[test]
    fn a_shatter_line_writes_the_counts() {
        let note = crate::explosion::ShatterNote {
            id: 19,
            connected: 8,
            pieces: 2,
            with_radius: 1,
            parts: vec![(b"Rh_tail_lod1".to_vec(), 7, 2.5), (Vec::new(), 0, 0.0)],
        };
        assert_eq!(
            shatter_line(11989, &note),
            r#"{"frame":11989,"rec":"shatter","id":19,"connected":8,"pieces":2,"with_radius":1,"parts":[{"name":"Rh_tail_lod1","arch":7,"radius":"40200000"},{"name":"","arch":0,"radius":"00000000"}]}"#
        );
    }

    /// `objlight` (PT15): the packed ambient and each linked light's
    /// type, diffuse colour, position, direction, range and attenuation,
    /// in the view (an identity view stores the direction's Z negated
    /// twice, as a negative zero here).
    #[test]
    fn an_object_light_line_writes_its_lights() {
        let light = D3dLight {
            kind: 3,
            diffuse: [1.0, 0.5, 0.25, 1.0],
            direction: [0.0, -1.0, 0.0],
            range: 120_000.0,
            attenuation: [1.0, 0.0, 0.0],
            ..D3dLight::default()
        };
        let lighting = ModelLighting {
            ambient: 0xff20_3040,
            lights: vec![(7, light.to_data())],
            fog: None,
            unlit: false,
        };
        assert_eq!(
            object_light_line(
                12,
                25,
                50.0,
                false,
                &lighting,
                &neuron_core::math::Transform::IDENTITY
            ),
            r#"{"frame":12,"rec":"objlight","id":25,"radius":"42480000","flag":false,"ambient":4280299584,"lights":[{"type":3,"diffuse":["3f800000","3f000000","3e800000"],"pos":["00000000","00000000","00000000"],"dir":["00000000","bf800000","80000000"],"range":"47ea6000","atten":["3f800000","00000000","00000000"]}]}"#
        );
    }

    /// `eqflare` (PT48): a flare's position, brightness and fade, its
    /// bulb and glow colours and sizes.
    #[test]
    fn an_equip_flare_line_writes_the_flare() {
        let note = crate::equip_light::FlareNote {
            pos: [1.0, 2.0, 0.5],
            brightness: 1.0,
            fade: 0.5,
            bulb: [1.0, 0.0, 0.0],
            glow: [0.5, 0.0, 0.0],
            bulb_size: 2.0,
            glow_size: 4.0,
        };
        assert_eq!(
            equip_flare_line(1918, &note),
            r#"{"frame":1918,"rec":"eqflare","pos":["3f800000","40000000","3f000000"],"brightness":"3f800000","fade":"3f000000","bulb":["3f800000","00000000","00000000"],"glow":["3f000000","00000000","00000000"],"bulb_size":"40000000","glow_size":"40800000"}"#
        );
    }

    /// `nebulaupdate` (PT10): the camera's position as hex words, its
    /// cut and `dt`, as `OracleOnNebulaUpdate` writes them.
    #[test]
    fn a_nebula_update_line_writes_the_camera_cut_and_dt() {
        assert_eq!(
            nebula_update_line(11040, [1.0, -2.0, 0.5], true, 1.0 / 30.0),
            r#"{"frame":11040,"rec":"nebulaupdate","camera":["3f800000","c0000000","3f000000"],"cut":true,"dt":"3d088889"}"#
        );
    }

    /// `dynast`: the centre, the spawn flag and the frame time, then each
    /// slot as -1 or its flags, position and velocity.
    #[test]
    fn the_dynast_record_lists_each_slot() {
        let note = crate::environment::dynamic_asteroids::DynastNote {
            zone: 9,
            centre: [1.0, 2.0, 3.0],
            spawn: true,
            dt: 0.5,
            rocks: vec![
                None,
                Some(crate::environment::dynamic_asteroids::RockNote {
                    flags: 3,
                    position: [4.0, 5.0, 6.0],
                    velocity: [0.0, -1.0, 0.25],
                    speed_change: [0.0; 3],
                    rot_speed: [0.0; 3],
                    rot_speed_change: [0.0; 3],
                }),
            ],
            places: Vec::new(),
            radii: Vec::new(),
            contacts: Vec::new(),
        };
        let line = dynast_line(7, &note);
        assert!(
            line.starts_with(r#"{"frame":7,"rec":"dynast","zone":9,"centre":["#),
            "{line}"
        );
        assert!(line.contains(r#""spawn":true"#), "{line}");
        assert!(line.contains(r#""rocks":[-1,3,"#), "{line}");
    }
}
