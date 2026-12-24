//! A room's runtime as `CreateRoomRuntime` builds it, against the C++
//! client (work package P5.9).
//!
//! `room_runtime_records_equal_the_cpp_client` (`OUTPOST_CLIENT_ORACLE_DIR`):
//! each `roomruntime` record of the run's `layout.jsonl` (the props and the
//! buttons) and the `roompads` record before it (the ship pads) equal the
//! port's `room_runtime::create` for that room. Everything the port uses is
//! found from its own data: the room's file through the base list
//! (`BaseDataList`), the base's market filled from the base's market and
//! the goods list (the pads read only its stock flags, which do not depend
//! on `rand`), and the RtcSlider. The player's ship archetype is the one
//! the run's saved character holds (`user/Accts/SinglePlayer/AutoSave.fl`,
//! `ship_archetype`; 0 without one), as the client's own state is not in
//! the run's files; the render surface is the run's `display` record. A
//! run that made no room runtime fails. Without the
//! variable it prints a notice.
//!
//! The room's animations (`RoomControlStartAnimations`, the `roomanims`
//! record before each runtime's `roompads`) play on the main prop's
//! instance in that engine.
//!
//! The room's flashlights (`RoomControlLoadFlashlights`, the
//! `roomflashlights` record after each runtime's) are resolved on the main
//! prop's instance in that engine.
//!
//! Each prop's engine instance (`MiscUtilLoadEngineInstance`, the
//! `engineinst` record) is made by the runtime in one engine over the
//! recording backend and `outdir/`'s data, the rooms in the run's order: a PetalDB
//! prop's load comes just before its `roompropload` record, an archetype's
//! just after it, a ship's attached equipment's (its loadout) after that.
//!
//! The ships on the pads (`FRoomShipPadTable::Build`'s `FObjectShip` and
//! `FDealerShipObject`) load between the room's `roomanims` and
//! `roompads` records: each of the port's ships' engine instances equals,
//! in order, the C++ run's `engineinst` record of a ship model
//! (`ships\...`) there, and the counts are equal (their loadouts' loads
//! are not judged).
//!
//! Each room is left before the next is entered (its runtime destroyed,
//! as `ReleaseClientLocationRoom` destroys it), so a room entered again in
//! the run (r1's equipment room) loads its models again, `found` false in
//! both clients.

use std::path::PathBuf;

use game_app::base::market::{self, ClientMarket, ListGood};
use game_app::base::room_data::RoomData;
use game_app::base::room_runtime::{self, RuntimeInputs, RuntimeProp};
use game_app::oracle::engine::engine_instance_line;
use game_app::oracle::room::{
    room_animations_line, room_flashlights_line, room_pads_line, room_prop_load_line,
    room_runtime_line,
};
use game_sim::data::Reports;
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::scene_script::ScriptModule;
use neuron_client::window::DisplayMode;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn uint_field(line: &str, key: &str) -> Option<u32> {
    let tag = format!("\"{key}\":");
    let at = line.find(&tag)? + tag.len();
    line[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// The `ship_archetype` of the run's saved character, as an archetype id
/// (`CreateID` of the nickname); 0 without one.
fn saved_ship_archetype(dir: &std::path::Path) -> u32 {
    let path = dir.join("user/Accts/SinglePlayer/AutoSave.fl");
    let Ok(text) = std::fs::read(path) else {
        return 0;
    };
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("ship_archetype"))
        .map_or(0, |(_, v)| neuron_core::id::create_id(v.trim().as_bytes()))
}

/// The client's engine over the recording backend and `outdir/`'s data.
fn engine(root: &std::path::Path, surface: (u32, u32)) -> Engine<RecordingBackend> {
    let mode = DisplayMode {
        width: surface.0,
        height: surface.1,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(root.join("data"), mode);
    config.engine_ini = std::fs::read(root.join("NeuronComponents.ini")).ok();
    config.client_ini = std::fs::read(root.join("OutpostFrontier.ini")).ok();
    config.audio_device = false;
    Engine::new(config, RecordingBackend::default()).expect("the engine")
}

/// The `engineinst` record of the prop whose `roompropload` record is
/// `lines[at]`: the one just before it for a PetalDB prop, just after it
/// for an archetype.
fn instance_record<'a>(lines: &[&'a str], at: usize, prop: &RuntimeProp) -> Option<&'a str> {
    let near = if matches!(prop.category, 0 | 5 | 6) {
        at.checked_sub(1)
    } else {
        Some(at + 1)
    };
    near.and_then(|i| lines.get(i))
        .copied()
        .filter(|l| l.contains("\"rec\":\"engineinst\""))
}

#[test]
fn room_runtime_records_equal_the_cpp_client() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; nothing was compared");
        return;
    };
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")
        .expect("outdir/OutpostFrontier.ini");
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    let goods: Vec<ListGood> = data
        .goods
        .goods()
        .iter()
        .map(|g| ListGood {
            id: g.id,
            price: g.price,
        })
        .collect();
    let archetype = saved_ship_archetype(&dir);
    // The render surface, the run's `display` record (the rooms' cameras).
    let session = std::fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    let display = session
        .lines()
        .find(|l| l.contains("\"rec\":\"display\""))
        .expect("a display record");
    let surface = (
        uint_field(display, "width").expect("a width"),
        uint_field(display, "height").expect("a height"),
    );

    let text = std::fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let lines: Vec<&str> = text.lines().collect();
    let cpp: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| {
            l.contains("\"rec\":\"roompads\"")
                || l.contains("\"rec\":\"roomanims\"")
                || l.contains("\"rec\":\"roomruntime\"")
                || l.contains("\"rec\":\"roomflashlights\"")
        })
        .collect();
    // The `roompropload` records just before each `roompads` record: the
    // runtime's props (a scene script's spawned props load elsewhere).
    // The ship models' `engineinst` records between each runtime's
    // `roomanims` and `roompads` records: its pads' ships.
    let mut prop_loads: Vec<Vec<(usize, &str)>> = Vec::new();
    let mut ship_loads: Vec<Vec<&str>> = Vec::new();
    let mut pending: Vec<(usize, &str)> = Vec::new();
    let mut ships: Option<Vec<&str>> = None;
    for (i, l) in lines.iter().enumerate() {
        if l.contains("\"rec\":\"roompropload\"") {
            pending.push((i, l));
        } else if l.contains("\"rec\":\"roomanims\"") {
            ships = Some(Vec::new());
        } else if l.contains("\"rec\":\"engineinst\",\"file\":\"ships\\\\")
            && let Some(ships) = ships.as_mut()
        {
            ships.push(l);
        } else if l.contains("\"rec\":\"roompads\"") {
            prop_loads.push(std::mem::take(&mut pending));
            ship_loads.push(ships.take().unwrap_or_default());
        }
    }
    let mut ship_records = 0;
    // The rooms already built, to count the re-entries.
    let mut built = std::collections::BTreeSet::new();
    let mut reentries = 0;
    let mut engine = engine(&root, surface);
    let mut prop_records = 0;
    let mut instances = 0;
    let mut flashlights = 0;
    let mut module = ScriptModule::new();
    let mut reports = Reports::default();
    let mut port = Vec::new();
    let mut runtimes = 0;
    for line in cpp.iter().filter(|l| l.contains("\"rec\":\"roomruntime\"")) {
        let id = uint_field(line, "room").expect("a room id");
        let frame = uint_field(line, "frame").expect("a frame");
        let (base, room) = data
            .bases
            .bases
            .iter()
            .find_map(|b| {
                b.rooms
                    .iter()
                    .flatten()
                    .find(|r| r.room_id == id)
                    .map(|r| (b, r))
            })
            .unwrap_or_else(|| panic!("room {id} is not in the base list"));
        let room_data = RoomData::read(&host, &room.file, &mut module, &mut reports);
        let mut client_market = ClientMarket::new();
        market::fill(
            &mut client_market,
            base.price_variance,
            &base.market,
            &goods,
            &mut || 0,
        );
        let inputs = RuntimeInputs {
            game: &data,
            market: Some(&client_market),
            player_ship_archetype: archetype,
            player_equipment: &[],
            player_collision_groups: &[],
            surface,
            light_archs: None,
            lods: None,
        };
        let mut runtime = room_runtime::create(
            id,
            room.base_id,
            &room_data,
            &inputs,
            Some(&mut engine),
            &mut reports,
            &mut neuron_core::rng::CrtRand::default(),
        );
        if !built.insert(id) {
            reentries += 1;
        }
        let loads = prop_loads.get(runtimes).cloned().unwrap_or_default();
        let tail = &loads[loads.len().saturating_sub(runtime.props.len())..];
        assert_eq!(
            tail.len(),
            runtime.props.len(),
            "room {id}: the C++ run loaded {} props, the port makes {}",
            tail.len(),
            runtime.props.len()
        );
        for (&(at, c), prop) in tail.iter().zip(&runtime.props) {
            let name = String::from_utf8_lossy(&prop.name).into_owned();
            assert_eq!(
                room_prop_load_line(frame, prop),
                c,
                "room {id}: the prop {name}"
            );
            prop_records += 1;
            let (Some(mesh), Some(loaded)) = (prop.mesh.as_deref(), prop.loaded.as_ref()) else {
                continue;
            };
            let record = instance_record(&lines, at, prop)
                .unwrap_or_else(|| panic!("room {id}: the prop {name} has no engineinst record"));
            let cpp_frame = uint_field(record, "frame").expect("a frame");
            assert_eq!(
                engine_instance_line(cpp_frame, mesh, loaded, Some(&prop.scripts), true),
                record,
                "room {id}: the prop {name}'s engine instance"
            );
            instances += 1;
            // `LoadLoadout`: each attached equipment's load after the
            // ship's own.
            for (i, (mesh, loaded)) in prop.loadout_loads.iter().enumerate() {
                assert_eq!(
                    lines.get(at + 2 + i).copied(),
                    Some(engine_instance_line(cpp_frame, mesh, loaded, None, true).as_str()),
                    "room {id}: the prop {name}'s attached equipment {i}"
                );
            }
        }
        let cpp_ships = ship_loads.get(runtimes).cloned().unwrap_or_default();
        let port_ships: Vec<String> = runtime
            .ships
            .iter()
            .filter_map(|ship| {
                let mesh = ship.object.mesh.as_deref()?;
                let loaded = ship.object.loaded.as_ref()?;
                Some(engine_instance_line(frame, mesh, loaded, None, true))
            })
            .collect();
        assert_eq!(
            port_ships.len(),
            cpp_ships.len(),
            "room {id}: the C++ run loaded {} ship models on its pads, the port {}:\n  C++:  {cpp_ships:#?}\n  port: {port_ships:#?}",
            cpp_ships.len(),
            port_ships.len()
        );
        for (c, p) in cpp_ships.iter().zip(&port_ships) {
            assert_eq!(p.as_str(), *c, "room {id}: a pad's ship model");
            ship_records += 1;
        }
        port.push(room_animations_line(frame, &runtime, &room_data));
        port.push(room_pads_line(frame, &runtime));
        port.push(room_runtime_line(frame, &runtime));
        port.push(room_flashlights_line(frame, &runtime));
        flashlights += runtime.flashlights.len();
        runtimes += 1;
        // The room is left before the next one is entered
        // (`ReleaseClientLocationRoom` at a count of 0): its runtime and
        // the props' engine instances go, and with the last instance its
        // models, so a room entered again loads them again (`found`
        // false), as the C++ does.
        runtime.destroy(&mut engine);
    }
    if let Some(i) = cpp.iter().zip(&port).position(|(c, p)| *c != p.as_str()) {
        panic!(
            "record {} differs:\n  C++:  {}\n  port: {}",
            i + 1,
            cpp[i],
            port[i]
        );
    }
    assert_eq!(cpp.len(), port.len(), "the record counts differ");
    assert!(runtimes > 0, "the run made no room runtime");
    assert!(instances > 0, "no prop made an engine instance");
    println!(
        "layout.jsonl: {runtimes} room runtimes, {} records equal ({flashlights} flashlights), {prop_records} prop loads, {instances} engine instances and {ship_records} pad ships equal ({reentries} rooms entered again)",
        cpp.len()
    );
}

/// Liberty's ship dealer (the owner's bug of 2026-12-03: no ship in the
/// hangar): over `outdir/`'s data, each for-sale pad the base's market
/// fills gets its package's hull ship as a model, placed so that its
/// `HpMount` lies on the pad (`GfShipPlaceOnMount`), and the runtime's
/// teardown destroys it.
#[test]
fn the_ship_dealers_pads_hold_their_packages_ships() {
    use game_app::engine_instance::InstanceEngine;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    let goods: Vec<ListGood> = data
        .goods
        .goods()
        .iter()
        .map(|g| ListGood {
            id: g.id,
            price: g.price,
        })
        .collect();
    // The first base's ship dealer: three for-sale pads, whose hull ships
    // C++ run r1 loads when it enters the room.
    const SHIP_DEALER: u32 = 2_882_771_458;
    let (base, room) = data
        .bases
        .bases
        .iter()
        .find_map(|b| {
            b.rooms
                .iter()
                .flatten()
                .find(|r| r.room_id == SHIP_DEALER)
                .map(|r| (b, r))
        })
        .expect("the ship dealer's room is in the base list");
    let mut module = ScriptModule::new();
    let mut reports = Reports::default();
    let room_data = RoomData::read(&host, &room.file, &mut module, &mut reports);
    let mut client_market = ClientMarket::new();
    market::fill(
        &mut client_market,
        base.price_variance,
        &base.market,
        &goods,
        &mut || 0,
    );
    let inputs = RuntimeInputs {
        game: &data,
        market: Some(&client_market),
        player_ship_archetype: 0,
        player_equipment: &[],
        player_collision_groups: &[],
        surface: (1024, 768),
        light_archs: None,
        lods: None,
    };
    let mut engine = engine(&root, (1024, 768));
    let mut runtime = room_runtime::create(
        SHIP_DEALER,
        room.base_id,
        &room_data,
        &inputs,
        Some(&mut engine),
        &mut reports,
        &mut neuron_core::rng::CrtRand::default(),
    );
    let filled: Vec<usize> = runtime
        .pads
        .pads
        .iter()
        .enumerate()
        .filter(|(_, p)| p.sale != 0)
        .map(|(i, _)| i)
        .collect();
    assert!(!filled.is_empty(), "the dealer's market fills no pad");
    let pads: Vec<usize> = runtime.ships.iter().map(|s| s.pad).collect();
    assert_eq!(pads, filled, "one ship per filled pad, in pad order");
    for ship in &runtime.ships {
        assert!(!ship.player);
        let instance = ship.object.instance().expect("the ship's model");
        let placed = engine.instance_transform(Some(instance));
        let mount = engine
            .hardpoints(Some(instance))
            .entries
            .into_iter()
            .find(|e| e.instance == Some(instance) && e.name.eq_ignore_ascii_case(b"HpMount"))
            .map(|e| e.info.position())
            .unwrap_or(neuron_core::math::Vector::ZERO);
        let r = placed.rotation.m;
        let t = placed.translation;
        let world = [
            r[0][0] * mount.x + r[0][1] * mount.y + r[0][2] * mount.z + t.x,
            r[1][0] * mount.x + r[1][1] * mount.y + r[1][2] * mount.z + t.y,
            r[2][0] * mount.x + r[2][1] * mount.y + r[2][2] * mount.z + t.z,
        ];
        let pad = room_data.ships[ship.pad].frame.pos;
        for axis in 0..3 {
            assert!(
                (world[axis] - pad[axis]).abs() < 1.0e-3,
                "pad {}: the ship's HpMount is at {world:?}, the pad at {pad:?}",
                ship.pad
            );
        }
    }
    println!(
        "the ship dealer: {} ships on pads {pads:?}",
        runtime.ships.len()
    );
    runtime.destroy(&mut engine);
    assert!(runtime.ships.iter().all(|s| s.object.instance().is_none()));
}

/// PT256: a room's animations end with its runtime
/// (`AnimScriptSetStopPlayback` in `~FRoomRuntime`), for every room that
/// has some; entering it over and over keeps none.
#[test]
fn a_rooms_animations_end_with_it() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    let inputs = RuntimeInputs {
        game: &data,
        market: None,
        player_ship_archetype: 0,
        player_equipment: &[],
        player_collision_groups: &[],
        surface: (1024, 768),
        light_archs: None,
        lods: None,
    };
    let mut engine = engine(&root, (1024, 768));
    let mut module = ScriptModule::new();
    let mut reports = Reports::default();
    let mut rand = neuron_core::rng::CrtRand::default();
    let mut animated = 0;
    // The first bases' rooms: each kind of room is among them.
    for room in data
        .bases
        .bases
        .iter()
        .take(12)
        .flat_map(|b| b.rooms.iter().flatten())
    {
        let room_data = RoomData::read(&host, &room.file, &mut module, &mut reports);
        if room_data.animations.is_empty() {
            continue;
        }
        let before = engine.animation().playback_count();
        let mut runtime = room_runtime::create(
            room.room_id,
            room.base_id,
            &room_data,
            &inputs,
            Some(&mut engine),
            &mut reports,
            &mut rand,
        );
        animated += engine.animation().playback_count() - before;
        runtime.destroy(&mut engine);
        assert!(runtime.animations.iter().all(Option::is_none));
        assert_eq!(engine.animation().playback_count(), before);
    }
    assert!(animated > 0, "no room has an animation");
}

/// The owner's case (2026-12-03: the launch failed with a ship): Manhattan's
/// cityscape with a player ship archetype. With `player_ship` enabled the
/// player's pad holds the player's ship (the launch's `GfObjectShip`), and
/// the pad names the launching script `PlayLaunchScript` plays; without it
/// the pad stays empty and the launch asks for the briefing at once.
#[test]
fn the_cityscape_pad_holds_the_players_ship_and_its_launching_script() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    const CITYSCAPE: u32 = 2_695_128_518;
    let (_, room) = data
        .bases
        .bases
        .iter()
        .find_map(|b| {
            b.rooms
                .iter()
                .flatten()
                .find(|r| r.room_id == CITYSCAPE)
                .map(|r| (b, r))
        })
        .expect("Manhattan's cityscape is in the base list");
    let mut module = ScriptModule::new();
    let mut reports = Reports::default();
    let room_data = RoomData::read(&host, &room.file, &mut module, &mut reports);
    // A ship archetype of the data: the starflier the first mission gives
    // when the data has it, else any.
    let starflier = neuron_core::id::create_id(b"ge_fighter");
    let ship = if data.archetypes.ships.contains_key(&starflier) {
        starflier
    } else {
        *data
            .archetypes
            .ships
            .keys()
            .next()
            .expect("a ship archetype")
    };
    let inputs = RuntimeInputs {
        game: &data,
        market: None,
        player_ship_archetype: ship,
        player_equipment: &[],
        player_collision_groups: &[],
        surface: (1024, 768),
        light_archs: None,
        lods: None,
    };
    let mut engine = engine(&root, (1024, 768));
    let runtime = room_runtime::create(
        CITYSCAPE,
        room.base_id,
        &room_data,
        &inputs,
        Some(&mut engine),
        &mut reports,
        &mut neuron_core::rng::CrtRand::default(),
    );
    let enabled = data.rtc_slider.is_enabled(b"player_ship", &mut reports);
    let player: Vec<_> = runtime.ships.iter().filter(|s| s.player).collect();
    if enabled {
        assert_eq!(player.len(), 1, "the player's ship on its pad");
        let pad = &room_data.ships[player[0].pad];
        assert!(player[0].object.instance().is_some(), "its model");
        assert!(
            pad.launching_script.is_some(),
            "the pad's launching script, which the launch plays"
        );
        println!(
            "the cityscape: the player's ship on pad {}, launching script {}",
            player[0].pad,
            String::from_utf8_lossy(pad.launching_script.as_deref().unwrap_or_default())
        );
    } else {
        assert!(player.is_empty(), "player_ship off: no ship on the pad");
        println!("the cityscape: player_ship is off; the launch asks for the briefing");
    }
}

/// The owner's case (2026-12-03, ships in the hangar without their
/// equipment): the player's ship on the cityscape's pad with the first
/// mission's loadout. With `ship_loadouts` on (the performance slider
/// above its 0.51), each external item whose hardpoint the model has and
/// whose good has an attachment shows its model, joined into the ship's
/// instance tree (`FEquipVisualSet::AttachAll`); leaving the room
/// destroys them. With the slider at 0 no item shows.
#[test]
fn the_players_ship_on_its_pad_shows_its_loadout() {
    use game_app::base::equip_visuals::LoadoutItem;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    const CITYSCAPE: u32 = 2_695_128_518;
    let (_, room) = data
        .bases
        .bases
        .iter()
        .find_map(|b| {
            b.rooms
                .iter()
                .flatten()
                .find(|r| r.room_id == CITYSCAPE)
                .map(|r| (b, r))
        })
        .expect("Manhattan's cityscape is in the base list");
    let mut module = ScriptModule::new();
    let mut reports = Reports::default();
    let room_data = RoomData::read(&host, &room.file, &mut module, &mut reports);
    let ship = neuron_core::id::create_id(b"ge_fighter");
    let loadout = data
        .loadouts
        .get(neuron_core::id::create_id(b"msn_playerloadout"))
        .expect("the first mission's loadout");
    let items: Vec<LoadoutItem> = loadout
        .items
        .iter()
        .map(|d| LoadoutItem::from_desc(d, &data))
        .collect();
    let mut engine = engine(&root, (1024, 768));
    let archs = game_app::equip_light::LightArchDb::from_config(&host, &config);
    for slider in [0.0, 1.0] {
        data.rtc_slider.slider.set(slider);
        let mut rand = neuron_core::rng::CrtRand::default();
        let inputs = RuntimeInputs {
            game: &data,
            market: None,
            player_ship_archetype: ship,
            player_equipment: &items,
            player_collision_groups: &[],
            surface: (1024, 768),
            light_archs: Some(&archs),
            lods: None,
        };
        let mut runtime = room_runtime::create(
            CITYSCAPE,
            room.base_id,
            &room_data,
            &inputs,
            Some(&mut engine),
            &mut reports,
            &mut rand,
        );
        // `RoomControlDrawShadow` asks the room's shadow light
        // (`LtShadowSource`).
        assert_eq!(runtime.shadow_light, room_data.shadow_light.on);
        let player = runtime
            .ships
            .iter()
            .find(|s| s.player)
            .expect("the player's ship on its pad");
        let hull = player.object.instance().expect("its model");
        let models: Vec<_> = player.equipment.models().collect();
        // `AddFlashLights` (la1's f192): each always-on light the ship
        // carries draws its blink period's jitter, then its phase, from
        // the CRT's `rand`; the C++ client draws 8 for the first mission's
        // 4 running lights.
        let mut fresh = neuron_core::rng::CrtRand::default();
        let lights = player.equipment.flash_lights.len();
        if slider == 0.0 {
            assert_eq!(lights, 0, "ship_loadouts off: no light");
        } else {
            assert_eq!(lights, 4, "the first mission's 4 running lights");
            let drawn: Vec<i32> = (0..8).map(|_| fresh.rand()).collect();
            let seeds: Vec<i32> = player
                .equipment
                .flash_lights
                .iter()
                .flat_map(|l| [l.period_rand, l.phase_rand])
                .collect();
            assert_eq!(seeds, drawn, "the period, then the phase, per light");
            // `FFlashLight(companion)` per seed, and
            // `UpdateFlashLights`: each placed at its hardpoint's frame,
            // off the origin, with its blink advanced.
            let lights = &player.equipment.lights;
            assert_eq!(lights.len(), 4, "a light per seed");
            for (light, seed) in lights.iter().zip(&player.equipment.flash_lights) {
                let arch = archs.records.get(&seed.arch_id).expect("its companion");
                assert_eq!(light.bulb_size, arch.bulb_size);
                assert_eq!(light.glow_size, arch.glow_size);
                assert!((0.0..1.0).contains(&light.phase), "the phase draw");
            }
            let mut ship = player.clone();
            ship.equipment.update_flash_lights(&mut engine, 1.0 / 30.0);
            for light in &ship.equipment.lights {
                let at = [light.pos.x, light.pos.y, light.pos.z];
                assert_ne!(at, [0.0; 3], "placed at its hardpoint");
                assert_ne!(light.flare().glow, [0.0; 3], "its colour set by the blink");
            }
        }
        assert_eq!(rand.rand(), fresh.rand(), "no other draw");
        if slider == 0.0 {
            assert!(models.is_empty(), "ship_loadouts off: no item shows");
        } else {
            // The items the model can show: external, on a hardpoint of the
            // model, with a good that has an attachment.
            let expected = items
                .iter()
                .filter(|i| {
                    i.hardpoint
                        .as_deref()
                        .is_some_and(|h| player.equipment.summary.find_name(h).is_some())
                        && data
                            .goods
                            .find_by_archetype(i.arch_id)
                            .is_some_and(|g| g.has_visual_attachment())
                })
                .count();
            assert!(expected > 0, "the loadout has items the ship can show");
            assert_eq!(models.len(), expected, "one model per item shown");
            let scene = engine.scene_handle();
            for &model in &models {
                assert_eq!(
                    scene.with_scene(|s| s.instance_root(Some(model))),
                    Some(hull),
                    "an item's model is joined into the ship's tree"
                );
            }
            println!(
                "the cityscape: the player's ship shows {} of {} items; shadow light {}",
                models.len(),
                items.len(),
                runtime.shadow_light
            );
        }
        runtime.destroy(&mut engine);
        let scene = engine.scene_handle();
        for model in models {
            assert!(
                scene.with_scene(|s| s.instance(model).is_none()),
                "the item's model is destroyed with the room"
            );
        }
    }
}

/// `FObjectShip::RebuildModel` with `GfShipApplyCollisionDamage`: the
/// first mission's ship on the cityscape's pad with its port wing's group
/// destroyed stands there without the wing, its damage mesh hung in its
/// place and the items of the hardpoints that are left shown; repaired
/// (`SyncPlayerCollisionGroupListbaseline`) its model is built again
/// whole, the lights drawing `rand()` again, on the same pad; another
/// archetype and list (`SetPlayerShipArchetypeIdbaseline`) take its place;
/// and an item mounted or unmounted is shown or goes.
#[test]
fn a_damaged_ship_on_its_pad_has_lost_its_parts_until_repaired() {
    use game_app::base::equip_visuals::LoadoutItem;
    use game_app::base::room_runtime::RoomShip;
    use game_sim::protocol::records::CollisionGroup;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    data.rtc_slider.slider.set(1.0);
    const CITYSCAPE: u32 = 2_695_128_518;
    let room = data
        .bases
        .bases
        .iter()
        .find_map(|b| b.rooms.iter().flatten().find(|r| r.room_id == CITYSCAPE))
        .expect("Manhattan's cityscape is in the base list");
    let mut module = ScriptModule::new();
    let mut reports = Reports::default();
    let room_data = RoomData::read(&host, &room.file, &mut module, &mut reports);
    let arch = neuron_core::id::create_id(b"ge_fighter");
    let items: Vec<LoadoutItem> = data
        .loadouts
        .get(neuron_core::id::create_id(b"msn_playerloadout"))
        .expect("the first mission's loadout")
        .items
        .iter()
        .map(|d| LoadoutItem::from_desc(d, &data))
        .collect();
    let groups = |wing: f32| -> Vec<CollisionGroup> {
        data.archetypes.ships[&arch]
            .eq_obj
            .collision_groups
            .iter()
            .map(|g| CollisionGroup {
                id: g.id,
                health: if data.strings.get(g.obj) == b"port_wing_lod1" {
                    wing
                } else {
                    0.5
                },
            })
            .collect()
    };
    let archs = game_app::equip_light::LightArchDb::from_config(&host, &config);
    let mut engine = engine(&root, (1024, 768));
    let scene = engine.scene_handle();
    let mut rand = neuron_core::rng::CrtRand::default();
    let inputs = RuntimeInputs {
        game: &data,
        market: None,
        player_ship_archetype: arch,
        player_equipment: &items,
        player_collision_groups: &groups(0.0),
        surface: (1024, 768),
        light_archs: Some(&archs),
        lods: None,
    };
    let mut runtime = room_runtime::create(
        CITYSCAPE,
        room.base_id,
        &room_data,
        &inputs,
        Some(&mut engine),
        &mut reports,
        &mut rand,
    );
    // Whether the wing is there, the models joined to the ship's tree
    // that are not its own parts, and where it stands.
    let look = |ship: &RoomShip| {
        let hull = ship.object.instance().expect("its model");
        scene.with_scene(|s| {
            let wing = s.find_first_name(Some(hull), b"port_wing_lod1").is_some();
            let mut guests = 0;
            let mut stack = vec![hull];
            while let Some(node) = stack.pop() {
                let mut cursor = None;
                while let Some(child) = s.related_instance(Some(node), 1, cursor) {
                    cursor = Some(child);
                    // A joined model is no part, or a compound's own root.
                    let name = s.instance_name(Some(child)).0;
                    guests += usize::from(name.is_none_or(|n| n == b"Root"));
                    stack.push(child);
                }
            }
            (wing, guests, s.instance_transform(Some(hull)))
        })
    };
    let ship = runtime
        .ships
        .iter_mut()
        .find(|s| s.player)
        .expect("the player's ship on its pad");
    let (wing, guests, pose) = look(ship);
    let shown = ship.equipment.models().count();
    assert!(!wing, "the destroyed group's part is gone");
    assert_eq!(guests, shown + 1, "its damage mesh hangs in its place");
    let damaged = ship.object.instance().expect("its model");

    // Repaired: the model again, whole.
    let mut expected = rand.clone();
    ship.rebuild_model(
        &groups(1.0),
        Some(&archs),
        None,
        &data,
        &mut engine,
        &mut reports,
        &mut rand,
    );
    let (wing, guests, whole_pose) = look(ship);
    assert!(wing, "the wing is back");
    assert_eq!(guests, ship.equipment.models().count(), "no damage mesh");
    assert!(ship.equipment.models().count() >= shown);
    assert_eq!(whole_pose, pose, "on the same pad");
    assert_eq!(ship.equipment.flash_lights.len(), 4);
    assert_eq!(ship.equipment.lights.len(), 4);
    for _ in 0..8 {
        expected.rand();
    }
    assert_eq!(rand.rand(), expected.rand(), "two draws a light, once");
    let hull = ship.object.instance().expect("its model");
    assert!(
        hull == damaged || scene.with_scene(|s| s.instance(damaged).is_none()),
        "the damaged model went"
    );

    // An item unmounted goes, and mounted again it shows; one folded into
    // another, or in the cargo bay, does neither.
    let count = ship.equipment.models().count();
    let index = ship
        .equipment
        .instances
        .iter()
        .position(Option::is_some)
        .expect("an item shows");
    let name = ship.equipment.summary.entries[index].name.clone();
    let item = ship.equipment.arch_ids[index];
    ship.unmount_equipment(false, &name, &mut engine);
    ship.unmount_equipment(true, b"", &mut engine);
    assert_eq!(ship.equipment.models().count(), count);
    ship.unmount_equipment(true, &name, &mut engine);
    assert_eq!(ship.equipment.models().count(), count - 1);
    ship.mount_equipment(true, item, &name, &data, &mut engine, &mut reports);
    assert_eq!(ship.equipment.models().count(), count - 1, "folded");
    ship.mount_equipment(false, item, &name, &data, &mut engine, &mut reports);
    assert_eq!(ship.equipment.models().count(), count);

    // Another ship bought: its model, with the list it was given.
    let other = neuron_core::id::create_id(b"ge_fighter2");
    assert!(data.archetypes.ships.contains_key(&other));
    ship.archetype = other;
    ship.loadout.clear();
    ship.rebuild_model(
        &[],
        Some(&archs),
        None,
        &data,
        &mut engine,
        &mut reports,
        &mut rand,
    );
    assert_eq!(ship.object.id, other);
    assert!(ship.object.instance().is_some());
    assert_eq!(ship.equipment.models().count(), 0);
    assert!(ship.equipment.lights.is_empty());
    runtime.destroy(&mut engine);
}

/// `RecomputeCompanionLod` of a prop: a ship's mesh parts take the switch
/// distances of its archetype's `LODranges`, each scaled by 0.700208, in
/// place of its model file's, and pick their level by their own distance;
/// a prop of the PetalDB keeps its file's.
#[test]
fn a_ship_props_levels_switch_at_its_archetypes_ranges() {
    use game_app::arch_lod::{ArchLodDb, ArchLods};
    use game_app::base::room_data::Frame;
    use game_app::base::room_runtime::load_prop;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    let mut reports = Reports::default();
    let lods = ArchLods {
        db: std::rc::Rc::new(ArchLodDb::from_config(&host, &config)),
        globals: (false, 1.0),
    };
    let ranges = |lods: Option<&ArchLods>, reports: &mut Reports| {
        let mut engine = engine(&root, (1024, 768));
        let prop = load_prop(
            b"ge_fighter",
            b"Ship",
            1,
            &Frame::IDENTITY,
            0,
            &data,
            Some(&mut engine),
            lods,
            reports,
        );
        let archetype = prop.loaded.and_then(|l| l.archetype).expect("its model");
        engine
            .archetype_lod_parts(archetype)
            .into_iter()
            .map(|(name, handle, count)| {
                let ranges: Vec<_> = (0..count)
                    .filter_map(|level| engine.archetype_lod_range(handle, level))
                    .collect();
                (name, ranges)
            })
            .collect::<Vec<_>>()
    };
    let own = ranges(None, &mut reports);
    let given = ranges(Some(&lods), &mut reports);
    println!("the model's own: {own:?}");
    println!("the archetype's: {given:?}");
    let node = &lods.db.archetypes[&neuron_core::id::create_id(b"ge_fighter")].nodes[0];
    assert_eq!(node.obj_crc, 0, "for the whole model");
    let mut switched = 0;
    for ((name, own), (_, given)) in own.iter().zip(&given) {
        for (level, range) in given.iter().enumerate() {
            let far = (f64::from(node.ranges[level + 1]) * 0.700_208) as f32;
            if node.ranges[level + 1] >= 0.0 {
                assert_eq!(range.1, far, "{} {level}", String::from_utf8_lossy(name));
            }
        }
        switched += usize::from(own != given);
    }
    assert!(switched > 0, "the archetype's ranges replace the file's");
}

/// `FObjectProp::LoadLoadout`: a ship prop with the first mission's
/// loadout. With `ship_loadouts` on, every attached equipment's own model
/// is loaded and joined into the ship's tree on the hardpoint its item
/// names, and each always-on light draws `rand()` twice and flares while
/// the prop's running lights are on; with the slider at 0, without a
/// loadout and for an unknown one nothing is made.
#[test]
fn a_ship_prop_wears_its_loadout() {
    use game_app::base::equip_visuals::LoadoutItem;
    use game_app::base::room_data::Frame;
    use game_app::base::room_runtime::{LoadoutInputs, load_prop};
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    let mut reports = Reports::default();
    let mut engine = engine(&root, (1024, 768));
    let archs = game_app::equip_light::LightArchDb::from_config(&host, &config);
    let frame = Frame {
        pos: [100.0, 0.0, 0.0],
        ..Frame::IDENTITY
    };
    for (slider, name) in [
        (0.0, &b"msn_playerloadout"[..]),
        (1.0, b"no_such_loadout"),
        (1.0, b""),
        (1.0, b"msn_playerloadout"),
    ] {
        data.rtc_slider.slider.set(slider);
        let mut rand = neuron_core::rng::CrtRand::default();
        let mut prop = load_prop(
            b"ge_fighter",
            b"Ship",
            1,
            &frame,
            0,
            &data,
            Some(&mut engine),
            None,
            &mut reports,
        );
        prop.load_loadout(
            name,
            &frame,
            &data,
            Some(&mut engine),
            LoadoutInputs {
                light_archs: Some(&archs),
                lods: None,
                rand: Some(&mut rand),
            },
            &mut reports,
        );
        prop.running_lights = true;
        let mut fresh = neuron_core::rng::CrtRand::default();
        if slider == 0.0 || name != b"msn_playerloadout" {
            assert!(prop.loadout.instances.is_empty(), "{name:?}");
            assert!(prop.flares(true).is_empty());
            assert_eq!(rand.rand(), fresh.rand(), "no draw");
            continue;
        }
        let items: Vec<LoadoutItem> = data
            .loadouts
            .get(neuron_core::id::create_id(name))
            .expect("the first mission's loadout")
            .items
            .iter()
            .map(|d| LoadoutItem::from_desc(d, &data))
            .collect();
        // Every attached equipment, and those that hang on the ship.
        let attached: Vec<bool> = items
            .iter()
            .filter_map(|i| {
                let equipment = data.archetypes.equipment.get(&i.arch_id)?.attached()?;
                Some(
                    !equipment.hp_child.is_empty()
                        && i.hardpoint
                            .as_deref()
                            .is_some_and(|h| prop.loadout.summary.find_name(h).is_some()),
                )
            })
            .collect();
        assert!(attached.contains(&true), "the loadout has guns");
        assert_eq!(prop.loadout.instances.len(), attached.len());
        assert_eq!(prop.loadout_loads.len(), attached.len());
        let scene = engine.scene_handle();
        for (model, joined) in prop.loadout.instances.iter().zip(&attached) {
            assert_eq!(
                scene.with_scene(|s| s.instance_root(*model)) == prop.instance(),
                *joined,
                "an item's model is joined into the ship's tree"
            );
            if *joined {
                let x = scene.instance_position(*model).x;
                assert!((x - 100.0).abs() < 30.0, "placed with the ship: {x}");
            }
        }
        assert_eq!(prop.loadout.lights.len(), 4, "its 4 running lights");
        for _ in 0..8 {
            fresh.rand();
        }
        assert_eq!(rand.rand(), fresh.rand(), "two draws a light");
        prop.update_flash_lights(&mut engine, 1.0 / 30.0);
        for light in &prop.loadout.lights {
            assert!((light.pos.x - 100.0).abs() < 30.0, "at its hardpoint");
        }
        assert_eq!(prop.flares(true).len(), 4);
        assert!(prop.flares(false).is_empty(), "the options off");
        prop.running_lights = false;
        assert!(prop.flares(true).is_empty(), "the script's flag off");
    }
}

/// PT4 (the owner's launch drawn rolled a quarter turn): a script's
/// `PlayerShip` compound places the ship at its `HpMount` offset from the
/// ship's `Visuals.Summary` (`GetHardpointSummary`), which `Populate` made
/// before the loadout was attached. With the first mission's loadout on,
/// the ship's tree holds the attached items' own `HpMount`s too, and the
/// last of the name is an item's: the offset from the ship's summary
/// takes the hull's own mount, which the tree's would not.
#[test]
fn the_launch_offset_is_the_hulls_mount_not_an_attached_items() {
    use game_app::base::equip_visuals::LoadoutItem;
    use game_app::base::scene_components::ship_mount_offset;
    use game_sim::object::bounds::HardpointSummary;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    const CITYSCAPE: u32 = 2_695_128_518;
    let (_, room) = data
        .bases
        .bases
        .iter()
        .find_map(|b| {
            b.rooms
                .iter()
                .flatten()
                .find(|r| r.room_id == CITYSCAPE)
                .map(|r| (b, r))
        })
        .expect("Manhattan's cityscape is in the base list");
    let mut module = ScriptModule::new();
    let mut reports = Reports::default();
    let room_data = RoomData::read(&host, &room.file, &mut module, &mut reports);
    let ship = neuron_core::id::create_id(b"ge_fighter");
    let loadout = data
        .loadouts
        .get(neuron_core::id::create_id(b"msn_playerloadout"))
        .expect("the first mission's loadout");
    let items: Vec<LoadoutItem> = loadout
        .items
        .iter()
        .map(|d| LoadoutItem::from_desc(d, &data))
        .collect();
    let mut engine = engine(&root, (1024, 768));
    data.rtc_slider.slider.set(1.0);
    let inputs = RuntimeInputs {
        game: &data,
        market: None,
        player_ship_archetype: ship,
        player_equipment: &items,
        player_collision_groups: &[],
        surface: (1024, 768),
        light_archs: None,
        lods: None,
    };
    let mut runtime = room_runtime::create(
        CITYSCAPE,
        room.base_id,
        &room_data,
        &inputs,
        Some(&mut engine),
        &mut reports,
        &mut neuron_core::rng::CrtRand::default(),
    );
    let player = runtime
        .ships
        .iter()
        .find(|s| s.player)
        .expect("the player's ship on its pad");
    let hull = player.object.instance();
    let summary = &player.equipment.summary;
    let own = summary.find_name(b"HpMount").expect("the hull's HpMount");
    assert_eq!(
        summary.entries[own].instance, hull,
        "the summary's mount is the hull's"
    );
    let scene = engine.scene_handle();
    let (from_summary, from_tree, tree_mount) = scene.with_scene(|s| {
        let mut tree = HardpointSummary::default();
        tree.analyze_instance(s, hull);
        let at = tree.find_name(b"HpMount").expect("a mount in the tree");
        (
            ship_mount_offset(s, Some(summary), hull),
            ship_mount_offset(s, None, hull),
            tree.entries[at].instance,
        )
    });
    // The hull's mount: its own frame inverted.
    let info = &summary.entries[own].info;
    let o = info.orientation().m;
    let expected = [
        o[0][0], o[1][0], o[2][0], o[0][1], o[1][1], o[2][1], o[0][2], o[1][2], o[2][2],
    ];
    for (a, b) in from_summary.orient.iter().zip(expected) {
        assert!(
            (a - b).abs() < 1e-4,
            "{:?} against {expected:?}",
            from_summary.orient
        );
    }
    if tree_mount != hull {
        assert_ne!(
            from_tree, from_summary,
            "the tree's last HpMount is an item's, whose offset differs"
        );
    }
    println!(
        "PT4: the hull's mount offset {:?}; the tree's last HpMount on {:?} (hull {:?})",
        from_summary, tree_mount, hull
    );
    runtime.destroy(&mut engine);
}

/// PT226: the player's body stands on the floor of a trader's desk that is
/// raised above the deck's (`Li01_08`, 1.1 m), put there by the bar
/// (`PlacePlayerAtSetpoint`) and by a talk with the trader (its
/// `special/p` mark): `SetFloat1C` gives the body its height, which
/// `SetPosePos` does not.
#[test]
fn the_player_stands_on_the_traders_raised_floor() {
    use game_app::base::character_object::{
        CharacterCx, CharacterDesc, CharacterLod, CharacterObject, SharedCharacter,
    };
    use game_app::base::room_runtime::CharacterFind;
    use game_app::base::scene_components::Frame;
    use game_app::base::script_sequence::{NoHost, RoomSource, ScriptCx, ScriptManager};
    use game_sim::protocol::base_props::CharacterProperties;
    use game_sim::protocol::costume::Costume;
    use neuron_client::engine::DeformablePlay;

    struct Deck<'a>(&'a RoomData, SharedCharacter);
    impl RoomSource for Deck<'_> {
        fn room_data(&self, room: u32) -> Option<&RoomData> {
            (room == 7).then_some(self.0)
        }
        fn room_character(
            &self,
            _: u32,
            find: CharacterFind<'_>,
            _: &mut Reports,
        ) -> Option<SharedCharacter> {
            (find == CharacterFind::Player).then(|| self.1.clone())
        }
    }

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ is missing: no rooms");
        return;
    };
    let host = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&host, &config, None);
    let mut reports = Reports::default();
    let mut module = ScriptModule::new();
    let deck = RoomData::read(
        &host,
        b"Universe\\Systems\\Li01\\Bases\\Rooms\\Li01_08_Deck.ini",
        &mut module,
        &mut reports,
    );
    let desk = deck
        .setpoints
        .iter()
        .find(|p| p.name.as_deref() == Some(b"Player_Trader"))
        .expect("the desk")
        .frame;
    assert!((desk.pos[1] - 1.102_445).abs() < 1e-5, "{desk:?}");

    let mut engine = engine(&root, (1024, 768));
    let costume = data.costumes.get_costume(
        game_sim::data::costume::nickname_id(b"rellan"),
        &mut reports,
    );
    let props = CharacterProperties {
        costume: Costume {
            parts: costume.part_ids,
            accessories: costume.accessory_ids,
        },
        ..CharacterProperties::default()
    };
    let start = deck
        .characters
        .iter()
        .find(|p| p.char_type == 1)
        .expect("the player's placement")
        .frame;
    assert_eq!(start.pos[1], 0.0, "the deck's floor");
    let player: SharedCharacter = std::rc::Rc::new(std::cell::RefCell::new(CharacterObject::load(
        7,
        &CharacterDesc {
            props: &props,
            placement: None,
            script_spatial: true,
            frame: start,
        },
        &mut CharacterCx {
            game: &data,
            engine: Some(&mut engine),
            reports: &mut reports,
            shared: &mut CharacterLod::default(),
        },
    )));
    let body = player.borrow().lod.body.expect("a body");
    let bone = player.borrow().root;
    let height =
        |engine: &Engine<RecordingBackend>| engine.scene_handle().instance_position(bone).y;

    let mut manager = ScriptManager::default();
    manager.bodies.begin(
        Some(engine.scene_handle()),
        true,
        false,
        Some(&data.costumes.animation_names),
    );
    // His idle, as his own script plays it.
    let slot = (u32::MAX, 1);
    let play = DeformablePlay {
        time: 0.0,
        blend: 0.0,
        speed: 1.0,
        scale: 1.0,
        flags: 2,
        twist: 0.0,
    };
    manager.bodies.start_motion(
        slot,
        body,
        b"Sc_MLBODY_STND_IDLE_000LV_xa_04",
        &play,
        None,
        None,
    );
    manager.bodies.advance(body, 0.0, None);
    let floor = height(&engine);
    manager.bodies.place_at(&player, &desk);
    manager.bodies.advance(body, 0.0, None);
    let at_desk = height(&engine);
    println!("root bone y: deck {floor}, desk {at_desk}");
    assert!((at_desk - floor - desk.pos[1]).abs() < 1e-4);

    // Every dealer's desk of every base, the battleships' ship dealers 13 m
    // below their decks among them.
    let (mut desks, mut raised, mut lowered) = (0, 0, 0);
    for base in &data.bases.bases {
        for room in base.rooms.iter().flatten() {
            let room = RoomData::read(&host, &room.file, &mut module, &mut reports);
            for point in &room.setpoints {
                let name = point.name.as_deref().unwrap_or_default();
                if ![&b"Player_Trader"[..], b"Player_Equip", b"Player_Ship"]
                    .iter()
                    .any(|desk| name.eq_ignore_ascii_case(desk))
                {
                    continue;
                }
                let y = point.frame.pos[1];
                manager.bodies.place_at(&player, &point.frame);
                manager.bodies.advance(body, 0.0, None);
                let stands = height(&engine) - floor;
                assert!((stands - y).abs() < 1e-3, "{point:?}: {stands}");
                desks += 1;
                raised += i32::from(y > 1.0);
                lowered += i32::from(y < -13.0);
            }
        }
    }
    println!("{desks} desks, {raised} raised, {lowered} lowered");
    assert!(desks > 300 && raised == 14 && lowered == 17);

    // Back on the deck; then a talk with the trader.
    manager.bodies.place_at(&player, &start);
    manager.bodies.stop_motion(slot);
    let id = manager.create_sequence(Some(7), false);
    let rooms = Deck(&deck, player.clone());
    let mut cx = ScriptCx {
        source: &host,
        module: &mut module,
        reports: &mut reports,
        host: &mut NoHost,
        game: Some(&data),
        rooms: &rooms,
        engine: Some(&mut engine),
        rand: None,
        light_archs: None,
        lods: None,
    };
    let sequence = manager.sequence_mut(id).expect("listed");
    sequence.set_name(Some(b"Zs/NPC/Trader/01/A/Stand"));
    sequence.add_script(
        b"scripts\\gcs\\GCS_MLStand_W01bB_01.thn",
        0,
        Frame::IDENTITY,
        None,
        &mut cx,
    );
    sequence.play(&mut cx);
    manager.update(33, &mut cx);
    manager.update(33, &mut cx);
    let mark = player.borrow().height;
    let talking = height(&engine);
    println!("the talk: height {mark}, root bone y {talking}");
    assert!(
        (mark - 1.097_045).abs() < 1e-5,
        "the trader's `P` mark: {mark}"
    );
    assert!((talking - floor - mark).abs() < 0.05, "{talking} {floor}");
}
