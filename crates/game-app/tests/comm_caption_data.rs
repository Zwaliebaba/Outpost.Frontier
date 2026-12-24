//! The HUD comm's caption (`FCommChannel::Appearance`'s `CommText`,
//! `hud_comm.cpp:1174-1241`) on the original data (`outdir/`, decision O15):
//! the speaking ship's pilot name (`GetShipPilotName`, its reputation vibe's
//! display name) and its group name (`CShip::get_group_name`, its vibe's
//! affiliation's `ids_name` without its own), as the C++ client shows
//! "Off. Benjamin Evans" over "Helion Police, Inc." in sn1; and a solar's
//! own name (`GetObjectIdsName`, the system file's `ids_name`), as the C++
//! client captions the dock's comm "Breakwater Docking Ring" in o1d.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::hud::comm::{ClientComm, CommHost, caption_text};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::data::reputation::group_id;
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::protocol::fmtstr::FmtStr;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn a_ships_caption_is_its_pilot_then_its_factions_name() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing compared");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let world_config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world =
        World::new(Arc::new(data), world_config).with_assets(Assets::new(root.join("data")));
    let he01 = create_id(b"he01");
    world.load_system(he01);

    // A police ship whose vibe has a pilot's name and the Helion police's
    // affiliation, and one whose vibe has neither.
    let police = group_id(b"he_p_grp");
    let (vibes, rep) = world.vibes();
    for key in [100, 101] {
        vibes.alloc(key);
    }
    let mut name = wide("Off. Benjamin Evans");
    name.push(0);
    let blank = FmtStr::default();
    assert_eq!(vibes.set_name(100, &blank, &blank, Some(&name)), 0);
    assert_eq!(vibes.set_affiliation(100, police, false, rep), 0);
    let faction_ids = rep.get_name(police);
    assert_ne!(faction_ids, 0, "he_p_grp's ids_name");
    let mut ids = Vec::new();
    for (key, x) in [(100, -33000.0), (101, -32000.0)] {
        let spawn = ShipSpawn {
            vibe: key,
            ..ShipSpawn::new(
                create_id(b"he_fighter"),
                create_id(b"li_p_he_fighter_loadout01"),
                Vector::new(x, 3000.0, -28000.0),
                Matrix::IDENTITY,
            )
        };
        let h = world.spawn_ship(he01, &spawn).expect("the ship");
        ids.push((world.get(h).unwrap().simple.id, h));
    }
    let mut objects = ClientObjects::default();
    for &(id, h) in &ids {
        objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"he_fighter"),
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
    }
    let mut sound = game_app::audio::Silent::default();
    let ids_text = |ids: u32| wide(&format!("<{ids}>"));
    let host = ClientComm {
        sound: &mut sound,
        world: Some(&world),
        objects: &objects,
        player: None,
        letterbox: false,
        ui_sounds: Vec::new(),
        ids: &ids_text,
        dynamic_comm_head: false,
        listener: None,
        script_camera: false,
        ids_text: &ids_text,
        dispatches: Vec::new(),
        instances: None,
        game: None,
        portraits: &mut game_app::hud::comm::PortraitBodies::default(),
    };

    // The named police ship: its pilot, then its faction's name; the
    // message's name ids are past the two lines.
    let names = host.speaker_names(ids[0].0).expect("the ship's names");
    let text = caption_text(Some(&names), 5, &mut |i| ids_text(i));
    let expected: Vec<u16> = [
        wide("Off. Benjamin Evans"),
        wide(&format!("<{faction_ids}>")),
    ]
    .join(&u16::from(b'\n'));
    assert_eq!(text, Some(expected));

    // The ship without a name or an affiliation: its archetype's name, then
    // the message's.
    let names = host.speaker_names(ids[1].0).expect("the ship's names");
    assert_eq!(names.pilot.as_deref().filter(|p| !p.is_empty()), None);
    assert_eq!(names.group_ids, Some(0));
    let arch_ids = world.data().archetypes.ships[&create_id(b"he_fighter")]
        .eq_obj
        .root
        .ids_name
        .cast_unsigned();
    let text = caption_text(Some(&names), 5, &mut |i| ids_text(i));
    let expected: Vec<u16> = [wide(&format!("<{arch_ids}>")), wide("<5>")].join(&u16::from(b'\n'));
    assert_eq!(text, Some(expected));
}

/// A docking ring speaks: the caption has no pilot or group line, only the
/// ring's own name from the system file (`CSimple::get_name`), then the
/// message's name ids.
#[test]
fn a_solars_caption_is_its_own_name() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing compared");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let world_config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world =
        World::new(Arc::new(data), world_config).with_assets(Assets::new(root.join("data")));
    let he01 = create_id(b"he01");
    world.load_system(he01);
    world.load_system_solars(he01);
    let id = create_id(b"Dock_Ring_he01_01");
    let h = world.find(id).expect("the docking ring");
    let mut objects = ClientObjects::default();
    objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Solar,
            archetype: world.get(h).unwrap().archetype,
            handle: Some(h),
            remote_physics: false,
        },
        &world,
    );
    let mut sound = game_app::audio::Silent::default();
    let ids_text = |ids: u32| wide(&format!("<{ids}>"));
    let host = ClientComm {
        sound: &mut sound,
        world: Some(&world),
        objects: &objects,
        player: None,
        letterbox: false,
        ui_sounds: Vec::new(),
        ids: &ids_text,
        dynamic_comm_head: false,
        listener: None,
        script_camera: false,
        ids_text: &ids_text,
        dispatches: Vec::new(),
        instances: None,
        game: None,
        portraits: &mut game_app::hud::comm::PortraitBodies::default(),
    };
    let names = host.speaker_names(id).expect("the ring's names");
    assert_eq!(names.pilot, None);
    assert_eq!(names.group_ids, None);
    // li01.ini: `nickname = Dock_Ring_he01_01`, `ids_name = 261168`.
    assert_eq!(names.object_ids, 261_168);
    let text = caption_text(Some(&names), 0, &mut |i| ids_text(i));
    assert_eq!(text, Some(wide("<261168>")));
}
