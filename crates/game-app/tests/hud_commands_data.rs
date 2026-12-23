//! The HUD's tractor, loot and fire commands on a ship of the original
//! data (`outdir/`, decision O15; P5.7, D2002): the player's he_fighter
//! (`li_p_he_fighter_loadout01`: a tractor, three guns, a missile launcher
//! and a counter-measure dropper) in he01 with loot containers of boron
//! next to it and far from it.
//!
//! - `the_tractor_pulls_a_loot_target_in_reach`: `RequestTractor` of the
//!   ship's target: none and a solar send nothing; loot in reach is pulled
//!   in (`TractorObjects`); loot out of the tractor's range is refused; no
//!   target switches the active tractor off (`ActivateEquip`).
//! - `the_loot_tractor_takes_the_loot_near_by_value`: `TractorInAllLoot`
//!   with and without loot within 1000 m.
//! - `loot_in_reach_needs_loot_near_with_room`: `IsLootInReach`.
//! - `the_fire_commands_pick_their_launchers`: `FireSeekerGuns`' kinds, the
//!   droppers, a launcher alone and a weapon group, and a launcher alone
//!   fired through the client's weapons (`CliShipFireWeapons`).
//! - `the_docking_hold_caption_names_a_target_with_bit_7`.
//! - `the_tractors_beam_reaches_for_the_loot`, `a_refused_tractor_says_why`:
//!   the tractor's wrapper on the client (PT110).
//!
//! Without the data each prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::cli_arch::CliArchDb;
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::hud::fire::{self, FireRequest};
use game_app::hud::status::ShipCommand;
use game_app::hud::weapon_groups::{WeaponGroup, WeaponGroups};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::player_tractor;
use game_app::space_effects::SpaceEffects;
use game_app::weapons_fx::{FireCx, WeaponsFx};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::{EquipKind, types};
use game_sim::object::world::{Assets, LootSpawn, ShipSpawn, WorldConfig};
use game_sim::object::{Command, ObjHandle, World};
use game_sim::protocol::CommonMessage;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

const SHIP_POS: Vector = Vector::new(15000.0, 3000.0, -25000.0);

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

struct Fixture {
    world: World,
    ship: ObjHandle,
    objects: ClientObjects,
    db: EffectArchDb,
    cli: CliArchDb,
}

fn fixture() -> Option<Fixture> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), config).with_assets(Assets::new(root.join("data")));
    let he01 = create_id(b"he01");
    world.load_system(he01);
    let _ = world.load_system_solars(he01);
    let mut spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        SHIP_POS,
        Matrix::IDENTITY,
    );
    spawn.owner_player = 1;
    let ship = world.spawn_ship(he01, &spawn).ok()?;
    let mut objects = ClientObjects::default();
    let id = world.get(ship)?.simple.id;
    objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    Some(Fixture {
        world,
        ship,
        objects,
        db,
        cli,
    })
}

/// A boron container `offset` from the ship, registered as a client
/// object.
fn loot(f: &mut Fixture, offset: Vector, contents: &[u8]) -> ObjHandle {
    let contents = create_id(contents);
    let archetype = f
        .world
        .data()
        .archetypes
        .equipment
        .get(&contents)
        .and_then(|a| match &a.kind {
            game_sim::data::archetype::equipment::EquipmentKind::Commodity {
                loot_appearance,
                ..
            } => *loot_appearance,
            _ => None,
        })
        .unwrap_or(contents);
    let spawn = LootSpawn {
        archetype,
        contents,
        units: 1,
        contents_hit_pts: 10.0,
        position: Vector::new(
            SHIP_POS.x + offset.x,
            SHIP_POS.y + offset.y,
            SHIP_POS.z + offset.z,
        ),
        ..LootSpawn::default()
    };
    let h = f
        .world
        .spawn_loot(create_id(b"he01"), &spawn)
        .expect("loot");
    let id = f.world.get(h).unwrap().simple.id;
    f.objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Loot,
            archetype,
            handle: Some(h),
            remote_physics: false,
        },
        &f.world,
    );
    h
}

fn tractor(world: &World, ship: ObjHandle) -> (u16, bool) {
    let e = world
        .get(ship)
        .unwrap()
        .as_equipped()
        .unwrap()
        .equipment
        .first(types::TRACTOR)
        .expect("a tractor");
    (e.id, e.is_active())
}

fn target(world: &mut World, ship: ObjHandle, t: Option<ObjHandle>) {
    let _ = world.command(ship, Command::SetTarget(t, 0xffff));
}

fn id(world: &World, h: ObjHandle) -> u32 {
    world.get(h).unwrap().simple.id
}

#[test]
fn the_tractor_pulls_a_loot_target_in_reach() {
    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; nothing was tractored");
        return;
    };
    let near = loot(&mut f, Vector::new(0.0, 0.0, -100.0), b"commodity_boron");
    let far = loot(&mut f, Vector::new(0.0, 0.0, -20000.0), b"commodity_boron");
    let ship = f.ship;
    let ship_id = id(&f.world, ship);
    let (tractor_id, active) = tractor(&f.world, ship);
    assert!(!active);
    // No target: the inactive tractor stays off and nothing is sent.
    assert!(player_tractor::request_tractor(&mut f.world, ship, None).is_empty());
    // A target that is not loot: nothing.
    let solar = f.world.find(create_id(b"he01_01")).expect("a solar");
    target(&mut f.world, ship, Some(solar));
    let t = f
        .world
        .inspect(ship)
        .and_then(|i| i.ship)
        .and_then(|s| s.target);
    assert_eq!(t, Some(solar));
    assert!(player_tractor::request_tractor(&mut f.world, ship, t).is_empty());
    // Loot out of the tractor's range: refused, nothing sent.
    assert!(player_tractor::request_tractor(&mut f.world, ship, Some(far)).is_empty());
    assert!(!tractor(&f.world, ship).1);
    // Loot in reach: the arm reaches, the tractor activates, the server
    // hears of it.
    let sent = player_tractor::request_tractor(&mut f.world, ship, Some(near));
    let [CommonMessage::TractorObjects(p)] = sent.as_slice() else {
        panic!("one tractor packet: {sent:?}");
    };
    assert_eq!(p.object_id, ship_id);
    assert_eq!(p.tractor_equip_id, tractor_id);
    assert_eq!(p.target_ids, [id(&f.world, near)]);
    assert!(tractor(&f.world, ship).1);
    // No target: the active tractor is switched off.
    let sent = player_tractor::request_tractor(&mut f.world, ship, None);
    let [CommonMessage::ActivateEquip(a)] = sent.as_slice() else {
        panic!("one activate packet: {sent:?}");
    };
    assert_eq!(
        (a.object_id, a.equip_id, a.active),
        (ship_id, tractor_id, 0)
    );
    assert!(!tractor(&f.world, ship).1);
}

#[test]
fn the_loot_tractor_takes_the_loot_near_by_value() {
    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; nothing was tractored");
        return;
    };
    let ship = f.ship;
    let far = loot(&mut f, Vector::new(0.0, 0.0, -1200.0), b"commodity_boron");
    // Only loot beyond 1000 m: nothing.
    assert_eq!(
        player_tractor::tractor_in_all_loot(&mut f.world, ship, &f.objects),
        None
    );
    let _ = far;
    let boron = loot(&mut f, Vector::new(0.0, 0.0, -100.0), b"commodity_boron");
    let gold = loot(&mut f, Vector::new(0.0, 50.0, -100.0), b"commodity_gold");
    let price = |w: &World, arch: &[u8]| {
        let goods = &w.data().goods;
        goods
            .find_by_id(goods.arch_to_good(create_id(arch)))
            .map_or(0.0, |g| g.price)
    };
    let (boron_price, gold_price) = (
        price(&f.world, b"commodity_boron"),
        price(&f.world, b"commodity_gold"),
    );
    let p = player_tractor::tractor_in_all_loot(&mut f.world, ship, &f.objects)
        .expect("the near loot taken");
    assert_eq!(p.object_id, id(&f.world, ship));
    assert_eq!(p.tractor_equip_id, tractor(&f.world, ship).0);
    let (first, second) = if boron_price < gold_price {
        (gold, boron)
    } else {
        (boron, gold)
    };
    assert_eq!(p.target_ids, [id(&f.world, first), id(&f.world, second)]);
    assert!(tractor(&f.world, ship).1);
}

#[test]
fn loot_in_reach_needs_loot_near_with_room() {
    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; no loot was looked for");
        return;
    };
    let ship = f.ship;
    assert!(f.world.ensure_behavior_manager(ship));
    let _ = loot(&mut f, Vector::new(0.0, 0.0, -1500.0), b"commodity_boron");
    assert!(!player_tractor::loot_in_reach(
        &mut f.world,
        ship,
        &f.objects
    ));
    let _ = loot(&mut f, Vector::new(0.0, 0.0, -900.0), b"commodity_boron");
    assert!(player_tractor::loot_in_reach(
        &mut f.world,
        ship,
        &f.objects
    ));
    // Without the player's ship's behaviour manager none is (the
    // reference's `get_behavior_interface` null).
    let mut bare = fixture().expect("data");
    let _ = loot(&mut bare, Vector::new(0.0, 0.0, -900.0), b"commodity_boron");
    let bare_ship = bare.ship;
    if bare.world.behavior_manager(bare_ship).is_none() {
        assert!(!player_tractor::loot_in_reach(
            &mut bare.world,
            bare_ship,
            &bare.objects
        ));
    }
}

#[test]
fn the_fire_commands_pick_their_launchers() {
    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; nothing was fired");
        return;
    };
    let ship = f.ship;
    let launchers: Vec<(u16, Vec<u8>, bool)> = {
        let eq = f.world.get(ship).unwrap().as_equipped().unwrap();
        eq.equipment
            .iter()
            .filter_map(|e| {
                let seeker = match &e.kind {
                    EquipKind::Gun(g) => g.launcher.projectile.is_some_and(|p| p.seeker != 0),
                    EquipKind::CmDropper(_) => false,
                    _ => return None,
                };
                let hp = e.mount.as_ref().map(|m| m.hardpoint.clone())?;
                Some((e.id, hp, seeker))
            })
            .collect()
    };
    let missile = launchers
        .iter()
        .find(|l| l.2)
        .map(|l| l.0)
        .expect("a missile launcher");
    assert_eq!(
        fire::seeker_ids(&f.world, ship, fire::SEEKER_MISSILES),
        [missile]
    );
    assert!(fire::seeker_ids(&f.world, ship, fire::SEEKER_TORPEDOES).is_empty());
    assert!(fire::seeker_ids(&f.world, ship, fire::SEEKER_CRUISE_DISRUPTORS).is_empty());
    let cm = launchers
        .iter()
        .find(|l| l.1.eq_ignore_ascii_case(b"HpCM01"))
        .map(|l| l.0)
        .expect("a dropper");
    assert_eq!(fire::dropper_ids(&f.world, ship, false), [cm]);
    assert!(fire::dropper_ids(&f.world, ship, true).is_empty());

    let aim = Some(Vector::new(15000.0, 3000.0, -26000.0));
    let gun1 = launchers
        .iter()
        .find(|l| l.1.eq_ignore_ascii_case(b"HpWeapon01"))
        .map(|l| l.0)
        .expect("HpWeapon01");
    let groups = WeaponGroups {
        groups: vec![WeaponGroup {
            id: 1,
            hardpoints: vec![b"hpweapon01".to_vec()],
        }],
        current: 0,
    };
    let status = |c| fire::status_fire(c, &f.world, ship, &groups, aim);
    assert_eq!(
        status(ShipCommand::FireLauncher(gun1)),
        Some(FireRequest {
            ids: vec![gun1],
            target: aim
        })
    );
    assert_eq!(
        status(ShipCommand::FireGroup {
            group: 0,
            all: true
        }),
        Some(FireRequest {
            ids: Vec::new(),
            target: aim
        })
    );
    assert_eq!(
        status(ShipCommand::FireGroup {
            group: 1,
            all: false
        }),
        Some(FireRequest {
            ids: vec![gun1],
            target: aim
        })
    );
    // A group without launchers fires nothing.
    assert_eq!(
        status(ShipCommand::FireGroup {
            group: 4,
            all: false
        }),
        None
    );
    assert_eq!(
        status(ShipCommand::FireSeekers(fire::SEEKER_MISSILES)),
        Some(FireRequest {
            ids: vec![missile],
            target: aim
        })
    );
    assert_eq!(
        status(ShipCommand::FireSeekers(fire::SEEKER_TORPEDOES)),
        None
    );
    assert_eq!(
        status(ShipCommand::FireDroppers(false)),
        Some(FireRequest {
            ids: vec![cm],
            target: None
        })
    );
    // Without an aim point nothing that aims fires.
    assert_eq!(
        fire::status_fire(
            ShipCommand::FireLauncher(gun1),
            &f.world,
            ship,
            &groups,
            None
        ),
        None
    );

    // A launcher alone through the client's weapons, after a second of
    // flight (the refire clocks start at 0): the server hears of that
    // launcher only.
    let objects_now = f.objects.clone();
    for _ in 0..30 {
        game_app::space_frame::simulate(
            &mut f.world,
            &objects_now,
            create_id(b"he01"),
            game_app::space_frame::LocalPlayer {
                connection: 1,
                ..Default::default()
            },
            1.0 / 30.0,
            &mut Default::default(),
        );
    }
    let mut effects = SpaceEffects {
        beam_texture: Some(0),
        ..SpaceEffects::default()
    };
    let mut fx = game_app::fx_host::no_fx();
    let mut weapons = WeaponsFx::default();
    let ship_id = id(&f.world, ship);
    let mut cx = FireCx {
        world: &mut f.world,
        objects: &mut f.objects,
        effects: &mut effects,
        db: &f.db,
        cli: &f.cli,
        fx: &mut fx,
        options: SpawnOptions {
            effects: true,
            particles: true,
        },
        player: Some(ship),
        player_id: 1,
        first_person: false,
        single_player: true,
        player_state: None,
    };
    let sent = weapons.fire_weapons(&mut cx, ship, &[gun1], aim, 1);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].object_id, ship_id);
    assert_eq!(sent[0].hardpoints, [gun1]);
}

#[test]
fn the_docking_hold_caption_names_a_target_with_bit_7() {
    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; no caption was built");
        return;
    };
    let ship = f.ship;
    let ui =
        neuron_client::ui::tree::Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
    let mut names = game_app::hud::target_view::SolarNames::default();
    // No target: no caption.
    assert_eq!(
        game_app::hud::status::live::docking_target_caption(
            &mut f.world,
            ship,
            &mut names,
            game_app::hud::known::Known::default(),
            &ui
        ),
        None
    );
    let bits = |w: &World, h| w.get(h).map_or(0, |o| o.simple.type_bits);
    // A trade lane ring (TRADELANE_RING, 0x80) and a planet.
    let with = f
        .world
        .find(create_id(b"he01_Trade_Lane_Ring_16"))
        .expect("a ring");
    assert_ne!(bits(&f.world, with) & 0x80, 0);
    let without = f.world.find(create_id(b"he01_01")).expect("a solar");
    assert_eq!(bits(&f.world, without) & 0x80, 0);
    target(&mut f.world, ship, Some(without));
    assert_eq!(
        game_app::hud::status::live::docking_target_caption(
            &mut f.world,
            ship,
            &mut names,
            game_app::hud::known::Known::default(),
            &ui
        ),
        None
    );
    target(&mut f.world, ship, Some(with));
    let caption = game_app::hud::status::live::docking_target_caption(
        &mut f.world,
        ship,
        &mut names,
        game_app::hud::known::Known::default(),
        &ui,
    )
    .expect("a caption");
    // Mode 1: the location line, as the caption builder makes it.
    let me = f.world.get(ship).unwrap().engine.position;
    let system = f.world.get(ship).unwrap().simple.system.unwrap_or(0);
    let object = game_app::hud::target_view::caption_object(
        &mut f.world,
        with,
        me,
        system,
        &mut names,
        Default::default(),
    )
    .unwrap();
    let place = game_app::hud::target_view::caption_system(&f.world, system);
    let expected = game_app::hud::caption::build(
        &object,
        1,
        false,
        place,
        &mut game_app::hud::caption::UiText(&ui),
    );
    assert_eq!(Some(caption), expected);
}

/// `SendServerItemTractored` (slot 64) on the tractor the HUD's command
/// reached with: the player's ship drops a loot whose units the take
/// leaves at none (`CETractor::RemoveTarget`, the tractor off with its
/// last arm); a take that leaves units, or another ship in single player,
/// keeps the arm.
#[test]
fn an_item_tractored_drops_the_loot_from_the_players_tractor() {
    use game_app::receiver::ClientReceiver;
    use game_sim::protocol::ToClient;
    use game_sim::protocol::to_client::ItemTractored;
    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; nothing was tractored");
        return;
    };
    let ship = f.ship;
    let ship_id = id(&f.world, ship);
    let near = loot(&mut f, Vector::new(0.0, 0.0, -100.0), b"commodity_boron");
    let loot_id = id(&f.world, near);
    let (tractor_id, _) = tractor(&f.world, ship);
    assert_eq!(
        player_tractor::request_tractor(&mut f.world, ship, Some(near)).len(),
        1
    );
    let arms = |w: &World| match &w
        .get(ship)
        .unwrap()
        .as_equipped()
        .unwrap()
        .equipment
        .by_id(tractor_id)
        .unwrap()
        .kind
    {
        EquipKind::Tractor(t) => t
            .arms
            .iter()
            .filter(|a| a.mode != game_sim::equip::misc::ArmMode::Off)
            .count(),
        _ => 0,
    };
    assert_eq!(arms(&f.world), 1);
    let mut r = ClientReceiver::new(false);
    r.objects = std::mem::take(&mut f.objects);
    let tractored = |units: u16| {
        ToClient::Server(
            ItemTractored {
                loot_id,
                ship_id,
                tractor_id,
                units,
            }
            .into(),
        )
    };
    // Not the player's ship (single player): the arm stays.
    r.deliver(Some(&mut f.world), 1, tractored(1));
    assert_eq!(arms(&f.world), 1);
    r.player.character_id = ship_id;
    // The loot's one unit outlasts a take of none.
    r.deliver(Some(&mut f.world), 1, tractored(0));
    assert_eq!(arms(&f.world), 1);
    assert!(tractor(&f.world, ship).1);
    r.deliver(Some(&mut f.world), 1, tractored(1));
    assert_eq!(arms(&f.world), 0);
    assert!(!tractor(&f.world, ship).1);
    assert!(r.unported.is_empty() && r.unported_effects.is_empty());
}

/// PT110: the player's tractor on the client (`FCliTractorEquipFx`). Its
/// switching on starts the beam and the operating effect, which is the
/// looping `tractor_operating`; the beam draws a
/// line from the ship to the arm's tip, and five sparks once the tip is on
/// the loot; its switching off plays the complete sound at the source and
/// ends both.
#[test]
fn the_tractors_beam_reaches_for_the_loot() {
    use game_app::cli_arch::EqCompanion;
    use game_app::equip_fx::{EquipFx, EquipFxCx};
    use game_app::fx_host::{Hosts, RecordingSounds};
    use game_app::tractor_beam::{beam, beam_color};
    use neuron_client::render::effects::host::NoParticles;

    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; no beam was drawn");
        return;
    };
    let near = loot(&mut f, Vector::new(0.0, 0.0, -300.0), b"commodity_boron");
    let ship = f.ship;
    let ship_id = id(&f.world, ship);
    let (tractor_id, _) = tractor(&f.world, ship);
    let arch = f
        .world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| eq.equipment.by_id(tractor_id))
        .expect("a tractor")
        .arch_id;
    let Some(EqCompanion::Tractor {
        color,
        complete_sound,
        ..
    }) = f.cli.equipment(arch).cloned()
    else {
        panic!("the tractor's companion");
    };
    assert_ne!(complete_sound, 0, "a complete sound is named");
    let mut fx = Hosts {
        particles: NoParticles,
        sounds: RecordingSounds {
            known: vec![complete_sound, create_id(b"tractor_operating")],
            ..RecordingSounds::default()
        },
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let mut update =
        |world: &World, objects: &ClientObjects, fx: &mut Hosts<NoParticles, RecordingSounds>| {
            let mut voices = Vec::new();
            let mut cx = EquipFxCx {
                world,
                objects,
                effects: &mut effects,
                db: &f.db,
                cli: &f.cli,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                fx,
                dt: 1.0 / 30.0,
                player_id: ship_id,
                voices: &mut voices,
                audio: 0,
            };
            equip.sync(&mut cx);
            equip.update(&mut cx);
            equip.beams()
        };
    // The sources attached and playing.
    let humming = |fx: &Hosts<NoParticles, RecordingSounds>| {
        let sources = fx.sounds.sources.iter();
        sources.filter(|s| s.1 != -1 && s.2).count()
    };
    assert!(update(&f.world, &f.objects, &mut fx).is_empty());
    assert_eq!(humming(&fx), 0);

    let sent = player_tractor::request_tractor(&mut f.world, ship, Some(near));
    assert_eq!(sent.len(), 1);
    let beams = update(&f.world, &f.objects, &mut fx);
    assert_eq!(beams, [(ship, tractor_id)]);
    assert_eq!(humming(&fx), 1);

    let color = beam_color(color);
    let mut rand = neuron_core::rng::CrtRand::default();
    let mut lines = Vec::new();
    for _ in 0..600 {
        let _ = game_app::space_frame::simulate(
            &mut f.world,
            &f.objects,
            create_id(b"he01"),
            game_app::space_frame::LocalPlayer {
                connection: 1,
                ship: ship_id,
                ..Default::default()
            },
            1.0 / 30.0,
            &mut Default::default(),
        );
        let eye = [SHIP_POS.x, SHIP_POS.y + 20.0, SHIP_POS.z + 50.0];
        let drawn = beam(&f.world, ship, tractor_id, color, eye, &mut rand).expect("it works");
        assert_eq!(drawn.color, color);
        assert!(!drawn.lines[0].is_empty());
        lines.push(drawn.lines);
        if lines.last().is_some_and(|l| l.len() == 6) {
            break;
        }
    }
    // Out one line; at the loot the five sparks with it.
    assert_eq!(lines.first().map(Vec::len), Some(1), "reaching");
    let last = lines.last().expect("a frame");
    assert_eq!(last.len(), 6, "{} frames", lines.len());
    let source = f
        .world
        .tractor_source_pos(ship, tractor_id)
        .expect("the source")
        .to_words();
    let target = f.world.get(near).expect("the loot").engine.position;
    let gap = |a: [f32; 3], b: [f32; 3]| {
        let d: f32 = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum();
        d.sqrt()
    };
    let (from, to) = (last[0][0].mid, last[0].last().expect("a quad").mid);
    assert!(gap(from, source) < 5.0, "{from:?} from {source:?}");
    let radius = f.world.physical_radius_r(near).0;
    let left = gap(to, target.to_words());
    assert!(left < radius + 5.0, "{left} from the loot of {radius}");
    assert!(
        lines.windows(2).all(|w| w[1][0].len() + 1 >= w[0][0].len()),
        "the beam grows"
    );

    let plays = |fx: &Hosts<NoParticles, RecordingSounds>| {
        let calls = fx.sounds.calls.iter();
        calls
            .filter(|c| c.starts_with("play "))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(plays(&fx).is_empty());
    let sent = player_tractor::request_tractor(&mut f.world, ship, None);
    assert_eq!(sent.len(), 1);
    assert!(update(&f.world, &f.objects, &mut fx).is_empty());
    assert_eq!(humming(&fx), 0);
    let [x, y, z] = source;
    assert_eq!(
        plays(&fx),
        [format!("play {complete_sound:#x} at {x} {y} {z}")]
    );
}

/// PT110: loot the player's tractor cannot take asks for its line
/// (`Event_0x14`, `Event_0x15`).
#[test]
fn a_refused_tractor_says_why() {
    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; nothing was refused");
        return;
    };
    let far = loot(&mut f, Vector::new(0.0, 0.0, -20000.0), b"commodity_boron");
    let near = loot(&mut f, Vector::new(0.0, 0.0, -300.0), b"commodity_boron");
    let ship = f.ship;
    let update = |f: &mut Fixture| {
        let out = game_app::space_frame::update_all(&mut f.world, &f.objects, 1, 1.0 / 30.0);
        out.voices
    };
    assert!(update(&mut f).is_empty());
    let line = |name: &[u8]| vec![(create_id(name), false)];
    let _ = player_tractor::request_tractor(&mut f.world, ship, Some(far));
    assert_eq!(update(&mut f), line(b"target_out_of_range"));
    assert!(update(&mut f).is_empty(), "once");
    // With an arm out a refusal says nothing.
    let _ = player_tractor::request_tractor(&mut f.world, ship, Some(near));
    let (tractor_id, _) = tractor(&f.world, ship);
    let _ = f.world.tractor_add_target(ship, tractor_id, far);
    assert!(update(&mut f).is_empty());
    // The one arm that is out loses its loot, now too big for the hold (an
    // engine of volume 400).
    if let Some(game_sim::object::KindData::Loot(l)) = f.world.get_mut(near).map(|o| &mut o.data) {
        l.contents_arch = create_id(b"ge_t_engine_01");
    }
    assert_eq!(update(&mut f), line(b"nnv_tractor_failure"));
    assert!(!tractor(&f.world, ship).1, "and the tractor stops");
}
