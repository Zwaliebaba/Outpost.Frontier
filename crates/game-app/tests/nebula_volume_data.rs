//! The volumetric nebula over he01's nebulae (the original data in
//! `outdir/`, decision O15; work package P6.4, feature
//! `volumetric-nebula`).
//!
//! `every_nebula_draws_from_inside_and_outside`: from the middle of each
//! nebula, in its shell, near it and far away, the frame picks the
//! nebulae, says what they replace, and draws each with two full-screen
//! passes whose registers are all finite. With `OUTPOST_VOLUME_DUMP`
//! naming a directory the registers and the noise volume are written
//! there, for looking at the shaders outside the game.
//!
//! Without the data it prints a notice.
#![cfg(feature = "volumetric-nebula")]

use std::path::{Path, PathBuf};

use game_app::environment::clouds::NebulaClouds;
use game_app::environment::fields::{
    FieldOptions, SpaceNebula, select_field_controllers, system_nebulae,
};
use game_app::environment::nebula::NebulaFile;
use game_app::environment::volume::{Eye, Frame, Glow, KeyStar, NebulaVolume, Notes};
use game_app::game_light::GameLights;
use game_app::star_system::StarSystemFile;
use game_sim::data::Reports;
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::render::ff::defaults::Defaults;
use neuron_client::render::ff::device::{Device, RecordingBackend};
use neuron_client::render::pass::PassTarget;
use neuron_client::render::volume::noise::noise;
use neuron_client::render::volume::{VolumeDraw, VolumeRenderer};
use neuron_client::ui::camera::Camera;
use neuron_client::ui::widescreen::Surface;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;
use neuron_core::vfs::Host;

const SIZE: (i32, i32) = (1280, 720);

struct System {
    nebulae: Vec<SpaceNebula>,
    draw_range: f32,
    source: Host,
}

fn system(name: &[u8]) -> Option<System> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was read");
        return None;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let system = data.universe.systems.get(&create_id(name))?;
    let path = data
        .universe
        .system_file_path(data.strings.get(system.file));
    let file = StarSystemFile::load(&source, &path)?;
    let mut nebulae = system_nebulae(&data.universe, &file, &source, &mut Reports::default());
    let mut rand = CrtRand::default();
    for n in &mut nebulae {
        n.clouds = NebulaFile::load(&source, &n.file)
            .clouds
            .into_iter()
            .map(|c| NebulaClouds::build(c, 1.0, &mut rand))
            .collect();
    }
    Some(System {
        nebulae,
        draw_range: file
            .far_clip
            .map_or(20_000.0, |far| far.max(1000.0) - 1000.0),
        source,
    })
}

/// The orientation that looks along `ahead` with the y axis up.
fn looking(ahead: [f32; 3]) -> Matrix {
    let unit = |v: [f32; 3]| {
        let len = v.iter().map(|c| c * c).sum::<f32>().sqrt();
        v.map(|c| c / len)
    };
    let back = unit(ahead.map(|v| -v));
    let right = unit([back[2], 0.0, -back[0]]);
    let up = [
        back[1] * right[2] - back[2] * right[1],
        back[2] * right[0] - back[0] * right[2],
        back[0] * right[1] - back[1] * right[0],
    ];
    Matrix::from_words([
        right[0], up[0], back[0], right[1], up[1], back[1], right[2], up[2], back[2],
    ])
}

fn finite(draw: &VolumeDraw) {
    for (i, r) in draw.registers.iter().enumerate() {
        assert!(r.iter().all(|v| v.is_finite()), "c{i}: {r:?}");
    }
}

fn write(dir: &Path, name: &str, registers: &[[f32; 4]]) {
    let bytes: Vec<u8> = registers
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    std::fs::write(dir.join(name), bytes).unwrap();
}

#[test]
fn every_nebula_draws_from_inside_and_outside() {
    let dump = std::env::var_os("OUTPOST_VOLUME_DUMP").map(PathBuf::from);
    if let Some(dir) = &dump {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("noise.bgra"), noise().texels()).unwrap();
    }
    let system_name = std::env::var("OUTPOST_VOLUME_SYSTEM").unwrap_or_else(|_| "he01".to_string());
    let Some(mut sys) = system(system_name.as_bytes()) else {
        return;
    };
    assert!(!sys.nebulae.is_empty());
    let options = FieldOptions {
        effects: true,
        nebula: true,
    };
    let mut device = Device::new(
        Defaults::builtin(),
        SIZE.0 as u32,
        SIZE.1 as u32,
        RecordingBackend::default(),
    );
    let mut renderer = VolumeRenderer::default();
    let star = KeyStar {
        position: [0.0, 0.0, 0.0],
        colour: [1.0, 0.9, 0.8],
    };
    let mut flashes = Vec::new();
    for index in 0..sys.nebulae.len() {
        let zone = sys.nebulae[index].zone.clone();
        let file = String::from_utf8_lossy(&sys.nebulae[index].file).into_owned();
        let name = file.rsplit('\\').next().unwrap().replace(".ini", "");
        let side = zone.radius_along(Vector::new(0.6, 0.0, 0.8)) as f32;
        // The last two from the side the star lights.
        let sun = (zone.pos.x.powi(2) + zone.pos.z.powi(2)).sqrt().max(1.0);
        for (view, at) in [
            ("in", 0.2),
            ("shell", 0.93),
            ("near", 1.6),
            ("far", 0.0),
            ("lit", 1.6),
            ("lit-far", 0.0),
        ] {
            let away = if at == 0.0 {
                side + 45_000.0
            } else {
                side * at
            };
            let [x, z] = if view.starts_with("lit") {
                [-zone.pos.x / sun, -zone.pos.z / sun]
            } else {
                [0.6, 0.8]
            };
            let mut camera = Camera::win3d(Surface::new(SIZE.0, SIZE.1));
            camera.set_half_fov_x(35.0);
            camera.set_near_far(1.0, sys.draw_range + 1000.0);
            camera.set_world(
                looking([-x, -0.05, -z]),
                Vector::new(
                    zone.pos.x + x * away,
                    zone.pos.y + 0.05 * away,
                    zone.pos.z + z * away,
                ),
            );
            let pos = camera.world_pos.to_words();
            for n in &mut sys.nebulae {
                n.update_fog(pos, true, 0.0);
            }
            let (fields, _) = select_field_controllers(&sys.nebulae, options, pos, sys.draw_range);
            let mut volume = NebulaVolume::default();
            volume.enter_system(Some(&sys.source));
            let mut lights = GameLights::default();
            // Some seconds, so that strikes come.
            let mut replaced = Default::default();
            let mut brightest = 0;
            for frame in 0..400 {
                replaced = volume.begin_frame(
                    &Frame {
                        nebulae: &sys.nebulae,
                        fields,
                        eye: Some(Eye::of(&camera)),
                        enabled: true,
                        scene_far: sys.draw_range + 1000.0,
                        now: f64::from(frame) / 30.0,
                    },
                    &mut lights,
                );
                brightest = brightest.max(volume.flash().unwrap_or(0));
            }
            if view == "in" {
                flashes.push(brightest);
            }
            let notes = Notes {
                glows: vec![Glow {
                    position: star.position,
                    radius: 5000.0,
                    alpha: 1.0,
                }],
                spheres: Vec::new(),
                asteroid_fade: None,
            };
            let draws = volume.draws(&sys.nebulae, Some(star), &notes);
            let all: Vec<_> = draws
                .background
                .iter()
                .map(|(_, d)| (d, true))
                .chain(draws.scene.iter().map(|d| (d, false)))
                .collect();
            assert!(
                (1..=4).contains(&all.len()),
                "{file} {view}: {} nebulae",
                all.len()
            );
            let r = replaced.of(index);
            if view == "in" {
                assert!(fields.enclosure == 2 && r.overlay && r.clouds && r.object_fog);
                assert!(replaced.real_background && replaced.far_plane.is_some());
            }
            if fields.enclosure == 0 {
                assert!(!replaced.real_background && replaced.far_plane.is_none());
            }
            for (i, (draw, no_depth)) in all.iter().enumerate() {
                finite(draw);
                device.backend.ex.draws.clear();
                assert!(renderer.draw(&mut device, &mut camera, draw, *no_depth));
                let [march, composite] = &device.backend.ex.draws[..] else {
                    panic!("two passes");
                };
                assert_eq!(march.target_size, (640, 360));
                assert_eq!(composite.target, PassTarget::Scene);
                if let Some(dir) = &dump {
                    let mut registers = march.pixel_constants[..103].to_vec();
                    registers.extend(&composite.pixel_constants[..5]);
                    write(dir, &format!("{name}-{view}-{i}.f32"), &registers);
                }
            }
        }
    }
    // `waitflash` (64 of 255) finds a strike in 13 seconds.
    println!("the brightest strikes in view: {flashes:?}");
    assert!(flashes.iter().any(|&f| f >= 64), "{flashes:?}");
}
