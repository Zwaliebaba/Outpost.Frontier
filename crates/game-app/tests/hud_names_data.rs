//! The HUD's names of a ship of the original data (`outdir/`, decision
//! O15; work package P5.7).
//!
//! - `the_target_panel_names_a_mission_npc_by_its_reputation_instance`:
//!   M01A's escort `escort_m01a` (`affiliation = li_lsf_grp`,
//!   `individual_name = 216000`) as `CreateMsnNpcReputation` makes its
//!   vibe: no first name, the individual name as the second. Targeted,
//!   its caption (`HudBuildObjectCaption`) has an empty name line and
//!   "LSF - King" as its location line, read through the text catalogs
//!   built from `outdir/data/text`. Its contact list row
//!   (`source::read_looks`, `label::row_name`) is labelled "LSF - King"
//!   and coloured by its attitude towards the player.
//!
//! - The names of what is no ship (`GetObjectIdsName`, PT135): every solar
//!   of the system files, a mission's battleship and a loot object.
//!
//! Without the data they print a notice.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use game_app::hud::caption::{self, UiText};
use game_app::hud::contact_list::{self, label, rebuild::ContactEntry};
use game_app::hud::target_view;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, LootSpawn, ShipSpawn, SolarSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::fmtstr::FmtStr;
use neuron_client::ui::tree::Ui;
use neuron_client::ui::widescreen::Surface;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A module's string table from its TOML source (the cards are not read).
fn catalog(text: &str) -> TextCatalog {
    let module: toml::Table = text.parse().expect("the module's TOML");
    let mut catalog = TextCatalog::new();
    if let Some(strings) = module.get("strings").and_then(toml::Value::as_table) {
        for (id, value) in strings {
            let units = value.as_str().unwrap_or_default().encode_utf16().collect();
            catalog.add_string(id.parse().unwrap(), units).unwrap();
        }
    }
    catalog
}

/// The client's modules from `outdir/data/text`, in the client's order.
fn catalogs() -> TextCatalogs {
    let dir = outdir().join("data/text");
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = fs::read_to_string(dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    catalogs
}

#[test]
fn the_target_panel_names_a_mission_npc_by_its_reputation_instance() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; no names were read");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let mut world = World::new(Arc::new(data), WorldConfig::default())
        .with_assets(Assets::new(root.join("data")));
    let he01 = create_id(b"he01");
    world.load_system(he01);

    // The escort's vibe, as `CreateMsnNpcReputation` allocates it.
    let vibe = 0x0100;
    let (vibes, rep) = world.vibes();
    let lsf = rep.get_id(b"li_lsf_grp");
    assert_eq!(rep.get_short_name(lsf), 196_896);
    assert_eq!(vibes.alloc(vibe), 0);
    assert_eq!(vibes.set_affiliation(vibe, lsf, false, rep), 0);
    let none = FmtStr::new(0);
    assert_eq!(vibes.set_name(vibe, &none, &FmtStr::new(216_000), None), 0);

    let fighter = |at: Vector, owner: u32, vibe: i32| {
        let mut spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            at,
            Matrix::IDENTITY,
        );
        spawn.owner_player = owner;
        spawn.vibe = vibe;
        spawn
    };
    let ship = world
        .spawn_ship(
            he01,
            &fighter(Vector::new(15000.0, 3000.0, -25000.0), 1, -1),
        )
        .expect("the player's fighter");
    let npc = world
        .spawn_ship(
            he01,
            &fighter(Vector::new(15500.0, 3000.0, -25000.0), 0, vibe),
        )
        .expect("the escort");
    let _ = game_app::player_target::set_target(
        &mut world,
        ship,
        Some(npc),
        game_app::player_target::SUBOBJ_ID_NONE,
    );

    let view =
        target_view::read(&mut world, ship, he01, Default::default()).expect("the target's view");
    assert!(view.ship && !view.player_ship);
    assert_ne!(view.caption.type_bits & 0x7f_0000, 0, "a ship's type bits");
    assert_eq!(view.caption.affiliation, Some(lsf));
    let names = view.caption.names.as_ref().expect("the vibe's names");
    assert_eq!(names.name2.mad_lib_id, 216_000);

    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs()));
    let line = |mode: i32| {
        caption::build(&view.caption, mode, true, view.system, &mut UiText(&ui))
            .map(|t| String::from_utf16_lossy(&t))
    };
    assert_eq!(line(0).as_deref(), Some(""));
    assert_eq!(line(1).as_deref(), Some("LSF - King"));

    // The contact list's row of the escort.
    let id = world.get(npc).unwrap().simple.id;
    let looks = contact_list::source::read_looks(&mut world, Some(ship), &[id], Default::default());
    let look = looks.get(&id).expect("the escort's look");
    assert!(!look.unaffiliated_npc);
    assert_eq!(
        look.colour,
        game_app::hud::reputation::hud_reputation_colour(&world, Some(ship), Some(npc))
    );
    let entry = ContactEntry {
        kind: 0,
        id,
        ..ContactEntry::default()
    };
    let name = label::row_name(&entry, Some(look), 0, &[], None, &[], &mut UiText(&ui));
    assert_eq!(
        name,
        label::RowName::Label {
            text: "LSF - King".encode_utf16().collect(),
            player_font: false,
        }
    );
}

/// The original data's world, `None` without it.
fn data_world() -> Option<World> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    Some(
        World::new(Arc::new(data), WorldConfig::default())
            .with_assets(Assets::new(root.join("data"))),
    )
}

/// The contact list's name of the object `h`.
fn row_text(world: &mut World, h: ObjHandle, ui: &Ui) -> String {
    let id = world.get(h).expect("the object").simple.id;
    let looks = contact_list::source::read_looks(world, None, &[id], Default::default());
    // Kind 0 is a ship's row.
    let entry = ContactEntry {
        kind: 1,
        id,
        ..ContactEntry::default()
    };
    match label::row_name(&entry, looks.get(&id), 0, &[], None, &[], &mut UiText(ui)) {
        label::RowName::Label { text, .. } | label::RowName::Text(text) => {
            String::from_utf16_lossy(&text)
        }
        label::RowName::Skip => "no row".to_owned(),
    }
}

/// `CEqObj::get_name` over every solar of every system file: its vibe has
/// the file's `ids_name`.
#[test]
fn every_solar_of_a_system_file_has_the_files_name() {
    let Some(mut world) = data_world() else {
        println!("notice: outdir/ has no data; no names were read");
        return;
    };
    let systems: Vec<u32> = world.data().universe.systems.keys().copied().collect();
    let mut named = 0;
    for system in systems {
        world.load_system(system);
        world.load_system_solars(system);
        let (data, source) = (world.data(), world.data_source().expect("the data"));
        let mut reports = game_sim::data::Reports(Vec::new());
        let record = &data.universe.systems[&system];
        let objects = data
            .universe
            .system_objects(source, record, world.strings(), &mut reports);
        for o in objects {
            let nickname = String::from_utf8_lossy(&o.nickname);
            let h = world.find(create_id(&o.nickname)).expect(&nickname);
            assert_eq!(
                target_view::object_ids_name(&world, h),
                o.ids_name.cast_unsigned(),
                "{nickname}"
            );
            named += usize::from(o.ids_name != 0);
        }
    }
    assert!(named > 1000, "{named} names");
}

/// PT135: a solar no system file has is named by its vibe too. Mission 7's
/// `sluthammer1` (`string_id = 216707`, `MSN_d_r_battleship`), as
/// `SpawnMissionSolarRecord` makes it: its contact list row, its caption
/// and its name in the information window were "Object Unknown".
#[test]
fn a_mission_solar_is_named_by_its_reputation_instance() {
    let Some(mut world) = data_world() else {
        println!("notice: outdir/ has no data; no names were read");
        return;
    };
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs()));
    let system = create_id(b"fr09");
    world.load_system(system);
    let vibe = 0x0100;
    let (vibes, rep) = world.vibes();
    let faction = rep.get_id(b"dm_n_grp");
    assert_eq!(vibes.alloc(vibe), 0);
    assert_eq!(vibes.set_affiliation(vibe, faction, false, rep), 0);
    let name = FmtStr::new(216_707);
    assert_eq!(vibes.set_name(vibe, &name, &FmtStr::new(0), None), 0);
    let spawn = SolarSpawn {
        archetype: create_id(b"MSN_d_r_battleship"),
        nickname: create_id(b"sluthammer1"),
        position: Vector::new(-22187.0, 150.0, -18508.0),
        // Seen by the player, else its row has only its type.
        visit: 1,
        vibe,
        dynamic: true,
        ..SolarSpawn::default()
    };
    let h = world.spawn_solar(system, &spawn).expect("the battleship");

    let expected = "Battleship RNC Schiller";
    assert_eq!(row_text(&mut world, h, &ui), expected);
    let known = game_app::hud::known::Known::default();
    let caption = target_view::caption_object(&mut world, h, Vector::ZERO, known).expect("it");
    let text = caption::build(&caption, 0, true, None, &mut UiText(&ui)).expect("a caption");
    assert!(String::from_utf16_lossy(&text).contains(expected));
    let info = target_view::object_info(&mut world, None, h, known).expect("it");
    assert_eq!(info.ids_name, 216_707);
}

/// `CLoot::get_name`: a loot object's override, else its contents'
/// `ids_name`; its caption counts the units over one.
#[test]
fn a_loot_object_is_named_by_its_contents() {
    let Some(mut world) = data_world() else {
        println!("notice: outdir/ has no data; no names were read");
        return;
    };
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs()));
    let system = create_id(b"he01");
    world.load_system(system);
    let contents = create_id(b"commodity_water");
    let data = world.data_arc();
    let arch = &data.archetypes.equipment[&contents];
    let container = data.archetypes.loot_appearance(arch).root.nickname;
    let mut spawn = LootSpawn {
        archetype: container,
        contents,
        units: 3,
        hit_pts: 100.0,
        contents_hit_pts: 100.0,
        ..LootSpawn::default()
    };
    let crate_of = |world: &mut World, spawn: &LootSpawn| {
        let h = world.spawn_loot(system, spawn).expect("the crate");
        let known = game_app::hud::known::Known::default();
        let caption = target_view::caption_object(world, h, Vector::ZERO, known).expect("it");
        let text = caption::build(&caption, 0, true, None, &mut UiText(&ui)).expect("a caption");
        (row_text(world, h, &ui), String::from_utf16_lossy(&text))
    };
    let (row, caption) = crate_of(&mut world, &spawn);
    assert_eq!((row.as_str(), caption.as_str()), ("Water", "Water (3)"));
    // Mission 2's `[MsnLoot]` gives a name of its own.
    spawn.name_id = 216_206;
    let (row, caption) = crate_of(&mut world, &spawn);
    assert!(row != "Water" && !row.contains("Unknown"), "{row}");
    assert_eq!(caption, format!("{row} (3)"));
}
