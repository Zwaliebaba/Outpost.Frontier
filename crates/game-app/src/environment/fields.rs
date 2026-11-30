//! The star system's nebulae as fields (`star_sys.cpp`'s
//! `StarSysFindNebula`, `cli_nebula.cpp`'s `ZoneExteriorFactor`,
//! `space_scene_obj_draw.cpp`'s `SelectFieldControllers` and the
//! `GetSpaceField*` answers; work package P5.8): which nebula a point is
//! in and how deep, and which one controls the camera's frame.
//!
//! A nebula's fog far distance (`+0x2b0`) is the fog update's
//! (`NebulaUpdateFog`, with the exclusion zones), which is not ported yet:
//! [`SpaceNebula::fog_far`] holds what the caller set.

use game_sim::data::DataSource;
use game_sim::data::universe::Universe;
use game_sim::data::zone::Zone;
use neuron_core::diag::{self, DumpFlags};
use neuron_core::id::create_id;
use neuron_core::math::Vector;

use super::nebula::NebulaFile;
use crate::star_system::StarSystemFile;

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// A nebula of the star system (`StarSysNebulaList`): its zone, its fog
/// and its fog far distance.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceNebula {
    /// The zone it fills.
    pub zone: Zone,
    /// `+0x298`: the fog's `distance`.
    pub fog_distance: f32,
    /// `+0x29c`: the fog's `near`.
    pub fog_near: f32,
    /// `+0x2b0`: the fog far distance (`GetFloat2B0`).
    pub fog_far: f32,
}

impl SpaceNebula {
    /// `ZoneExteriorFactor(pos)`: 0 outside the zone's bounding sphere or
    /// beyond its surface, 1 near its centre or deeper than the fog
    /// distance, else the depth over the fog distance.
    #[must_use]
    pub fn zone_exterior_factor(&self, pos: [f32; 3]) -> f32 {
        let z = &self.zone;
        let d = [
            r(e(pos[0]) - e(z.pos.x)),
            r(e(pos[1]) - e(z.pos.y)),
            r(e(pos[2]) - e(z.pos.z)),
        ];
        let radius = e(z.radius());
        let dist_sq = r((e(d[0]) * e(d[0]) + e(d[2]) * e(d[2])) + e(d[1]) * e(d[1]));
        if e(dist_sq) > radius * radius {
            return 0.0;
        }
        if e(dist_sq) < 0.1 {
            return 1.0;
        }
        let dist = e(dist_sq).sqrt();
        let dist_f = r(dist);
        let inv = 1.0 / dist;
        let dir = Vector {
            x: r(e(d[0]) * inv),
            y: r(e(d[1]) * inv),
            z: r(e(d[2]) * inv),
        };
        let edge = e(r(z.radius_along(dir))) - e(dist_f);
        let edge_f = r(edge);
        if edge < 0.0 {
            return 0.0;
        }
        if edge_f > self.fog_distance {
            return 1.0;
        }
        r(e(edge_f) / e(self.fog_distance))
    }
}

/// `StarSysLoadIni`'s nebulae (`G_Nebulae`): one per `[Nebula]` that
/// names a file, in the file's order, each with the zone `FNebulaEffect::Load`
/// finds by name (`get_zone`) and its file's fog. A nebula whose zone is
/// missing is reported and left out (D1704).
#[must_use]
pub fn system_nebulae(
    universe: &Universe,
    file: &StarSystemFile,
    source: &dyn DataSource,
) -> Vec<SpaceNebula> {
    let mut out = Vec::new();
    for n in &file.nebulae {
        let shown = String::from_utf8_lossy(&n.zone).into_owned();
        let Some(zone) = universe.zones.get(&create_id(&n.zone)) else {
            diag::dump(
                DumpFlags::WARNING,
                &format!("Common\\Systems.cpp(3228) : *** WARNING: get_zone({shown}) failed"),
            );
            diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "Client\\Space\\Nebula.cpp(494) : *** ERROR: Nebula linked to missing Zone ({shown})"
                ),
            );
            continue;
        };
        let nebula = NebulaFile::load(source, &n.file);
        out.push(SpaceNebula {
            zone: zone.clone(),
            fog_distance: nebula.fog.distance,
            fog_near: nebula.fog.near,
            fog_far: 0.0,
        });
    }
    out
}

/// The game options the fields read: `[EFFECTS]` (0x25) and `NEBULA`
/// (0x27).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldOptions {
    /// `[EFFECTS]`.
    pub effects: bool,
    /// `NEBULA`.
    pub nebula: bool,
}

/// `StarSysFindNebula(pos, &factor, hint)`: with both options on, the hint
/// when the point is in it, else the first nebula of the list it is in,
/// with its exterior factor; none (factor 0) otherwise.
#[must_use]
pub fn find_nebula(
    nebulae: &[SpaceNebula],
    options: FieldOptions,
    pos: [f32; 3],
    hint: Option<usize>,
) -> (Option<usize>, f32) {
    if options.effects && options.nebula {
        if let Some(h) = hint.filter(|&h| h < nebulae.len()) {
            let factor = nebulae[h].zone_exterior_factor(pos);
            if factor > 0.0 {
                return (Some(h), factor);
            }
        }
        for (i, n) in nebulae.iter().enumerate() {
            let factor = n.zone_exterior_factor(pos);
            if factor > 0.0 {
                return (Some(i), factor);
            }
        }
    }
    (None, 0.0)
}

/// The field controller of the camera's frame (`G_FieldController`,
/// `G_FieldEnclosure`, `G_FieldRadiusSq`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpaceFields {
    /// `GetSpaceFieldController`: the controlling nebula.
    pub controller: Option<usize>,
    /// `GetSpaceFieldEnclosure`: 0 outside, 1 partly inside, 2 fully
    /// inside.
    pub enclosure: i32,
    /// `GetSpaceFieldRadiusSq`: the controller's fog far distance squared
    /// once the camera is in it.
    pub radius_sq: f32,
}

/// `SelectFieldControllers`: the camera's field controller among the
/// nebulae, and the others with their scores in the order the reference
/// queues them for the far pass (`PushNebulaZItem`; a nebula that fully
/// encloses the camera empties the queue).
///
/// With both options on, each nebula is scored by how far the camera is
/// beyond its zone along the line to its centre (squared, 0 when inside;
/// the distance by the reference's one-step inverse square root). The
/// first that fully encloses the camera controls it at level 2; one that
/// partly does takes over at level 1 until another fully does; otherwise
/// the nearest within the draw range controls it at level 0.
#[must_use]
pub fn select_field_controllers(
    nebulae: &[SpaceNebula],
    options: FieldOptions,
    camera: [f32; 3],
    draw_range: f32,
) -> (SpaceFields, Vec<(f32, usize)>) {
    let mut fields = SpaceFields::default();
    let mut queue = Vec::new();
    let mut best = r(e(draw_range) * e(draw_range));
    if !options.effects || !options.nebula {
        return (fields, queue);
    }
    for (i, n) in nebulae.iter().enumerate() {
        let z = &n.zone;
        let dz = e(z.pos.z) - e(camera[2]);
        let dy = e(z.pos.y) - e(camera[1]);
        let dx = e(z.pos.x) - e(camera[0]);
        let sum = dx * dx + dy * dy + dz * dz;
        let sum_f = r(sum);
        let estimate = f32::from_bits(
            0x5f37_59dfu32.wrapping_sub(
                sum_f
                    .to_bits()
                    .cast_signed()
                    .wrapping_shr(1)
                    .cast_unsigned(),
            ),
        );
        let newton = (1.5 - e(estimate) * e(estimate) * sum * 0.5) * e(estimate);
        let dist = r(newton * sum);
        let inv = r(1.0 / e(dist));
        let dir = Vector {
            x: r(e(inv) * dx),
            y: r(e(inv) * dy),
            z: r(e(inv) * dz),
        };
        let hit = r(z.radius_along(dir));
        let score = if dist <= hit {
            0.0
        } else {
            let beyond = e(dist) - e(hit);
            r(beyond * beyond)
        };
        if fields.enclosure != 0 {
            queue.push((score, i));
            continue;
        }
        let enclose = n.zone_exterior_factor(camera);
        if enclose >= 1.0 {
            fields.enclosure = 2;
            fields.controller = Some(i);
            fields.radius_sq = r(e(n.fog_far) * e(n.fog_far));
            queue.clear();
            return (fields, queue);
        }
        if enclose > 0.0 {
            if let Some(c) = fields.controller {
                queue.push((best, c));
            }
            fields.enclosure = 1;
            fields.controller = Some(i);
            fields.radius_sq = r(e(n.fog_far) * e(n.fog_far));
            continue;
        }
        if score >= best || score.is_nan() || best.is_nan() {
            queue.push((score, i));
            continue;
        }
        if let Some(c) = fields.controller {
            queue.push((best, c));
        }
        best = score;
        fields.controller = Some(i);
    }
    (fields, queue)
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_sim::data::zone::ZoneShape;

    fn sphere(at: [f32; 3], radius: f32) -> SpaceNebula {
        let mut zone = Zone::new(0);
        zone.shape = ZoneShape::Sphere;
        zone.pos = Vector {
            x: at[0],
            y: at[1],
            z: at[2],
        };
        zone.size = Vector {
            x: radius,
            y: radius,
            z: radius,
        };
        SpaceNebula {
            zone,
            fog_distance: 100.0,
            fog_near: 0.0,
            fog_far: 50.0,
        }
    }

    const ON: FieldOptions = FieldOptions {
        effects: true,
        nebula: true,
    };

    #[test]
    fn the_exterior_factor_ramps_over_the_fog_distance() {
        let n = sphere([0.0; 3], 1000.0);
        assert_eq!(n.zone_exterior_factor([0.0; 3]), 1.0, "at the centre");
        assert_eq!(n.zone_exterior_factor([950.0, 0.0, 0.0]), 0.5);
        assert_eq!(
            n.zone_exterior_factor([500.0, 0.0, 0.0]),
            1.0,
            "deep inside"
        );
        assert_eq!(n.zone_exterior_factor([1001.0, 0.0, 0.0]), 0.0, "outside");
    }

    #[test]
    fn a_point_finds_the_hint_first_then_the_list_order() {
        let list = [sphere([0.0; 3], 1000.0), sphere([500.0, 0.0, 0.0], 1000.0)];
        assert_eq!(find_nebula(&list, ON, [400.0, 0.0, 0.0], None).0, Some(0));
        assert_eq!(
            find_nebula(&list, ON, [400.0, 0.0, 0.0], Some(1)).0,
            Some(1)
        );
        let off = FieldOptions {
            effects: true,
            nebula: false,
        };
        assert_eq!(find_nebula(&list, off, [0.0; 3], None), (None, 0.0));
    }

    #[test]
    fn the_enclosing_nebula_controls_and_the_others_queue() {
        let list = [
            sphere([5000.0, 0.0, 0.0], 1000.0),
            sphere([0.0; 3], 1000.0),
            sphere([9000.0, 0.0, 0.0], 1000.0),
        ];
        let (f, queue) = select_field_controllers(&list, ON, [0.0; 3], 20_000.0);
        assert_eq!(
            (f.controller, f.enclosure, f.radius_sq),
            (Some(1), 2, 2500.0)
        );
        assert!(queue.is_empty(), "full enclosure empties the queue");
        // Outside every zone the nearest controls at level 0.
        let (f, queue) = select_field_controllers(&list, ON, [3000.0, 0.0, 0.0], 20_000.0);
        assert_eq!((f.controller, f.enclosure), (Some(0), 0));
        assert_eq!(queue.len(), 2);
    }
}
