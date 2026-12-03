use neuron_client::engine::ViewCamera;

use super::*;

const ARCH: &[u8] = b"[star]
nickname = sun_a
lens_flare = flare_a
lens_glow = glow_a
spines = spines_a
intensity_fade_in = 0
intensity_fade_out = 0
zone_occlusion_fade_in = 1
zone_occlusion_fade_out = 1
radius = 3000

[lens_glow]
nickname = glow_a
shape = glow_shape
radius_scale = 3
inner_color = 1, 0.5, 0
outer_color = 0, 0.5, 1
glow_fade_in_seconds = 0.5
glow_fade_out_seconds = 0.25
interior_tween = 0.25
max_LOD = 4.9

[lens_flare]
nickname = flare_a
bead = 0.5, 1, 1, 1, 1, 0.5
bead = -0.25, 2, 1, 0, 0, 1
min_radius = 10
shape = flare_shape

[spines]
nickname = spines_a
radius_scale = 2
shape = spine_shape
spine = 4, 0.5, 1, 1, 1, 0, 0, 0, 1
spine = 6, 0.25, 1, 1, 1, 0, 0, 0, 1
";

fn loaded() -> SunEffect {
    let mut sun = SunEffect::default();
    sun.load(ARCH, b"SUN_A");
    sun
}

#[test]
fn a_star_loads_its_glow_flare_spines_and_fades() {
    let sun = loaded();
    let g = &sun.glow;
    assert_eq!(g.shape, b"glow_shape");
    assert_eq!(g.radius_scale, 3.0);
    assert_eq!(g.center_color, [1.0, 0.5, 0.0]);
    assert_eq!(g.outer_color, [0.0, 0.5, 1.0]);
    assert_eq!(g.mid_color, [0.75, 0.5, 0.25]);
    assert_eq!((g.fade_in, g.fade_out, g.max_lod), (0.5, 0.25, 4));
    assert_eq!(sun.flare.beads.len(), 2);
    assert_eq!(sun.flare.beads[1], [-0.25, 2.0, 1.0, 0.0, 0.0, 1.0]);
    assert_eq!((sun.flare.min_radius, sun.flare.max_radius), (10.0, 800.0));
    assert_eq!(sun.spines.spines.len(), 2);
    // Lengths and widths scaled; the angles spread from 0 by pi.
    assert_eq!(sun.spines.spines[0][..4], [1.0, 0.0, 8.0, 1.0]);
    assert!((sun.spines.spines[1][0] + 1.0).abs() < 1e-6);
    assert_eq!(sun.spines.spines[1][2..4], [12.0, 0.5]);
    // `intensity_fade_*` 0 become tiny, then the zone lines overwrite them
    // (the reference's stores), and the zone fades keep their defaults.
    assert_eq!((sun.intensity_fade_in, sun.intensity_fade_out), (1.0, 1.0));
    assert_eq!((sun.zone_fade_in, sun.zone_fade_out), (2.0, 2.0));
}

#[test]
fn the_corona_is_baked_around_the_centre() {
    let g = loaded().glow;
    assert_eq!(g.ring[0].uv, [0.5, 0.5]);
    assert_eq!(g.ring[1].offset, [1.0, -0.0]);
    assert_eq!(g.ring[1].uv, [1.0, 0.5]);
    // Slot 4 is 90 degrees on, toward -y.
    assert!(g.ring[4].offset[0].abs() < 1e-6 && (g.ring[4].offset[1] + 1.0).abs() < 1e-6);
    // The middle ring a quarter of the way out.
    assert_eq!(g.mid[0].offset, [0.25, 0.0]);
    assert_eq!(g.mid[0].uv, [0.625, 0.5]);
    assert!(g.ring.iter().chain(&g.mid).all(|s| s.alpha == 1.0));
}

#[test]
fn the_corona_factor_weighs_the_rings_by_level() {
    let mut g = loaded().glow;
    g.ring[0].alpha = 1.0;
    for s in &mut g.ring[1..] {
        s.alpha = 0.5;
    }
    for s in &mut g.mid {
        s.alpha = 0.0;
    }
    assert_eq!(g.corona_factor(), 1.0);
    g.lod = 2;
    assert!((g.corona_factor() - 0.6).abs() < 1e-6);
    g.lod = 3;
    assert!((g.corona_factor() - (0.1 + 0.9 * 0.25)).abs() < 1e-6);
}

#[test]
fn quality_drops_levels_of_detail() {
    assert_eq!(sun_effect_quality(1.0), 1.0);
    assert!((sun_effect_quality(0.5) - 0.666_665).abs() < 1e-6);
    let mut sun = loaded();
    sun.apply_quality(0.0);
    assert_eq!(sun.glow.lod_drop, 4);
    sun.apply_quality(1.0);
    assert_eq!(sun.glow.lod_drop, 0);
}

#[test]
fn intensity_steps_toward_what_the_corona_shows() {
    let mut sun = loaded();
    sun.hidden = 1.0;
    sun.update_intensity(0.25);
    assert_eq!(sun.intensity, 0.75);
    sun.update_intensity(1.0);
    assert_eq!(sun.intensity, 0.0);
}

fn shape() -> Option<StarShape> {
    Some(StarShape {
        texture: 7,
        uv: [0.0, 0.0, 1.0, 1.0],
        has_alpha: false,
    })
}

fn draw(sun: &mut SunEffect, blocked: bool, zone: f32) -> Vec<ScreenBatch> {
    let mut camera = ViewCamera::new((640, 480), 35.0, 0.25, 1_000_000.0);
    let mut rays = |_from: Vector, _to: Vector| {
        if blocked {
            vec![SunRayHit {
                object: 5,
                shield: false,
                position: Vector::new(0.0, 0.0, -100.0),
                radius: 50.0,
            }]
        } else {
            Vec::new()
        }
    };
    let mut world = SunWorld {
        position: [0.0, 0.0, -100_000.0],
        radius: 3000.0,
        zone_target: zone,
        rays: &mut rays,
        excluded: [Some(1), None],
        corona_shape: shape(),
    };
    sun.draw(&mut camera, &mut world)
}

#[test]
fn a_sun_ahead_draws_its_corona_and_fades_with_what_blocks_it() {
    let mut sun = loaded();
    sun.apply_quality(1.0);
    sun.update_intensity(0.1);
    let batches = draw(&mut sun, false, 0.0);
    assert!((sun.screen[0] - 320.0).abs() < 1.0 && (sun.screen[1] - 240.0).abs() < 1.0);
    // The star's 3000 at 100000 is about 14 pixels: level 1, a fan of the
    // centre and the outer ring.
    assert!(
        sun.pixel_scale > 8.0 && sun.pixel_scale < 15.0,
        "{}",
        sun.pixel_scale
    );
    assert_eq!(sun.glow.lod, 1);
    assert_eq!(batches.len(), 1);
    let fan = &batches[0];
    assert_eq!(
        (fan.texture, fan.blend, fan.primitive),
        (7, (2, 2), primitive::TRIANGLE_FAN)
    );
    assert_eq!(fan.vertices.len(), 14);
    assert_eq!(fan.vertices[0].color, [1.0, 0.5, 0.0, 0.5]);
    assert!(sun.glow.ring.iter().all(|s| s.alpha == 1.0));
    // A big object in front: every sample fades by dt / fade_in a frame
    // (it was visible, so the step down is `glow_fade_out_seconds`).
    let _ = draw(&mut sun, true, 0.0);
    assert!(
        (sun.glow.ring[0].alpha - 0.6).abs() < 1e-6,
        "{}",
        sun.glow.ring[0].alpha
    );
    // A hit on the excluded object does not block.
    let mut excluded = loaded();
    excluded.apply_quality(1.0);
    excluded.update_intensity(0.1);
    let mut camera = ViewCamera::new((640, 480), 35.0, 0.25, 1_000_000.0);
    let mut rays = |_: Vector, _: Vector| {
        vec![SunRayHit {
            object: 1,
            shield: false,
            position: Vector::new(0.0, 0.0, -100.0),
            radius: 50.0,
        }]
    };
    let mut world = SunWorld {
        position: [0.0, 0.0, -100_000.0],
        radius: 3000.0,
        zone_target: 0.0,
        rays: &mut rays,
        excluded: [Some(1), None],
        corona_shape: shape(),
    };
    let _ = excluded.draw(&mut camera, &mut world);
    assert_eq!(excluded.glow.ring[0].alpha, 1.0);
}

#[test]
fn a_zone_fades_the_effects_out() {
    let mut sun = loaded();
    sun.apply_quality(1.0);
    sun.update_intensity(1.0);
    let batches = draw(&mut sun, false, 1.0);
    // One second over the zone fade of 2.
    assert_eq!(sun.zone_occlusion, 0.5);
    assert_eq!(batches[0].vertices[0].color[3], 0.25);
    let _ = draw(&mut sun, false, 1.0);
    assert_eq!(sun.zone_occlusion, 1.0);
    assert!(draw(&mut sun, false, 1.0).is_empty());
}

#[test]
fn a_sun_behind_the_camera_fades_its_corona() {
    let mut sun = loaded();
    sun.apply_quality(1.0);
    sun.update_intensity(0.1);
    let mut camera = ViewCamera::new((640, 480), 35.0, 0.25, 1_000_000.0);
    let mut rays = |_: Vector, _: Vector| Vec::new();
    let mut world = SunWorld {
        position: [0.0, 0.0, 100_000.0],
        radius: 3000.0,
        zone_target: 0.0,
        rays: &mut rays,
        excluded: [None, None],
        corona_shape: shape(),
    };
    // Fully visible (`hidden` 0): the corona fades toward 0 off screen.
    assert!(sun.draw(&mut camera, &mut world).is_empty());
    assert!(
        (sun.glow.ring[0].alpha - 0.6).abs() < 1e-6,
        "{}",
        sun.glow.ring[0].alpha
    );
}

#[test]
fn a_near_sun_draws_the_band_and_the_inner_fan() {
    let mut sun = loaded();
    sun.apply_quality(1.0);
    sun.update_intensity(0.1);
    let mut camera = ViewCamera::new((640, 480), 35.0, 0.25, 1_000_000.0);
    let mut rays = |_: Vector, _: Vector| Vec::new();
    let mut world = SunWorld {
        position: [0.0, 0.0, -10_000.0],
        radius: 3000.0,
        zone_target: 0.0,
        rays: &mut rays,
        excluded: [None, None],
        corona_shape: shape(),
    };
    let batches = sun.draw(&mut camera, &mut world);
    // Over 60 pixels: level 5, capped at `max_LOD` 4.
    assert_eq!(sun.glow.lod, 4);
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0].primitive, primitive::TRIANGLES);
    assert_eq!(batches[0].vertices.len(), 72);
    assert_eq!(batches[1].primitive, primitive::TRIANGLE_FAN);
    assert_eq!(batches[1].vertices.len(), 14);
    // Everything visible: the middle ring in its colour at full alpha.
    assert_eq!(batches[1].vertices[1].color, [0.75, 0.5, 0.25, 0.5]);
}
