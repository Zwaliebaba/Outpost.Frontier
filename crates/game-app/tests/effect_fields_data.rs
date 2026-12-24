//! The particle effects' field rules over the space fields of he01 (the
//! original data in `outdir/`, decision O15; work package P5.6 over P5.8's
//! fields).
//!
//! - `the_field_rules_read_the_frames_fields`: with the camera at the
//!   centre of one of he01's nebulae (its fog updated there, the field
//!   controller selected as the star system's update does), a ship inside
//!   that nebula keeps its particles, and a ship far outside every nebula
//!   has them hidden while the camera is fully inside one
//!   (`space_effects::FrameFields` under `ObjectEffects`). Without a field
//!   frame no rule applies.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::environment::fields::{FieldOptions, select_field_controllers, system_nebulae};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_effects::{EffectFields, FieldFrame, FrameFields, ObjectEffects};
use game_app::star_system::StarSystemFile;
use game_sim::data::Reports;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use neuron_client::render::effects::set::EffectHost;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn the_field_rules_read_the_frames_fields() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was read");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let he01 = create_id(b"he01");
    let system = data.universe.systems.get(&he01).expect("he01");
    let path = data
        .universe
        .system_file_path(data.strings.get(system.file));
    let file = StarSystemFile::load(&source, &path).expect("he01's file");
    let draw_range = file
        .far_clip
        .map_or(20_000.0, |far| far.max(1000.0) - 1000.0);
    let mut nebulae = system_nebulae(&data.universe, &file, &source, &mut Reports::default());
    assert!(!nebulae.is_empty(), "he01 has nebulae");
    let options = FieldOptions {
        effects: true,
        nebula: true,
    };
    let center = nebulae[0].zone.pos;
    let camera = [center.x, center.y, center.z];
    for n in &mut nebulae {
        n.update_fog(camera, true, 0.0);
    }
    let (fields, _) = select_field_controllers(&nebulae, options, camera, draw_range);
    assert_eq!(fields.controller, Some(0), "the camera's nebula controls");
    assert_eq!(fields.enclosure, 2, "fully inside");

    let mut world = World::new(
        Arc::new(data),
        WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        },
    )
    .with_assets(Assets::new(root.join("data")));
    world.load_system(he01);
    let spawn = |world: &mut World, at: Vector| {
        let s = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            at,
            Matrix::IDENTITY,
        );
        world.spawn_ship(he01, &s).expect("a fighter")
    };
    let inside_at = Vector::new(center.x + 10.0, center.y, center.z);
    let outside_at = Vector::new(center.x + 1.0e6, center.y, center.z);
    let inside = spawn(&mut world, inside_at);
    let outside = spawn(&mut world, outside_at);
    let mut objects = ClientObjects::default();
    let register = |objects: &mut ClientObjects, world: &World, h, id| {
        objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"he_fighter"),
                handle: Some(h),
                remote_physics: false,
            },
            world,
        )
    };
    let inside_key = register(&mut objects, &world, inside, 1);
    let outside_key = register(&mut objects, &world, outside, 2);

    let frame = FieldFrame {
        replaced: Default::default(),
        overlay: None,
        queue: Vec::new(),
        nebulae,
        fields,
        options,
        camera: center,
    };
    // A new ship looks for its nebula once its clock passes a second.
    let fields_of = |objects: &ClientObjects| {
        let f = FrameFields {
            frame: &frame,
            objects,
        };
        (f.object_field(inside_key), f.object_field(outside_key))
    };
    assert_eq!(fields_of(&objects), (None, None));
    objects.update_nebulae(&world, &frame.nebulae, options, None, &|_| false, 1.5);
    assert_eq!(fields_of(&objects), (Some(0), None));
    let frame_fields = FrameFields {
        frame: &frame,
        objects: &objects,
    };

    let host = ObjectEffects {
        objects: &objects,
        view: &world,
        lod: None,
        fields: Some(&frame_fields),
    };
    assert!(
        !host.hides_particles(inside_key.watch(), inside_at),
        "inside the camera's nebula, within its radius"
    );
    assert!(
        host.hides_particles(outside_key.watch(), outside_at),
        "outside every nebula while the camera is fully inside one"
    );
    let bare = ObjectEffects {
        objects: &objects,
        view: &world,
        lod: None,
        fields: None,
    };
    assert!(
        !bare.hides_particles(outside_key.watch(), outside_at),
        "no field frame"
    );
}
