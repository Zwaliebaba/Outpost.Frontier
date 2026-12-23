//! The tractor beam (`cli_tractor_beam.cpp`; work package P5.6, PT110): the
//! effect the tractor's wrapper starts when the tractor switches on
//! ([`crate::equip_fx`]). For every arm that reaches for loot it draws a
//! jittered line from the ship's tractor to the arm's tip, and once the tip
//! is inside the loot's sphere five sparks that close around it.
//!
//! The lines draw their jitter from the client's shared `rand` in the draw
//! phase, after the scene's own. The port makes their quads as the frame's
//! draw is prepared ([`beam`]) and draws them with the effects
//! ([`draw`]).

use game_sim::ai::dock::look_matrix_yup;
use game_sim::equip::{EquipKind, SubObjId};
use game_sim::object::{ObjHandle, World};
use neuron_client::engine::SceneImmediate;
use neuron_client::render::ff::device::Backend;
use neuron_client::ui::immediate::capability;
use neuron_client::ui::win3d_immediate::{FuzzyLine, FuzzyQuad};
use neuron_core::math::{Vector, transform_matrix};
use neuron_core::rng::CrtRand;

/// The shape whose texture the lines have (`G_EffectShapeDB.Find("line")`).
pub const LINE_SHAPE: &[u8] = b"line";

/// The straight beam's width.
const BEAM_WIDTH: f32 = 5.0;
/// The lines' jitter over their width.
const LINE_JITTER: f32 = 0.2;
/// The part of the loot's radius the beam stops at.
const LOOT_RADIUS_SCALE: f64 = 0.2;
/// The end's jitter.
const END_JITTER: f32 = 0.5;
/// 0.8 pi as the reference stores it.
const SPARK_SPREAD: f64 = 2.513_274_192_810_058_6;
/// How far the sparks' centre is back along the beam.
const SPARK_PULL_BACK: f32 = 0.3;
/// 2 pi.
const TWO_PI: f32 = core::f32::consts::TAU;
/// The most arms drawn before the loop stops (`JG 0xa`: eleven are).
const MOST_DRAWN: usize = 10;
/// The sparks of an arm.
const SPARKS: usize = 5;

/// A beam's lines of one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct BeamDraw {
    /// The tractor companion's colour.
    pub color: [f32; 3],
    /// Each line's quads, in the draw's order.
    pub lines: Vec<Vec<FuzzyQuad>>,
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `RandomScaled`: `rand() * scale / 32767`, unrounded.
fn random_scaled(scale: f32, rand: &mut CrtRand) -> f64 {
    f64::from(rand.rand()) * e(scale) * e(1.0 / 32767.0)
}

/// `(y*y + z*z) + x*x`, unrounded.
fn length_sq(v: [f32; 3]) -> f64 {
    e(v[1]) * e(v[1]) + e(v[2]) * e(v[2]) + e(v[0]) * e(v[0])
}

/// The companion's colour bytes over 255 (`CliTractorBeamInit`).
#[must_use]
pub fn beam_color(bytes: [u8; 3]) -> [f32; 3] {
    bytes.map(|b| f32::from(b) * (1.0 / 255.0))
}

/// `FCliTractorBeam::BuildGeometry` of the tractor `id` of the ship `h`,
/// seen from `eye`: `None` when the tractor does not work.
#[must_use]
pub fn beam(
    world: &World,
    h: ObjHandle,
    id: SubObjId,
    color: [f32; 3],
    eye: [f32; 3],
    rand: &mut CrtRand,
) -> Option<BeamDraw> {
    let eq = world.get(h)?.equipped.as_deref()?;
    let equip = eq.equipment.by_id(id)?;
    if !equip.is_functioning(eq.weapons_offline) {
        return None;
    }
    let EquipKind::Tractor(tractor) = &equip.kind else {
        return None;
    };
    let source = world.tractor_source_pos(h, id)?;
    let mut line = FuzzyLine {
        eye,
        color,
        jitter_scale: LINE_JITTER,
        side_scale: 1.0,
        // The shape's; only its being there matters for the quads.
        texture: Some(0),
        ..FuzzyLine::default()
    };
    let mut lines = Vec::new();
    let mut drawn = 0;
    for arm in &tractor.arms {
        if drawn > MOST_DRAWN {
            break;
        }
        let Some((loot, loot_pos)) = arm
            .target
            .and_then(|l| world.get(l).map(|o| (l, o.engine.position)))
        else {
            continue;
        };
        let tip = arm.tip_pos(source, Some(loot_pos));
        let to_tip = [tip.x - source.x, tip.y - source.y, tip.z - source.z];
        let tip_distance = r(length_sq(to_tip).sqrt());
        let inv = 1.0 / e(tip_distance);
        let tip_dir = to_tip.map(|v| r(e(v) * inv));
        let to_loot = [
            loot_pos.x - source.x,
            loot_pos.y - source.y,
            loot_pos.z - source.z,
        ];
        let loot_distance_sq = length_sq(to_loot);
        let loot_distance = r(loot_distance_sq.sqrt());
        let radius = r(e(world.physical_radius_r(loot).0) * LOOT_RADIUS_SCALE);
        let reach = loot_distance - radius;
        let excess = tip_distance - reach;
        // The tip is inside the loot's shell: the beam ends on it.
        let inside = excess > 0.0;
        let mut end = [tip.x, tip.y, tip.z];
        if inside {
            let (mut x, mut y, mut z) = (to_loot[0], to_loot[1], e(to_loot[2]));
            if loot_distance_sq != 0.0 {
                let scale = e(reach) / loot_distance_sq.sqrt();
                x = r(e(to_loot[0]) * scale);
                y = r(e(to_loot[1]) * scale);
                z = e(to_loot[2]) * scale;
            }
            end = [x + source.x, y + source.y, r(z + e(source.z))];
        }
        let jitter_y = r(random_scaled(END_JITTER, rand));
        let jitter_x = random_scaled(END_JITTER, rand);
        end[0] = r(e(end[0]) + jitter_x);
        end[1] += jitter_y;
        line.curved = false;
        line.start = [source.x, source.y, source.z];
        line.end = end;
        line.width = BEAM_WIDTH;
        lines.push(line.quads(rand));
        if inside {
            let spread = r(e(excess) / e(radius) * SPARK_SPREAD);
            let look = look_matrix_yup(Vector::new(to_loot[0], to_loot[1], to_loot[2]));
            let centre = [
                r(e(loot_pos.x) - e(tip_dir[0]) * e(SPARK_PULL_BACK)),
                r(e(loot_pos.y) - e(tip_dir[1]) * e(SPARK_PULL_BACK)),
                loot_pos.z - tip_dir[2] * SPARK_PULL_BACK,
            ];
            let sin_spread = e(spread).sin();
            let cos_spread = r(e(spread).cos());
            for _ in 0..SPARKS {
                let theta = random_scaled(TWO_PI, rand);
                let cone = Vector::new(
                    r(theta.cos() * sin_spread),
                    r(theta.sin() * sin_spread),
                    cos_spread,
                );
                let local = transform_matrix(&look, cone);
                line.end = [
                    local.x + centre[0],
                    local.y + centre[1],
                    local.z + centre[2],
                ];
                line.control = centre;
                line.start = end;
                line.width = 1.0;
                line.curved = true;
                lines.push(line.quads(rand));
            }
        }
        drawn += 1;
    }
    Some(BeamDraw { color, lines })
}

/// The beams' draw (`BuildGeometry`'s state around its lines), the camera
/// already applied; `texture` is the line shape's frame 0.
pub fn draw<B: Backend>(im: &mut SceneImmediate<'_, B>, beams: &[BeamDraw], texture: u32) {
    for beam in beams {
        im.set_depth_write(false);
        im.disable(capability::CULL_FACE);
        for quads in &beam.lines {
            im.fuzzy_quads(texture, beam.color, quads);
        }
        im.set_depth_write(true);
        im.enable(capability::CULL_FACE);
        im.disable(capability::BLEND);
    }
}
