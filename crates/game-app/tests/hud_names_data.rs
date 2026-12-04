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
//! Without the data it prints a notice.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use game_app::hud::caption::{self, UiText};
use game_app::hud::contact_list::{self, label, rebuild::ContactEntry};
use game_app::hud::target_view::{self, SolarNames};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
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

    let view = target_view::read(
        &mut world,
        ship,
        he01,
        &mut SolarNames::default(),
        &Default::default(),
    )
    .expect("the target's view");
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
    let looks = contact_list::source::read_looks(
        &mut world,
        Some(ship),
        &[id],
        &Default::default(),
        he01,
        &mut SolarNames::default(),
    );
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
