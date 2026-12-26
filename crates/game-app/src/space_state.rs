//! Entering space (`InitSpaceState`, `space_state.cpp:852-1016`, and
//! `SpawnPlayerShip`, `player_spawn.cpp:376-474`; work package P5.4): the
//! client's dialogue with the server on the way into a system.
//!
//! This part holds the server's side of the entry, in the C++ order: the
//! ship requested (`RequestCreateShip`) and waited for, the system entered,
//! the player's ship registered and launched (`PlayerLaunch`, the request
//! `REQUESTLAUNCH`), the server's pump (`IServer::Update`), and the wait
//! for the launch. The loading screen, the scene, the cockpit, the cameras
//! and the state's events between those steps are the rest of P5.4; none
//! of them talks to the server.

use game_sim::object::World;
use game_sim::protocol::to_server::{RequestCreateShip, RequestLaunch};
use game_sim::protocol::{ClientMessage, ToClient, ToServer};
use neuron_core::diag::tick_profile::{self, ClientTickSection};
use neuron_core::net::transport::Transport;

use crate::environment::fields::{FieldOptions, SpaceFields, SpaceNebula};
use crate::environment::gate_tunnel::GateTunnels;
use crate::login::wait_in_entry;
use crate::objects::{ClientObject, ClientObjectKind, ClientObjects};
use crate::receiver::ClientLink;
use crate::session::{Session, tick_modal_server};
use crate::space_camera::{GameCamera, SpaceCameraMode};
use crate::space_camera_third::{
    CameraShake, ChaseCx, ChaseWarning, ShakeHits, ShipCameraTable, ThirdPersonCamera,
};

/// How the entry ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceEntry {
    /// The ship launched: `InitSpaceState` answers true.
    Entered,
    /// No answer in single player: `SetClientQuitRequested(true)`, the
    /// frame loop ends.
    Quit,
    /// No answer from a remote server: `G_bServerDisconnected`.
    Disconnected,
}

/// The server's part of `InitSpaceState` with the player's ship spawned
/// between its waits. Without an answer to the ship request the entry stops
/// there; without the launch it ends after the rest, as the C++ does.
///
/// `refresh` is `RefreshLoadingProgress` at the time it is given: called
/// where `InitSpaceState` and `LoadSpaceSceneSlice` call it, and after
/// each of the waits' server ticks (the server's `Update` refreshes the
/// loading screen itself, D1305). On a remote server `look` is asked in
/// the waits whether to go on ([`crate::login::wait_in_entry`]).
#[allow(clippy::too_many_arguments)]
pub fn enter_space<T, S>(
    link: &mut ClientLink<T>,
    mut session: Option<&mut S>,
    tunnels: &mut GateTunnels,
    fields: &mut crate::environment::entry::EntryFields,
    now: &mut dyn FnMut() -> f64,
    refresh: &mut dyn FnMut(f64),
    look: &mut dyn FnMut(f64) -> bool,
) -> SpaceEntry
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    camera_ready(&mut link.receiver.player.space_scripts);
    // IServer slot 64 RequestCreateShip, then ClearPlayerCreateShipResponse
    // and the wait on the answered byte.
    link.send(ToServer::Client(ClientMessage::RequestCreateShip(
        RequestCreateShip {},
    )));
    link.receiver.player.create_ship_answered = false;
    link.receiver.player.create_ship_result = 0;
    wait_in_entry(
        link,
        session.as_deref_mut(),
        |r| r.player.create_ship_answered,
        now,
        refresh,
        look,
    );
    if !link.receiver.player.create_ship_answered {
        return no_answer(link);
    }
    // `RefreshLoadingProgress` before `LoadSpaceSceneSlice`.
    refresh(now());

    // GateTunnelIniLoad of `[Data] gate_tunnels`: the tunnels' curves are
    // built from the shared rand before the system is entered (D1421).
    tunnels.load(
        session.as_deref_mut().and_then(|s| s.world().data_source()),
        &mut link.receiver.objects.rand,
    );
    // `LoadSpaceSceneSlice`'s `JumpEffectIniLoad` (no draws).
    link.receiver.jumps.descs = session
        .as_deref_mut()
        .and_then(|s| s.world().data_source())
        .filter(|_| !tunnels.jump_effect_path.is_empty())
        .map(|src| crate::jump::load_jump_effects(src, &tunnels.jump_effect_path))
        .unwrap_or_default();
    link.receiver.jumps.ship_desc = session
        .as_deref_mut()
        .and_then(|s| s.world().data_source())
        .filter(|_| !tunnels.jump_effect_path.is_empty())
        .map(|src| crate::jump::load_jump_ship_effect(src, &tunnels.jump_effect_path))
        .unwrap_or_default();
    // The jumps run the loaded tunnels (`FJumpShipEffect`'s `Tunnel`).
    link.receiver.jumps.tunnels = std::mem::take(&mut tunnels.tunnels);
    // `LoadSpaceSceneSlice`'s own `RefreshLoadingProgress`, then the one
    // before `StarSysEnter`.
    refresh(now());
    refresh(now());

    // StarSysEnter(GetPlayerStarSystemIdbaseline()): the system's physics
    // and its solars. Without a session there is no world: only the
    // physics flag is raised.
    link.receiver.player.forget_music();
    let system = player_system(link);
    match session.as_deref_mut() {
        Some(s) => {
            let _ = crate::star_system::enter_system(
                s.world(),
                &mut link.receiver.objects,
                fields,
                system,
            );
        }
        None => link.receiver.objects.physics_active = true,
    }
    refresh(now());

    spawn_player_ship(link, session.as_deref_mut());

    // IServer slot 11 Update: rpclocal's pump, the client's delivery first,
    // between two `RefreshLoadingProgress`.
    refresh(now());
    tick_modal_server(session.as_deref_mut(), true, |s| {
        link.deliver_all(Some(s.world()));
    });
    refresh(now());

    wait_in_entry(
        link,
        session,
        |r| r.player.launch_acknowledged,
        now,
        refresh,
        look,
    );
    // The launch's beam (`SendServerLaunch`, delivered in the wait) is the
    // caller's to apply ([`apply_launch_placement`]): the C++ installs and
    // attaches the "player" camera before this wait, on the ship as the
    // server's launch and the mission's start left it (PT76).
    if link.receiver.player.launch_acknowledged {
        SpaceEntry::Entered
    } else {
        no_answer(link)
    }
}

/// `bCameraReady` raised (`space_state.cpp:887`, before the entry's
/// server waits): a camera mode or docking frame asked for before it, while
/// docked (`RequestSpaceCameraMode` with the flag down, a mission's revert),
/// was dropped as the C++ returns at once; a script request keeps its place
/// (`SetupSpaceScriptCamera` reads no flag). The requests made from here on
/// (the launch's docking camera, `LaunchFromDock`) find the cameras ready
/// and are applied once the controller is made.
pub fn camera_ready(requests: &mut Vec<crate::space_camera_script::SpaceCameraRequest>) {
    requests.retain(|r| matches!(r, crate::space_camera_script::SpaceCameraRequest::Script(_)));
}

/// The jump part of each ship's update (`FClientShipGameobj::update`,
/// [`crate::jump`]): the steps the jumps' state changes ask for, on the
/// shared world. The player camera is taken here; the fades, the arrival
/// caption and the NeuroNet's screen flag go to the client's frame
/// ([`SpaceApp::jump_presentation`]).
/// The effects of a jump that ended with its ship end too, and what the
/// watched ship's jump does to the cameras is noted
/// ([`SpaceApp::jump_views`]).
pub fn update_jumps<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    dt: f32,
) {
    let player = link.receiver.player.character_id;
    let receiver = &mut link.receiver;
    // `~FClientShipGameobj` takes the ship's jump with it.
    let objects = &receiver.objects;
    receiver
        .jumps
        .ships
        .retain(|&id, _| objects.find(id, 1).is_some());
    // The ships in their list's order; one marked done is not updated
    // (`Slot158`).
    let ships: Vec<(u32, Option<game_sim::object::ObjHandle>)> = objects
        .bucket(crate::objects::ClientObjectKind::Ship)
        .filter(|(key, _)| !objects.is_done(*key))
        .map(|(_, o)| (o.id, o.handle))
        .filter(|(id, _)| receiver.jumps.ships.contains_key(id))
        .collect();
    let order: Vec<u32> = ships.iter().map(|(id, _)| *id).collect();
    let handles: std::collections::BTreeMap<u32, game_sim::object::ObjHandle> = ships
        .into_iter()
        .filter_map(|(id, h)| Some((id, h?)))
        .collect();
    let steps = receiver
        .jumps
        .update(&mut receiver.objects.rand, dt, player, &order, &|id| {
            handles.get(&id).copied()
        });
    run_jump_steps(app, link, world, weapons, steps);
    let jumps = &link.receiver.jumps;
    let data = app.weapon_data.clone();
    app.jump_effects.keep(
        |id| jumps.ships.contains_key(&id),
        &mut crate::jump_effects::JumpFxCx {
            world,
            objects: &link.receiver.objects,
            effects: &mut app.effects,
            db: &data.effects,
            fx: &mut *weapons.fx,
            options: weapons.options,
        },
    );
    app.jump_views = handles
        .into_iter()
        .filter_map(|(id, h)| {
            let jump = jumps.ships.get(&id)?;
            Some((h, (jump.shake_amplitude(), matches!(jump.state, 2 | 3))))
        })
        .collect();
}

/// What the deliveries asked of the jumps (`BeginJumpOut`, `BeginJumpIn`):
/// the tunnel's effect, the player camera and the camera's cut, made after
/// the messages, before the server's frame.
fn delivered_jumps<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
) {
    let steps = std::mem::take(&mut link.receiver.jumps.queued);
    run_jump_steps(app, link, world, weapons, steps);
}

/// The jumps' steps in order.
fn run_jump_steps<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    steps: Vec<crate::jump::JumpStep>,
) {
    let player = link.receiver.player.character_id;
    for step in steps {
        match step {
            crate::jump::JumpStep::Effect(fx) => {
                let data = app.weapon_data.clone();
                app.jump_effects.play(
                    fx,
                    &mut crate::jump_effects::JumpFxCx {
                        world: &*world,
                        objects: &link.receiver.objects,
                        effects: &mut app.effects,
                        db: &data.effects,
                        fx: &mut *weapons.fx,
                        options: weapons.options,
                    },
                );
            }
            crate::jump::JumpStep::CameraCut => {
                if let Some(camera) = app.cameras.active_camera_mut() {
                    camera.cut = true;
                }
            }
            crate::jump::JumpStep::PendingSystem(system) => {
                link.receiver.player.pending_jump_system = system;
            }
            crate::jump::JumpStep::JumpIn {
                ship,
                position,
                orientation,
                speed,
            } => world.jump_in(ship, position, orientation, speed),
            crate::jump::JumpStep::Beam {
                ship,
                position,
                orientation,
            } => world.beam_object(ship, position, orientation),
            step @ crate::jump::JumpStep::Ended { ship } => {
                world.set_control_exclusion(ship, 0);
                app.jump_presentation.push(step);
            }
            crate::jump::JumpStep::EnterTunnel { ship } => world.end_jump_out(ship),
            crate::jump::JumpStep::Leave { ship } => {
                let found = link.receiver.objects.find(ship, 1);
                if let Some((key, h)) = found.and_then(|(k, o)| Some((k, o.handle?))) {
                    world.set_collisions(h, false);
                    // Its record goes in the frame's reap, and on a remote
                    // server the client's own ship with it. In single player
                    // the ship is the server's, which ends it now.
                    app.destruction.landed(key, h, &mut link.receiver.objects);
                    if world.config().single_player {
                        world.mark_jumped_out(h);
                    }
                }
            }
            crate::jump::JumpStep::DropTarget { ship } => {
                let ship = link.receiver.objects.find(ship, 1);
                if let Some(h) = ship.and_then(|(_, o)| o.handle) {
                    world.drop_ship_target(h);
                }
            }
            crate::jump::JumpStep::PlayerCamera => {
                let ship = link
                    .receiver
                    .objects
                    .find(player, 1)
                    .and_then(|(_, o)| o.handle);
                app.switch_applied(world, b"player", ship);
                app.jump_presentation.push(step);
            }
            step @ (crate::jump::JumpStep::FadeOut
            | crate::jump::JumpStep::FadeIn
            | crate::jump::JumpStep::ArrivalCaption) => app.jump_presentation.push(step),
        }
    }
}

/// The landing part of each ship's update (`Action_Land::update` from the
/// ship's `ActionDB`): each landing's clock runs by the step; once it is
/// due the player's ship asks for the dock's base (`SetPendingLandBase`)
/// and the action goes; any other ship's goes too and the ship leaves the
/// client's records in the frame's reap (`Slot15c(true)` marks it,
/// `ClientObjDb_Reap` removes it; its collisions are already off), the
/// server destroying the ship (D1290): these ships are returned, for
/// [`crate::destruction::Destruction::landed`]. A ship that is gone takes
/// its landing with it.
#[must_use]
pub fn update_lands(
    receiver: &mut crate::receiver::ClientReceiver,
    world: &mut World,
    dt: f32,
) -> Vec<(crate::objects::GameobjKey, game_sim::object::ObjHandle)> {
    let mut landed = Vec::new();
    let lands = std::mem::take(&mut receiver.lands);
    for (id, player) in lands {
        let Some((key, h)) = receiver
            .objects
            .find(id, 1)
            .and_then(|(key, o)| Some((key, o.handle?)))
        else {
            continue;
        };
        match world.land_update(h, dt) {
            None if world.land_state(h).is_some() => receiver.lands.push((id, player)),
            None => {}
            Some(base) => {
                if player {
                    receiver.player.pending_land_base = base;
                } else {
                    // `Slot15c(true)`: the landed ship leaves the client's
                    // records in the frame's reap.
                    landed.push((key, h));
                    world.end_land(h);
                    continue;
                }
                world.end_land(h);
            }
        }
    }
    landed
}

/// The nebulae the objects are in (`Slot1b8` in `FClientGameobj::update`,
/// after the object's actions): [`crate::objects::ClientObjects::
/// update_nebulae`] over the system's list, a ship's jump state as the last
/// frame left it.
fn object_nebulae<T>(app: &mut SpaceApp, link: &mut ClientLink<T>, world: &World, dt: f32) {
    load_nebulae(app, world);
    let receiver = &mut link.receiver;
    let player = receiver
        .objects
        .find(receiver.player.character_id, 1)
        .map(|(key, _)| key);
    let jumps = &receiver.jumps.ships;
    receiver.objects.update_nebulae(
        world,
        app.nebulae.as_deref().unwrap_or_default(),
        app.field_options,
        player,
        &|id| jumps.get(&id).is_some_and(|j| matches!(j.state, 2 | 3)),
        dt,
    );
}

/// The bays the jettisons opened (`FClientShipGameobj::update`'s +0xe4
/// countdown): once a ship's time is up its bay closes as often as it
/// opened. A ship that is gone takes its count with it.
fn update_bays(receiver: &mut crate::receiver::ClientReceiver, world: &mut World, dt: f32) {
    let objects = &receiver.objects;
    receiver.open_bays.retain(|&id, (left, count)| {
        let Some(h) = objects.find(id, 1).and_then(|(_, o)| o.handle) else {
            return false;
        };
        let remaining = f64::from(*left) - f64::from(dt);
        *left = remaining as f32;
        if remaining > 0.0 {
            return true;
        }
        for _ in 0..*count {
            let _ = world.close_bay(h);
        }
        false
    });
}

/// `ProcessPendingSystemSwitch`, once per space frame: with a pending jump
/// system, the player's ship leaves its system and enters the pending one
/// with its body's parameters ([`crate::jump::switch_system`]), the trade
/// lanes' nodes go (`TradeLaneShutdown`) and the old system's client
/// records but the ship's (`StarSysLeave`'s `ClientObjDb_ClearExcept`; its
/// other parts are D1425's), the star
/// system is entered (`StarSysEnter`), and the local server hears
/// `SystemSwitchOutComplete`
/// with the ship's id. The new system comes back.
pub fn process_pending_system_switch<T>(
    link: &mut ClientLink<T>,
    world: &mut World,
    fields: &mut crate::environment::entry::EntryFields,
) -> Option<u32>
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    let system = std::mem::take(&mut link.receiver.player.pending_jump_system);
    if system == 0 {
        return None;
    }
    let left = player_system(link);
    // `SetPlayerStarSystemIdbaseline(G_PendingJumpSystem)`, between the
    // leave and the entry (nothing in them reads it).
    if let Some(r) = link.receiver.login.selected.as_mut() {
        r.system_id = system;
    }
    crate::login::mark_system_visited(link, world, system);
    let ship_id = link.receiver.player.character_id;
    let ship = link
        .receiver
        .objects
        .find(ship_id, 1)
        .and_then(|(_, o)| o.handle);
    let objects = &mut link.receiver.objects;
    let lanes = &mut link.receiver.lanes;
    let mut enter = |w: &mut World| {
        let player = objects.find(ship_id, 1).map(|(k, _)| k);
        // `StarSysLeave(player)`'s `TradeLaneShutdown`, then its
        // `ClientObjDb_ClearExcept`: the old system's records go, the
        // player's ship stays.
        lanes.shutdown(&crate::tradelane::LaneView {
            world: &*w,
            objects: &*objects,
            player,
        });
        let keep: Vec<_> = player.into_iter().collect();
        for &key in &keep {
            objects.forget_nebula(key);
        }
        objects.clear_except(&keep);
        w.keep_client_lights(ship);
        crate::star_system::leave_own_system(w, left, Some(system));
        let _ = crate::star_system::enter_system(w, objects, fields, system);
    };
    match ship {
        Some(h) => {
            let _ = crate::jump::switch_system(world, h, system, enter);
        }
        None => enter(world),
    }
    link.receiver.player.forget_music();
    link.send(ToServer::Client(ClientMessage::SystemSwitchOutComplete(
        game_sim::protocol::to_server::SystemSwitchOutComplete { value: ship_id },
    )));
    Some(system)
}

/// `SendServerLaunch`'s beam (`beam_object(Position, Orient, false)`),
/// recorded by the receiver: the ship of that id in the world moved to the
/// pose. Nothing without one.
pub fn apply_launch_placement<T>(link: &mut ClientLink<T>, world: &mut World) {
    let Some((id, position, orientation)) = link.receiver.player.launch_placement.take() else {
        return;
    };
    let handle = link
        .receiver
        .objects
        .find(id, 1)
        .and_then(|(_, o)| o.handle);
    if let Some(h) = handle {
        world.beam_object(h, position, orientation);
    }
}

/// `SpawnPlayerShip`: the player's ship made from the selected character
/// (in single player in the shared world, record 0002, `CShip::init` with
/// the fields `ApplyCharacterSelectEquipFields` and
/// `NotifyCharacterSelectComplete` kept), registered in the object
/// database, the launch acknowledgement cleared and
/// `PlayerLaunch(ship, connection)` sent.
///
/// The parameters: the id `G_PlayerCharacterId`, the owner the connection,
/// the reputation group the select answer's (`GetPlayerSpawnSystemId`, -1
/// before one), the comm costume, the voice, the hit points the hull
/// status times the archetype's, the player's equipment (each on the
/// hardpoint it names, `StringAlloc`, or in the cargo bay) and collision
/// groups, and the group's rank; at the origin with the identity, as
/// `CSimple::CreateParms` leaves them, until the launch beams it. Without
/// a session there is no world: only the object is registered. The game
/// object's render set-up (the companions' `Load`, the instance tree's
/// materials) is the renderer's; of slot 92 (`Slot170`) the port makes the
/// local player's ship its behaviour interface for the "Player" state
/// graph, as the reference does before `PlayerLaunch`, and turns the ship's
/// collisions on.
pub fn spawn_player_ship<T, S>(link: &mut ClientLink<T>, session: Option<&mut S>)
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    // `new FClientShipGameobj()` first.
    link.receiver.objects.construct_ship();
    let id = link.receiver.player.character_id;
    // `Archetype::GetShip(GetPlayerShipArchetypeIdbaseline())`
    // (`player_spawn.cpp:369-375`): the archetype `SendServerSetShipArch`
    // last wrote, not the selected character's saved record.
    let archetype = link.receiver.player.ship_arch;
    let world: Option<&mut World> = session.map(|s| s.world());
    let mut note = crate::receiver::PlayerShipNote {
        id,
        archetype,
        world: world.is_some(),
        ..Default::default()
    };
    let handle = world.map(|w| {
        let spawned = match player_ship_spawn(link, w, id, archetype) {
            Some((system, spawn)) => {
                note.items = spawn.equipment.len();
                match w.spawn_ship(system, &spawn) {
                    Ok(h) => Some(h),
                    Err(e) => {
                        note.error = Some(format!("{e:?}"));
                        None
                    }
                }
            }
            None => {
                note.error = Some("no spawn (no selected record or unknown archetype)".into());
                None
            }
        };
        (spawned, w)
    });
    let object = ClientObject {
        id,
        kind: ClientObjectKind::Ship,
        archetype,
        handle: handle.as_ref().and_then(|(h, _)| *h),
        remote_physics: true,
    };
    let ship = object.handle;
    match handle {
        Some((_, world)) => {
            let key = link.receiver.objects.register(object, world);
            if let Some(h) = ship {
                note.lights = link.receiver.objects.activate_lights(world, h, key);
                note.mounted = world
                    .get(h)
                    .and_then(|o| o.equipped.as_deref())
                    .map_or(0, |eq| {
                        eq.equipment
                            .iter()
                            .filter(|e| e.mount.as_ref().is_some_and(|m| m.connected))
                            .count()
                    });
                // The game object's slot 92 (`FClientShipGameobj::Slot170`,
                // `client_gameobj.cpp:2816-2823`): after the equipped
                // object's own (the registration, whose draws come first in
                // the shared `rand`; once D2008), the local player's ship gets
                // its behaviour interface for the "Player" state graph,
                // before the launch reaches the server (whose `SpaceEnter`
                // then finds it).
                let graph = world
                    .data()
                    .state_graphs
                    .find(b"Player", game_sim::ai::state_graph::GraphType::Leader);
                let _ = world.create_behavior_interface(h, graph);
                // Its last step (`:2826-2827`): collisions back on unless
                // the ship is launching or jumping. The spawn left them
                // off, and only a launch or a jump-in ends with them on, so
                // a ship that starts in open space needs this.
                if !world.is_launching(h) && !world.is_jumping(h) {
                    world.set_collisions(h, true);
                }
            }
        }
        None => {
            link.receiver.objects.register(object, &());
        }
    };
    link.receiver.player.ship_note = Some(note);
    link.receiver.player.launch_acknowledged = false;
    link.send(ToServer::Client(ClientMessage::RequestLaunch(
        RequestLaunch { value: id },
    )));
}

/// The system and `CShip::CreateParms` of [`spawn_player_ship`]; `None`
/// without a selected character or for an unknown ship archetype (the
/// reference tests neither).
fn player_ship_spawn<T>(
    link: &ClientLink<T>,
    world: &mut World,
    id: u32,
    archetype: u32,
) -> Option<(u32, game_sim::object::world::ShipSpawn)> {
    let record = link.receiver.login.selected.as_ref()?;
    let arch_hit_pts = world
        .data()
        .archetypes
        .ships
        .get(&archetype)?
        .eq_obj
        .root
        .hit_pts;
    let mut spawn = game_sim::object::world::ShipSpawn::new(
        archetype,
        0,
        neuron_core::math::Vector::ZERO,
        neuron_core::math::Matrix::IDENTITY,
    );
    spawn.id = Some(id);
    spawn.owner_player = link.receiver.login.connection_id;
    #[allow(clippy::cast_possible_wrap)]
    let vibe = link
        .receiver
        .login
        .char_select
        .as_ref()
        .map_or(-1, |c| c.rep_instance as i32);
    spawn.vibe = vibe;
    if let Some(c) = &record.com_costume {
        spawn.costume = game_sim::data::costume::Costume {
            part_ids: c.parts,
            accessory_ids: c.accessories.clone(),
        };
    }
    spawn.voice = record.voice_id;
    #[allow(clippy::cast_possible_truncation)]
    {
        spawn.hit_pts = (f64::from(record.hull_status) * f64::from(arch_hit_pts)) as f32;
    }
    spawn.equipment = player_spawn_equipment(&link.receiver.player.equipment, world);
    spawn.collision_groups = Some(
        record
            .collision_groups
            .iter()
            .map(|g| (g.id, g.health))
            .collect(),
    );
    spawn.rank = world.vibes().0.rank(vibe).1;
    Some((player_system(link), spawn))
}

/// `EquipDescVector(GetPlayerEquipDescListbaseline())`
/// (`player_spawn.cpp:423`): the ship's equipment from the player's list
/// as the select and the server's equipment calls since left it
/// (`PlayerState::equipment`), not the selected character's record; each
/// item on the hardpoint it names (`StringAlloc`) or in the cargo bay.
fn player_spawn_equipment(
    items: &[game_sim::protocol::records::EquipRecord],
    world: &mut World,
) -> Vec<game_sim::data::equip_desc::EquipDesc> {
    items
        .iter()
        .map(|e| {
            let mut desc = game_sim::data::equip_desc::EquipDesc::new(world.strings());
            desc.arch_id = e.arch_id;
            desc.count = e.count;
            desc.health = e.health;
            desc.id = e.id;
            desc.equipped = e.equipped;
            desc.mission = crate::receiver::player_equipment::is_mission(e);
            let name = e.hardpoint.strip_suffix(&[0]).unwrap_or(&e.hardpoint);
            if name.is_empty() {
                desc.make_internal(world.strings());
            } else {
                desc.hardpoint = world.strings_mut().alloc(name, false);
            }
            desc
        })
        .collect()
}

/// `StarSysLeave`'s environment at a jump's system switch: the effects'
/// lights taken off their animations (`GameLightLeaveSystem`), the dust shut
/// down (`SpaceDustShutdown`), the star sphere, stars and lights released
/// ([`crate::space_scene::SpaceScene::leave_system`]), the nebulae
/// destroyed and the system's music forgotten, so the next frames load the
/// new system's from its file (`StarSysLoadIni`) as the first frames in
/// space do. The fields and the client objects go in
/// [`process_pending_system_switch`].
fn star_sys_leave(app: &mut SpaceApp, weapons: &mut WeaponsFrame<'_>) {
    // `GameLightLeaveSystem`, before the dust and the nebulae go.
    app.effects.game_lights.leave_system();
    let mut fx = crate::space_effects::DustFx {
        effects: &mut app.effects,
        db: &app.weapon_data.effects,
        fx: &mut *weapons.fx,
        particles: weapons.options.particles,
    };
    app.dust.shutdown(&mut fx);
    app.dust_loaded = false;
    for n in app.nebulae.iter_mut().flatten() {
        n.release_light(&mut app.effects.game_lights);
    }
    #[cfg(feature = "volumetric-nebula")]
    app.volume.leave_system(&mut app.effects.game_lights);
    app.nebulae = None;
    app.music = None;
    app.scene.leave_system();
}

/// `StarSysUpdate`'s dust (`SpaceDustUpdate`, P5.8), before its music:
/// the system's `[Dust]` names set at the first frame
/// (`SpaceDustSetSystemDust` from `StarSysLoadIni`), then the dust placed
/// on the active camera with the detail and background option, the zone
/// dust from the smallest zone flagged 0x200000 at the dust frame.
fn star_sys_dust(app: &mut SpaceApp, world: &World, weapons: &mut WeaponsFrame<'_>) {
    let system = app.system;
    if !app.dust_loaded {
        app.dust_loaded = true;
        let file = crate::star_system::system_file_path(world, system)
            .and_then(|path| crate::star_system::StarSystemFile::load(world.data_source()?, &path));
        for name in file.iter().flat_map(|f| f.dust.iter()) {
            app.dust.set_system_dust(name);
        }
    }
    let Some(camera) = app.cameras.active_camera() else {
        return;
    };
    let transform = neuron_core::math::Transform {
        rotation: camera.camera.world,
        translation: camera.camera.world_pos,
    };
    let data = world.data();
    let zone_at = |p| crate::environment::dust::dust_zone_at(data, system, p);
    let mut fx = crate::space_effects::DustFx {
        effects: &mut app.effects,
        db: &app.weapon_data.effects,
        fx: &mut *weapons.fx,
        particles: weapons.options.particles,
    };
    app.dust.update(
        &transform,
        app.dust_detail,
        app.dust_background,
        zone_at,
        &mut fx,
    );
    app.dust_note = Some((transform, app.dust_detail, app.dust_background));
}

/// `StarSysUpdate`'s asteroid fields after its nebulae
/// (`CliAsteroidUpdateFields`, P5.8, PT75): the dynamic asteroids about
/// the active camera, from the client's shared `rand` (the objects'
/// generator, linked to it, taken for the update and put back).
fn star_sys_asteroids<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    ship: Option<game_sim::object::ObjHandle>,
    fields: &mut crate::environment::entry::EntryFields,
    dt: f32,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    let Some(camera) = app.cameras.active_camera() else {
        return;
    };
    let player_in_lane = ship.is_some_and(|h| {
        world
            .get(h)
            .is_some_and(|o| o.kind == game_sim::object::ObjectKind::Ship)
            && world.is_using_tradelane(h)
    });
    let frame = crate::environment::dynamic_asteroids::FieldsFrame {
        camera_pos: camera.camera.world_pos.to_words(),
        camera_orientation: camera.camera.world.to_words(),
        cut: camera.cut,
        dt,
        player_in_lane,
        system: app.system,
    };
    // `CliAsteroidUpdate`'s head, once and with the options off too: the
    // nebula at the zone's centre (`+0xd4`).
    for field in &mut fields.fields {
        if field.nebula.is_none() {
            field.nebula = Some(field.field_zone.as_ref().and_then(|zone| {
                crate::environment::fields::find_nebula(
                    app.nebulae.as_deref().unwrap_or_default(),
                    app.field_options,
                    zone.pos.to_words(),
                    None,
                )
                .0
            }));
        }
    }
    let mut rng = std::mem::take(&mut link.receiver.objects.rand);
    crate::environment::dynamic_asteroids::update_fields(
        &mut fields.fields,
        app.asteroid_options,
        &frame,
        world,
        &mut rng,
    );
    link.receiver.objects.rand = rng;
    // The `dynast` records' notes, in the fields' and managers' order.
    for field in &mut fields.fields {
        for manager in &mut field.dynamic {
            if let Some(note) = manager.note.take() {
                app.dynast_notes.push(note);
            }
        }
    }
}

/// The client's own walk of the common fields on a remote server, then
/// `CliAsteroidUpdate`'s cube events ([`crate::environment::field_rocks`]),
/// which stand for one frame:
/// the rocks of the cubes that filled get their client records, those of
/// the cubes that went far lose theirs (`Slot15c(true)`, whose collisions
/// go off at once and whose record `ClientObjDb_Reap` drops at the frame's
/// end). Nothing the fields' updates do reads these records, so every
/// field's events are applied before the first field's dynamic asteroids.
fn field_rocks<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    fields: &mut crate::environment::entry::EntryFields,
    dt: f32,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    if app.cameras.active_camera().is_none() {
        return;
    }
    crate::environment::field_rocks::fill(world, app.system, app.asteroid_options, dt);
    let gone = crate::environment::field_rocks::update(
        &mut fields.fields,
        app.asteroid_options,
        app.system,
        world,
        &mut link.receiver.objects,
    );
    let objects = &mut link.receiver.objects;
    for key in gone {
        if let Some(h) = objects.get(key).and_then(|o| o.handle) {
            world.set_collisions(h, false);
        }
        app.destruction.vanish(key, objects);
    }
}

/// `CliDynamicAsteroidDraw`'s effect part, in `CliAsteroidTickFields`'
/// draw (`ASTEROIDS` on): with `DYN_ASTEROIDS` on, a camera and a manager
/// with its slots and a visible rock, each active rock above the visible
/// alpha sets its particle's intensity to its alpha (`ParticleSetIntensity`)
/// and has its effect list swept (`GameobjSweepEffectList`: each live
/// particle takes the head flag, `+0x08 |= 1`, and is linked). The rocks'
/// mesh is drawn with the fields ([`field_cubes`]), and the sweep's freeing of the nodes with
/// nothing alive is not ported, as on the objects' lists (D1435).
pub fn sweep_dynamic_rocks(
    app: &mut SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
    fx: &mut dyn crate::fx_host::FxHost,
) {
    use crate::environment::dynamic_asteroids::VISIBLE_ALPHA;
    use neuron_client::render::effects::set::SpaceEffect;
    let options = app.asteroid_options;
    if !options.asteroids || !options.dynamic {
        return;
    }
    let Some(camera_pos) = app.cameras.active_camera().map(|c| c.camera.world_pos) else {
        return;
    };
    for manager in fields.fields.iter_mut().flat_map(|f| &mut f.dynamic) {
        let Some(slots) = &manager.slots else {
            continue;
        };
        // `CameraPos`, which the loot roll reads.
        manager.camera_pos = camera_pos;
        if !manager.any_visible {
            continue;
        }
        for rock in slots.iter().flatten() {
            if !rock.active || rock.alpha <= VISIBLE_ALPHA {
                continue;
            }
            let Some((list, companion)) = app.rock_effects.get(&rock.handle) else {
                continue;
            };
            if let Some(p) = companion
                .particle
                .and_then(|id| app.effects.particles.get_mut(id))
            {
                p.set_intensity(rock.alpha, fx);
            }
            for id in list.nodes.iter().filter_map(|node| node.particle) {
                let Some(p) = app.effects.particles.get_mut(id) else {
                    continue;
                };
                if p.base.dead() {
                    continue;
                }
                p.base.flags |= 1;
                app.effects.particles.link(id);
            }
        }
    }
}

/// `CliDynamicAsteroidUpdate`'s effects for the rocks the update placed
/// (P5.8, neb1 f220): each drops the effect of its last placement
/// (`CliEffectListRemove`) and takes its archetype companion's
/// `particle_effect` as a one-shot on its instance with an identity frame
/// (`CliCreateEffectOneShot`), in the order the update placed them. The
/// effects draw nothing from the shared `rand`, so making them after the
/// update keeps its draws. The effect follows its rock
/// ([`crate::space_effects::rock_watch`]); the dropped one stays in the
/// world where the rock was before it was placed again, and runs out there
/// (PT102). A rock that is gone has its companion released and its list
/// cleared, each effect left where the rock was.
fn rock_effects<T>(
    app: &mut SpaceApp,
    link: &ClientLink<T>,
    world: &World,
    fields: &mut crate::environment::entry::EntryFields,
    weapons: &mut WeaponsFrame<'_>,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    use crate::effect_spawn::{EffectList, Placement, create_one_shot};
    let data = app.weapon_data.clone();
    let host = crate::space_effects::ObjectEffects {
        objects: &link.receiver.objects,
        view: world,
        lod: None,
        fields: None,
    };
    let released: Vec<_> = fields
        .fields
        .iter_mut()
        .flat_map(|f| &mut f.dynamic)
        .flat_map(|m| std::mem::take(&mut m.released))
        .collect();
    for rock in released {
        let Some((mut list, mut companion)) = app.rock_effects.remove(&rock.handle) else {
            continue;
        };
        rock.leave(
            list.nodes.iter().filter_map(|n| n.particle),
            &mut app.effects,
        );
        companion.clear(&mut app.effects, weapons.fx);
        list.clear(None, &mut app.effects, &host, weapons.fx);
    }
    for manager in fields.fields.iter().flat_map(|f| &f.dynamic) {
        let effect = manager
            .archetype
            .and_then(|a| data.cli.dynamic_asteroid_effect(a))
            .and_then(|e| data.effects.find(e));
        for was in &manager.placed {
            let rock = was.handle;
            if let Some((_, companion)) = app.rock_effects.get(&rock) {
                was.leave(companion.particle, &mut app.effects);
            }
            let (list, companion) = app
                .rock_effects
                .entry(rock)
                .or_insert_with(|| (EffectList::default(), Default::default()));
            list.remove(companion, &mut app.effects, &host, weapons.fx);
            let Some(arch) = effect else {
                continue;
            };
            let engine_index = world
                .get(rock)
                .and_then(|o| o.engine.instance)
                .map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
            if let Some(Some(made)) = create_one_shot(
                &mut app.effects,
                &data.effects,
                arch,
                Placement::Attached {
                    owner: crate::space_effects::rock_watch(engine_index),
                    engine_index,
                    local: neuron_core::math::Transform::IDENTITY,
                },
                Some(list),
                weapons.options,
                true,
                &host,
                weapons.fx,
            ) {
                *companion = made;
            }
        }
    }
    let gone: Vec<_> = app
        .rock_effects
        .keys()
        .copied()
        .filter(|&h| world.get(h).is_none())
        .collect();
    for h in gone {
        if let Some((mut list, mut companion)) = app.rock_effects.remove(&h) {
            for id in list.nodes.iter().filter_map(|n| n.particle) {
                if let Some(p) = app.effects.particles.get_mut(id)
                    && p.base.instance != -1
                {
                    p.base.detach_at_last_world();
                }
            }
            companion.clear(&mut app.effects, weapons.fx);
            list.clear(None, &mut app.effects, &host, weapons.fx);
        }
    }
}

/// `StarSysLoadIni`'s nebulae: the system's list (`system_nebulae`, with the
/// draw range from the system's far clip), made at the system's first frame,
/// before anything asks for it.
fn load_nebulae(app: &mut SpaceApp, world: &World) {
    let system = app.system;
    if app.nebulae.is_none() {
        let file = crate::star_system::system_file_path(world, system)
            .and_then(|path| crate::star_system::StarSystemFile::load(world.data_source()?, &path));
        let mut reports = game_sim::data::Reports::default();
        app.draw_range = file
            .as_ref()
            .and_then(|f| f.far_clip)
            .map_or(20_000.0, |far| far.max(1000.0) - 1000.0);
        app.nebulae = Some(match (file, world.data_source()) {
            (Some(file), Some(source)) => crate::environment::fields::system_nebulae(
                &world.data().universe,
                &file,
                source,
                &mut reports,
            ),
            _ => Vec::new(),
        });
        #[cfg(feature = "volumetric-nebula")]
        app.volume.enter_system(
            world
                .data_source()
                .map(|s| s as &dyn game_sim::data::DataSource),
        );
        // The exteriors the system entry made (D1724), by zone.
        let exteriors = std::mem::take(&mut app.entry_exteriors);
        for n in app.nebulae.iter_mut().flatten() {
            if let Some((_, x, files, clouds)) =
                exteriors.iter().find(|(z, ..)| *z == n.zone.nickname)
            {
                n.exterior = Some(x.clone());
                n.shape_files.clone_from(files);
                n.clouds.clone_from(clouds);
            }
        }
    }
}

/// `StarSysUpdate`'s nebulae (P5.8): each nebula's fog updated around the
/// active camera with both options on. The frame's field controller is the
/// draw's ([`select_draw_fields`]).
fn star_sys_nebulae(
    app: &mut SpaceApp,
    world: &World,
    rand: &mut neuron_core::rng::CrtRand,
    dt: f32,
) {
    load_nebulae(app, world);
    let Some(camera) = app.cameras.active_camera() else {
        return;
    };
    let p = camera.camera.world_pos;
    let (pos, cut) = ([p.x, p.y, p.z], camera.cut);
    let transform = neuron_core::math::Transform {
        rotation: camera.camera.world,
        translation: p,
    };
    let options = app.field_options;
    let nebulae = app.nebulae.get_or_insert_with(Vec::new);
    if options.effects && options.nebula {
        if !nebulae.is_empty() {
            app.nebula_update_note = Some((pos, cut, dt));
        }
        for (i, n) in nebulae.iter_mut().enumerate() {
            n.update_fog(pos, cut, dt);
            n.update_clouds(&transform, pos, rand);
            // The volumetric nebula's strikes may drive the light instead.
            #[cfg(feature = "volumetric-nebula")]
            let driven = app.volume.drives_light(i);
            #[cfg(not(feature = "volumetric-nebula"))]
            let driven = {
                let _ = i;
                false
            };
            if !driven {
                if let Some(color) = n.tick_ambient_light(pos, rand) {
                    let byte = color.into_iter().max().unwrap_or(0);
                    app.nebula_flash = Some(app.nebula_flash.map_or(byte, |b| b.max(byte)));
                }
                n.light_scene(&mut app.effects.game_lights);
            }
            // `NebulaDrawBolts`' sort: back to front while `+0x54` is
            // above 1.15, then `+0x54` cleared (the reference sorts in
            // the draw, once the zone is in view).
            if n.fog_amount < 1.0
                && n.timers[1] > 1.15
                && let Some(x) = n.exterior.as_mut()
            {
                x.sort(n.zone.pos, pos);
                n.timers[1] = 0.0;
            }
        }
    }
}

/// `StarSysUpdate`'s `TexturePanelsUpdateAll` (D1730): with `[EFFECTS]` on,
/// each planet ring's dust updated by the active camera's immersion in it,
/// from the shared `rand`, after the nebulae and before the asteroids.
fn star_sys_rings(
    app: &SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
    rand: &mut neuron_core::rng::CrtRand,
    dt: f32,
) {
    if !app.field_options.effects {
        return;
    }
    let Some(camera) = app.cameras.active_camera() else {
        return;
    };
    let transform = neuron_core::math::Transform {
        rotation: camera.camera.world,
        translation: camera.camera.world_pos,
    };
    for ring in &mut fields.rings {
        ring.update(&transform, dt, rand);
    }
}

/// `DrawScene`'s `SelectFieldControllers` (`space_scene_obj_draw.cpp`,
/// before the far pass): the frame's field controller about the active
/// camera, which the draw reads, with the oracle's `spacefields` after it.
/// The draw runs on every drawn frame, the frames whose update a held local
/// server tick skips included (PT77). The jump arm returns before it, with
/// the controller dropped (`G_FieldController = 0`), for the effects too.
pub fn select_draw_fields(app: &mut SpaceApp, in_tunnel: bool) {
    if in_tunnel {
        app.fields.controller = None;
        // The effects' walk reads the same global
        // (`GetSpaceFieldController` in `FParticleEffect::UpdateVisibility`):
        // with none, no field hides the particles of the player's ship, its
        // engine fire among them (PT336).
        if let Some(frame) = app.effects.field_frame.as_mut() {
            frame.fields.controller = None;
        }
        return;
    }
    let Some(camera) = app.cameras.active_camera() else {
        return;
    };
    let p = camera.camera.world_pos;
    let pos = [p.x, p.y, p.z];
    let options = app.field_options;
    let nebulae = app.nebulae.as_deref().unwrap_or_default();
    if !nebulae.is_empty() {
        app.fields_note = Some(pos);
    }
    let (fields, queue) =
        crate::environment::fields::select_field_controllers(nebulae, options, pos, app.draw_range);
    app.fields = fields;
    // `DrawFogOverlay`, with the camera in the controller's field.
    let overlay = if fields.enclosure == 0 {
        None
    } else {
        fields
            .controller
            .and_then(|i| app.nebulae.as_mut()?.get_mut(i))
            .and_then(crate::environment::fields::SpaceNebula::fog_overlay)
    };
    // The particle effects' field rules read the same frame (P5.6, D1405).
    app.effects.field_frame = Some(crate::space_effects::FieldFrame {
        queue,
        nebulae: app.nebulae.clone().unwrap_or_default(),
        fields,
        options,
        camera: p,
        overlay,
        replaced: Default::default(),
    });
}

/// `DrawScene`'s `NebulaVolume::BeginFrame` after
/// [`select_draw_fields`]: the volumetric nebulae of the frame (P6.4) and
/// what they replace, at the client's clock `now`. In the jump tunnel, with
/// no nebula near or once the engine refused one, nothing is replaced: the
/// far plane, the asteroid cubes and the plain nebulae are the reference's.
#[cfg(feature = "volumetric-nebula")]
pub fn begin_volumes(app: &mut SpaceApp, in_tunnel: bool, now: f64) {
    use crate::environment::volume::{Eye, Frame};
    if std::mem::take(&mut app.effects.volumes_refused) {
        app.volume.refuse();
    }
    let options = app.field_options;
    let replaced = app.volume.begin_frame(
        &Frame {
            nebulae: app.nebulae.as_deref().unwrap_or_default(),
            fields: app.fields,
            eye: app.cameras.active_camera().map(|c| Eye::of(&c.camera)),
            enabled: options.effects && options.nebula && !in_tunnel,
            scene_far: app.draw_range + 1000.0,
            now,
        },
        &mut app.effects.game_lights,
    );
    // `None` keeps the plain nebula's.
    app.nebula_flash = app.nebula_flash.max(app.volume.flash());
    if let Some(frame) = app.effects.field_frame.as_mut() {
        if frame
            .fields
            .controller
            .is_some_and(|i| replaced.of(i).overlay)
        {
            frame.overlay = None;
        }
        frame.replaced = replaced;
    }
}

/// The frame's volumetric nebulae for the engine's draw, once the scene
/// and the asteroid fields are known: `NoteStarGlow`'s suns and
/// `NoteOpaqueSphere`'s planets with them.
#[cfg(feature = "volumetric-nebula")]
pub fn draw_volumes(app: &mut SpaceApp, asteroid_fade: Option<AsteroidFade>) {
    use crate::environment::volume::{Glow, KeyStar, Notes};
    let suns = &app.effects.star_billboards;
    let (alpha, scale) = app.effects.star_factors;
    let notes = Notes {
        glows: suns
            .iter()
            .filter(|s| s.glow_shape.is_some())
            .map(|s| {
                let center = s.star.center.as_ref().map_or(0.0, |c| c.scale);
                // Its solar draws it whole besides the star list.
                let (alpha, scale) = if s.node.is_some() {
                    (alpha.max(1.0), scale.max(1.0))
                } else {
                    (alpha, scale)
                };
                Glow {
                    position: s.position,
                    radius: s.star.radius * scale * s.star.glow.scale.max(center),
                    alpha,
                }
            })
            .collect(),
        spheres: app.scene.planets.clone(),
        asteroid_fade,
    };
    // `StarSphereList`'s first star.
    let star = app
        .scene
        .first_star
        .map(|(position, colour)| KeyStar { position, colour });
    app.effects.volumes =
        app.volume
            .draws(app.nebulae.as_deref().unwrap_or_default(), star, &notes);
}
#[cfg(feature = "volumetric-nebula")]
use crate::environment::volume::AsteroidFade;

/// What the volumetric nebula draws in the nebulae's place this frame.
fn replaced(app: &SpaceApp) -> crate::environment::replaced::Replaced {
    app.effects
        .field_frame
        .as_ref()
        .map(|f| f.replaced.clone())
        .unwrap_or_default()
}

/// The longer cube walk of a field under a volumetric nebula.
fn extended_fill(
    replaced: &crate::environment::replaced::Replaced,
    field: &crate::environment::billboards::ClientAsteroidField,
) -> Option<crate::environment::replaced::ExtendedFill> {
    let zone = field.field_zone.as_ref()?;
    let params = &field.file.field;
    let fill = f64::from(params.fill_dist) * f64::from(field.detail_scale);
    replaced.asteroid_fill(zone.pos, zone.radius(), params.cube_size, fill)
}

/// `CliAsteroidTickOne`'s billboards under a volumetric nebula: they take
/// over where the longer cube walk fades. The planes as they were come
/// back, to be set again after the placement.
pub fn extend_billboards(
    app: &SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
) -> Vec<(usize, [f32; 2])> {
    let replaced = replaced(app);
    let mut saved = Vec::new();
    if replaced.asteroids.is_empty() {
        return saved;
    }
    for (i, field) in fields.fields.iter_mut().enumerate() {
        if let Some(fill) = extended_fill(&replaced, field)
            && let Some(block) = field.billboards.as_mut()
        {
            saved.push((i, block.fade_planes));
            block.fade_planes = [fill.reach, (f64::from(fill.reach) - fill.band) as f32];
        }
    }
    saved
}

/// `DrawScene`'s in-field `DrawCloudsPanels` (D1724) up to the puffs'
/// geometry: with a field controller and the camera in its field
/// (enclosure 1 or 2), each of its `[Clouds]`' `TexturePanelDrawClouds`
/// head: placed afresh on the camera's cut (`RegenExcluded`, from the
/// shared `rand`), then the shown puffs' depth keys, which the next update
/// sorts by, and the puffs' quads, drawn after the models and tested
/// against their depth under the nebula's fog (`NebulaDrawCloudsPanels`'
/// `FogApplyColorAndRange` of the fog colour, the frame's fog near distance
/// and the fog far distance); the oracle's `clouds` record follows each.
/// `cut` is the camera's cut as the draw began.
pub fn draw_clouds(
    app: &mut SpaceApp,
    models: &mut dyn crate::space_scene::SceneModels,
    cut: bool,
    rand: &mut neuron_core::rng::CrtRand,
) {
    app.effects.cloud_fans = (Vec::new(), None);
    if app.fields.enclosure == 0 {
        return;
    }
    let Some(index) = app.fields.controller else {
        return;
    };
    let Some(camera) = app.cameras.active_camera() else {
        return;
    };
    let transform = neuron_core::math::Transform {
        rotation: camera.camera.world,
        translation: camera.camera.world_pos,
    };
    let Some(n) = app.nebulae.as_mut().and_then(|v| v.get_mut(index)) else {
        return;
    };
    // The volumetric nebula draws its own clouds.
    let volume = app.effects.field_frame.as_ref();
    if volume.is_some_and(|f| f.replaced.of(index).clouds) {
        return;
    }
    let zone_id = n.zone.nickname;
    let mut fans = Vec::new();
    for (i, c) in n.clouds.iter_mut().enumerate() {
        let shapes = puff_shapes(c, models);
        let quads = c.draw(
            &transform,
            cut,
            &shapes,
            &n.zone,
            n.exclusions.as_ref(),
            rand,
        );
        fans.extend(crate::environment::clouds::fans(&quads, &transform));
        if let Some(notes) = app.effects.cloud_notes.as_mut() {
            notes.push(c.note(zone_id, i, quads.len()));
        }
    }
    let fog = nebula_fog(n);
    app.effects.cloud_fans = (fans, Some(fog));
}

/// The tractor beams' lines for the frame's draw
/// ([`crate::tractor_beam::beam`]), with their draws from the shared
/// `rand`, which the reference makes in the effects' walk after the rest of
/// the scene. A beam whose reach (its tractor's `max_length`) is out of the
/// camera's view is not drawn; its type exists off screen, so it goes on.
pub fn draw_tractor_beams(app: &mut SpaceApp, world: &World, rand: &mut neuron_core::rng::CrtRand) {
    app.effects.tractor_beams.clear();
    let data = app.weapon_data.clone();
    let Some(camera) = app.cameras.active_camera_mut() else {
        return;
    };
    let camera = &mut camera.camera;
    let view = camera.view_transform();
    let eye = camera.world_pos.to_words();
    for (h, id) in app.equip_fx.beams() {
        let Some(tractor) = world
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .and_then(|eq| eq.equipment.by_id(id))
        else {
            continue;
        };
        let game_sim::equip::EquipKind::Tractor(state) = &tractor.kind else {
            continue;
        };
        let Some(source) = world.tractor_source_pos(h, id) else {
            continue;
        };
        let centre = neuron_core::math::transform_xform(&view, source).to_words();
        if camera.classify_sphere(centre, state.max_length) < 3 {
            continue;
        }
        let color = match data.cli.equipment(tractor.arch_id) {
            Some(crate::cli_arch::EqCompanion::Tractor { color, .. }) => *color,
            _ => continue,
        };
        let color = crate::tractor_beam::beam_color(color);
        app.effects
            .tractor_beams
            .extend(crate::tractor_beam::beam(world, h, id, color, eye, rand));
    }
}

/// Each `puff_shape` of the clouds as the shared shape database finds it
/// (`+0x28`, a name not found keeping its slot).
fn puff_shapes(
    clouds: &crate::environment::clouds::NebulaClouds,
    models: &mut dyn crate::space_scene::SceneModels,
) -> Vec<Option<crate::environment::clouds::PuffShape>> {
    clouds
        .params
        .puff_shapes
        .iter()
        .map(|s| {
            models
                .nebula_shape(s)
                .map(|s| crate::environment::clouds::PuffShape {
                    texture: s.texture,
                    uv: s.uv,
                    has_alpha: s.has_alpha,
                })
        })
        .collect()
}

/// `DrawScene`'s in-field `DrawExclusionShell`: with the camera in the
/// field controller's nebula and there in an exclusion zone with a shell,
/// the shell's model placed for the drain.
pub fn exclusion_shell(app: &mut SpaceApp, models: &mut dyn crate::space_scene::SceneModels) {
    let shell = app
        .fields
        .controller
        .filter(|_| app.fields.enclosure != 0)
        .and_then(|i| app.nebulae.as_ref()?.get(i))
        .and_then(|n| {
            let pose = n.shell_pose()?;
            Some((n.shells.get(&pose.key)?.path.as_slice(), pose))
        });
    app.effects.exclusion_shell = app.scene.place_shell(models, shell);
}

/// A nebula's fog inside it: its colour, from the frame's near distance to
/// its far distance.
fn nebula_fog(
    n: &crate::environment::fields::SpaceNebula,
) -> neuron_client::engine::light::ModelFog {
    n.fog(n.fog_near_now, n.fog_far)
}

/// `CliAsteroidAmbientPass(field, camera, 100)`: the lights, ambient and
/// fog a field's billboards, cubes and dynamic rocks are drawn under. The
/// object lighting (`StarSysApplyObjectLighting`) 100 behind the camera
/// along its back axis with radius 250, in the field's nebula at depth 1
/// (`contains_fog_zone`: in the field controller at its fog amount while
/// the camera is in it, else in none), then the ambient raised by
/// `ambient_increase`, each channel capped at 255.
fn field_ambient_pass(
    app: &mut SpaceApp,
    field: &crate::environment::billboards::ClientAsteroidField,
    lighting: crate::scene_lights::LightingOptions,
    now: f32,
) -> Option<neuron_client::engine::light::ModelLighting> {
    let camera = &app.cameras.active_camera()?.camera;
    let (o, at) = (camera.world.to_words(), camera.world_pos.to_words());
    let point = [
        o[2] * 100.0 + at[0],
        o[5] * 100.0 + at[1],
        o[8] * 100.0 + at[2],
    ];
    let params = &field.file.field;
    let nebulae = app.nebulae.as_deref().unwrap_or_default();
    let (index, depth) = if params.contains_fog_zone {
        let index = app.fields.controller.filter(|_| app.fields.enclosure != 0);
        (
            index,
            index.and_then(|i| nebulae.get(i)).map(|n| n.fog_amount),
        )
    } else {
        (field.nebula.flatten(), None)
    };
    let volume = app.effects.field_frame.as_ref();
    let nebula = index
        .and_then(|i| Some((i, nebulae.get(i)?)))
        .map(|(i, n)| crate::scene_lights::ObjectNebula {
            ambient: n.ambient,
            depth: depth.unwrap_or(1.0),
            fog: (!volume.is_some_and(|f| f.replaced.of(i).object_fog))
                .then(|| n.fog(n.fog_near_now, n.fog_end_at(point))),
        });
    let base = app.scene.base_ambient();
    let mut lit = app.scene.lights.object_lighting_in(
        point,
        250.0,
        true,
        base,
        lighting,
        now,
        nebula.as_ref(),
    );
    let raise = |shift: u32, by: u8| {
        u8::try_from(((lit.ambient >> shift) & 0xff) + u32::from(by)).unwrap_or(0xff)
    };
    let [r, g, b] = params.ambient_increase;
    lit.ambient =
        neuron_client::engine::light::ambient_bytes([raise(16, r), raise(8, g), raise(0, b)]);
    Some(lit)
}

/// `G_SpaceColor`'s initial value.
pub const SPACE_COLOR: [u8; 3] = [0, 0, 0x40];

/// The clear colour the end of `DrawScene` leaves (`+0xe9` to `+0xeb`):
/// the system's `space_color`, or with a field controller whose fog amount
/// (`GetFloat294`) is at least 1, its `FillFogRgb` colour times 255
/// through `ftol`, byte by byte.
pub fn next_clear_color(app: &mut SpaceApp) -> [u8; 3] {
    let controller = app.fields.controller;
    // Behind the volumetric nebula the space colour stays; the flash still
    // runs.
    let volume = app.effects.field_frame.as_ref();
    let real_background = volume.is_some_and(|f| f.replaced.real_background);
    let Some(n) = controller.and_then(|i| app.nebulae.as_mut()?.get_mut(i)) else {
        return app.space_color;
    };
    let clear = if n.fog_amount < 1.0 || n.fog_amount.is_nan() {
        app.space_color
    } else {
        let fog = n.fill_fog_rgb(&mut app.rand).map(|c| {
            let [low, ..] =
                neuron_core::num::trunc_to_i32(f64::from(c) * f64::from(255.0f32)).to_le_bytes();
            low
        });
        if real_background {
            app.space_color
        } else {
            fog
        }
    };
    app.fog_clear_note = Some(FogClearNote {
        amount: n.fog_amount,
        timer: n.background_lightning.timer,
        flash: n.flashing,
        clear,
    });
    clear
}

/// What the oracle's `fogclear` record says of the end of a `DrawScene`
/// with a field controller (D2037).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogClearNote {
    /// The controller's fog amount (`+0x294`).
    pub amount: f32,
    /// The background lightning's timer (`+0x258`).
    pub timer: f32,
    /// The background lightning's flash this frame (`+0x26c`).
    pub flash: bool,
    /// The clear colour the next frame takes.
    pub clear: [u8; 3],
}

/// The `Nebula` and `Asteroids` options' applies while in space
/// (`NebulaApplyGlobalDetail`, `CliAsteroidApplyGlobalDetail`), for each
/// whose applied value moved, in the options' order: the active camera's
/// cut raised, then every nebula's clouds and exterior, or every field's
/// billboards, exclusion cut-off and dynamic asteroids, made again at the
/// new detail from the client's shared `rand`. `textures` is
/// `high_detail_textures`' applied value, which the next planet ring reads
/// as it loads (PT240).
pub fn apply_field_details<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: Option<&mut World>,
    fields: &mut crate::environment::entry::EntryFields,
    asteroids: Option<f32>,
    nebula: Option<f32>,
    textures: Option<f32>,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    fields.set_texture_detail(textures);
    let moved =
        |new: Option<f32>, old: f32| new.filter(|v| *v >= 0.0 && v.to_bits() != old.to_bits());
    let nebula = moved(nebula, fields.nebula_detail);
    let asteroids = moved(asteroids, fields.asteroid_detail);
    if nebula.is_none() && asteroids.is_none() {
        return;
    }
    if let Some(camera) = app.cameras.active_camera_mut() {
        camera.cut = true;
    }
    let rand = &mut link.receiver.objects.rand;
    if let Some(detail) = nebula {
        fields.nebula_detail = detail;
        if let Some(nebulae) = app.nebulae.as_mut() {
            for n in nebulae {
                n.apply_detail(detail, rand);
            }
        } else if let Some(world) = world.as_deref() {
            // Before the space state's first frame takes them.
            fields.apply_nebula_detail(detail, &world.data().universe, rand);
            app.entry_exteriors = entry_exteriors(fields);
        }
        // `TexturePanelsApplyDetailAll`.
        for ring in &mut fields.rings {
            ring.apply_detail(detail, rand);
        }
    }
    if let Some(detail) = asteroids {
        fields.apply_asteroid_detail(detail, world, rand);
    }
}

/// The exteriors of the nebulae the system entry made (D1724): by zone,
/// each nebula's placed bolt anchors, `[Exterior]` and base alpha, with its
/// shape files and its clouds; the space state attaches them to its
/// nebulae as it makes them.
#[must_use]
pub fn entry_exteriors(fields: &crate::environment::entry::EntryFields) -> Vec<EntryExterior> {
    fields
        .nebulae
        .iter()
        .map(|n| {
            (
                n.zone,
                crate::environment::exterior::NebulaExterior::new(
                    n.anchors.clone(),
                    n.exterior.clone(),
                    n.base_alpha,
                ),
                n.shape_files.clone(),
                n.clouds.clone(),
            )
        })
        .collect()
}

/// A nebula's exterior, shape files and clouds as the system entry made
/// them, by zone id ([`entry_exteriors`]).
pub type EntryExterior = (
    u32,
    crate::environment::exterior::NebulaExterior,
    Vec<Vec<u8>>,
    Vec<crate::environment::clouds::NebulaClouds>,
);

/// The nebulae's exterior shapes (D1724): each nebula file's
/// `[TexturePanels]` shapes loaded once (`FNebulaEffect::Load`'s shape
/// database), then the exterior's shapes and fill shape looked up in them
/// (`NebulaShapes(nebula)->Find`) the first frame the nebula has its
/// exterior.
fn resolve_exterior_shapes(app: &mut SpaceApp, models: &mut dyn crate::space_scene::SceneModels) {
    use crate::environment::exterior::ExteriorShape;
    let Some(nebulae) = app.nebulae.as_mut() else {
        return;
    };
    let to_shape = |s: neuron_client::engine::StarShape| ExteriorShape {
        texture: s.texture,
        uv: s.uv,
        has_alpha: s.has_alpha,
    };
    for n in nebulae.iter_mut() {
        if n.exterior_shapes.is_some() {
            continue;
        }
        let Some(x) = n.exterior.as_ref() else {
            continue;
        };
        for file in &n.shape_files {
            if app.nebula_shape_files.insert(file.clone()) {
                models.load_nebula_shapes(file);
            }
        }
        let shapes = x
            .exterior
            .shapes
            .iter()
            .map(|name| models.nebula_shape(name).map(to_shape))
            .collect();
        let fill = x
            .exterior
            .fill_shape
            .as_ref()
            .and_then(|name| models.nebula_shape(name).map(to_shape));
        n.exterior_shapes = Some((shapes, fill));
    }
}

/// The bands' part of `CliAsteroidUpdate` (D1724, PT42) for every field:
/// `BandUpdate` of its own band and its exclusion bands, with `ASTEROIDS`,
/// `[EFFECTS]`, the common field and `ASTEROID_EXT` in (0, 3).
///
/// The second update bakes the band's light, once for the whole stay in the
/// system. The fields' update runs in every frame, in the jump tunnel too
/// (PT125): after a jump the new system's bands are baked there and keep the
/// tunnel's light. Runs after [`update_scene`], which files the frame's
/// lights.
pub fn update_bands(
    app: &mut SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
    now: f32,
) {
    let options = app.asteroid_options;
    let ext = options.asteroid_ext;
    if !options.asteroids || !options.effects || ext <= 0 || ext >= 3 {
        return;
    }
    let Some(cam_pos) = app
        .cameras
        .active_camera()
        .map(|c| c.camera.world_pos.to_words())
    else {
        return;
    };
    let ambient = app.scene.base_ambient();
    let scene = &app.scene;
    let lights_at = |zone_pos: [f32; 3]| move || scene.lights.band_lights(zone_pos, ambient, now);
    for field in fields.fields.iter_mut().filter(|f| f.file.opened) {
        if let Some(ring) = field.band.as_mut() {
            ring.update(cam_pos, &lights_at(ring.zone_pos));
        }
        // The exclusion bands: `near_field_fraction(camera, 1000)` of the
        // common field once, each band's cap set to it, then its update.
        if !field.exclusion_bands.is_empty() {
            let camera = neuron_core::math::Vector::new(cam_pos[0], cam_pos[1], cam_pos[2]);
            let fraction = game_sim::object::field::FieldRuntime::new(
                game_sim::data::asteroid_field::AsteroidField::default(),
            )
            .near_field_fraction(field.band_zone.as_ref(), camera, 1000.0);
            for ring in &mut field.exclusion_bands {
                ring.max_alpha = fraction;
                ring.update(cam_pos, &lights_at(ring.zone_pos));
            }
        }
    }
}

/// A field's band in the space draw (D1724, PT42), after its update
/// ([`update_bands`]): its `band` record (`[EFFECTS]` and
/// `ASTEROID_EXT` not 0), then
/// `CliAsteroidDrawFarPiece` for each of its pieces the camera's sphere
/// test keeps (`ASTEROID_EXT` in (0, 3) and `[EFFECTS]`), queued among the
/// models.
fn band_frame(
    app: &mut SpaceApp,
    field: &mut crate::environment::billboards::ClientAsteroidField,
    models: &mut dyn crate::space_scene::SceneModels,
    cam_pos: [f32; 3],
    now: f32,
) {
    use crate::environment::band;
    if field.band.is_none() && field.exclusion_bands.is_empty() {
        return;
    }
    for ring in field
        .band
        .iter_mut()
        .chain(field.exclusion_bands.iter_mut())
    {
        if ring.texture.is_none() {
            ring.texture = Some(
                ring.shape
                    .as_ref()
                    .and_then(|name| models.nebula_shape(name))
                    .map(|s| s.texture),
            );
        }
    }
    let options = app.asteroid_options;
    let ext = options.asteroid_ext;
    let ambient = app.scene.base_ambient();
    let scene = &app.scene;
    let lights_at = |zone_pos: [f32; 3]| move || scene.lights.band_lights(zone_pos, ambient, now);
    // `DrawScene` walks the far helpers only outside a field's core
    // (`G_FieldEnclosure != 2`): inside one the band is neither recorded
    // nor drawn (neb1, from f220).
    if app.fields.enclosure == 2 {
        return;
    }
    // The `band` record as the reference's draw writes it, in its far-piece
    // walk (`EnqueueAsteroidFarHelpers`: `[EFFECTS]` and `ASTEROID_EXT`),
    // for the field's own band.
    let note = (options.effects && ext != 0 && app.effects.band_notes.is_some())
        .then(|| field.band.as_mut().map(|ring| ring.note(field.zone)))
        .flatten();
    if ext == 0 || !options.effects || ext >= 3 {
        if let (Some(note), Some(notes)) = (note, app.effects.band_notes.as_mut()) {
            notes.push(note);
        }
        return;
    }
    // `EnqueueAsteroidFarHelpers`: the field's pieces, its own band's then
    // each exclusion band's in turn; each piece's middle in the view, its
    // sphere (the part's radius, not its height) classified by the camera,
    // a piece outside the frustum not drawn. A one-piece field is one node,
    // not classified.
    let pieces: usize = field
        .band
        .iter()
        .chain(&field.exclusion_bands)
        .map(|ring| ring.spokes.len())
        .sum();
    let mut camera = app.cameras.active_camera().map(|c| c.camera);
    let mut queued = Vec::new();
    for ring in field
        .band
        .iter_mut()
        .chain(field.exclusion_bands.iter_mut())
    {
        let lights = lights_at(ring.zone_pos);
        for piece in 0..ring.spokes.len() {
            let spoke = ring.spokes[piece];
            let (pass, key) = if pieces == 1 {
                match field.field_zone.as_ref() {
                    Some(zone) => band::zone_key(zone, cam_pos, app.draw_range),
                    None => continue,
                }
            } else {
                band::piece_key(spoke.pos, cam_pos, app.draw_range)
            };
            if let Some(cam) = camera.as_mut().filter(|_| pieces != 1) {
                let world =
                    neuron_core::math::Vector::new(spoke.pos[0], spoke.pos[1], spoke.pos[2]);
                let view = neuron_core::math::transform_xform(&cam.view_transform(), world);
                if cam.classify_sphere([view.x, view.y, view.z], spoke.radius) < 3 {
                    continue;
                }
            }
            let quads = ring.draw_piece(piece, &lights);
            if let Some(Some(texture)) = ring.texture {
                queued.push(neuron_client::engine::QueuedFans {
                    pass,
                    key,
                    runs: vec![neuron_client::engine::FanRun {
                        fans: band::fans(&quads, texture),
                        fog: neuron_client::engine::FanFog::Keep,
                        alpha_ref: Some(5),
                        leaves_white: false,
                    }],
                });
            }
        }
    }
    if let (Some(note), Some(notes)) = (note, app.effects.band_notes.as_mut()) {
        notes.push(note);
    }
    app.effects.band_pieces.extend(queued);
}

/// The start of `TexturePanelsDrawAll` (D1730): on the camera's cut,
/// outside every nebula, the dust of each ring the camera is in placed
/// afresh from the shared `rand`, before `CliAsteroidTickFields` draws from
/// it.
pub fn regen_ring_dust(
    app: &SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
    rand: &mut neuron_core::rng::CrtRand,
) {
    let cut = app.cameras.active_camera().is_some_and(|c| c.cut);
    if cut && app.fields.enclosure == 0 {
        for ring in &mut fields.rings {
            ring.regen(rand);
        }
    }
}

/// `TexturePanelsDrawAll` past the cut ([`regen_ring_dust`]): outside every
/// nebula, the quads of the dust of each ring the camera is in.
pub fn ring_dust(
    app: &mut SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
    models: &mut dyn crate::space_scene::SceneModels,
) {
    app.effects.ring_dust.clear();
    if app.fields.enclosure != 0 {
        return;
    }
    let Some(camera) = app.cameras.active_camera() else {
        return;
    };
    let transform = neuron_core::math::Transform {
        rotation: camera.camera.world,
        translation: camera.camera.world_pos,
    };
    for ring in fields.rings.iter_mut().filter(|r| r.visibility > 0.0) {
        for c in &mut ring.clouds {
            let shapes = puff_shapes(c, models);
            let quads = c.quads(&transform, &shapes);
            app.effects
                .ring_dust
                .extend(crate::environment::clouds::fans(&quads, &transform));
        }
    }
}

/// The planet rings' part of the space draw (D1730,
/// `EnqueueTexturePanelPieces`): outside a field's core and with
/// `[EFFECTS]` on, each ring's pieces the camera's sphere test keeps,
/// queued among the models. A ring's shapes are looked up the first time.
pub fn ring_pieces(
    app: &mut SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
    models: &mut dyn crate::space_scene::SceneModels,
) {
    use crate::environment::planet_ring;
    app.effects.ring_pieces.clear();
    if app.fields.enclosure == 2 || !app.asteroid_options.effects {
        return;
    }
    let Some(mut camera) = app.cameras.active_camera().map(|c| c.camera) else {
        return;
    };
    let cam_pos = camera.world_pos.to_words();
    let view = camera.view_transform();
    // The walk's far plane (`kDefaultZFar`).
    camera.set_near_far(camera.z_near, neuron_client::engine::BACKDROP_FAR);
    for ring in &mut fields.rings {
        for file in &ring.file.texture_panels {
            if app.nebula_shape_files.insert(file.clone()) {
                models.load_nebula_shapes(file);
            }
        }
        ring.resolve(&mut |name| models.nebula_shape(name));
        for piece in &ring.pieces {
            let [x, y, z] = piece.center;
            let at =
                neuron_core::math::transform_xform(&view, neuron_core::math::Vector::new(x, y, z));
            if camera.classify_sphere([at.x, at.y, at.z], piece.radius) < 3 {
                continue;
            }
            let Some(strip) = ring.strip(piece) else {
                continue;
            };
            let (pass, key) = planet_ring::piece_key(piece, cam_pos, app.draw_range);
            app.effects
                .ring_pieces
                .push(neuron_client::engine::QueuedPanels { pass, key, strip });
        }
    }
}

/// The asteroid billboards' draw (D1724, PT42; `BillboardDraw` past its
/// placement): each field's `[TexturePanels]` loaded into the shared shape
/// database once and its `shape` looked up (its frame-0 texture); then for
/// each block placed this frame, with a texture, the rocks' colours (with
/// `LIGHTING` the ambient its field's ambient pass left
/// ([`field_ambient_pass`]) and the directional lights near the camera,
/// else the tinted diffuse), its triangles and their fans, under the pass's
/// fog.
pub fn billboard_fans(
    app: &mut SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
    models: &mut dyn crate::space_scene::SceneModels,
    lighting: crate::scene_lights::LightingOptions,
    now: f32,
) {
    use crate::environment::billboard_draw;
    app.effects.band_pieces.clear();
    app.effects.asteroid_fields = vec![Default::default(); fields.fields.len()];
    let Some(camera) = app.cameras.active_camera() else {
        return;
    };
    let cam_pos = camera.camera.world_pos.to_words();
    let o = camera.camera.world.to_words();
    let forward = [-o[2], -o[5], -o[8]];
    for (index, field) in fields.fields.iter_mut().enumerate() {
        for file in &field.file.texture_panels {
            if app.nebula_shape_files.insert(file.clone()) {
                models.load_nebula_shapes(file);
            }
        }
        band_frame(app, field, models, cam_pos, now);
        // The pass before `BillboardDraw`, whose ambient the rocks take.
        let lit = field
            .billboards
            .as_ref()
            .is_some_and(|b| b.placed)
            .then(|| field_ambient_pass(app, field, lighting, now))
            .flatten();
        let Some(block) = field.billboards.as_mut() else {
            continue;
        };
        if block.texture.is_none() {
            block.texture = Some(
                block
                    .params
                    .shape
                    .as_ref()
                    .and_then(|name| models.nebula_shape(name))
                    .map(|s| s.texture),
            );
        }
        let mut note = billboard_draw::BillboardNote {
            zone: field.zone,
            placed: block.placed,
            gate: block.gate,
            distance: block.zone_distance,
            texture: block.texture,
            rocks: block.rocks.len(),
            visible: block.rocks.iter().filter(|r| r.visible).count(),
            opaque: 0,
            blended: 0,
            lit: lighting.lighting,
            lights: 0,
            center: [0.0; 3],
            corner: [0.0; 3],
            light: None,
        };
        let texture = match block.texture {
            Some(Some(texture)) if block.placed => Some(texture),
            _ => None,
        };
        if let Some(texture) = texture {
            let colors = if lighting.lighting {
                let packed = lit.as_ref().map_or(0, |l| l.ambient);
                let [_, r, g, b] = packed.to_be_bytes();
                let ambient = [r, g, b];
                let lights = app.scene.lights.billboard_lights(cam_pos, now);
                note.lights = lights.len();
                billboard_draw::lit_colors(block, forward, block.right, ambient, &lights)
            } else {
                billboard_draw::unlit_colors(block)
            };
            let list = billboard_draw::emit(block, block.right, &colors);
            note.opaque = list.opaque.len();
            note.blended = list.blended.len();
            note.center = colors.center;
            note.corner = colors.corners[0];
            note.light = Some((colors.corners, lit.as_ref().and_then(|l| l.fog)));
            let draw = &mut app.effects.asteroid_fields[index];
            draw.billboards = billboard_draw::fans(&list, texture);
            draw.fog = lit.and_then(|l| l.fog);
        }
        if let Some(notes) = app.effects.billboard_notes.as_mut() {
            notes.push(note);
        }
    }
}

/// The fields' merged cube meshes (`CliAsteroidMergeCubeMesh`) and their
/// dynamic asteroid managers' (each its archetype's at level 0), made in
/// the first frame after the system's load whether the field is drawn or
/// not: the load has no engine.
pub fn load_field_meshes(
    fields: &mut crate::environment::entry::EntryFields,
    models: &mut dyn crate::space_scene::SceneModels,
) {
    for field in &mut fields.fields {
        if field.cube_mesh.is_none() {
            let lod = field.file.field.lod;
            field.cube_mesh = Some(models.create_field_mesh(&field.cube_rocks, lod));
        }
        for manager in &mut field.dynamic {
            if manager.mesh.is_none()
                && let Some(model) = &manager.model
            {
                manager.mesh = Some(models.create_field_mesh(std::slice::from_ref(model), 0));
            }
        }
    }
}

/// The asteroid fields' near-field cubes and dynamic rocks (D1724, D1729;
/// `CliAsteroidTickOne` after its billboards): with `ASTEROIDS` and
/// `[OBJECTS]` on, each field with a common field near the camera
/// (`near_field`) and without `test_asteroid_placement` walks its cubes
/// ([`crate::environment::cube_field::walk`]); then its managers' rocks
/// (`CliDynamicAsteroidDraw`), all under its ambient pass
/// ([`field_ambient_pass`]). After [`billboard_fans`], which begins the
/// frame's list. The answer is the farthest walk a volumetric nebula made
/// longer, and its cubes' size.
pub fn field_cubes(
    app: &mut SpaceApp,
    fields: &mut crate::environment::entry::EntryFields,
    world: &game_sim::object::World,
    lighting: crate::scene_lights::LightingOptions,
    now: f32,
) -> Option<(crate::environment::replaced::ExtendedFill, i32)> {
    use crate::environment::cube_field::{WalkCamera, WalkField, walk};
    use neuron_client::engine::field_mesh::FieldCubes;
    let options = app.asteroid_options;
    if !options.asteroids {
        return None;
    }
    let camera = app.cameras.active_camera()?;
    let cam = &camera.camera;
    let walk_camera = WalkCamera {
        orientation: cam.world.to_words(),
        position: cam.world_pos.to_words(),
        half_fov_y_deg: cam.fov_y_deg,
        aspect: cam.aspect,
    };
    let cam_pos = cam.world_pos;
    let replaced = replaced(app);
    let mut farthest: Option<(crate::environment::replaced::ExtendedFill, i32)> = None;
    for (index, field) in fields.fields.iter().enumerate() {
        let params = field.file.field.clone();
        // Under a volumetric nebula the walk goes out to where its haze
        // hides the cubes, and the exclusion zones with it.
        let extended = extended_fill(&replaced, field);
        let mut longer = None;
        if let (Some(x), Some(exclusion)) = (extended, field.exclusion.as_ref()) {
            let cut_off = (x.fill * 1.25 * (x.fill * 1.25)) as f32;
            let mut exclusion = exclusion.clone();
            if cut_off > exclusion.max_cli_dist {
                exclusion.set_max_cliasteroid_exclusion_distance_sq(cut_off);
            }
            longer = Some(exclusion);
        }
        let near = |zone| match extended {
            Some(x) => field.common.near_within(
                Some(zone),
                cam_pos,
                ((f64::from(params.cube_size) + x.fill) * 1.74) as f32,
            ),
            None => field.common.near_field(Some(zone), cam_pos),
        };
        // The cubes: `[OBJECTS]`, `near_field` and no
        // `test_asteroid_placement` (`CliAsteroidDrawNearField`'s `+0x00`).
        let cubes = match field.field_zone.as_ref() {
            Some(zone) if options.objects && !params.test_asteroid_placement && near(zone) => {
                if let Some(x) = extended
                    && farthest.is_none_or(|(most, _)| x.fill > most.fill)
                {
                    farthest = Some((x, params.cube_size));
                }
                walk(
                    &WalkField {
                        common: &field.common,
                        zone,
                        exclusion: longer.as_ref().or(field.exclusion.as_ref()),
                        extended,
                        cube_size: params.cube_size,
                        fill_dist: params.fill_dist,
                        detail_scale: field.detail_scale,
                        empty_cube_frequency: params.empty_cube_frequency,
                        max_alpha: params.max_alpha,
                    },
                    &walk_camera,
                )
            }
            _ => crate::environment::cube_field::CubeWalk::default(),
        };
        let rocks = dynamic_rocks(field, world, options.dynamic);
        if cubes.cubes.is_empty() && rocks.is_empty() {
            continue;
        }
        let fading = params.max_alpha < 1.0;
        let Some(lit) = field_ambient_pass(app, field, lighting, now) else {
            return farthest;
        };
        let ambient = if lighting.lighting && !fading {
            params.ambient
        } else {
            params.diffuse
        };
        if !cubes.cubes.is_empty()
            && let Some(mesh) = field.cube_mesh.flatten()
        {
            app.effects.asteroid_fields[index].meshes.push(FieldCubes {
                mesh,
                diffuse: params.diffuse,
                ambient,
                fading,
                cubes: cubes
                    .cubes
                    .iter()
                    .map(|c| (c.transform.to_words(), c.alpha))
                    .collect(),
                lighting: Some(lit.clone()),
                dynamic: false,
            });
        }
        // `CliDynamicAsteroidDraw` for each manager with a visible rock: the
        // tints the field's times its `color_shift` (each clamped to 1), the
        // rocks' frames and alphas.
        for (at, frames) in rocks {
            let manager = &field.dynamic[at];
            let Some(mesh) = manager.mesh.flatten() else {
                continue;
            };
            let shift = manager.params.color_shift;
            let tint = |a: [f32; 3]| [0, 1, 2].map(|i| (a[i] * shift[i]).min(1.0));
            let diffuse = tint(params.diffuse);
            let tinted_ambient = tint(params.ambient);
            app.effects.asteroid_fields[index].meshes.push(FieldCubes {
                mesh,
                diffuse,
                ambient: if lighting.lighting {
                    tinted_ambient
                } else {
                    diffuse
                },
                fading: false,
                cubes: frames,
                lighting: Some(lit.clone()),
                dynamic: true,
            });
        }
    }
    farthest
}

/// A manager's index in its field and its visible rocks' world frames
/// (12 words) and alphas.
type ManagerRocks = (usize, Vec<([f32; 12], f32)>);

/// Each dynamic asteroid manager of `field` with a visible rock
/// (`CliDynamicAsteroidDraw`'s gates: `DYN_ASTEROIDS`, a slot array, a
/// visible rock), with its active rocks above the visible alpha: their
/// frames in the shared world and their alphas, in slot order.
fn dynamic_rocks(
    field: &crate::environment::billboards::ClientAsteroidField,
    world: &game_sim::object::World,
    enabled: bool,
) -> Vec<ManagerRocks> {
    use crate::environment::dynamic_asteroids::VISIBLE_ALPHA;
    if !enabled {
        return Vec::new();
    }
    field
        .dynamic
        .iter()
        .enumerate()
        .filter(|(_, m)| m.any_visible)
        .filter_map(|(index, manager)| {
            let frames: Vec<_> = manager
                .slots
                .as_ref()?
                .iter()
                .flatten()
                .filter(|rock| rock.active && rock.alpha > VISIBLE_ALPHA)
                .filter_map(|rock| {
                    let o = world.get(rock.handle)?;
                    let t =
                        neuron_core::math::Transform::new(o.engine.orientation, o.engine.position);
                    Some((t.to_words(), rock.alpha))
                })
                .collect();
            (!frames.is_empty()).then_some((index, frames))
        })
        .collect()
}

/// The space camera's scene (P5.4c, [`crate::space_scene`]): the system's
/// `[Background]` read at the first frame (`StarSysLoadIni`), then the star
/// sphere and the client objects' models updated for the active camera.
#[allow(clippy::too_many_arguments)]
pub fn update_scene<T>(
    app: &mut SpaceApp,
    link: &ClientLink<T>,
    world: &World,
    fields: &crate::environment::entry::EntryFields,
    models: &mut dyn crate::space_scene::SceneModels,
    options: crate::space_scene::SceneOptions,
    lighting: crate::scene_lights::LightingOptions,
    now: f32,
    dt: f32,
) {
    resolve_exterior_shapes(app, models);
    if !app.scene.background_read() {
        let path = crate::star_system::system_file_path(world, app.system).unwrap_or_default();
        let file = world
            .data_source()
            .and_then(|source| crate::star_system::StarSystemFile::load(source, &path));
        app.scene.set_system(file.as_ref(), &path);
        // `StarSysLoadIni`'s `space_color`, which the camera's install
        // clears with (`StarSysGetFogColor` outside a nebula's core).
        if let Some(color) = file.as_ref().and_then(|f| f.space_color) {
            app.space_color = color;
            app.clear_color = color;
            app.clear_next = color;
        }
        let star_arch = world
            .data_source()
            .and_then(|source| source.read(crate::star_sphere::STAR_ARCH));
        app.scene
            .set_stars(file.as_ref(), &path, star_arch.as_deref());
    }
    // `GameLightTickAll(dt)` with `LIGHTING` on, before the grid's
    // rebuild: the effects' lights follow their instances and animate.
    if lighting.lighting {
        let host = crate::space_effects::ObjectEffects {
            objects: &link.receiver.objects,
            view: world,
            lod: None,
            fields: None,
        };
        app.effects.game_lights.tick_all(dt, &host);
        app.effects.place_equip_game_lights(world);
    }
    app.scene.lights.game = app.effects.game_lights.enabled_lights();
    // The jump tunnel's light, on the same list while it is on.
    let player_id = link.receiver.player.character_id;
    if let Some((direction, colour)) = link.receiver.jumps.player_tunnel_lighting(player_id).light {
        let ship = link
            .receiver
            .objects
            .find(player_id, 1)
            .and_then(|(_, o)| o.handle)
            .and_then(|h| world.get(h))
            .map_or([0.0; 3], |o| o.engine.position.to_words());
        let light = crate::scene_lights::tunnel_light(direction, colour, ship);
        app.scene.lights.game.push(light);
    }
    let objects = &link.receiver.objects;
    let pieces: Vec<_> = app
        .destruction
        .debris
        .iter()
        .filter_map(|d| d.split.map(|(owner, part)| (d.key, owner, part)))
        .collect();
    // `SpaceObjDrawPass`'s jump arm: the player's jump in the tunnel, and
    // its colour.
    let in_tunnel = link
        .receiver
        .jumps
        .player_in_tunnel(link.receiver.player.character_id);
    // The LOD pick's view: the active camera's view transform and frustum.
    let view = app
        .cameras
        .active_camera_mut()
        .map(|c| c.camera.view_transform());
    let cockpit_inputs = cockpit_inputs(app, link, world, in_tunnel.is_some());
    let frame = crate::space_scene::SceneFrame {
        options,
        objects,
        view: world,
        player: objects
            .find(link.receiver.player.character_id, 1)
            .map(|(key, _)| key),
        first_person: app.cameras.active() == Some(SpaceCameraMode::FirstPerson),
        camera: app.cameras.active_camera().map(|c| c.camera.world_pos),
        lighting,
        now,
        draw_range: app.draw_range,
        fields: app.effects.field_frame.as_ref(),
        pieces: &pieces,
        pilots: Some(&*app.weapon_data.cli),
        jump_tunnel: in_tunnel.is_some(),
        tunnel_lighting: link
            .receiver
            .jumps
            .player_tunnel_lighting(link.receiver.player.character_id),
        frustum: view.zip(app.cameras.active_camera().map(|c| &c.camera)),
    };
    let player = frame.player;
    let first_person = frame.first_person;
    let camera = frame.camera;
    app.scene.update(models, &frame);
    app.effects.first_person = cockpit_inputs.map(|inputs| {
        app.scene
            .cockpit
            .draw(models, &mut app.scene.lights, &frame, &inputs)
    });
    // `FClientDebrisGameobj::Slot17c`'s flag: the pieces the pick saw out
    // of view or past their `LodPick` end once they lived their minimum.
    for key in &app.scene.debris_out_of_view {
        if let Some(piece) = app.destruction.debris.iter_mut().find(|d| d.key == *key) {
            piece.lod_near = false;
        }
    }
    app.effects
        .star_billboards
        .clone_from(&app.scene.star_billboards);
    app.effects.star_factors = app.scene.star_factors;
    // The objects whose effect lists the frame swept (`GameobjPickLod`):
    // their running lights tick and draw.
    app.effects.player = player;
    app.effects.swept = link
        .receiver
        .objects
        .light_seeds
        .keys()
        .copied()
        .filter(|&k| app.scene.object_swept(k))
        .collect();
    app.effects.list_swept.clone_from(&app.scene.effect_swept);
    app.effects.light_db = Some(app.weapon_data.lights.clone());
    update_suns(app, link, world, fields, player, first_person, camera, dt);
}

/// The end of the frame's draw, after everything the scene places and
/// draws from the shared `rand` (the cloud puffs, the tractor beams):
/// `DrawScene`'s last step, the colour the next frame clears with, then
/// [`end_draw_pass`]. The jump arm (`in_tunnel`, the player's jump and its
/// colour) runs no `DrawScene`: its `JumpShipEffectColor`, when there is
/// one, is the clear colour, else the colour stays.
pub fn end_scene(app: &mut SpaceApp, in_tunnel: Option<Option<[u8; 3]>>) {
    app.clear_color = app.clear_next;
    app.clear_next = match in_tunnel {
        Some(Some(color)) => color,
        Some(None) => app.clear_next,
        None => next_clear_color(app),
    };
    end_draw_pass(app);
}

/// What the first-person view's cockpit pass reads this frame; `None` from
/// another camera, or without an object watched (the draw returns at once).
fn cockpit_inputs<T>(
    app: &SpaceApp,
    link: &ClientLink<T>,
    world: &World,
    in_tunnel: bool,
) -> Option<crate::cockpit_pass::CockpitInputs> {
    let camera = app.cameras.active_camera()?;
    if app.cameras.active() != Some(SpaceCameraMode::FirstPerson)
        || camera.watched.and_then(|h| world.get(h)).is_none()
    {
        return None;
    }
    let player = link.receiver.player.character_id;
    Some(crate::cockpit_pass::CockpitInputs {
        pose: neuron_core::math::Transform::new(
            app.first_person.mesh_orientation,
            app.first_person.mesh_position,
        ),
        option: app.cockpit_option,
        effect_perf_one_minus: 1.0 - f64::from(app.effects.walk.generic_effect_perf),
        tunnel: in_tunnel.then(|| link.receiver.jumps.player_tunnel_ambient(player)),
        base_ambient: app.scene.base_ambient(),
    })
}

/// The end of `SpaceObjDrawPass`, on the jump arm as on the scene's: the
/// drawn camera's cut flag (`+0xbc`) lowered, so a cut is seen by the
/// updates of one frame (the nebulae's fog, PT33), not by every later one.
fn end_draw_pass(app: &mut SpaceApp) {
    if let Some(camera) = app.cameras.active_camera_mut() {
        camera.cut = false;
    }
}

/// `StarZoneOcclusionFactor`'s zones: whether the segment from the camera
/// to the sun crosses a nebula's zone (`StarSysNebulaSegmentHits`) or an
/// asteroid field's (`CliAsteroidForEach`).
#[must_use]
pub fn zone_hides_sun(
    world: &World,
    nebulae: &[SpaceNebula],
    fields: &crate::environment::entry::EntryFields,
    camera: neuron_core::math::Vector,
    sun: neuron_core::math::Vector,
) -> bool {
    let mut reports = game_sim::data::Reports::default();
    let zones = &world.data().universe.zones;
    let fields = fields.fields.iter().filter_map(|f| zones.get(&f.zone));
    nebulae
        .iter()
        .map(|n| &n.zone)
        .chain(fields)
        .any(|z| z.intersect(camera, sun, &mut reports).is_some())
}

/// The suns' effects for the frame: each star's kept state made from what
/// it loaded (with the quality's level drop, as its constructor does),
/// `UpdateIntensity(dt)` (the solar's update), and what the draw reads:
/// the zone occlusion factor (`StarZoneOcclusionFactor`: the player in a
/// trade lane, or [`zone_hides_sun`]), the system the rays are cast in,
/// the player's ship from the cockpit, and whether a field fully encloses
/// the camera.
#[allow(clippy::too_many_arguments)]
fn update_suns<T>(
    app: &mut SpaceApp,
    link: &ClientLink<T>,
    world: &World,
    fields: &crate::environment::entry::EntryFields,
    player: Option<crate::objects::GameobjKey>,
    first_person: bool,
    camera: Option<neuron_core::math::Vector>,
    dt: f32,
) {
    let quality = app.effects.sun_inputs.quality;
    let templates = &app.scene.sun_effects;
    app.effects.suns.retain(|id, _| templates.contains_key(id));
    for (id, template) in templates {
        app.effects.suns.entry(*id).or_insert_with(|| {
            let mut effect = template.clone();
            effect.apply_quality(quality);
            effect
        });
    }
    let ship = player
        .and_then(|key| link.receiver.objects.get(key))
        .and_then(|o| o.handle);
    let lane = ship.is_some_and(|h| world.is_using_tradelane(h));
    let mut frame = app.scene.sun_frame.clone();
    for sun in &mut frame {
        let hidden = lane
            || camera.is_some_and(|cam| {
                let sun = neuron_core::math::Vector::from_words(sun.position);
                let nebulae = app.nebulae.as_deref().unwrap_or_default();
                zone_hides_sun(world, nebulae, fields, cam, sun)
            });
        sun.zone_target = if hidden { 1.0 } else { 0.0 };
        if let Some(effect) = app.effects.suns.get_mut(&sun.id) {
            effect.update_intensity(dt);
        }
    }
    app.effects.sun_frame = frame;
    app.effects.sun_inputs.system = app.system;
    app.effects.sun_inputs.cockpit_player = if first_person {
        ship.and_then(|h| world.get(h)).map(|o| o.simple.id)
    } else {
        None
    };
    app.effects.sun_inputs.enclosed = app
        .effects
        .field_frame
        .as_ref()
        .is_some_and(|f| f.fields.enclosure == 2);
}

/// One danger scan of `StarSysUpdate`'s music (`ScannerSeesHostile`), for
/// the `musicscan` record (PT10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MusicScanNote {
    /// The player's scanner's list length.
    pub scans: usize,
    /// The first hostile's id, 0 without one.
    pub hostile: u32,
    /// `G_bMusicDanger` after the scan.
    pub danger: bool,
    /// `G_MusicState` before the frame's state change.
    pub state: i32,
}

/// `StarSysUpdate`'s music: the zone music at the player's ship, the
/// danger scan over the ship's scanner list, and the machine's change left
/// in [`SpaceApp::music_change`].
fn star_sys_music(
    app: &mut SpaceApp,
    world: &World,
    ship: Option<game_sim::object::ObjHandle>,
    commands: &[crate::receiver::MusicCommand],
    battle_noted: bool,
    player_jumping: bool,
    dt: f32,
) {
    use game_sim::ai::world::AiWorld;
    use game_sim::equip::{EquipKind, types};

    let system = app.system;
    let music = app.music.get_or_insert_with(|| {
        let tracks = crate::star_system::system_file_path(world, system)
            .and_then(|path| crate::star_system::StarSystemFile::load(world.data_source()?, &path))
            .map(|f| f.music)
            .unwrap_or_default();
        crate::star_system::SystemMusicState::enter(tracks)
    });
    // The override's calls from the deliveries since the last update, in
    // order (`IClientImpl::SendServerSetMusic`, `SendServerCancelMusic`).
    for command in commands {
        match command {
            crate::receiver::MusicCommand::Set(m) => music.set_server_music(m),
            crate::receiver::MusicCommand::Cancel => music.clear_override(),
        }
    }
    if battle_noted {
        music.note_battle();
    }
    let data = world.data();
    let position = ship.and_then(|h| world.get(h)).map(|o| o.engine.position);
    let zone_music = position
        .filter(|_| music.override_music.space == 0)
        .and_then(|p| {
            data.universe
                .smallest_zone_with_properties_at(system, p, 0x40_0000)
        })
        .and_then(|z| data.universe.zones.get(&z))
        .map(|z| z.music)
        .filter(|&m| m != 0);
    let frame = crate::star_system::MusicFrame {
        dt,
        background_finished: std::mem::take(&mut app.background_music_finished),
        zone_music,
        player_jumping,
        cross_fade_delay: data.constants.general.music_cross_fade_delay,
    };
    // ScannerSeesHostile: a scanned object whose attitude to the player is
    // at most -0.6 (GetAttitudeClass -1). The scan's list length and the
    // first hostile's id go to the `musicscan` record (PT10).
    let seen = std::cell::Cell::new(None::<(usize, u32)>);
    let ran = std::cell::Cell::new(false);
    let hostile = || {
        ran.set(true);
        let Some(h) = ship.filter(|&h| {
            world
                .get(h)
                .is_some_and(|o| o.kind == game_sim::object::ObjectKind::Ship)
        }) else {
            return false;
        };
        let Some(scanner) = world
            .get(h)
            .and_then(|o| o.as_equipped())
            .and_then(|e| e.equipment.first(types::SCANNER))
        else {
            return false;
        };
        let EquipKind::Scanner(s) = &scanner.kind else {
            return false;
        };
        let first = s
            .scans
            .iter()
            .find(|&&t| world.attitude(t, h).is_some_and(|a| a <= -0.6));
        let id = first.and_then(|&t| world.get(t)).map_or(0, |o| o.simple.id);
        seen.set(Some((s.scans.len(), id)));
        first.is_some()
    };
    let state_before = music.state;
    app.music_change = music.update(&frame, hostile);
    // The scan ran this frame: the `musicscan` note, an empty list when the
    // player has no ship or scanner.
    if ran.get() {
        let (scans, hostile) = seen.get().unwrap_or((0, 0));
        app.music_scan_note = Some(crate::space_state::MusicScanNote {
            scans,
            hostile,
            danger: music.danger,
            state: state_before,
        });
    }
}

/// `GetPlayerStarSystemIdbaseline`: the player's system
/// (`G_PlayerStarSystemId`), which the selected character's record holds:
/// the character select and every `SetPlayerBaseIdbaseline` of a base set
/// it to the base's system ([`crate::receiver::set_player_base`]), a jump
/// to the new one.
pub(crate) fn player_system<T>(link: &ClientLink<T>) -> u32 {
    link.receiver
        .login
        .selected
        .as_ref()
        .map_or(0, |r| r.system_id)
}

fn no_answer<T>(link: &mut ClientLink<T>) -> SpaceEntry {
    if link.receiver.single_player {
        SpaceEntry::Quit
    } else {
        link.receiver.login.server_disconnected = true;
        SpaceEntry::Disconnected
    }
}

/// The in-flight controller's state that `UpdateSpaceState` reads and
/// writes (`SpaceApp`): the cameras, the mouse flight, the active system
/// and the leave and player-lost latches.
#[derive(Debug)]
pub struct SpaceApp {
    /// The eight cameras (+0x00c .. +0xba4).
    pub cameras: crate::space_camera::SpaceCameras,
    /// `player_behavior.cpp`'s module state.
    pub flight: crate::player_behavior::PlayerFlight,
    /// `StarSysGetActiveSystemId`.
    pub system: u32,
    /// `G_RemotePhysBlocks`: the updates of the client's own ship.
    pub own_updates: crate::own_updates::OwnUpdates,
    /// `bLeaveRequested`: the next frame leaves space (state 6).
    pub leave_requested: bool,
    /// `bPlayerLostHandled`.
    pub player_lost_handled: bool,
    /// `star_sys.cpp`'s music state, made from the system file's `[Music]`
    /// on the first frame with a world (`StarSysEnter` reads the same file).
    pub music: Option<crate::star_system::SystemMusicState>,
    /// Set by the sound layer before [`update`]: the background music
    /// source has finished (`BindClientBackgroundMusic`, `IsFinished`).
    pub background_music_finished: bool,
    /// Left by [`update`] for the sound layer to play
    /// (`SetClientBackgroundMusic`); `None` when the track is unchanged.
    pub music_change: Option<crate::star_system::MusicChange>,
    /// The cockpit camera's own state (`FFirstPersonCamera` +0x100 ..).
    pub first_person: crate::space_camera_first::FirstPersonCamera,
    /// The `cockpit` performance option's applied value
    /// (`FindPerfOption("cockpit")->Applied`; -1 until applied), set by the
    /// owner from `PerfOptions::applied`.
    pub cockpit_option: f32,
    /// The chase camera's own state (`FThirdPersonCamera` +0x100 ..).
    pub third_person: ThirdPersonCamera,
    /// `G_CameraShakeAmount`, shared by the HUD cameras.
    pub shake: CameraShake,
    /// The ship companions' camera blocks; the owner fills them from the
    /// data configuration ([`ShipCameraTable::from_config`]). Empty, the
    /// chase camera keeps its constructor's values.
    pub ship_cameras: ShipCameraTable,
    /// The client's `rand` for the camera shake (the caller's generator,
    /// as D513).
    pub rand: neuron_core::rng::CrtRand,
    /// The last frame's camera report (the reference's `FDUMP`), for the
    /// caller to log.
    pub camera_warning: Option<ChaseWarning>,
    /// The install waiting for the first frame has had its attach
    /// ([`Self::attach_in_entry`]).
    entry_attached: bool,
    /// The live effects, walked in the frame's draw phase
    /// (`SpaceEffectsDrawFrame`).
    pub effects: crate::space_effects::SpaceEffects,
    /// The effects the client's objects reference (PT286).
    pub effect_refs: crate::effect_refs::EffectRefs,
    /// The destroyed objects' explosions and debris.
    pub destruction: crate::destruction::Destruction,
    /// The client's launchers and bolts (P5.6).
    pub weapons: crate::weapons_fx::WeaponsFx,
    /// The munitions whose `const_effect` waits out its
    /// `const_effect_delay` (`FClientProjectileGameobj::ConstEffectDelay`):
    /// the object, the time left and the effect.
    pub munition_effect_delays: Vec<(crate::objects::GameobjKey, f32, u32)>,
    /// The objects' voices for the munitions' hits (P5.6).
    pub hit_effects: crate::hit_effects::HitEffects,
    /// `SURFACE_HIT_EFFECTS` and `SPLASH_HIT_EFFECTS` this frame (their
    /// defaults, on and off, until the client reads them).
    pub surface_hits: bool,
    pub splash_hits: bool,
    /// The `[AUDIO]` game option this frame, which the engines' sounds
    /// read.
    pub audio_option: i32,
    /// The player's ship's hits since the HUD last took them, for its
    /// damage arrows (D1117).
    pub damage_flashes: Vec<crate::hud::damage_indicator::DamageFlash>,
    /// The equipment items' effects (the equip-FX wrappers but the
    /// launchers').
    pub equip_fx: crate::equip_fx::EquipFx,
    /// The jump gates' glow rings (D1425).
    pub gate_rings: crate::doors::GateRings,
    /// The jumps' effects (PT123).
    pub jump_effects: crate::jump_effects::JumpEffects,
    /// Each jumping ship's shake (`FJumpShipEffect::ShakeAmplitude`) and
    /// whether it is in the tunnel, as of the frame's update, for the
    /// cameras.
    pub jump_views: std::collections::BTreeMap<game_sim::object::ObjHandle, (f64, bool)>,
    /// The objects' fuses (P5.6).
    pub fuses: crate::client_fuse::ClientFuses,
    /// The camera-particles flashes and the fades they ask of the client.
    pub flashes: crate::camera_particles::CameraFlashes,
    /// The ships' burns in an atmosphere.
    pub atmosphere: crate::atmosphere::AtmosphereBurns,
    /// The sounds of the ships' thrusters.
    pub thruster_sounds: crate::thruster_sound::ThrusterSounds,
    /// The trade lanes' companions (D1726).
    pub lane_effects: crate::lane_effects::LaneEffects,
    /// What they read.
    pub weapon_data: crate::weapons_fx::WeaponData,
    /// The system's nebulae (`G_Nebulae`), made at the first frame.
    pub nebulae: Option<Vec<SpaceNebula>>,
    /// The nebulae's exteriors the system entry made (zone id, exterior,
    /// shape files), attached to [`SpaceApp::nebulae`] when they are made.
    pub entry_exteriors: Vec<EntryExterior>,
    /// The nebula shape files the engine has loaded.
    pub nebula_shape_files: std::collections::BTreeSet<Vec<u8>>,
    /// The space dust around the camera (`space_dust.cpp`), its system
    /// dust read at the first frame.
    pub dust: crate::environment::dust::SpaceDust<neuron_client::render::effects::set::EffectId>,
    /// The system's dust was read.
    pub dust_loaded: bool,
    /// `G_SpaceDustDetail` (perf option `space_dust_detail`, 1 by
    /// default).
    pub dust_detail: f32,
    /// The `[BACKGROUND]` option, set by the caller before [`update`].
    pub dust_background: bool,
    /// The last `SpaceDustUpdate`'s inputs (the camera, the detail, the
    /// background option), for the oracle's `spacedust` record.
    pub dust_note: Option<(neuron_core::math::Transform, f32, bool)>,
    /// The nebulae's update of the frame (`StarSysUpdate`, with both
    /// options on and nebulae listed): the camera position, its cut and
    /// `dt`, for the oracle's `nebulaupdate` record.
    pub nebula_update_note: Option<([f32; 3], bool, f32)>,
    /// The brightest byte of the lightning light's colour in a frame that
    /// lit it, for the oracle's `waitflash` command.
    pub nebula_flash: Option<u8>,
    /// The dynamic asteroid managers' `dynast` notes of the frame's update.
    pub dynast_notes: Vec<crate::environment::dynamic_asteroids::DynastNote>,
    /// Each dynamic asteroid's effect list and the companion its last
    /// placement made (`FCliDynamicAsteroidGameobj`'s `EffectList` and
    /// `Companion`), by the rock's world object.
    pub rock_effects: crate::hit_effects::RockEffects,
    /// The danger scan's result this frame, for the `musicscan` record
    /// (PT10; `None` on frames without a scan).
    pub music_scan_note: Option<MusicScanNote>,
    /// The draw camera's position at the frame's `SelectFieldControllers`
    /// with nebulae listed, for the oracle's `spacefields` record.
    pub fields_note: Option<[f32; 3]>,
    /// The end of the last `DrawScene` with a field controller: its fog
    /// amount, the background lightning's timer and flash as
    /// `FillFogRgb` left them, and the clear colour, for the oracle's
    /// `fogclear` record (D2037).
    pub fog_clear_note: Option<FogClearNote>,
    /// The field controller of the frame (`SelectFieldControllers`).
    pub fields: SpaceFields,
    /// The `[EFFECTS]` and `NEBULA` options the caller sets.
    pub field_options: FieldOptions,
    /// `ASTEROIDS`, `[OBJECTS]` and `DYN_ASTEROIDS`, which the client
    /// state reads from the game options each frame.
    pub asteroid_options: crate::environment::dynamic_asteroids::AsteroidOptions,
    /// The system's draw range (`G_SpaceDrawRange`: its `space_farclip`
    /// less 1000, at least 0; 20000 without one).
    pub draw_range: f32,
    /// The volumetric nebula (P6.4).
    #[cfg(feature = "volumetric-nebula")]
    pub volume: crate::environment::volume::NebulaVolume,
    /// `G_SpaceColor`: the system's `space_color` (0, 0, 0x40 until one
    /// is read).
    pub space_color: [u8; 3],
    /// The camera's clear colour this frame's draw clears with
    /// (`GameCameraClear`): what the previous frame's scene left.
    pub clear_color: [u8; 3],
    /// The clear colour this frame's scene leaves for the next
    /// ([`next_clear_color`]).
    pub clear_next: [u8; 3],
    /// The HUD camera's event state, shared with the client's command
    /// dispatcher ([`crate::hud_camera`]).
    pub hud_camera: crate::hud_camera::SharedHudCamera,
    /// The scene's models in the engine (P5.4c).
    pub scene: crate::space_scene::SpaceScene,
    /// The target view's wireframes of the player's target, read from the
    /// engine when the target changes ([`crate::space_scene::SpaceScene::view_wires`]).
    pub view_wires: Option<std::sync::Arc<crate::hud::target::part_cache::ViewWires>>,
    /// +0x760 the script camera.
    pub script: crate::space_camera_script::ScriptCamera,
    /// +0xa9c the docking camera's own fields.
    pub docking: crate::space_camera_docking::DockingCamera,
    /// The docking camera came since the player's ship was last told to
    /// hold still ([`docking_attach`]).
    docking_attached: bool,
    /// +0x60c the death camera's own fields (PT85).
    pub death: crate::space_camera_death::DeathCamera,
    /// The status panel's views as the client last saw them, for
    /// [`Self::close_rear_and_turret_views`] and
    /// [`Self::arm_death_camera`].
    pub hud_views: HudViews,
    /// The views closed since the client last took them (the
    /// `HudPostCommand`s of `CloseRearAndTurretViewsForDocking` and
    /// `SpaceAppArmDeathCamera`), for its status panel.
    pub closed_views: ClosedViews,
    /// The rear-view camera's own fields (`FRearViewCamera`).
    pub rear_view: crate::space_camera_rear::RearViewCamera,
    /// What the cockpit cameras read of the player's cockpit file
    /// (`SpaceCameraLoadCockpit`).
    pub cockpit: crate::cockpit_load::Cockpit,
    /// The turret camera's angles and rates, shared with its event face.
    pub turret: crate::space_camera_turret::SharedTurret,
    /// What the turret camera read of the client at the last update, for
    /// its attach.
    pub turret_input: crate::space_camera_turret::TurretInput,
    /// `GetFadeDuration`: the fade's duration as the client last had it,
    /// which the docking camera's sequence reads.
    pub fade_duration: f32,
    /// +0xba8 raised by a script request (`SetupSpaceScriptCamera`),
    /// dropped when the finished camera returns to `player`.
    pub script_latch: bool,
    /// +0xba9 raised by `InitSpaceState`, dropped by `UpdateSpaceDocking`
    /// once the player's ship is free of control exclusion 4 (the launch
    /// over), which then returns the view to `player` unless the script
    /// latch holds it ([`update_space_docking`]).
    pub space_ready: bool,
    /// What the script camera's activations asked of the client, for it
    /// to take (the letterbox) or for the frame to send (the cinematic
    /// view).
    pub script_effects: crate::space_camera_script::ScriptEffects,
    /// The jump's fades, arrival caption and screen flag for the client's
    /// frame ([`update_jumps`]).
    pub jump_presentation: Vec<crate::jump::JumpStep>,
    /// +0xbaa `bDockingPending`: the approach to a docking port is under
    /// way ([`update_space_docking_approach`]).
    pub docking_pending: bool,
    /// +0xbab `bDockingActive`: the ship's jump state left 0 while docking
    /// ([`track_docking_jump`]).
    pub docking_active: bool,
    /// `HudCameraUpdate`'s cursor and letterbox latch this frame, with the
    /// number of camera switches' cursor changes made before it
    /// (`cameras.cursor_changes`), for the client to apply in that order.
    pub hud_latch: Option<(usize, crate::hud_camera::CinematicLatch)>,
}

impl SpaceApp {
    /// The active camera as the effects read it (`FSpaceCamera`'s view,
    /// near plane and side planes), for the frame's draw phase; none
    /// without an active camera.
    pub fn refresh_effect_camera(&mut self) {
        // `G_EffectTypeTable` and `G_EffectLodTable` as `effect_types.ini`
        // and the `[LOD]` sections left them (their seeds without the
        // data): the walk's radius, run time and visibility rules, and the
        // LOD blend (D1438).
        let (types, lods) = (
            self.weapon_data.effects.types,
            self.weapon_data.effects.lods,
        );
        self.effects.types = crate::space_effects::walk_types(&types);
        // `IsFirstPersonCameraCurrent()`, which the walk's beams read.
        self.effects.walk.first_person =
            self.cameras.active() == Some(SpaceCameraMode::FirstPerson);
        self.effects.lod = self.cameras.active_camera().map(|c| {
            #[allow(clippy::cast_possible_truncation)]
            let x_scale_over_near = c.camera.x_scale_over_near() as f32;
            crate::space_effects::LodTable {
                types,
                lods,
                cam: crate::effect_arch::LodCamera {
                    x_scale_over_near,
                    z_near: c.camera.z_near,
                },
            }
        });
        let flight_view = matches!(
            self.cameras.active(),
            Some(
                SpaceCameraMode::FirstPerson
                    | SpaceCameraMode::ThirdPerson
                    | SpaceCameraMode::Turret
            )
        );
        self.effects.camera = self.cameras.active_camera_mut().map(|c| {
            let camera = &mut c.camera;
            neuron_client::render::effects::set::EffectCamera {
                view: camera.view_transform(),
                z_near: camera.z_near,
                plane_x: camera.plane_x,
                plane_y: camera.plane_y,
                position: camera.world_pos,
                flight_view,
            }
        });
    }

    /// The controller for a surface, in `system`, with no camera installed.
    #[must_use]
    pub fn new(surface: neuron_client::ui::widescreen::Surface, system: u32) -> Self {
        Self {
            cameras: crate::space_camera::SpaceCameras::new(surface),
            flight: crate::player_behavior::PlayerFlight::default(),
            system,
            own_updates: crate::own_updates::OwnUpdates::default(),
            leave_requested: false,
            player_lost_handled: false,
            music: None,
            background_music_finished: false,
            music_change: None,
            first_person: crate::space_camera_first::FirstPersonCamera::default(),
            cockpit_option: -1.0,
            third_person: ThirdPersonCamera::default(),
            shake: CameraShake::default(),
            ship_cameras: ShipCameraTable::default(),
            rand: neuron_core::rng::CrtRand::default(),
            camera_warning: None,
            entry_attached: false,
            effects: crate::space_effects::SpaceEffects::default(),
            destruction: crate::destruction::Destruction::default(),
            weapons: crate::weapons_fx::WeaponsFx::default(),
            munition_effect_delays: Vec::new(),
            effect_refs: crate::effect_refs::EffectRefs::default(),
            hit_effects: crate::hit_effects::HitEffects::default(),
            surface_hits: true,
            splash_hits: false,
            audio_option: 0,
            damage_flashes: Vec::new(),
            equip_fx: crate::equip_fx::EquipFx::default(),
            gate_rings: crate::doors::GateRings::default(),
            jump_effects: crate::jump_effects::JumpEffects::default(),
            jump_views: std::collections::BTreeMap::new(),
            fuses: crate::client_fuse::ClientFuses::default(),
            flashes: crate::camera_particles::CameraFlashes::default(),
            atmosphere: crate::atmosphere::AtmosphereBurns::default(),
            thruster_sounds: crate::thruster_sound::ThrusterSounds::default(),
            lane_effects: crate::lane_effects::LaneEffects::default(),
            weapon_data: crate::weapons_fx::WeaponData::default(),
            nebulae: None,
            entry_exteriors: Vec::new(),
            nebula_shape_files: std::collections::BTreeSet::new(),
            dust: crate::environment::dust::SpaceDust::default(),
            dust_loaded: false,
            dust_detail: 1.0,
            dust_background: true,
            dust_note: None,
            nebula_update_note: None,
            nebula_flash: None,
            dynast_notes: Vec::new(),
            rock_effects: std::collections::BTreeMap::new(),
            music_scan_note: None,
            fields_note: None,
            fog_clear_note: None,
            fields: SpaceFields::default(),
            field_options: FieldOptions {
                effects: true,
                nebula: true,
            },
            asteroid_options: crate::environment::dynamic_asteroids::AsteroidOptions::default(),
            draw_range: 20_000.0,
            #[cfg(feature = "volumetric-nebula")]
            volume: Default::default(),
            space_color: SPACE_COLOR,
            clear_color: SPACE_COLOR,
            clear_next: SPACE_COLOR,
            hud_camera: crate::hud_camera::SharedHudCamera::default(),
            scene: crate::space_scene::SpaceScene::default(),
            view_wires: None,
            script: crate::space_camera_script::ScriptCamera::new(),
            docking: crate::space_camera_docking::DockingCamera::default(),
            docking_attached: false,
            death: crate::space_camera_death::DeathCamera::default(),
            hud_views: HudViews::default(),
            closed_views: ClosedViews::default(),
            rear_view: crate::space_camera_rear::RearViewCamera::default(),
            cockpit: crate::cockpit_load::Cockpit::default(),
            turret: crate::space_camera_turret::SharedTurret::default(),
            turret_input: crate::space_camera_turret::TurretInput::default(),
            fade_duration: 1.0,
            script_latch: false,
            space_ready: false,
            script_effects: Vec::new(),
            jump_presentation: Vec::new(),
            hud_latch: None,
            docking_pending: false,
            docking_active: false,
        }
    }

    /// The active camera's update (slot 0x6c): the chase camera's own, or
    /// the base's.
    fn update_camera(
        &mut self,
        world: &mut World,
        ship: Option<game_sim::object::ObjHandle>,
        dt: f32,
    ) {
        let Some(mode) = self.cameras.active() else {
            return;
        };
        // `HudCameraUpdateShake`'s reads of the watched ship's hit bits,
        // which it clears (the chase and cockpit cameras' shake), and of
        // its jump.
        let hits = if matches!(
            mode,
            SpaceCameraMode::ThirdPerson
                | SpaceCameraMode::FirstPerson
                | SpaceCameraMode::Rearview
                | SpaceCameraMode::Turret
        ) {
            self.cameras
                .camera_mut(mode)
                .watched
                .filter(|h| world.get(*h).is_some())
                .map_or_else(ShakeHits::default, |h| {
                    let jump = self.jump_views.get(&h);
                    ShakeHits {
                        jump: jump.map(|v| v.0),
                        tunnel: jump.is_some_and(|v| v.1),
                        ..self.hit_effects.take_ship_hits(h)
                    }
                })
        } else {
            ShakeHits::default()
        };
        if mode == SpaceCameraMode::ThirdPerson {
            let mut cx = ChaseCx {
                world,
                ships: &self.ship_cameras,
                shake: &mut self.shake,
                rand: &mut self.rand,
                hits,
            };
            let cam = self.cameras.camera_mut(mode);
            self.camera_warning = self.third_person.update(cam, &mut cx, dt).err();
        } else if mode == SpaceCameraMode::FirstPerson {
            let mut cx = ChaseCx {
                world,
                ships: &self.ship_cameras,
                shake: &mut self.shake,
                rand: &mut self.rand,
                hits,
            };
            let cam = self.cameras.camera_mut(mode);
            self.first_person
                .update(cam, &mut cx, dt, self.cockpit_option);
        } else if mode == SpaceCameraMode::Turret {
            let mut cx = ChaseCx {
                world,
                ships: &self.ship_cameras,
                shake: &mut self.shake,
                rand: &mut self.rand,
                hits,
            };
            let cam = self.cameras.camera_mut(mode);
            crate::space_camera_turret::update(
                &mut self.turret.borrow_mut(),
                &self.cockpit.turret,
                cam,
                &mut cx,
                dt,
                self.turret_input,
            );
        } else if mode == SpaceCameraMode::Rearview {
            let mut cx = ChaseCx {
                world,
                ships: &self.ship_cameras,
                shake: &mut self.shake,
                rand: &mut self.rand,
                hits,
            };
            let cam = self.cameras.camera_mut(mode);
            self.rear_view.update(cam, &mut cx, dt);
        } else if mode == SpaceCameraMode::Death {
            let cam = self.cameras.camera_mut(mode);
            self.death.update(cam, &mut self.rand, dt);
        } else if mode == SpaceCameraMode::Script {
            let cam = self.cameras.camera_mut(mode);
            self.script.update(cam, world, dt);
        } else if mode == SpaceCameraMode::Docking {
            let at = ship.and_then(|h| world.get(h)).map(|o| o.engine.position);
            let cam = self.cameras.camera_mut(mode);
            self.docking
                .update(cam, at, dt, self.fade_duration, &mut self.script_effects);
        } else {
            self.cameras.camera_mut(mode).update(dt);
        }
    }

    /// `RequestLand`'s docking camera for the player's ship at a dock:
    /// unless the docking camera is the active one
    /// (`IsDockingCameraCurrent`), with the dock's `HPDockCamA` frame it
    /// takes that frame and becomes the active camera
    /// (`SetDockingCameraTransform`, `SwitchSpaceCameraMode("docking")`)
    /// once the rear and turret views closed
    /// ([`Self::close_rear_and_turret_views`]); then, always, its
    /// fade sequence over `seconds` (`BeginDockingCameraSequence`, an error
    /// when it is not the active camera).
    pub fn request_docking_camera(
        &mut self,
        world: &mut World,
        ship: Option<game_sim::object::ObjHandle>,
        frame: Option<(neuron_core::math::Vector, neuron_core::math::Matrix)>,
        seconds: f32,
    ) {
        if self.cameras.active() != Some(SpaceCameraMode::Docking)
            && let Some((position, orientation)) = frame
        {
            self.close_rear_and_turret_views(world, ship);
            self.cameras
                .camera_mut(SpaceCameraMode::Docking)
                .camera
                .set_world(orientation, position);
            let _ = self.cameras.switch_mode(b"docking");
            self.apply_camera_installs(world, ship);
        }
        if self.cameras.active() != Some(SpaceCameraMode::Docking) {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::ERROR,
                "Client\\space\\space.cpp(2221) : *** ERROR: static docking camera must be the active camera before setting the fade out timer",
            );
        }
        self.docking.begin_sequence(seconds);
    }

    /// `SetDockingCameraTransform(csys)` (`space_camera.cpp:781-796`): the
    /// docking camera's frame and view-dirty byte written, then with the
    /// controller's cameras ready (`ready`, `bCameraReady`)
    /// `SwitchSpaceCameraMode("docking", null)`.
    pub fn set_docking_camera_transform(
        &mut self,
        world: &mut World,
        ship: Option<game_sim::object::ObjHandle>,
        (position, orientation): (neuron_core::math::Vector, neuron_core::math::Matrix),
        ready: bool,
    ) {
        self.cameras
            .camera_mut(SpaceCameraMode::Docking)
            .camera
            .set_world(orientation, position);
        if ready {
            let _ = self.cameras.switch_mode(b"docking");
            self.apply_camera_installs(world, ship);
        }
    }

    /// `SetStaticCameraTransform(csys)` (`space_state.cpp:695-708`): the
    /// static camera's frame and view-dirty byte written, then
    /// `SwitchSpaceCameraMode("static", null)`. The C++ writes the frame
    /// before the cameras are ready too, but nothing reads it then: only
    /// this switches to the camera.
    pub fn set_static_camera_transform(
        &mut self,
        world: &mut World,
        ship: Option<game_sim::object::ObjHandle>,
        (position, orientation): (neuron_core::math::Vector, neuron_core::math::Matrix),
    ) {
        self.cameras
            .camera_mut(SpaceCameraMode::Static)
            .camera
            .set_world(orientation, position);
        let _ = self.cameras.switch_mode(b"static");
        self.apply_camera_installs(world, ship);
    }

    /// `SetupSpaceScriptCamera(object, transform, name)`: the script
    /// camera set up, `script` switched to (the controller exists, so its
    /// cameras are ready) and the latch raised.
    pub fn setup_script_camera(
        &mut self,
        world: &mut World,
        ship: Option<game_sim::object::ObjHandle>,
        request: &crate::space_camera_script::ScriptRequest,
    ) {
        self.script.setup(request);
        let _ = self.cameras.switch_mode(b"script");
        self.script_latch = true;
        self.apply_camera_installs(world, ship);
    }

    /// The installs since the last call, in order (`InstallSpaceCamera`,
    /// `space_camera.cpp:442-552`): the outgoing camera's deactivation; the
    /// incoming camera attached to the player's ship `ship`
    /// (`Attach(GetPlayerObjRW())`, whatever target the switch was given),
    /// then its activation (the script camera's script loaded from the
    /// world's data), the fog's colour where it is now, and its cut flag
    /// when its view differs from the outgoing camera's.
    pub fn apply_camera_installs(
        &mut self,
        world: &mut World,
        ship: Option<game_sim::object::ObjHandle>,
    ) {
        use crate::space_camera_script::{LETTERBOX_SPEED, ScriptEffect};
        let installs = std::mem::take(&mut self.cameras.installs);
        for (from, to) in installs {
            let old = from.map(|m| self.cameras.camera(m).camera.world);
            if from == Some(SpaceCameraMode::Script) {
                self.script.deactivate(&mut self.script_effects);
            }
            if from == Some(SpaceCameraMode::Docking) {
                self.docking.deactivate(&mut self.script_effects);
            }
            // `StaticCameraDeactivate` and `StaticCameraActivate`
            // (`space_camera_static.cpp`): the bars and the cinematic view,
            // in the opposite order.
            if from == Some(SpaceCameraMode::Static) {
                self.script_effects.extend([
                    ScriptEffect::Cinematic(false),
                    ScriptEffect::Letterbox {
                        target: 0.0,
                        speed: LETTERBOX_SPEED,
                    },
                ]);
            }
            if let Some(mode) = to
                && !std::mem::take(&mut self.entry_attached)
            {
                self.attach_mode(world, mode, ship);
            }
            if to == Some(SpaceCameraMode::Static) {
                self.script_effects.extend([
                    ScriptEffect::Letterbox {
                        target: 1.0,
                        speed: LETTERBOX_SPEED,
                    },
                    ScriptEffect::Cinematic(true),
                ]);
            }
            if to == Some(SpaceCameraMode::Docking) {
                self.docking_attached = true;
                self.docking.activate(&mut self.script_effects);
            }
            if to == Some(SpaceCameraMode::Script) {
                let cam = self.cameras.camera_mut(SpaceCameraMode::Script);
                let surface = cam.camera.surface;
                let rect = [0, 0, surface.width - 1, surface.height - 1];
                let mut reports = game_sim::data::Reports::default();
                // The sink reads its object live in the C++; the script's
                // start may already place the camera from it (PT34).
                self.script.refresh_object(world);
                let _ = self.script.activate(
                    cam,
                    rect,
                    world.data_source(),
                    &mut reports,
                    &mut self.script_effects,
                );
                for r in reports.0 {
                    neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::WARNING,
                        &format!("{}({}) : {}", r.source, r.line, r.text),
                    );
                }
            }
            // `InstallSpaceCamera`: the incoming camera, activated, takes
            // the fog colour at its position as its clear colour
            // (`StarSysGetFogColor`), which this frame's clear uses (D1436).
            if let Some(mode) = to {
                let p = self.cameras.camera(mode).camera.world_pos;
                self.clear_next = self.fog_color_at([p.x, p.y, p.z]);
                if let Some(old) = old {
                    self.cameras.cut_from(&old, mode);
                }
            }
        }
    }

    /// `StarSysGetFogColor(pos)`: inside a nebula fully (its exterior
    /// factor at least 1, `StarSysFindNebula` without a hint), its
    /// `FillFogRgb` colour, each channel times 255 as a float, truncated
    /// (`FloatToByte`, the low byte); elsewhere `G_SpaceColor`.
    pub fn fog_color_at(&mut self, pos: [f32; 3]) -> [u8; 3] {
        let options = self.field_options;
        let Some(nebulae) = self.nebulae.as_mut() else {
            return self.space_color;
        };
        let (found, factor) = crate::environment::fields::find_nebula(nebulae, options, pos, None);
        match found {
            Some(i) if factor >= 1.0 => nebulae[i].fill_fog_rgb(&mut self.rand).map(|c| {
                let scaled = (f64::from(c) * f64::from(255.0f32)) as f32;
                let [low, ..] = neuron_core::num::trunc_to_i32(f64::from(scaled)).to_le_bytes();
                low
            }),
            _ => self.space_color,
        }
    }

    /// The active camera's `IsFinished` (slot 0x60): the script camera's
    /// own; never the docking camera's (`FDockingCamera::IsFinished`,
    /// `space_camera_docking.cpp:186`) nor the static camera's
    /// (`FGameCamera::IsFinished`); the others' when they watch nothing.
    #[must_use]
    pub fn camera_finished(&self) -> bool {
        match self.cameras.active() {
            Some(SpaceCameraMode::Script) => self.script.is_finished(),
            Some(SpaceCameraMode::Docking | SpaceCameraMode::Static) => false,
            Some(SpaceCameraMode::Death) => self.death.is_finished(),
            Some(_) => self
                .cameras
                .active_camera()
                .is_some_and(GameCamera::has_no_target),
            None => false,
        }
    }

    /// `SwitchSpaceCameraMode(name)`: `player`, `first_person` and
    /// `third_person` close the rear and turret views first; then
    /// [`SpaceCameras::switch_mode`]. The installs are the caller's to
    /// apply.
    pub fn switch_mode(
        &mut self,
        world: &mut World,
        name: &[u8],
        ship: Option<game_sim::object::ObjHandle>,
    ) {
        if matches!(name, b"player" | b"first_person" | b"third_person") {
            self.close_rear_and_turret_views(world, ship);
        }
        let _ = self.cameras.switch_mode(name);
    }

    /// `CloseRearAndTurretViewsForDocking` (`client_gameobj.cpp:4443`): an
    /// up rear view closes, then an up turret view, by the commands the
    /// keys post ([`close_views`]).
    pub fn close_rear_and_turret_views(
        &mut self,
        world: &mut World,
        ship: Option<game_sim::object::ObjHandle>,
    ) {
        self.close_views(world, ship, true);
    }

    /// [`close_views`] made: the panel's views it closed are kept for the
    /// client ([`Self::closed_views`]), its cameras switched to with the
    /// player's ship. The views count as closed at once, so the switch to
    /// `player` does not close them again.
    fn close_views(
        &mut self,
        world: &mut World,
        ship: Option<game_sim::object::ObjHandle>,
        turret: bool,
    ) {
        // A mode without the cursor blocks the mouse pick at once
        // (`SetClientMouseCursorDrawFlag(0)` in the switch).
        self.hud_views.pick_blocked |= self
            .cameras
            .cursor_changes
            .last()
            .is_some_and(|c| *c == crate::space_camera::CursorChange::Hidden);
        let (closed, switches) = close_views(self.hud_views, self.cameras.active(), turret);
        self.closed_views.rear |= closed.rear;
        self.closed_views.turret |= closed.turret;
        self.hud_views.rear &= !closed.rear;
        self.hud_views.turret &= !closed.turret;
        for name in switches.into_iter().flatten() {
            self.switch_applied(world, name, ship);
        }
    }

    /// `SwitchSpaceCameraMode(name, null)`: a camera it installs is
    /// attached to the player's ship ([`Self::apply_camera_installs`]);
    /// one already active keeps its state.
    pub fn switch_applied(
        &mut self,
        world: &mut World,
        name: &[u8],
        ship: Option<game_sim::object::ObjHandle>,
    ) {
        self.switch_mode(world, name, ship);
        self.apply_camera_installs(world, ship);
    }

    /// `SwitchSpaceCameraMode(name, ship)`: the switch, then the camera
    /// attached to the ship once more, installed or not.
    fn switch_attached(
        &mut self,
        world: &mut World,
        name: &[u8],
        ship: Option<game_sim::object::ObjHandle>,
    ) {
        self.switch_applied(world, name, ship);
        self.attach_camera(world, ship);
    }

    /// `SpaceAppArmDeathCamera` (`space_state.cpp:609-693`; PT85): the
    /// player's ship is destroyed. An up rear view closes, and with a solar
    /// within 50 of the camera the turret view too ([`close_views`]); a
    /// first-person view goes to the chase camera first. The death camera takes over from the
    /// view as it is, drifting less when something is close, and the ship
    /// takes no more input (control exclusion 3).
    pub fn arm_death_camera(
        &mut self,
        world: &mut World,
        objects: &ClientObjects,
        ship: Option<game_sim::object::ObjHandle>,
    ) {
        let Some(at) = self.cameras.active_camera().map(|c| c.camera.world_pos) else {
            return;
        };
        let mut crowded = false;
        if let Some(entries) = objects.spatial() {
            let e = f64::from;
            crowded = entries.iter().any(|s| {
                let (x, y, z) = (
                    e(s.position.x) - e(at.x),
                    e(s.position.y) - e(at.y),
                    e(s.position.z) - e(at.z),
                );
                (x * x + y * y + z * z).sqrt() <= 50.0 + e(s.radius)
            });
            self.close_views(world, ship, crowded);
        }
        if self.cameras.active() == Some(SpaceCameraMode::FirstPerson) {
            self.switch_attached(world, b"third_person", ship);
        }
        // `GetClientSoundListenerObject()`: the active camera, as only
        // `InstallSpaceCamera` sets either and it sets both.
        if let Some((frame, position)) = self
            .cameras
            .active_camera()
            .map(|c| (c.camera.world, c.camera.world_pos))
        {
            self.death.arm(frame, position, crowded);
            self.cameras
                .camera_mut(SpaceCameraMode::Death)
                .camera
                .set_world(frame, position);
        }
        if let Some(h) = ship
            && world
                .get(h)
                .and_then(|o| o.equipped.as_deref())
                .is_some_and(|eq| eq.control_exclusion & 3 == 0)
        {
            world.set_control_exclusion(h, 3);
        }
        self.switch_attached(world, b"death", ship);
    }

    /// The "player" camera's attach made in the entry, on the ship as the
    /// server's launch left it (PT76), ahead of its install's clear colour:
    /// an install still waiting for the first frame does not attach again.
    pub fn attach_in_entry(
        &mut self,
        world: &mut World,
        object: Option<game_sim::object::ObjHandle>,
    ) {
        self.entry_attached = !self.cameras.installs.is_empty();
        self.attach_camera(world, object);
    }

    /// The active camera's attach (slot 0x58).
    pub fn attach_camera(
        &mut self,
        world: &mut World,
        object: Option<game_sim::object::ObjHandle>,
    ) {
        if let Some(mode) = self.cameras.active() {
            self.attach_mode(world, mode, object);
        }
    }

    /// The camera of `mode`'s attach (slot 0x58): its own, or the base's.
    fn attach_mode(
        &mut self,
        world: &mut World,
        mode: SpaceCameraMode,
        object: Option<game_sim::object::ObjHandle>,
    ) {
        if mode == SpaceCameraMode::ThirdPerson {
            let mut cx = ChaseCx {
                world,
                ships: &self.ship_cameras,
                shake: &mut self.shake,
                rand: &mut self.rand,
                hits: ShakeHits::default(),
            };
            let cam = self.cameras.camera_mut(mode);
            self.camera_warning = self.third_person.attach(cam, &mut cx, object).err();
        } else if mode == SpaceCameraMode::FirstPerson {
            let cam = self.cameras.camera_mut(mode);
            self.first_person.attach(cam, world, object);
        } else if mode == SpaceCameraMode::Death {
            self.cameras.camera_mut(mode).attach(object);
            self.death.attach(object.and_then(|h| {
                let o = world.get(h)?;
                Some(crate::space_camera_death::DeathShip {
                    velocity: world.velocity(h),
                    in_atmosphere: o.as_ship().is_some_and(|s| s.atmosphere_solar.is_some()),
                })
            }));
        } else if mode == SpaceCameraMode::Turret {
            let mut cx = ChaseCx {
                world,
                ships: &self.ship_cameras,
                shake: &mut self.shake,
                rand: &mut self.rand,
                hits: ShakeHits::default(),
            };
            let cam = self.cameras.camera_mut(mode);
            crate::space_camera_turret::attach(
                &mut self.turret.borrow_mut(),
                &self.cockpit.turret,
                cam,
                &mut cx,
                object,
                self.turret_input,
            );
        } else {
            self.cameras.camera_mut(mode).attach(object);
        }
    }
}

/// `UpdateSpaceState(dt)`: the in-space frame; the next client state
/// (`G_SpaceNextState`, the receiver's [`PlayerState::space_next_state`]:
/// 0 stays, 3 enters the base, 6 leaves space).
///
/// - No installed camera: 6 at once.
/// - Unless the local server's tick is held (`ShouldSkipLocalServerTick`):
///   the next state reset to 0, then the simulation half
///   ([`crate::space_frame::simulate`]; single player), then the trade
///   lanes' tick ([`crate::tradelane::TradeLanes::detach_tick`]).
/// - In the scene bracket: `UpdateMouseFlightDirection` on the player's
///   ship with `flight_frame`.
/// - The pending landing ([`process_pending_land`]): 3.
/// - A requested leave: 6.
///
/// The active camera's update is the chase camera's own solve when it is
/// `third_person`, the cockpit camera's when it is `first_person`.
///
/// [`PlayerState::space_next_state`]: crate::receiver::PlayerState::space_next_state
#[allow(clippy::too_many_arguments)]
pub fn update<T, S>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    session: Option<&mut S>,
    flight_frame: &crate::player_behavior::FlightFrame,
    skip_local_server_tick: bool,
    dt: f32,
    mut weapons: WeaponsFrame<'_>,
    fields: &mut crate::environment::entry::EntryFields,
) -> i32
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    if app.cameras.active().is_none() {
        return 6;
    }
    // `G_SpaceNextState = 0` at the start of the simulation half: a 4 that
    // `EnterBaseFromDock` wrote in this frame's delivery is dropped here.
    if !skip_local_server_tick {
        link.receiver.player.space_next_state = 0;
    }
    let Some(session) = session else {
        // Without a session there is no world: the lanes' effect calls
        // have nothing to be made on.
        let _ = link.receiver.lanes.take_effects();
        app.refresh_effect_camera();
        process_pending_land(link, None);
        return next_state(app, link);
    };
    let single_player = session.single_player();
    let mut world = session.world();
    follow_hand_overs(app, link, world);
    // An object the server's tick freed without a word to the client yet
    // (`Act_Destroy ..., SILENT`, a despawn): its record goes with the next
    // delivery. The reference's client keeps the object until then, and with
    // it what its effects are attached to; here they leave its instance
    // before anything of the frame stops or kills one of them.
    app.effects
        .detach_orphans(&crate::space_effects::ObjectEffects {
            objects: &link.receiver.objects,
            view: &*world,
            lod: None,
            fields: None,
        });
    reference_effects(app, link, world, &mut *weapons.fx);
    let player = link.receiver.login.connection_id;
    link.receiver.lanes.forget_gone(&link.receiver.objects);
    // The lanes' companions as alive as they are (`CreateEffectCompanionAlive`).
    app.lane_effects
        .note_alive(&mut link.receiver.lanes, &app.effects, &*weapons.fx);
    take_script_requests(app, link, world);
    if !skip_local_server_tick {
        // The client objects' own part of the profile's object updates.
        let _profile = tick_profile::scope(ClientTickSection::Objects);
        // What a delivery outside the local server's pump queued (the
        // pump's own is run inside it, [`delivered`]).
        delivered_destruction(app, link, world, &mut weapons);
        // The shots the delivery queued (`slot_34`) that [`delivered`] did
        // not make: none in single player.
        remote_fire(app, link, world, &mut weapons, single_player);
        // The munitions such a delivery made (`Slot170`, the launcher's
        // `FireDirect`), the jettisons' cargo sounds
        // (`PlayCargoJettisonSound`) and the fuses it lit or put out
        // (`Slot1c0`, `Slot1c4`): none in single player, where
        // [`delivered`] ran them before the server's frame.
        munitions_created(app, link, world, &mut weapons, single_player);
        cargo_jettisons(app, link, world, &mut weapons);
        delivered_fuses(app, link, world, &mut weapons);
        // `FClientProjectileGameobj::update`: the trails whose delay ran
        // out.
        munition_trails(app, link, world, &mut weapons, dt);
        // `GetClientSoundListenerObject()`: the active camera, where the
        // last frame left it; the solars around it are updated.
        link.receiver.objects.listener = app.cameras.active_camera().map(|c| c.camera.world_pos);
        // The ships in an atmosphere (`FClientShipGameobj::update`).
        atmosphere_burns(app, link, world, &mut weapons);
        // Their thrusters' sounds (the same update, after the burn).
        app.thruster_sounds
            .update(&mut crate::thruster_sound::ThrusterCx {
                world: &*world,
                objects: &link.receiver.objects,
                fx: &mut *weapons.fx,
                player_id: link.receiver.player.character_id,
                connection: player,
                first_person: app.cameras.active()
                    == Some(crate::space_camera::SpaceCameraMode::FirstPerson),
            });
        // The objects' fuses burn (`FClientEquippedObj::update`'s last
        // pass, in `ClientObjDb_UpdateAll`), before the frame's physics and
        // collisions, whose hit effects come after them (D2031).
        run_fuses(app, link, world, &mut weapons, |f, cx| f.burn(dt, cx));
        // The explosions' and the debris' updates (the client objects'
        // `ActionDB` and `FClientDebrisGameobj::update`), in
        // `ClientObjDb_UpdateAll` before the physics step and its
        // collisions' hit effects (o1d f3102: the shatter, then the hit).
        run_destruction(app, link, world, &mut weapons, |d, cx| d.update(dt, cx));
    }
    if !skip_local_server_tick {
        let mut hits = crate::space_frame::FrameHits::default();
        let local = crate::space_frame::LocalPlayer {
            connection: player,
            ship: link.receiver.player.character_id,
            collisions_suppressed: link.receiver.player.collisions_suppressed(dt),
        };
        let requests = crate::space_frame::update_objects(world, &link.receiver.objects, local, dt);
        let reports = requests.messages;
        link.receiver
            .player
            .nn_voice_requests
            .extend(requests.voices);
        // A missile near a ship of this connection makes its
        // counter-measure droppers fire by themselves: the player's, and
        // another ship's in the seconds between the server's hand-over and
        // the jump tunnel (`FCliCmDropperFx::notify`'s `slot_34` on its
        // host). The reference fires inside the object updates, the port
        // right after them (PT181).
        for (host, id) in requests.droppers {
            let fire = crate::hud::fire::FireRequest {
                ids: vec![id],
                target: None,
            };
            ship_fires(
                app,
                link,
                world,
                &mut weapons,
                single_player,
                Some(host),
                &[fire],
            );
        }
        // The rest of `FClientShipGameobj::update`, before the physics step
        // too: a landing's clock (the ship's `ActionDB`), the nebula it is
        // in, the bays, the jump.
        {
            let _profile = tick_profile::scope(ClientTickSection::Objects);
            for (key, h) in update_lands(&mut link.receiver, world, dt) {
                app.destruction.landed(key, h, &mut link.receiver.objects);
            }
            object_nebulae(app, link, world, dt);
            update_bays(&mut link.receiver, world, dt);
            update_jumps(app, link, world, &mut weapons, dt);
        }
        let mut paused = crate::space_frame::begin_step(world, app.system, local, dt);
        // An AI traveller's lane that ends in the physics step is served
        // there, before the ship's next controller runs: the reference's
        // `LaneAction` calls the server's own wrapper (`Ship::
        // stop_tradelane`) inside the step, and what the missions and the
        // AI make of it is the ship's from then on (PT64, D731).
        while paused {
            let _step = crate::space_frame::step_profile();
            session.serve_world_requests();
            crate::oracle::trace::note_all(session.take_affect_trace());
            world = session.world();
            paused = world.resume_physics(app.system);
        }
        let mut hit_reports = Vec::new();
        crate::space_frame::end_simulation(
            world,
            &link.receiver.objects,
            app.system,
            local,
            dt,
            &mut hits,
            &mut hit_reports,
        );
        let physics_profile = tick_profile::scope(ClientTickSection::Physics);
        let hits_profile = tick_profile::scope(ClientTickSection::HitDispatch);
        // What else the frame's physics left for the server, and its
        // `affect` notes, in this frame.
        session.serve_world_requests();
        crate::oracle::trace::note_all(session.take_affect_trace());
        world = session.world();
        // The effects on the objects the step ended (a munition on its
        // hit, whose client record lives on to the sweep) leave their
        // instances before the hits stop or kill any of them (PT80).
        {
            let host = crate::space_effects::ObjectEffects {
                objects: &link.receiver.objects,
                view: &*world,
                lod: None,
                fields: None,
            };
            app.effects.detach_orphans(&host);
        }
        for m in reports {
            link.send(m);
        }
        frame_hits(app, link, world, &mut weapons, fields, &hits, hit_reports);
        note_damage_flashes(app, link, &hits);
        hits_profile.stop();
        physics_profile.stop();
        let _profile = tick_profile::scope(ClientTickSection::WorldFx);
        speak_ship_reports(&mut link.receiver, world);
        // `RequestLand`'s docking camera, over the landing's 3 s run.
        if let Some(frame) = link.receiver.docking_camera.take() {
            let ship = link
                .receiver
                .objects
                .find(link.receiver.player.character_id, 1)
                .and_then(|(_, o)| o.handle);
            app.request_docking_camera(world, ship, frame, game_sim::object::world::LAND_SECONDS);
            docking_attach(app, world, ship);
        }
        // `TradeLaneDetachTick(dt)` after the collision pass, the player
        // ship's own lane slots first.
        let slots = world.take_client_lane_slots();
        let receiver = &mut link.receiver;
        // The lights the frame switched on or off, whoever did.
        receiver.objects.follow_lights(world);
        let view = crate::tradelane::LaneView {
            world: &*world,
            objects: &receiver.objects,
            player: receiver
                .objects
                .find(receiver.player.character_id, 1)
                .map(|(k, _)| k),
        };
        client_lane_slots(&mut receiver.lanes, &view, &slots);
        receiver.lanes.detach_tick(&view, dt);
        // The lanes' effect calls of the deliveries and the tick, made.
        run_lane_effects(app, link, world, &mut weapons);
        // `ClientObjDb_UpdateRemotePhysics(Dt)`.
        for m in app.own_updates.update(&link.receiver.objects, world, dt) {
            link.send(m);
        }
    }
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    if !skip_local_server_tick {
        let _profile = tick_profile::scope(ClientTickSection::WorldFx);
        // What the turret camera reads of the client (its mouse aim).
        app.turret_input = crate::space_camera_turret::TurretInput {
            left_button: flight_frame.mouse_buttons & 1 == 1,
            mouse_flight_locked: app.flight.is_locked(flight_frame),
            frame_time: flight_frame.frame_time,
            surface: flight_frame.surface,
            cursor: flight_frame.cursor,
        };
        // `UpdateSpaceDocking`, before the camera's update: the launch
        // arm, else the approach to a docking port, then the docking
        // flags' jump tracking.
        let was_ready = app.space_ready;
        update_space_docking(app, world, ship);
        if !was_ready {
            update_space_docking_approach(app, link, world, ship);
        }
        docking_attach(app, world, ship);
        track_docking_jump(app, &link.receiver, ship);
        // The active camera's update (slot 0x6c), and for a HUD camera
        // watching an object its fire latch and key steering
        // (`HudCameraUpdate`, [`crate::hud_camera::update`]).
        app.update_camera(world, ship, dt);
        let hud = app
            .cameras
            .active()
            .is_some_and(crate::hud_camera::is_hud_camera)
            && app
                .cameras
                .active_camera()
                .is_some_and(|c| !c.has_no_target());
        if hud {
            // The head: the cursor and letterbox latch under control
            // exclusion 4.
            let switches = app.cameras.cursor_changes.len();
            app.hud_latch = crate::hud_camera::cinematic_latch(
                world,
                app.cameras.active_camera().and_then(|c| c.watched),
                skip_local_server_tick,
            )
            .map(|latch| (switches, latch));
            let fire = crate::hud_camera::update_fire(
                &mut app.hud_camera.borrow_mut(),
                &mut crate::player_behavior::PlayerShip {
                    world: &mut *world,
                    ship,
                },
                flight_frame.hud_camera,
            );
            let aim = app.hud_camera.borrow().aim_point;
            if let Some(h) = ship
                && fire != crate::hud_camera::HudFire::None
            {
                let ids = match &fire {
                    crate::hud_camera::HudFire::Guns(ids) => ids.clone(),
                    _ => Vec::new(),
                };
                let data = app.weapon_data.clone();
                let player_id = link.receiver.login.connection_id;
                let mut cx = crate::weapons_fx::FireCx {
                    world: &mut *world,
                    objects: &mut link.receiver.objects,
                    effects: &mut app.effects,
                    db: &data.effects,
                    cli: &data.cli,
                    fx: weapons.fx,
                    options: weapons.options,
                    player: Some(h),
                    player_id,
                    first_person: app.cameras.active()
                        == Some(crate::space_camera::SpaceCameraMode::FirstPerson),
                    single_player,
                    player_state: Some(&mut link.receiver.player),
                };
                #[allow(clippy::cast_possible_wrap)]
                let messages =
                    app.weapons
                        .fire_weapons(&mut cx, h, &ids, Some(aim), player_id as i32);
                for m in messages {
                    link.send(ToServer::Common(
                        game_sim::protocol::CommonMessage::FireWeapon(m),
                    ));
                }
            }
            crate::hud_camera::update_steering(
                &mut app.hud_camera.borrow_mut(),
                &mut crate::player_behavior::PlayerShip {
                    world: &mut *world,
                    ship,
                },
                flight_frame,
                flight_frame.hud_camera,
                dt,
            );
        }
        // StarSysUpdate: the dust, the music, the nebulae, the planet rings
        // and the asteroids.
        let music = std::mem::take(&mut link.receiver.player.music);
        star_sys_dust(app, world, &mut weapons);
        let battle_noted = std::mem::take(&mut link.receiver.player.battle_noted);
        let jumping = link
            .receiver
            .jumps
            .jumping(link.receiver.player.character_id);
        star_sys_music(app, world, ship, &music, battle_noted, jumping, dt);
        star_sys_nebulae(app, world, &mut link.receiver.objects.rand, dt);
        star_sys_rings(app, fields, &mut link.receiver.objects.rand, dt);
        field_rocks(app, link, world, fields, dt);
        star_sys_asteroids(app, link, world, ship, fields, dt);
        app.effect_refs.follow_fields(
            &fields.fields,
            &mut link.receiver.objects,
            &crate::effect_refs::RefsCx {
                world,
                data: &app.weapon_data,
            },
            &mut *weapons.fx,
        );
        rock_effects(app, link, world, fields, &mut weapons);
    }
    let mut player_ship = crate::player_behavior::PlayerShip {
        world: &mut *world,
        ship,
    };
    app.flight
        .update_mouse_flight(&mut player_ship, flight_frame);
    // `ProcessPendingSystemSwitch`'s landing; its system switch waits for
    // the frame's draw ([`switch_system`]).
    process_pending_land(link, Some(&*world));
    app.apply_camera_installs(world, ship);
    send_cinematic_view(
        app,
        link,
        ship.and_then(|h| world.get(h)).map(|o| o.simple.id),
    );
    app.refresh_effect_camera();
    next_state(app, link)
}

/// `f` on the objects' fuses with their context: the world, the client's
/// objects, the effects with the weapons' effect archetypes, the particle
/// system and the client's `rand()`.
/// The trade lanes' effect calls made with the space state's effects
/// ([`crate::lane_effects`]).
fn run_lane_effects<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &World,
    weapons: &mut WeaponsFrame<'_>,
) {
    let requests = link.receiver.lanes.take_effects();
    if requests.is_empty() {
        return;
    }
    let data = app.weapon_data.clone();
    let camera = app
        .cameras
        .active()
        .zip(app.cameras.active_camera())
        .map(|(mode, c)| (crate::cinema::space_camera_key(mode), c.camera.world_pos));
    let mut cx = crate::lane_effects::LaneFxCx {
        world,
        objects: &link.receiver.objects,
        effects: &mut app.effects,
        db: &data.effects,
        fx: &mut *weapons.fx,
        options: weapons.options,
        flashes: &mut app.flashes,
        camera,
    };
    app.lane_effects.play(requests, &mut cx);
}

/// The ships' burns in an atmosphere, and the player's ship's lines.
fn atmosphere_burns<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
) {
    let data = app.weapon_data.clone();
    let receiver = &mut link.receiver;
    let player = receiver.objects.find(receiver.player.character_id, 1);
    let player = player.and_then(|(_, o)| o.handle);
    let mut cx = crate::atmosphere::BurnCx {
        world,
        objects: &receiver.objects,
        effects: &mut app.effects,
        db: &data.effects,
        fx: &mut *weapons.fx,
        options: weapons.options,
    };
    let voices = &mut receiver.player.nn_voice_requests;
    app.atmosphere.update(player, voices, &mut cx);
}

/// Asks for the lines of what the player's ship reported since the last call.
pub fn speak_ship_reports(receiver: &mut crate::receiver::ClientReceiver, world: &mut World) {
    let own = receiver.objects.find(receiver.player.character_id, 1);
    if let Some(own) = own.and_then(|(_, o)| o.handle) {
        let reports = world.take_ship_reports(own);
        ship_report_lines(&reports, &mut receiver.player.nn_voice_requests);
    }
}

/// `FClientShipGameobj::slot_6c`: the lines of the player's ship's reports.
fn ship_report_lines(reports: &[i64], voices: &mut Vec<(u32, bool)>) {
    for report in reports {
        let line: &[u8] = match report {
            0 => b"nnv_dock_too_far",
            1 => b"nnvoice_trade_lane_disrupted",
            5 => b"nnv_formation_lost",
            _ => continue,
        };
        voices.push((neuron_core::id::create_id(line), false));
    }
}

fn run_fuses<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    f: impl FnOnce(&mut crate::client_fuse::ClientFuses, &mut crate::client_fuse::FuseCx<'_>),
) {
    let data = app.weapon_data.clone();
    // The client's `rand()` lives in its objects: taken out for the call
    // and put back (it stays linked to the shared one).
    let mut rng = std::mem::take(&mut link.receiver.objects.rand);
    let camera = app
        .cameras
        .active()
        .zip(app.cameras.active_camera())
        .map(|(mode, c)| (crate::cinema::space_camera_key(mode), c.camera.world_pos));
    let mut cx = crate::client_fuse::FuseCx {
        world,
        objects: &link.receiver.objects,
        effects: &mut app.effects,
        db: &data.effects,
        fx: &mut *weapons.fx,
        options: weapons.options,
        rng: &mut rng,
        flashes: &mut app.flashes,
        camera,
    };
    f(&mut app.fuses, &mut cx);
    link.receiver.objects.rand = rng;
}

/// `f` on the space state's destruction with its context: the world, the
/// client's objects, the effects with the weapons' effect archetypes, the
/// particle system, the player's ship and the client's `rand()`. The
/// debris archetypes come from the weapons' data.
fn run_destruction<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    f: impl FnOnce(&mut crate::destruction::Destruction, &mut crate::destruction::DestructionCx<'_>),
) {
    let data = app.weapon_data.clone();
    if app.destruction.debris_db.is_none() {
        app.destruction.debris_db = Some(data.debris.clone());
    }
    let player = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    // The client's `rand()` lives in its objects: taken out for the call
    // and put back (it stays linked to the shared one).
    let objects = &mut link.receiver.objects;
    let mut rng = std::mem::take(&mut objects.rand);
    let mut cx = crate::destruction::DestructionCx {
        world,
        objects,
        effects: &mut app.effects,
        db: &data.effects,
        fx: &mut *weapons.fx,
        options: weapons.options,
        player,
        rng: &mut rng,
    };
    f(&mut app.destruction, &mut cx);
    link.receiver.objects.rand = rng;
}

/// `ProcessPendingSystemSwitch`'s landing (`space_state.cpp:829-838`): a
/// base the player's ship asked for (`G_PendingLandBase`) becomes the
/// player's base, location 0, the next state 3 (the base) and the request
/// is consumed.
pub fn process_pending_land<T>(link: &mut ClientLink<T>, world: Option<&World>) {
    let base = std::mem::take(&mut link.receiver.player.pending_land_base);
    if base != 0 {
        link.receiver.set_player_base(base, world);
        link.receiver.player.space_next_state = 3;
    }
}

/// The end of `UpdateSpaceState`: a requested leave makes the next state
/// 6; the next state is returned.
fn next_state<T>(app: &SpaceApp, link: &mut ClientLink<T>) -> i32 {
    if app.leave_requested {
        link.receiver.player.space_next_state = 6;
    }
    link.receiver.player.space_next_state
}

/// `UpdateSpaceDocking`'s first arm (`space_state.cpp:119-133`): while
/// `space_ready` is up, the first frame the player's ship (`ship`) is an
/// equipped object free of control exclusion 4 drops it and, unless the
/// script latch holds the view, switches to `player`, whose install
/// attaches it to the ship. The second arm, the approach to a docking port, is
/// [`update_space_docking_approach`].
pub fn update_space_docking(
    app: &mut SpaceApp,
    world: &mut World,
    ship: Option<game_sim::object::ObjHandle>,
) {
    if !app.space_ready {
        return;
    }
    let free = ship
        .and_then(|h| world.get(h))
        .and_then(|o| o.as_equipped())
        .is_some_and(|e| e.control_exclusion & 4 == 0);
    if free {
        app.space_ready = false;
        if !app.script_latch {
            app.switch_applied(world, b"player", ship);
        }
    }
}

/// What `CloseRearAndTurretViewsForDocking` and `SpaceAppArmDeathCamera`
/// read of the status panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudViews {
    /// `bTurretView` (+0x5b9).
    pub turret: bool,
    /// `bRearView` (+0x5ba).
    pub rear: bool,
    /// `HudIsMousePickBlocked()`, which refuses the turret view's toggle.
    pub pick_blocked: bool,
}

/// The views [`close_views`] closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClosedViews {
    /// The rear view.
    pub rear: bool,
    /// The turret view.
    pub turret: bool,
}

/// The two `HudPostCommand`s of `CloseRearAndTurretViewsForDocking` and
/// `SpaceAppArmDeathCamera`, which run at once: the
/// views they close and the cameras they switch to, in order. 0x39 closes an
/// up rear view and, when its camera is the active one, goes back to the
/// turret view's camera or `player` (`SpaceAppRestoreViewAfterRear`); 0xbf,
/// with `with_turret` (the death's: something close), closes an up turret view and goes to `player`,
/// unless the mouse pick is blocked.
fn close_views(
    views: HudViews,
    active: Option<SpaceCameraMode>,
    with_turret: bool,
) -> (ClosedViews, [Option<&'static [u8]>; 2]) {
    let turret = with_turret && views.turret && !views.pick_blocked;
    let back: Option<&'static [u8]> = (views.rear && active == Some(SpaceCameraMode::Rearview))
        .then_some(if views.turret { b"turret" } else { b"player" });
    (
        ClosedViews {
            rear: views.rear,
            turret,
        },
        [back, turret.then_some(b"player")],
    )
}

/// `NnExitPostShipLostMessage`'s text: "You are dead."
const SHIP_LOST_TEXT: u32 = 0x723;
/// Its message type, which opens the forced mission log.
const SHIP_LOST_KIND: u32 = 5;

/// `INVINCIBILITY_REASON_2`, the docking approach's reason.
pub const INVINCIBILITY_REASON_DOCKING: u8 = 2;

/// `DockingCameraAttach` (`space_camera_docking.cpp:61`), part of every
/// install of the docking camera: the player's ship stops steering
/// (`ResetPlayerBehaviorDirection`) and its strafe ends
/// (`SetPlayerStrafeBurst(StrafeNone)`).
pub fn docking_attach(
    app: &mut SpaceApp,
    world: &mut World,
    ship: Option<game_sim::object::ObjHandle>,
) {
    if std::mem::take(&mut app.docking_attached) {
        let mut player = crate::player_behavior::PlayerShip { world, ship };
        player.reset_direction();
        player.strafe_burst(game_sim::ai::world::StrafeDir::None);
    }
}

/// `UpdateSpaceDocking`'s second arm (`space_state.cpp:134-195`): with no
/// docking under way (`bDockingPending`), when the active camera watches
/// the player's ship (`ship`) and its behaviour manager answers a docking
/// port (`get_docking_port`), the docking is under way. The ship asks the
/// server for invincibility with reason 2 (`SPRequestInvincibility`); for
/// a port whose type has 0x20 or 0x100 the docking camera takes its
/// `HPDockCam` hardpoint of the port's letter, when it has one
/// (`GetDockCameraCsys`, `SetDockingCameraTransform`); the rear and turret
/// views close ([`SpaceApp::close_rear_and_turret_views`]), after the
/// camera: with the docking camera's cursor hidden the turret view stays
/// up; the bars come in and the cursor goes, unless the bars show already
/// ([`ScriptEffect::DockingBars`]); and the ship is held under control
/// exclusion 4.
pub fn update_space_docking_approach<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    ship: Option<game_sim::object::ObjHandle>,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    if app.docking_pending {
        return;
    }
    let Some(ship) = ship.filter(|h| world.get(*h).and_then(|o| o.as_equipped()).is_some()) else {
        return;
    };
    let watched = app.cameras.active_camera().and_then(|c| c.watched);
    if watched != Some(ship) {
        return;
    }
    let Some((port, index)) = world.behavior_manager(ship).and_then(|m| m.docking_port()) else {
        return;
    };
    app.docking_pending = true;
    if let Some(ship_id) = world.get(ship).map(|o| o.simple.id) {
        link.send(ToServer::Client(
            game_sim::protocol::ClientMessage::ReqInvincibility(
                game_sim::protocol::to_server::ReqInvincibility {
                    ship_id,
                    reason: INVINCIBILITY_REASON_DOCKING,
                    invincible: 1,
                },
            ),
        ));
    }
    let port = port.and_then(|id| world.find(id));
    let port_type = port
        .and_then(|h| world.inspect(h))
        .map_or(0, |i| i.type_bits);
    if port_type & 0x120 != 0
        && let Some(h) = port
    {
        // "HPDockCam" and the letter 'A' + index (`sprintf "%s%c"`).
        let letter = (0x41_i32.wrapping_add(index) & 0xff) as u8;
        let mut name = b"HPDockCam".to_vec();
        name.push(letter);
        if let Some(frame) = world.hardpoint_world(h, &name) {
            app.set_docking_camera_transform(world, Some(ship), frame, true);
        }
    }
    app.close_rear_and_turret_views(world, Some(ship));
    app.script_effects
        .push(crate::space_camera_script::ScriptEffect::DockingBars);
    world.set_control_exclusion(ship, 4);
}

/// The base `FSpaceAppEventFace`'s `USER_CANCEL` docks at
/// (`space_state.cpp:519-547`), read where the face would read it: with
/// the docking under way (`bDockingPending`), the player's docking port
/// (`get_docking_port` with a null port and index -1) and its dock target
/// (`IObjInspect::get_dock_target`: a solar's `DockingPointBaseId`), when
/// it names one. `None` otherwise; single player is the caller's test.
#[must_use]
pub fn docking_dock_target(
    app: &SpaceApp,
    world: &World,
    ship: Option<game_sim::object::ObjHandle>,
) -> Option<u32> {
    if !app.docking_pending {
        return None;
    }
    let (port, _) = world.behavior_manager(ship?)?.docking_port()?;
    let port = world.get(world.find(port?)?)?;
    if port.kind != game_sim::object::ObjectKind::Solar {
        return None;
    }
    let base = port.as_equipped()?.docking_point_base;
    (base != 0).then_some(base)
}

/// `UpdateSpaceDocking`'s tail (`space_state.cpp:200-218`): while docking
/// with the player's ship, its game object's jump state (+0x158, the
/// receiver's jumps) raises `bDockingActive` once it leaves 0, and back at
/// 0 with it raised both flags drop.
pub fn track_docking_jump(
    app: &mut SpaceApp,
    receiver: &crate::receiver::ClientReceiver,
    ship: Option<game_sim::object::ObjHandle>,
) {
    if !app.docking_pending || ship.is_none() {
        return;
    }
    let state = receiver
        .jumps
        .ships
        .get(&receiver.player.character_id)
        .map_or(0, |j| j.state);
    if app.docking_active {
        if state == 0 {
            app.docking_active = false;
            app.docking_pending = false;
        }
    } else if state != 0 {
        app.docking_active = true;
    }
}

/// The space camera's requests the receiver queued, in order: a script
/// camera set up (`SetupSpaceScriptCamera`), or a mode switched to
/// (`RequestSpaceCameraMode`: `SwitchSpaceCameraMode(name, null)`), with
/// the installs each made applied: any of them attaches the camera to the
/// player's ship.
pub fn take_script_requests<T>(app: &mut SpaceApp, link: &mut ClientLink<T>, world: &mut World) {
    use crate::space_camera_script::SpaceCameraRequest;
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    for request in std::mem::take(&mut link.receiver.player.space_scripts) {
        match request {
            SpaceCameraRequest::Script(request) => app.setup_script_camera(world, ship, &request),
            SpaceCameraRequest::Mode(name) => {
                app.switch_applied(world, name, ship);
            }
            SpaceCameraRequest::Docking(position, orientation) => {
                app.close_rear_and_turret_views(world, ship);
                app.set_docking_camera_transform(world, ship, (position, orientation), true);
            }
            SpaceCameraRequest::Static(position, orientation) => {
                app.set_static_camera_transform(world, ship, (position, orientation));
            }
        }
    }
}

/// `NotifyCinematicView(active)` for each the script camera queued:
/// without the player's ship nothing; otherwise the ship's invincibility
/// request with reason 5 (`SPRequestInvincibility`). The letterbox effects
/// stay queued for the client.
fn send_cinematic_view<T>(app: &mut SpaceApp, link: &mut ClientLink<T>, ship: Option<u32>)
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    use crate::space_camera_script::ScriptEffect;
    let mut kept = Vec::new();
    for effect in std::mem::take(&mut app.script_effects) {
        match effect {
            ScriptEffect::Cinematic(on) => {
                if let Some(ship_id) = ship {
                    link.send(ToServer::Client(
                        game_sim::protocol::ClientMessage::ReqInvincibility(
                            game_sim::protocol::to_server::ReqInvincibility {
                                ship_id,
                                reason: INVINCIBILITY_REASON_CINEMATIC,
                                invincible: u8::from(on),
                            },
                        ),
                    ));
                }
            }
            kept_effect @ (ScriptEffect::Letterbox { .. }
            | ScriptEffect::FadeOut
            | ScriptEffect::DockingBars) => {
                kept.push(kept_effect);
            }
        }
    }
    app.script_effects = kept;
}

/// `INVINCIBILITY_REASON_5`, the cinematic cameras' reason.
pub const INVINCIBILITY_REASON_CINEMATIC: u8 = 5;

/// The client's weapons in the space frame (P5.6): the effects' options
/// and the engine's particle system.
pub struct WeaponsFrame<'a> {
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: crate::effect_spawn::SpawnOptions,
    /// The engine's particle system.
    pub fx: &'a mut dyn crate::fx_host::FxHost,
}

/// The oracle's `rock` command (PT94, `DoRock`), before its `fire`: the
/// first active drifting asteroid, in the order of the fields, their
/// managers and the managers' slots, put at rest `distance` ahead of the
/// player's ship; the `effects.jsonl` line, its slot -1 without such a
/// rock. Nothing without the player's ship.
pub fn oracle_rock<T, S>(
    link: &ClientLink<T>,
    session: &mut S,
    fields: &crate::environment::entry::EntryFields,
    distance: u32,
    frame: u32,
) -> Option<String>
where
    S: Session + ?Sized,
{
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle)?;
    let world = session.world();
    let pose = &world.get(ship)?.engine;
    let (p, m) = (pose.position, pose.orientation.m);
    let ahead = |at: f32, back: f32| (f64::from(at) - f64::from(back) * f64::from(distance)) as f32;
    let at = neuron_core::math::Vector::new(
        ahead(p.x, m[0][2]),
        ahead(p.y, m[1][2]),
        ahead(p.z, m[2][2]),
    );
    let found = fields.fields.iter().find_map(|field| {
        field.dynamic.iter().find_map(|manager| {
            let slots = manager.slots.as_ref()?;
            let slot = slots.iter().position(|r| r.is_some_and(|r| r.active))?;
            Some((field.zone, slot, slots[slot]?.handle))
        })
    });
    if let Some((_, _, rock)) = found {
        world.beam_object(rock, at, neuron_core::math::Matrix::IDENTITY);
    }
    let (zone, slot) = found.map_or((0, -1), |(zone, slot, _)| {
        (zone, i32::try_from(slot).unwrap_or(-1))
    });
    Some(crate::oracle::effects::rock_line(frame, zone, slot, at))
}

/// The oracle's `fire` command after the interface update, before the
/// local server's tick (the space state's `after_interface`): the player's ship fires (`DoFire`) and the
/// requests go to the server; the `effects.jsonl` lines. Nothing without
/// the player's ship.
pub fn oracle_fire<T, S>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    session: &mut S,
    weapons: WeaponsFrame<'_>,
    aim: crate::weapons_fx::FireAim,
    frame: u32,
) -> Vec<String>
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    let single_player = session.single_player();
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    let Some(ship) = ship else {
        return Vec::new();
    };
    let data = app.weapon_data.clone();
    let mut cx = crate::weapons_fx::FireCx {
        world: session.world(),
        objects: &mut link.receiver.objects,
        effects: &mut app.effects,
        db: &data.effects,
        cli: &data.cli,
        fx: weapons.fx,
        options: weapons.options,
        player: Some(ship),
        player_id: link.receiver.login.connection_id,
        first_person: app.cameras.active()
            == Some(crate::space_camera::SpaceCameraMode::FirstPerson),
        single_player,
        player_state: Some(&mut link.receiver.player),
    };
    let (lines, messages) =
        crate::weapons_fx::oracle_fire(&mut app.weapons, &mut cx, ship, aim, frame);
    for m in messages {
        link.send(ToServer::Common(
            game_sim::protocol::CommonMessage::FireWeapon(m),
        ));
    }
    lines
}

/// The client effects of the local server's delivery, made inside it
/// (rpclocal's `IServerImpl::Update`, whose `HandlePacket` runs the
/// client's handlers before the server's pump and its `ElapseTime`): the
/// jumps', the destruction ([`delivered_destruction`]), the shots it queued
/// ([`remote_fire`], `IClientImpl::SendCommonFireWeapon`'s `slot_34`), the
/// munitions it made ([`munitions_created`]), the jettisons' cargo sounds
/// ([`cargo_jettisons`]) and the fuses it lit or put out
/// ([`delivered_fuses`]), each kind in the order its messages came. Nothing
/// without an active camera, which [`update`] needs to run at all; they
/// then wait for it, as before.
pub fn delivered<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    mut weapons: WeaponsFrame<'_>,
    single_player: bool,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    if app.cameras.active().is_none() {
        return;
    }
    reference_effects(app, link, world, &mut *weapons.fx);
    delivered_jumps(app, link, world, &mut weapons);
    delivered_destruction(app, link, world, &mut weapons);
    remote_fire(app, link, world, &mut weapons, single_player);
    munitions_created(app, link, world, &mut weapons, single_player);
    cargo_jettisons(app, link, world, &mut weapons);
    delivered_fuses(app, link, world, &mut weapons);
    hear_doors(app, link, world, weapons);
}

/// The fuses a delivery lit or put out (`SendServerObjectFuse`'s `Slot1c0`
/// and `Slot1c4`), and the target the player's ship lets go of when a fuse
/// kills it (`SendCommonSetTarget`, which the server's pump of the same
/// tick takes).
fn delivered_fuses<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    let messages = std::mem::take(&mut link.receiver.fuse_messages);
    if messages.is_empty() {
        return;
    }
    let fuses = app.weapon_data.fuses.clone();
    run_fuses(app, link, world, weapons, |f, cx| {
        for m in &messages {
            f.receive(&fuses, m, cx);
        }
    });
    let dying = std::mem::take(&mut app.fuses.dying);
    let player = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    if let Some(player) = player
        && let Some(packet) = crate::client_fuse::let_go_of_the_dying(world, player, &dying)
    {
        link.send(ToServer::Common(
            game_sim::protocol::CommonMessage::SetTarget(packet),
        ));
    }
}

/// The objects made since the last call reference their effects, whose files
/// load then (PT286): where a delivery made them, before anything it asked
/// for starts an effect.
pub fn reference_effects<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &World,
    fx: &mut dyn crate::fx_host::FxHost,
) {
    let cx = crate::effect_refs::RefsCx {
        world,
        data: &app.weapon_data,
    };
    app.effect_refs.follow(&mut link.receiver.objects, &cx, fx);
}

/// A system's entry (`StarSysEnter`): the material files of the archetypes
/// `solars` load, the companions of those `preloads` names, its asteroid
/// fields', then its solars' and the ship's
/// ([`crate::effect_refs::EffectRefs::enter_system`]).
pub fn load_system_files<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &World,
    fx: &mut dyn crate::fx_host::FxHost,
    solars: &[u32],
    preloads: &[crate::star_system::Preload],
    fields: &[crate::environment::billboards::ClientAsteroidField],
) {
    let cx = crate::effect_refs::RefsCx {
        world,
        data: &app.weapon_data,
    };
    let objects = &mut link.receiver.objects;
    app.effect_refs
        .enter_system(solars, preloads, fields, objects, &cx, fx);
}

/// The doors that moved since the last call, heard by the client's ships
/// and solars ([`crate::doors::hear`], PT108): after the delivery, after the
/// local server's pump and its frame, and after the client's own updates.
/// Nothing without an active camera, as [`delivered`].
pub fn hear_doors<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: WeaponsFrame<'_>,
) {
    let notices = world.take_door_notices();
    if notices.is_empty() || app.cameras.active().is_none() {
        return;
    }
    let data = app.weapon_data.clone();
    let mut cx = crate::equip_fx::EquipFxCx {
        world,
        objects: &link.receiver.objects,
        effects: &mut app.effects,
        db: &data.effects,
        cli: &data.cli,
        options: weapons.options,
        fx: weapons.fx,
        dt: 0.0,
        player_id: link.receiver.player.character_id,
        voices: &mut link.receiver.player.nn_voice_requests,
        audio: app.audio_option,
    };
    crate::doors::hear(
        &notices,
        &mut app.gate_rings,
        &link.receiver.jumps.descs,
        &mut cx,
    );
}

/// What the local server's pump did to the objects the client shares with
/// it, heard before the server's frame: a shield the pump's damage took
/// down plays its collapse sound, whose random pitch the reference draws
/// inside the pump (`CEShield::SetHitPoints` tells `FCliShieldEquipFx`), so
/// ahead of the server's shots (dr1 f307). Nothing without an active
/// camera, as [`delivered`].
pub fn server_pumped<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: WeaponsFrame<'_>,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    if app.cameras.active().is_none() {
        return;
    }
    let data = app.weapon_data.clone();
    let mut cx = crate::equip_fx::EquipFxCx {
        world: &*world,
        objects: &link.receiver.objects,
        effects: &mut app.effects,
        db: &data.effects,
        cli: &data.cli,
        options: weapons.options,
        fx: &mut *weapons.fx,
        dt: 0.0,
        player_id: link.receiver.player.character_id,
        voices: &mut link.receiver.player.nn_voice_requests,
        audio: app.audio_option,
    };
    app.equip_fx.hear_damage(None, &mut cx);
    hear_doors(app, link, world, weapons);
}

/// The objects the server's reap handed over (O64) since the last frame:
/// what the client keeps of each follows the handle the world now holds it
/// under, as the reference's client points at the object itself: the client
/// records, the deaths begun on the server's handle (their destroy reached
/// the client's pump before the reap, D2040), the cameras that watch it
/// (PT304), its launchers' state, its hits and what it uses.
pub fn follow_hand_overs<T>(app: &mut SpaceApp, link: &mut ClientLink<T>, world: &mut World) {
    for (old, new) in world.take_handed_over() {
        let keys: Vec<_> = link
            .receiver
            .objects
            .iter()
            .filter(|(_, o)| o.handle == Some(old))
            .map(|(k, _)| k)
            .collect();
        for key in keys {
            if let Some(o) = link.receiver.objects.get_mut(key) {
                o.handle = Some(new);
            }
        }
        for death in &mut link.receiver.deaths {
            if death.handle == old {
                death.handle = new;
            }
        }
        app.destruction.follow_hand_over(old, new);
        app.cameras.follow_hand_over(old, new);
        if app.script.watched == Some(old) {
            app.script.watched = Some(new);
        }
        app.weapons.follow_hand_over(old, new);
        app.hit_effects.follow_hand_over(old, new);
        app.effect_refs.follow_hand_over(old, new);
        let warned = &mut link.receiver.player.hull_warned;
        if *warned == Some(old) {
            *warned = Some(new);
        }
    }
}

/// The destruction a delivery queued, run where the reference's RPC pump
/// runs its handlers, before the server's frame (o1d f3102: the deaths'
/// explosions are made before the AI and the server's fuses, so their
/// first update is that frame's):
/// - the damage lists (`Slot198`'s `destroy_sub_objs`): the groups they
///   destroy, and the debris of those that separate;
/// - the fields' mines that went off (`SendServerExplodeAsteroidMine`),
///   before the deaths their blasts cause;
/// - the objects the server kept that the delivery took away
///   (`Slot15c(true)`);
/// - the deaths of objects the server's last reap handed over (O64), then
///   the deaths it queued (`Slot19c`).
fn delivered_destruction<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    let damages = std::mem::take(&mut link.receiver.damage_messages);
    if !damages.is_empty() {
        let data = app.weapon_data.clone();
        let mut equip_fx = std::mem::take(&mut app.equip_fx);
        let audio = app.audio_option;
        let player_id = link.receiver.player.character_id;
        let mut voices = std::mem::take(&mut link.receiver.player.nn_voice_requests);
        run_destruction(app, link, world, weapons, |d, cx| {
            for (key, list) in &damages {
                d.receive_damage(*key, list, cx, &mut |h, cx| {
                    equip_fx.hear_damage(
                        Some(h),
                        &mut crate::equip_fx::EquipFxCx {
                            world: &*cx.world,
                            objects: &*cx.objects,
                            effects: &mut *cx.effects,
                            db: cx.db,
                            cli: &data.cli,
                            options: cx.options,
                            fx: &mut *cx.fx,
                            dt: 0.0,
                            player_id,
                            voices: &mut voices,
                            audio,
                        },
                    );
                });
            }
        });
        app.equip_fx = equip_fx;
        link.receiver.player.nn_voice_requests = voices;
    }
    let vanished = std::mem::take(&mut link.receiver.vanished);
    link.receiver.release_declined(world);
    link.receiver.resolve_pending_deaths(world);
    let deaths = std::mem::take(&mut link.receiver.deaths);
    if let Some(kind) = link.receiver.player_death.take() {
        if kind == 1 {
            // `ReqPlayerHullStatus(0)`.
            link.send(ToServer::Client(
                game_sim::protocol::ClientMessage::ReqHullStatus(
                    game_sim::protocol::to_server::ReqHullStatus { value: 0.0 },
                ),
            ));
        }
        let ship = link
            .receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle);
        app.arm_death_camera(world, &link.receiver.objects, ship);
    }
    let bursts = std::mem::take(&mut link.receiver.mine_bursts);
    if vanished.is_empty() && deaths.is_empty() && bursts.is_empty() {
        return;
    }
    run_destruction(app, link, world, weapons, |d, cx| {
        for (key, offset) in bursts {
            d.explode_mine(key, offset, cx);
        }
        for key in vanished {
            d.vanish(key, cx.objects);
        }
        for death in deaths {
            d.die(death, cx);
        }
    });
}

/// `ClientObjDb_Reap` at the end of `UpdateSpaceState`, after
/// `DrawScene`: the objects the frame marked done go
/// ([`crate::destruction::Destruction::reap`]). The client runs it once
/// the engine has drawn the frame.
pub fn reap<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    mut weapons: WeaponsFrame<'_>,
) {
    if app.destruction.reap_pending() {
        run_destruction(app, link, world, &mut weapons, |d, cx| d.reap(cx));
    }
    // A remote client's world has no server to step it: what the frame ended
    // goes here.
    if !world.config().single_player {
        world.reap();
        let _ = world.take_events();
    }
}

/// `ProcessPendingSystemSwitch`'s system switch at the end of
/// `UpdateSpaceState`, after `ClientObjDb_Reap`: the frame a jump or the
/// server asks for the switch in is updated and drawn in the old system.
/// The old system's small rocks go (`CliAsteroidDestroyAll`, their effects
/// left where they were), then the ship, the client's records and the
/// fields change over ([`process_pending_system_switch`]), and the old
/// system's environment goes with the effects of the objects that went
/// ([`sweep_weapons`]). Whether there was a switch.
pub fn switch_system<T, S>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    session: &mut S,
    mut weapons: WeaponsFrame<'_>,
    fields: &mut crate::environment::entry::EntryFields,
) -> bool
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    if link.receiver.player.pending_jump_system == 0 {
        return false;
    }
    let world = session.world();
    fields.release_rocks(world);
    rock_effects(app, link, world, fields, &mut weapons);
    let Some(system) = process_pending_system_switch(link, world, fields) else {
        return false;
    };
    star_sys_leave(app, &mut weapons);
    app.system = system;
    app.entry_exteriors = entry_exteriors(fields);
    load_system_files(
        app,
        link,
        session.world(),
        &mut *weapons.fx,
        &fields.solars,
        &fields.preloads,
        &fields.fields,
    );
    sweep_weapons(app, link, session, weapons, 0.0);
    true
}

/// The finished camera's test at the end of `UpdateSpaceState`
/// (`space_state.cpp:1168-1191`), after `DrawScene` and
/// `ProcessPendingSystemSwitch`: without a player ship the ship-lost message
/// once (`NnExitPostShipLostMessage`, which opens the forced mission log);
/// otherwise back to `player`, attached to the ship. The frame a camera
/// finishes in is still drawn with it, and the `cut` of the camera that
/// follows it lasts until the end of the next frame's draw
/// ([`end_draw_pass`]), so the next frame's `StarSysUpdate` sees it (PT234).
/// Whether a camera had finished.
pub fn finish_camera<T>(app: &mut SpaceApp, link: &mut ClientLink<T>, world: &mut World) -> bool
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    if !app.camera_finished() {
        return false;
    }
    let player = &mut link.receiver.player;
    let ship = link
        .receiver
        .objects
        .find(player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    let Some(h) = ship else {
        if !app.player_lost_handled {
            player
                .story_events
                .push(crate::receiver::StoryEvent::Message(
                    game_sim::protocol::fmtstr::FmtStr::new(SHIP_LOST_TEXT),
                    SHIP_LOST_KIND,
                ));
            app.player_lost_handled = true;
        }
        return true;
    };
    app.switch_attached(world, b"player", Some(h));
    app.script_latch = false;
    let id = world.get(h).map(|o| o.simple.id);
    send_cinematic_view(app, link, id);
    app.refresh_effect_camera();
    true
}

/// The shots of other sources the delivery queued
/// (`IClientImpl::SendCommonFireWeapon`, [`ClientReceiver::remote_fires`]):
/// each object's `slot_34` (`CliShipFireWeapons` with source 0, not the
/// player's connection) with its hardpoints and its target, the launchers
/// firing directly with their effects and fire sounds; a shot of an
/// object the client no longer has is dropped. Nothing goes to the server.
///
/// [`ClientReceiver::remote_fires`]: crate::receiver::ClientReceiver::remote_fires
pub fn remote_fire<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    single_player: bool,
) {
    let fires = std::mem::take(&mut link.receiver.remote_fires);
    if fires.is_empty() {
        return;
    }
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    let data = app.weapon_data.clone();
    let player_id = link.receiver.login.connection_id;
    for fire in fires {
        let Some(h) = link
            .receiver
            .objects
            .find(fire.object_id, 0)
            .and_then(|(_, o)| o.handle)
        else {
            continue;
        };
        let target = neuron_core::math::Vector::new(
            fire.target[0].value(),
            fire.target[1].value(),
            fire.target[2].value(),
        );
        if !single_player {
            for &gun in &fire.hardpoints {
                link.receiver.apply_sub_target(world, fire.object_id, gun);
            }
        }
        let mut cx = crate::weapons_fx::FireCx {
            world: &mut *world,
            objects: &mut link.receiver.objects,
            effects: &mut app.effects,
            db: &data.effects,
            cli: &data.cli,
            fx: &mut *weapons.fx,
            options: weapons.options,
            player: ship,
            player_id,
            first_person: app.cameras.active()
                == Some(crate::space_camera::SpaceCameraMode::FirstPerson),
            single_player,
            player_state: Some(&mut link.receiver.player),
        };
        let _ = app
            .weapons
            .fire_weapons(&mut cx, h, &fire.hardpoints, Some(target), 0);
    }
}

/// `FClientShipGameobj::PlayCargoJettisonSound` for each owner whose
/// jettison `SendServerCreateLoot` queued
/// ([`ClientReceiver::cargo_jettisons`]): nothing for an empty
/// `SND_CARGO_JETTISONED`, an owner the client does not have or one that
/// is not a ship (the reference narrows it with no null test). Otherwise an
/// effect that carries only that sound (`LookupClientSoundArch`, none for a
/// sound the client does not know) starts on the ship at its archetype's
/// `HP_bay_surface` (`FindHardpoint_PS` in its own frame; an empty name or
/// a miss is the ship's origin), into its effect list.
///
/// [`ClientReceiver::cargo_jettisons`]: crate::receiver::ClientReceiver::cargo_jettisons
pub fn cargo_jettisons<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &World,
    weapons: &mut WeaponsFrame<'_>,
) {
    let owners = std::mem::take(&mut link.receiver.cargo_jettisons);
    let data = app.weapon_data.clone();
    for owner in owners {
        cargo_jettison_sound(
            world,
            &link.receiver.objects,
            &mut app.effects,
            &data.effects,
            &mut *weapons.fx,
            weapons.options,
            owner,
        );
    }
}

/// A munition's frame for its `const_effect` (`Slot1c0`), in its own
/// space. `FClientProjectileGameobj`'s is the identity; a guided one's
/// (`FClientGuidedGameobj`) is its companion's `HP_trail_parent` hardpoint
/// (`FindHardpoint_PS`). Without that hardpoint the C++ asks the renderer
/// for the mesh's centroid and bounds, which is not ported (D1424): the
/// identity then. Every guided munition of the data names `HPExhaust`,
/// which its mesh has.
#[must_use]
pub fn const_effect_frame(
    world: &World,
    munition: game_sim::object::ObjHandle,
    trail_parent: &[u8],
) -> neuron_core::math::Transform {
    let identity = neuron_core::math::Transform::IDENTITY;
    let Some(o) = world.get(munition) else {
        return identity;
    };
    if o.kind != game_sim::object::ObjectKind::Guided || trail_parent.is_empty() {
        return identity;
    }
    world
        .find_hardpoint_ps(o.engine.instance, trail_parent)
        .map_or(identity, |(_, frame)| frame)
}

/// The munitions a delivery made in single player
/// ([`ClientReceiver::munitions_created`]), each as its message's handler
/// makes it (`SendServerCreateGuided` and the other munitions' slots):
///
/// - `FClientProjectileGameobj::Slot170`: the companion's `const_effect`
///   (`CliProjConstEffect`), at once when `const_effect_delay` is 0, else
///   armed for [`munition_trails`]; started as a one-shot on the munition
///   at its `Slot1c0` frame ([`const_effect_frame`]) into its effect list;
/// - the launcher that let it go (`FindRemoteLauncher`: an owner that is
///   set and not the player's ship, with that launcher) fires at the
///   message's point (`FireDirect`: its muzzle flash and sound).
///
/// [`ClientReceiver::munitions_created`]: crate::receiver::ClientReceiver::munitions_created
pub fn munitions_created<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    single_player: bool,
) {
    let created = std::mem::take(&mut link.receiver.munitions_created);
    if created.is_empty() {
        return;
    }
    let data = app.weapon_data.clone();
    let player_ship = link.receiver.player.character_id;
    let ship = link
        .receiver
        .objects
        .find(player_ship, 1)
        .and_then(|(_, o)| o.handle);
    let player_id = link.receiver.login.connection_id;
    for m in created {
        // `Slot170`.
        let munition = m.object.and_then(|id| link.receiver.objects.find(id, 0));
        if let Some((key, _)) = munition
            && let Some(companion) = data.cli.projectile(m.archetype)
            && companion.const_effect != 0
        {
            if companion.const_effect_delay == 0.0 {
                start_const_effect(app, link, world, weapons, key, companion.const_effect);
            } else {
                app.munition_effect_delays.push((
                    key,
                    companion.const_effect_delay,
                    companion.const_effect,
                ));
            }
        }
        // The launcher that let it go (`FindRemoteLauncher`, `FireDirect`).
        if m.owner == 0 || m.owner == player_ship {
            continue;
        }
        let Some(owner) = link
            .receiver
            .objects
            .find(m.owner, 0)
            .and_then(|(_, o)| o.handle)
        else {
            continue;
        };
        let mut cx = crate::weapons_fx::FireCx {
            world: &mut *world,
            objects: &mut link.receiver.objects,
            effects: &mut app.effects,
            db: &data.effects,
            cli: &data.cli,
            fx: &mut *weapons.fx,
            options: weapons.options,
            player: ship,
            player_id,
            first_person: app.cameras.active()
                == Some(crate::space_camera::SpaceCameraMode::FirstPerson),
            single_player,
            player_state: Some(&mut link.receiver.player),
        };
        app.weapons.fire_direct(
            &mut cx,
            owner,
            game_sim::equip::SubObjId::from(m.launcher),
            m.target,
        );
    }
}

/// `FClientProjectileGameobj::update`: a munition's armed `const_effect`
/// delay counts down and the effect starts at or below 0; a munition the
/// client no longer has drops its delay.
pub fn munition_trails<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &World,
    weapons: &mut WeaponsFrame<'_>,
    dt: f32,
) {
    let mut start: Vec<(crate::objects::GameobjKey, u32)> = Vec::new();
    let mut armed = std::mem::take(&mut app.munition_effect_delays);
    armed.retain_mut(|(key, left, effect)| {
        if link.receiver.objects.get(*key).is_none() {
            return false;
        }
        // Below 0 or NaN: not armed.
        if matches!(
            (*left).partial_cmp(&0.0),
            None | Some(std::cmp::Ordering::Less)
        ) {
            return false;
        }
        *left = (f64::from(*left) - f64::from(dt)) as f32;
        // Above 0 or NaN: still waiting.
        if matches!(
            (*left).partial_cmp(&0.0),
            None | Some(std::cmp::Ordering::Greater)
        ) {
            return true;
        }
        start.push((*key, *effect));
        false
    });
    app.munition_effect_delays.extend(armed);
    for (key, effect) in start {
        start_const_effect(app, link, world, weapons, key, effect);
    }
}

/// A munition's `const_effect` started as a one-shot on it, at its
/// `Slot1c0` frame ([`const_effect_frame`]), into its effect list. Nothing
/// for an effect the archetypes do not know or a munition without a world
/// object.
fn start_const_effect<T>(
    app: &mut SpaceApp,
    link: &ClientLink<T>,
    world: &World,
    weapons: &mut WeaponsFrame<'_>,
    key: crate::objects::GameobjKey,
    effect: u32,
) {
    let data = app.weapon_data.clone();
    let Some(arch) = data.effects.find(effect) else {
        return;
    };
    let Some(h) = link.receiver.objects.get(key).and_then(|o| o.handle) else {
        return;
    };
    let engine_index = world
        .get(h)
        .and_then(|o| o.engine.instance)
        .map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
    let trail_parent = world
        .get(h)
        .and_then(|o| data.cli.projectile(o.archetype))
        .map_or(&[][..], |p| &p.trail_parent);
    let local = const_effect_frame(world, h, trail_parent);
    let host = crate::space_effects::ObjectEffects {
        objects: &link.receiver.objects,
        view: world,
        lod: None,
        fields: None,
    };
    let fx = &mut *weapons.fx;
    let options = weapons.options;
    app.effects.with_object_list(key.watch(), |effects, list| {
        crate::effect_spawn::create_one_shot(
            effects,
            &data.effects,
            arch,
            crate::effect_spawn::Placement::Attached {
                owner: Some(key.watch()),
                engine_index,
                local,
            },
            Some(list),
            options,
            false,
            &host,
            fx,
        )
    });
}

/// The player ship's own lane slots the world kept for the client
/// ([`World::take_client_lane_slots`]), in order: the tail of
/// `FClientShipGameobj::go_tradelane`, `TradeLaneShipGoHandler` with both
/// rings found through the client's objects (`ClientObjDb_FindObject(id,
/// 2)`; the handler is skipped when one is missing, where the reference
/// passes it null), and of `stop_tradelane`, `TradeLaneShipStop`. A slot
/// of a ship the client has no record of as its player's is skipped.
pub fn client_lane_slots(
    lanes: &mut crate::tradelane::TradeLanes,
    view: &crate::tradelane::LaneView<'_>,
    slots: &[game_sim::object::world::ClientLaneSlot],
) {
    use game_sim::object::world::ClientLaneSlot;
    let Some(player) = view.player else {
        return;
    };
    let is_player = |h| view.objects.get(player).and_then(|o| o.handle) == Some(h);
    let ring = |h: Option<game_sim::object::ObjHandle>| {
        let id = view.world.get(h?)?.simple.id;
        view.objects.find(id, 2).map(|(k, _)| k)
    };
    for slot in slots {
        match *slot {
            ClientLaneSlot::Go {
                ship,
                entrance,
                exit,
            } if is_player(ship) => {
                if let (Some(entrance), Some(exit)) = (ring(entrance), ring(exit)) {
                    let _ = lanes.ship_go(view, player, entrance, exit);
                }
            }
            ClientLaneSlot::Stop { ship } if is_player(ship) => lanes.ship_stop(view, player),
            _ => {}
        }
    }
}

/// [`cargo_jettisons`]' work for one owner.
pub fn cargo_jettison_sound(
    world: &World,
    objects: &crate::objects::ClientObjects,
    effects: &mut crate::space_effects::SpaceEffects,
    db: &crate::effect_arch::EffectArchDb,
    fx: &mut dyn crate::fx_host::FxHost,
    options: crate::effect_spawn::SpawnOptions,
    owner: u32,
) {
    let sound = world.data().constants.general.snd_cargo_jettisoned;
    if sound.is_empty() {
        return;
    }
    let Some((key, o)) = objects.find(owner, 0) else {
        return;
    };
    if o.kind != ClientObjectKind::Ship {
        return;
    }
    let Some(ship) = o.handle.and_then(|h| world.get(h)) else {
        return;
    };
    let instance = ship.engine.instance;
    let local = world
        .data()
        .archetypes
        .ships
        .get(&ship.archetype)
        .map(|a| a.hp_bay_surface)
        .filter(|hp| !hp.is_empty())
        .and_then(|hp| world.find_hardpoint_ps(instance, world.data().strings.get(hp)))
        .map_or(neuron_core::math::Transform::IDENTITY, |(_, local)| local);
    let engine_index = instance.map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
    let arch = crate::effect_arch::EffectArch {
        snd_effect: fx.is_known(sound.0).then_some(sound.0),
        ..crate::effect_arch::EffectArch::default()
    };
    let host = crate::space_effects::ObjectEffects {
        objects,
        view: world,
        lod: None,
        fields: None,
    };
    effects.with_object_list(key.watch(), |effects, list| {
        crate::effect_spawn::create_one_shot(
            effects,
            db,
            &arch,
            crate::effect_spawn::Placement::Attached {
                owner: Some(key.watch()),
                engine_index,
                local,
            },
            Some(list),
            options,
            false,
            &host,
            fx,
        )
    });
}

/// The player's ship's hits of the collision pass, for the HUD's damage
/// arrows ([`crate::hud::damage_indicator::DamageFlash`]): a collision's
/// contact point (`Slot1a0`), a munition's point and velocity (`Slot1a4`),
/// and the blasts that reached it, in that order.
fn note_damage_flashes<T>(
    app: &mut SpaceApp,
    link: &ClientLink<T>,
    hits: &crate::space_frame::FrameHits,
) {
    use crate::hud::damage_indicator::DamageFlash;
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    let Some(ship) = ship else {
        app.destruction.damage_flashes.clear();
        return;
    };
    for c in &hits.collisions {
        if c.target == ship {
            app.damage_flashes.push(DamageFlash::FromPosition(c.point));
        }
    }
    for hit in &hits.munitions {
        if hit.target == ship {
            app.damage_flashes.push(DamageFlash::AlongRay {
                origin: hit.point,
                direction: hit.velocity,
            });
        }
    }
    let blasts = std::mem::take(&mut app.destruction.damage_flashes);
    app.damage_flashes
        .extend(blasts.into_iter().map(DamageFlash::Towards));
}

/// The effects of the collision pass's munition hits and collisions
/// ([`crate::hit_effects::HitEffects::slot_1a4`] and `slot_1a0`) and the
/// dynamic asteroids shot ([`rock_hit`]), in the pass's order, and the
/// pass's `reports` for the local server: a rock's request goes out after
/// the reports of the hits before it, as each `Slot194` sends its own.
fn frame_hits<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    fields: &mut crate::environment::entry::EntryFields,
    hits: &crate::space_frame::FrameHits,
    reports: Vec<ToServer>,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    app.hit_effects
        .prune(&link.receiver.objects, &mut *weapons.fx);
    if hits.order.is_empty() && reports.is_empty() {
        return;
    }
    let mut reports = reports.into_iter();
    let mut sent = 0;
    let data = app.weapon_data.clone();
    for call in &hits.order {
        if let crate::space_frame::FrameHit::Rock(i) = *call {
            let rock = &hits.rocks[i];
            for m in reports.by_ref().take(rock.reported - sent) {
                link.send(m);
            }
            sent = rock.reported;
            rock_hit(app, link, world, weapons, fields, rock);
            continue;
        }
        let player = link
            .receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle);
        if let crate::space_frame::FrameHit::Munition(i) = *call {
            let hit = &hits.munitions[i];
            let on_player = player == Some(hit.target);
            app.weapons.mark_hit(hit.shot, on_player, &mut app.effects);
        }
        let mut rng = link.receiver.objects.rand.clone();
        let mut cx = crate::hit_effects::HitCx {
            world: &*world,
            objects: &link.receiver.objects,
            effects: &mut app.effects,
            db: &data.effects,
            cli: &data.cli,
            fx: &mut *weapons.fx,
            options: weapons.options,
            rng: &mut rng,
            player,
            surface_hits: app.surface_hits,
            splash_hits: app.splash_hits,
            rock_effects: &mut app.rock_effects,
        };
        match *call {
            crate::space_frame::FrameHit::Munition(i) => {
                app.hit_effects.slot_1a4(&hits.munitions[i], &mut cx);
            }
            crate::space_frame::FrameHit::Collision(i) => {
                app.hit_effects.slot_1a0(&hits.collisions[i], &mut cx);
            }
            crate::space_frame::FrameHit::Rock(_) => {}
        }
        link.receiver.objects.rand = rng;
        // `FCliMedAsteroidGameobj::Slot1a0`'s own `Slot1b0`.
        let bursts = std::mem::take(&mut app.hit_effects.rock_bursts);
        if !bursts.is_empty() {
            run_destruction(app, link, world, weapons, |d, cx| {
                for (key, at) in bursts {
                    d.explode_field_rock(key, at, cx);
                }
            });
        }
    }
    for m in reports {
        link.send(m);
    }
}

/// The end of `FCliDynamicAsteroidGameobj::Slot194` for a rock a projectile
/// hit: an active rock is put out of play (`Slot1b0`: its collisions off,
/// its effect removed, its archetype's explosion at the hit); then, for the
/// player's own shot, the loot of the zone at the manager's camera position
/// is rolled and asked of the local server (`IServer::MineAsteroid`).
fn rock_hit<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    fields: &mut crate::environment::entry::EntryFields,
    hit: &crate::space_frame::RockHit,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    let found = fields.fields.iter_mut().find_map(|field| {
        let zone = field.zone;
        field
            .dynamic
            .iter_mut()
            .find_map(|m| m.deactivate(hit.rock, world).then_some((zone, &*m)))
    });
    let Some((zone, manager)) = found else {
        return;
    };
    if let Some((list, companion)) = app.rock_effects.get_mut(&hit.rock) {
        let host = crate::space_effects::ObjectEffects {
            objects: &link.receiver.objects,
            view: &*world,
            lod: None,
            fields: None,
        };
        list.remove(companion, &mut app.effects, &host, weapons.fx);
    }
    let arch = manager
        .archetype
        .and_then(|a| world.data().archetypes.dynamic_asteroids.get(&a))
        .map_or(0, |a| a.explosion_arch);
    run_destruction(app, link, world, weapons, |d, cx| {
        d.explode_rock(hit.rock, arch, hit.point, cx);
    });
    if hit.shooter != link.receiver.player.character_id {
        return;
    }
    // `get_lootable_zone`: a loot zone at the camera, else the field's own.
    // The loot itself is the world's, which the fields' load set.
    let system = app.system;
    let loot = world
        .asteroid_fields(system)
        .iter()
        .find(|f| f.field.zone == Some(zone))
        .and_then(|f| {
            let universe = &world.data().universe;
            game_sim::data::asteroid_field::lootable_zone(&f.field, universe, manager.camera_pos)
                .map(|z| z.nickname)
                .or(f.field.zone)
        })
        .and_then(|z| world.zone_lootable(z));
    let Some(loot) = loot else {
        return;
    };
    let Some(count) = manager.roll_loot(&loot, &mut link.receiver.objects.rand) else {
        return;
    };
    let at = world
        .get(hit.rock)
        .map_or(neuron_core::math::Vector::ZERO, |o| o.engine.position);
    link.send(ToServer::Client(
        game_sim::protocol::ClientMessage::MineAsteroid(
            game_sim::protocol::to_server::MineAsteroid {
                system_id: system,
                position: at.to_words(),
                loot_id: loot.dynamic_loot_container,
                secondary_loot: loot.dynamic_loot_commodity,
                quantity: count.cast_unsigned(),
            },
        ),
    ));
}

/// The HUD's fire commands after the interface update, before the local
/// server's tick (the space state's `after_interface`, D1287): each request fired by the player's ship
/// (`CliShipFireWeapons` with the player's connection) and the requests
/// sent to the server. Nothing without the player's ship.
pub fn hud_fire<T, S>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    session: &mut S,
    mut weapons: WeaponsFrame<'_>,
    fires: &[crate::hud::fire::FireRequest],
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    let single_player = session.single_player();
    player_fires(
        app,
        link,
        session.world(),
        &mut weapons,
        single_player,
        fires,
    );
}

/// `CliShipFireWeapons` of the player's ship with the player's connection
/// for each request, and what it sends to the server. Nothing without the
/// player's ship.
fn player_fires<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    single_player: bool,
    fires: &[crate::hud::fire::FireRequest],
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    ship_fires(app, link, world, weapons, single_player, None, fires);
}

/// [`player_fires`] for the ship `host` of this connection (`slot_34` on
/// the host's game object), the player's without one.
fn ship_fires<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    weapons: &mut WeaponsFrame<'_>,
    single_player: bool,
    host: Option<game_sim::object::ObjHandle>,
    fires: &[crate::hud::fire::FireRequest],
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    if fires.is_empty() {
        return;
    }
    let player = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    let Some(ship) = host.or(player) else {
        return;
    };
    let data = app.weapon_data.clone();
    let player_id = link.receiver.login.connection_id;
    let mut cx = crate::weapons_fx::FireCx {
        world,
        objects: &mut link.receiver.objects,
        effects: &mut app.effects,
        db: &data.effects,
        cli: &data.cli,
        fx: &mut *weapons.fx,
        options: weapons.options,
        player,
        player_id,
        first_person: app.cameras.active()
            == Some(crate::space_camera::SpaceCameraMode::FirstPerson),
        single_player,
        player_state: Some(&mut link.receiver.player),
    };
    let mut messages = Vec::new();
    for fire in fires {
        #[allow(clippy::cast_possible_wrap)]
        messages.extend(app.weapons.fire_weapons(
            &mut cx,
            ship,
            &fire.ids,
            fire.target,
            player_id as i32,
        ));
    }
    for m in messages {
        link.send(ToServer::Common(
            game_sim::protocol::CommonMessage::FireWeapon(m),
        ));
    }
}

/// After the frame's simulation: the bolts' pending effects and the bolts
/// the world ended ([`crate::weapons_fx::WeaponsFx::sweep`]), then the
/// frames the effects' attached sounds follow ([`follow_sounds`]).
pub fn sweep_weapons<T, S>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    session: &mut S,
    weapons: WeaponsFrame<'_>,
    dt: f32,
) where
    S: Session + ?Sized,
{
    let data = app.weapon_data.clone();
    let spent = app.weapons.sweep(
        session.world_ref(),
        &mut link.receiver.objects,
        &mut app.effects,
        &data.effects,
        &data.cli,
        weapons.options,
        weapons.fx,
        dt,
    );
    // `Slot1b0`'s `Slot15c(true)` on a bullet that hit: its client object is
    // gone, so no update would end it, and the world's next reap takes it
    // (PT104).
    for bullet in spent {
        session.world().retire_client_object(bullet);
    }
    {
        // The other items' equip-FX wrappers follow the equipment and
        // update (`FClientEquippedObj::update`'s list walk).
        let mut cx = crate::equip_fx::EquipFxCx {
            world: session.world_ref(),
            objects: &link.receiver.objects,
            effects: &mut app.effects,
            db: &data.effects,
            cli: &data.cli,
            options: weapons.options,
            fx: &mut *weapons.fx,
            dt,
            player_id: link.receiver.player.character_id,
            voices: &mut link.receiver.player.nn_voice_requests,
            audio: app.audio_option,
        };
        app.equip_fx.sync(&mut cx);
        app.equip_fx.update(&mut cx);
        app.weapons.destroyed_events(&mut cx);
        if !session.world_ref().config().single_player {
            app.weapons.update_sparks(&mut cx);
        }
        // `FClientSolarGameobj::update`: a gate's rings after its items.
        app.gate_rings.update(&mut cx);
    }
    // The doors the client's own update of its objects moved.
    hear_doors(
        app,
        link,
        session.world(),
        WeaponsFrame {
            options: weapons.options,
            fx: &mut *weapons.fx,
        },
    );
    {
        // `~FClientGameobj`: a gone object's effect list is cleared.
        let objects = &link.receiver.objects;
        let world = session.world_ref();
        let host = crate::space_effects::ObjectEffects {
            objects,
            view: world,
            lod: None,
            fields: None,
        };
        app.effects.prune_object_lists(
            &|w| objects.iter().any(|(k, _)| k.watch() == w),
            &host,
            weapons.fx,
        );
        app.hit_effects
            .prune_surface(objects, world, &mut app.effects, weapons.fx);
    }
    follow_sounds(
        &mut app.effects.sound_frames,
        &link.receiver.objects,
        session.world_ref(),
        weapons.fx,
    );
    app.thruster_sounds.follow(session.world_ref(), weapons.fx);
}

/// The space state's end, once `ClientObjDb_ClearExcept` took every client
/// object (`StarSysLeave`): what the objects' destructors and
/// `EffectTypeListKillAll` let go of. The passes that end a gone object's
/// effects run once more, now that every object is gone; then what is left
/// goes with the effects' lists. The engine keeps the sound sources and the
/// particle systems, which nothing else would free (PT316).
pub fn end_effects<T>(
    app: &mut SpaceApp,
    link: &mut ClientLink<T>,
    world: &mut World,
    mut weapons: WeaponsFrame<'_>,
) {
    let data = app.weapon_data.clone();
    let player = link.receiver.login.connection_id;
    let host = |objects| crate::space_effects::ObjectEffects {
        objects,
        view: &*world,
        lod: None,
        fields: None,
    };
    app.effects
        .prune_object_lists(&|_| false, &host(&link.receiver.objects), weapons.fx);
    app.weapons.end(&mut app.effects, weapons.fx);
    run_fuses(app, link, world, &mut weapons, |f, cx| f.clear(cx));
    atmosphere_burns(app, link, world, &mut weapons);
    app.thruster_sounds
        .update(&mut crate::thruster_sound::ThrusterCx {
            world: &*world,
            objects: &link.receiver.objects,
            fx: &mut *weapons.fx,
            player_id: link.receiver.player.character_id,
            connection: player,
            first_person: false,
        });
    app.jump_effects.keep(
        |_| false,
        &mut crate::jump_effects::JumpFxCx {
            world,
            objects: &link.receiver.objects,
            effects: &mut app.effects,
            db: &data.effects,
            fx: &mut *weapons.fx,
            options: weapons.options,
        },
    );
    app.lane_effects.end(&mut crate::lane_effects::LaneFxCx {
        world,
        objects: &link.receiver.objects,
        effects: &mut app.effects,
        db: &data.effects,
        fx: &mut *weapons.fx,
        options: weapons.options,
        flashes: &mut app.flashes,
        camera: None,
    });
    {
        let mut cx = crate::equip_fx::EquipFxCx {
            world,
            objects: &link.receiver.objects,
            effects: &mut app.effects,
            db: &data.effects,
            cli: &data.cli,
            options: weapons.options,
            fx: &mut *weapons.fx,
            dt: 0.0,
            player_id: link.receiver.player.character_id,
            voices: &mut link.receiver.player.nn_voice_requests,
            audio: app.audio_option,
        };
        app.equip_fx.sync(&mut cx);
        app.gate_rings.update(&mut cx);
    }
    let _ = app.weapons.sweep(
        world,
        &mut link.receiver.objects,
        &mut app.effects,
        &data.effects,
        &data.cli,
        weapons.options,
        weapons.fx,
        0.0,
    );
    let objects = &link.receiver.objects;
    app.hit_effects.prune(objects, &mut *weapons.fx);
    app.hit_effects
        .prune_surface(objects, world, &mut app.effects, weapons.fx);
    app.effects.particles.destroy_all(weapons.fx);
    app.effects.beams.destroy_all(weapons.fx);
}

/// The frames of the instances the effects' sounds are attached to, for
/// the client's sounds (`SoundFrames::update`): an instance's world
/// transform and its object's velocity, while its owner is a client object
/// the world still has.
pub fn follow_sounds(
    frames: &mut crate::space_effects::SoundFrames,
    objects: &crate::objects::ClientObjects,
    view: &dyn crate::objects::ObjectView,
    sounds: &mut dyn crate::audio::SoundSources,
) {
    use neuron_core::scene::InstanceId;
    frames.update(sounds, &|instance, owner| {
        if let Some(watch) = owner
            && !crate::space_effects::watch_lives(watch, objects, view)
        {
            return None;
        }
        let id = InstanceId::from_index(instance);
        let transform = view.instance_transform(id)?;
        let velocity = view
            .instance_object_velocity(id)
            .unwrap_or(neuron_core::math::Vector::ZERO);
        Some((transform.to_words(), velocity.to_words()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use game_sim::protocol::to_client::CharacterRecord;
    use neuron_core::net::transport::loopback;

    use crate::receiver::ClientReceiver;

    /// `FClientShipGameobj::slot_6c` speaks of three reports only.
    #[test]
    fn the_ships_reports_have_their_lines() {
        let mut voices = Vec::new();
        ship_report_lines(&[0, 1, 2, 5, -1], &mut voices);
        let lines: [&[u8]; 3] = [
            b"nnv_dock_too_far",
            b"nnvoice_trade_lane_disrupted",
            b"nnv_formation_lost",
        ];
        let expected = lines.map(|l| (neuron_core::id::create_id(l), false));
        assert_eq!(voices, expected);
    }

    /// `CloseRearAndTurretViewsForDocking` (D1290): a landing's docking
    /// camera and a switch to a piloting camera close the rear and turret
    /// views; on a docking approach the camera comes first, and with its
    /// cursor hidden the turret view stays up.
    #[test]
    fn a_docking_camera_and_a_piloting_camera_close_the_rear_and_turret_views() {
        let mut world = World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            game_sim::object::world::WorldConfig::default(),
        );
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        let at = (
            neuron_core::math::Vector::ZERO,
            neuron_core::math::Matrix::IDENTITY,
        );
        let both = ClosedViews {
            rear: true,
            turret: true,
        };
        let in_rear_view = |world: &mut World| {
            let mut app = SpaceApp::new(surface, 7);
            app.switch_mode(world, b"player", None);
            app.switch_mode(world, b"rearview", None);
            app.cameras.installs.clear();
            app.cameras.cursor_changes.clear();
            app.hud_views = HudViews {
                turret: true,
                rear: true,
                pick_blocked: false,
            };
            app
        };
        let mut app = in_rear_view(&mut world);
        app.request_docking_camera(&mut world, None, Some(at), 3.0);
        assert_eq!(app.closed_views, both);
        assert_eq!(app.cameras.active(), Some(SpaceCameraMode::Docking));
        // The same again closes nothing more.
        app.closed_views = ClosedViews::default();
        app.close_rear_and_turret_views(&mut world, None);
        assert_eq!(app.closed_views, ClosedViews::default());

        let mut app = in_rear_view(&mut world);
        app.switch_mode(&mut world, b"first_person", None);
        assert_eq!(app.closed_views, both);
        assert_eq!(app.cameras.active(), Some(SpaceCameraMode::FirstPerson));

        let mut app = in_rear_view(&mut world);
        app.set_docking_camera_transform(&mut world, None, at, true);
        app.close_rear_and_turret_views(&mut world, None);
        assert_eq!(
            app.closed_views,
            ClosedViews {
                rear: true,
                turret: false
            }
        );
        assert_eq!(app.cameras.active(), Some(SpaceCameraMode::Docking));
    }

    /// The jump's request for the player camera (`SwitchSpaceCameraMode`
    /// without a target, PT123): the chase camera is attached when the
    /// switch installs it, from the rear view, whose view closes first
    /// (D1290); already active, it keeps its state.
    #[test]
    fn a_switch_attaches_only_the_camera_it_installs() {
        let mut world = World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            game_sim::object::world::WorldConfig::default(),
        );
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        let mut app = SpaceApp::new(surface, 7);
        app.cameras.switch_mode(b"third_person");
        app.cameras.switch_mode(b"rearview");
        app.apply_camera_installs(&mut world, None);
        app.hud_views.rear = true;
        app.third_person.initialised = false;
        app.switch_applied(&mut world, b"player", None);
        assert_eq!(app.cameras.active(), Some(SpaceCameraMode::ThirdPerson));
        assert!(app.closed_views.rear, "the rear view closed");
        assert!(app.third_person.initialised, "attached");
        app.third_person.initialised = false;
        app.switch_applied(&mut world, b"player", None);
        assert!(!app.third_person.initialised, "not attached again");
    }

    /// The views the player's death closes: the rear view goes back to the
    /// turret view's camera when that view is up, and the turret view
    /// itself closes only with something close and the mouse pick free.
    #[test]
    fn the_death_closes_the_views_as_the_commands_do() {
        let views = |turret, rear, pick_blocked| HudViews {
            turret,
            rear,
            pick_blocked,
        };
        let closed = |rear, turret| ClosedViews { rear, turret };
        let (player, turret): (Option<&[u8]>, Option<&[u8]>) = (Some(b"player"), Some(b"turret"));
        let rear_camera = Some(SpaceCameraMode::Rearview);
        let turret_camera = Some(SpaceCameraMode::Turret);
        for (v, active, crowded, expected) in [
            (
                views(false, false, false),
                None,
                true,
                (closed(false, false), [None, None]),
            ),
            (
                views(false, true, false),
                rear_camera,
                false,
                (closed(true, false), [player, None]),
            ),
            (
                views(true, true, false),
                rear_camera,
                false,
                (closed(true, false), [turret, None]),
            ),
            (
                views(true, true, false),
                rear_camera,
                true,
                (closed(true, true), [turret, player]),
            ),
            (
                views(true, true, true),
                rear_camera,
                true,
                (closed(true, false), [turret, None]),
            ),
            (
                views(true, false, false),
                turret_camera,
                false,
                (closed(false, false), [None, None]),
            ),
            (
                views(true, false, false),
                turret_camera,
                true,
                (closed(false, true), [None, player]),
            ),
            // Another camera (the script's) stays under the rear view's end.
            (
                views(false, true, false),
                Some(SpaceCameraMode::Script),
                false,
                (closed(true, false), [None, None]),
            ),
        ] {
            assert_eq!(
                close_views(v, active, crowded),
                expected,
                "{v:?} {active:?} {crowded}"
            );
        }
    }

    /// The end of `DrawScene`'s clear colour (D2037): the system's
    /// `space_color` outside a nebula's core; inside one (the field
    /// controller's fog amount at 1), its fog colour times 255, byte by
    /// byte; the frame clears with the colour the previous frame left.
    #[test]
    fn the_clear_colour_is_the_space_colour_or_the_nebulas_fog() {
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        assert_eq!(app.clear_color, SPACE_COLOR);
        app.space_color = [10, 40, 80];
        assert_eq!(next_clear_color(&mut app), [10, 40, 80]);

        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.size = neuron_core::math::Vector {
            x: 100.0,
            y: 100.0,
            z: 100.0,
        };
        let mut n = crate::environment::fields::SpaceNebula::new(zone, 100.0, 0.0);
        n.fog_color = [0.5, 0.25, 0.125];
        n.background_lightning.duration = 0.0;
        n.fog_amount = 0.5;
        app.nebulae = Some(vec![n]);
        app.fields.controller = Some(0);
        assert_eq!(next_clear_color(&mut app), [10, 40, 80], "not in the core");
        assert_eq!(
            app.fog_clear_note.map(|n| (n.amount, n.flash, n.clear)),
            Some((0.5, false, [10, 40, 80])),
            "the fogclear note without FillFogRgb"
        );
        app.nebulae.as_mut().unwrap()[0].fog_amount = 1.0;
        assert_eq!(next_clear_color(&mut app), [127, 63, 31]);
        app.effects.field_frame = Some(crate::space_effects::FieldFrame {
            queue: Vec::new(),
            nebulae: Vec::new(),
            fields: app.fields,
            options: app.field_options,
            camera: neuron_core::math::Vector::ZERO,
            overlay: None,
            replaced: crate::environment::replaced::Replaced {
                real_background: true,
                ..Default::default()
            },
        });
        assert_eq!(next_clear_color(&mut app), [10, 40, 80], "a volumetric one");
        app.effects.field_frame = None;
        assert_eq!(next_clear_color(&mut app), [127, 63, 31]);
        assert_eq!(
            app.fog_clear_note.map(|n| (n.amount, n.clear)),
            Some((1.0, [127, 63, 31]))
        );
        let line =
            crate::oracle::environment::fog_clear_line(7, &app.fog_clear_note.take().unwrap());
        assert!(line.starts_with(r#"{"frame":7,"rec":"fogclear""#), "{line}");
        assert!(
            line.ends_with(r#""flash":false,"clear":[127,63,31]}"#),
            "{line}"
        );
    }

    /// PT77: the draw picks the field controller about the active camera
    /// (`SelectFieldControllers`), with or without the frame's update, and
    /// notes the oracle's `spacefields`; the jump arm drops the controller.
    #[test]
    fn the_draw_picks_the_field_controller() {
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        let _ = app.cameras.switch_mode(b"player");
        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.size = neuron_core::math::Vector {
            x: 100.0,
            y: 100.0,
            z: 100.0,
        };
        let n = crate::environment::fields::SpaceNebula::new(zone, 100.0, 0.0);
        app.nebulae = Some(vec![n]);
        select_draw_fields(&mut app, false);
        assert_eq!(
            app.fields.controller,
            Some(0),
            "the camera is inside the zone"
        );
        assert_eq!(app.fields_note, Some([0.0, 0.0, 0.0]));
        assert!(app.effects.field_frame.is_some());
        select_draw_fields(&mut app, true);
        assert_eq!(app.fields.controller, None);
        assert_eq!(
            app.effects
                .field_frame
                .as_ref()
                .map(|f| f.fields.controller),
            Some(None),
            "nor for the effects' walk (PT336)"
        );
    }

    /// The volumetric nebula replaces the plain one's parts, pushes the far
    /// plane out and the asteroid cubes with it only in the frames it draws:
    /// with the option off, in the jump tunnel, far from every nebula or
    /// after the engine refused it, all of it is the reference's again.
    #[cfg(feature = "volumetric-nebula")]
    #[test]
    fn what_a_volume_replaces_comes_back_when_none_draws() {
        use crate::environment::replaced::Replaced;
        use neuron_core::math::Vector;
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        let _ = app.cameras.switch_mode(b"player");
        app.field_options = crate::environment::fields::FieldOptions {
            effects: true,
            nebula: true,
        };
        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = Vector::new(20_000.0, 0.0, 0.0);
        let mut n = crate::environment::fields::SpaceNebula::new(zone, 1000.0, 0.0);
        n.fog_amount = 1.0;
        app.nebulae = Some(vec![n]);
        let frame = |app: &mut SpaceApp, tunnel| {
            select_draw_fields(app, false);
            begin_volumes(app, tunnel, 1.0);
            let replaced = app.effects.field_frame.as_ref().unwrap().replaced.clone();
            draw_volumes(app, None);
            (replaced, app.effects.volumes.scene.len())
        };
        let (replaced, drawn) = frame(&mut app, false);
        assert_eq!(drawn, 1);
        assert!(replaced.of(0).overlay && replaced.real_background);
        assert!(replaced.far_plane.is_some() && !replaced.asteroids.is_empty());

        let plain = (Replaced::default(), 0);
        assert_eq!(frame(&mut app, true), plain, "in the tunnel");
        assert_eq!(frame(&mut app, false).1, 1);
        app.field_options.nebula = false;
        assert_eq!(frame(&mut app, false), plain, "the option off");
        app.field_options.nebula = true;
        let zone = |app: &mut SpaceApp, x, fog| {
            let n = &mut app.nebulae.as_mut().unwrap()[0];
            (n.zone.pos.x, n.fog_amount) = (x, fog);
        };
        zone(&mut app, 1.0e6, 0.0);
        assert_eq!(frame(&mut app, false), plain, "far from it");
        zone(&mut app, 0.0, 1.0);
        assert_eq!(frame(&mut app, false).1, 1);
        app.effects.volumes_refused = true;
        assert_eq!(frame(&mut app, false), plain, "refused");
        assert_eq!(frame(&mut app, false), plain, "and not tried again");
    }

    /// `CliDynamicAsteroidDraw`'s sweep (neb1 fxobj `flags` 1): an active
    /// rock above the visible alpha has its live particles take the head
    /// flag; a faded or inactive rock's, or any with `DYN_ASTEROIDS` off or
    /// no camera, are left alone.
    #[test]
    fn a_drawn_dynamic_rock_sweeps_its_effect_list() {
        use crate::effect_spawn::{Companion, EffectList};
        use crate::environment::dynamic_asteroids::{DynamicAsteroidManager, DynamicRock};
        use game_sim::object::ObjHandle;
        use neuron_client::render::effects::particle::ParticleEffect;
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        let rock = |key: u64, active: bool, alpha: f32| DynamicRock {
            handle: ObjHandle::from_key(key),
            placed: true,
            active,
            alpha,
        };
        let rocks = [
            rock(1, true, 0.5),
            rock(2, true, 0.004),
            rock(3, false, 1.0),
        ];
        let mut particles = Vec::new();
        for r in &rocks {
            let id = app.effects.particles.insert(ParticleEffect::new(23));
            particles.push(id);
            let node = Companion {
                particle: Some(id),
                ..Companion::default()
            };
            app.rock_effects
                .insert(r.handle, (EffectList { nodes: vec![node] }, node));
        }
        let manager = DynamicAsteroidManager {
            params: crate::environment::asteroid_field::DynamicAsteroids::default(),
            archetype: None,
            model: None,
            mesh: None,
            detail_scale: 1.0,
            inv_detail_scale: 1.0,
            camera_pos: neuron_core::math::Vector::ZERO,
            zone: None,
            slots: Some(rocks.iter().copied().map(Some).collect()),
            spawn_allowed: true,
            any_visible: true,
            note: None,
            placed: Vec::new(),
            released: Vec::new(),
        };
        let mut fields = crate::environment::entry::EntryFields {
            fields: vec![crate::environment::billboards::ClientAsteroidField {
                path: Vec::new(),
                zone: 0,
                file: crate::environment::asteroid_field::AsteroidFieldFile::default(),
                billboards: None,
                exclusion: None,
                exclusion_timer: 0.0,
                dynamic: vec![manager],
                band: None,
                exclusion_bands: Vec::new(),
                band_zone: None,
                common: game_sim::object::field::FieldRuntime::new(
                    game_sim::data::asteroid_field::AsteroidField::default(),
                ),
                field_zone: None,
                detail_scale: 1.0,
                cube_rocks: Vec::new(),
                cube_mesh: None,
                nebula: None,
                rocks: Default::default(),
            }],
            ..crate::environment::entry::EntryFields::default()
        };
        let flags = |app: &SpaceApp| -> Vec<u8> {
            particles
                .iter()
                .map(|&id| {
                    app.effects
                        .particles
                        .get(id)
                        .map_or(0, |p| p.base.flags & 1)
                })
                .collect()
        };
        let mut fx = crate::fx_host::no_fx();
        sweep_dynamic_rocks(&mut app, &mut fields, &mut fx);
        assert_eq!(flags(&app), [0, 0, 0], "no camera");
        let _ = app.cameras.switch_mode(b"third_person");
        app.asteroid_options.dynamic = false;
        sweep_dynamic_rocks(&mut app, &mut fields, &mut fx);
        assert_eq!(flags(&app), [0, 0, 0], "DYN_ASTEROIDS off");
        app.asteroid_options.dynamic = true;
        sweep_dynamic_rocks(&mut app, &mut fields, &mut fx);
        assert_eq!(flags(&app), [1, 0, 0]);
    }

    /// `DrawScene` walks the far helpers only outside a field's core
    /// (`G_FieldEnclosure != 2`): a field's band is recorded there and not
    /// inside one (neb1, where the port wrote 12 `band` rows and the C++
    /// none, run 50131435075).
    #[test]
    fn a_band_is_recorded_only_outside_a_fields_core() {
        struct NoModels;
        impl crate::space_scene::SceneModels for NoModels {
            fn create_model(&mut self, _: &[u8]) -> Option<usize> {
                None
            }
            fn model_extent(&mut self, _: usize) -> (f32, neuron_core::math::Vector) {
                (0.0, neuron_core::math::Vector::ZERO)
            }
            fn place_model(&mut self, _: usize, _: &neuron_core::math::Transform) {}
            fn set_model_visible(&mut self, _: usize, _: bool) {}
            fn destroy_model(&mut self, _: usize) {}
            fn set_starspheres(&mut self, _: &[usize]) {}
            fn set_model_lighting(
                &mut self,
                _: usize,
                _: Option<neuron_client::engine::light::ModelLighting>,
            ) {
            }
        }
        let band = crate::environment::asteroid_field::Band {
            render_parts: 2,
            height: 100.0,
            ..crate::environment::asteroid_field::Band::default()
        };
        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Ellipsoid;
        zone.size = neuron_core::math::Vector::new(1000.0, 500.0, 1000.0);
        let mut field = crate::environment::billboards::ClientAsteroidField {
            path: b"f.ini".to_vec(),
            zone: 4,
            file: crate::environment::asteroid_field::AsteroidFieldFile::default(),
            billboards: None,
            exclusion: None,
            exclusion_timer: 0.0,
            dynamic: Vec::new(),
            band: Some(crate::environment::band::BandRing::build(
                &band, [1.0; 3], [1.0; 3], [0; 3], &zone,
            )),
            exclusion_bands: Vec::new(),
            band_zone: None,
            common: game_sim::object::field::FieldRuntime::new(
                game_sim::data::asteroid_field::AsteroidField::default(),
            ),
            field_zone: None,
            detail_scale: 1.0,
            cube_rocks: Vec::new(),
            cube_mesh: None,
            nebula: None,
            rocks: Default::default(),
        };
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        app.effects.band_notes = Some(Vec::new());
        app.fields.enclosure = 2;
        band_frame(&mut app, &mut field, &mut NoModels, [0.0; 3], 0.0);
        assert_eq!(
            app.effects.band_notes.as_ref().map(Vec::len),
            Some(0),
            "inside the core"
        );
        app.fields.enclosure = 1;
        band_frame(&mut app, &mut field, &mut NoModels, [0.0; 3], 0.0);
        assert_eq!(
            app.effects.band_notes.as_ref().map(Vec::len),
            Some(1),
            "outside it"
        );
    }

    /// `CliAsteroidAmbientPass`: a field in a nebula takes that nebula's
    /// ambient and its fog wherever the camera is, raised by the field's
    /// `ambient_increase`; one with `contains_fog_zone` the field
    /// controller's while the camera is in it; any other the system's
    /// ambient without fog.
    #[test]
    fn a_fields_ambient_pass_is_its_nebulas() {
        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Ellipsoid;
        zone.size = neuron_core::math::Vector::new(1.0e6, 1.0e6, 1.0e6);
        let mut n = crate::environment::fields::SpaceNebula::new(zone, 100.0, 5.0);
        n.fog_color = [0.5, 0.25, 0.125];
        n.fog_far = 1000.0;
        n.fog_near_now = 5.0;
        n.fog_amount = 0.5;
        n.ambient = Some([10, 20, 30]);
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        app.nebulae = Some(vec![n]);
        let _ = app.cameras.switch_mode(b"third_person");
        let mut field = crate::environment::billboards::ClientAsteroidField {
            path: b"f.ini".to_vec(),
            zone: 4,
            file: crate::environment::asteroid_field::AsteroidFieldFile::default(),
            billboards: None,
            exclusion: None,
            exclusion_timer: 0.0,
            dynamic: Vec::new(),
            band: None,
            exclusion_bands: Vec::new(),
            band_zone: None,
            common: game_sim::object::field::FieldRuntime::new(
                game_sim::data::asteroid_field::AsteroidField::default(),
            ),
            field_zone: None,
            detail_scale: 1.0,
            cube_rocks: Vec::new(),
            cube_mesh: None,
            nebula: Some(Some(0)),
            rocks: Default::default(),
        };
        field.file.field.ambient_increase = [1, 2, 250];
        let options = crate::scene_lights::LightingOptions {
            lighting: true,
            ambient: 0,
            effects: false,
        };
        let base = app.scene.base_ambient();
        let pass = |field: &_, app: &mut SpaceApp| {
            let lit = field_ambient_pass(app, field, options, 0.0).expect("a camera");
            let [_, r, g, b] = lit.ambient.to_be_bytes();
            ([r, g, b], lit.fog.map(|f| (f.start, f.end)))
        };
        assert_eq!(pass(&field, &mut app), ([11, 22, 255], Some((5.0, 1000.0))));
        field.nebula = Some(None);
        let raised = [
            base[0].saturating_add(1),
            base[1].saturating_add(2),
            base[2].saturating_add(250),
        ];
        assert_eq!(pass(&field, &mut app), (raised, None));
        // `contains_fog_zone`: the controller, at the camera's fog amount.
        field.file.field.contains_fog_zone = true;
        field.nebula = Some(Some(0));
        assert_eq!(pass(&field, &mut app), (raised, None), "outside it");
        app.fields.controller = Some(0);
        app.fields.enclosure = 1;
        let (_, fog) = pass(&field, &mut app);
        assert_eq!(fog, Some((5.0, 1000.0)));
    }

    /// D1436: a camera's install takes the fog colour at its position as
    /// the frame's clear colour (`StarSysGetFogColor`): `G_SpaceColor`
    /// outside a nebula, the nebula's fog colour inside its core.
    #[test]
    fn a_camera_install_clears_with_the_fog_colour_where_it_is() {
        use game_sim::object::world::WorldConfig;
        let mut world = game_sim::object::World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            WorldConfig::default(),
        );
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        app.space_color = [10, 40, 80];
        app.field_options = crate::environment::fields::FieldOptions {
            effects: true,
            nebula: true,
        };
        let _ = app.cameras.switch_mode(b"third_person");
        app.apply_camera_installs(&mut world, None);
        assert_eq!(app.clear_next, [10, 40, 80], "no nebula");

        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.size = neuron_core::math::Vector {
            x: 1.0e6,
            y: 1.0e6,
            z: 1.0e6,
        };
        let mut n = crate::environment::fields::SpaceNebula::new(zone, 100.0, 0.0);
        n.fog_color = [0.5, 0.25, 0.125];
        n.background_lightning.duration = 0.0;
        app.nebulae = Some(vec![n]);
        let _ = app.cameras.switch_mode(b"first_person");
        app.apply_camera_installs(&mut world, None);
        assert_eq!(app.clear_next, [127, 63, 31], "inside the core");
    }

    /// PT33: a hard cut raises the camera's flag for the frame's updates,
    /// and the draw pass's end lowers it.
    /// The background lightning steps at the end of the draw, not in the
    /// scene's update: what the frame places from `rand` before it (the
    /// cloud puffs, the beams) draws first, and the flash is seen by the
    /// next frame.
    #[test]
    fn the_scenes_end_steps_the_background_lightning() {
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        app.space_color = [10, 40, 80];
        app.clear_next = [1, 2, 3];
        let mut zone = game_sim::data::zone::Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = neuron_core::math::Vector::new(100.0, 100.0, 100.0);
        let mut n = SpaceNebula::new(zone, 100.0, 0.0);
        n.fog_amount = 1.0;
        n.background_lightning.duration = 0.5;
        n.background_lightning.timer = 0.1;
        n.dt = 0.1;
        app.nebulae = Some(vec![n]);
        app.fields.controller = Some(0);

        // In a jump the lightning waits, and the tunnel's colour clears.
        end_scene(&mut app, Some(Some([7, 8, 9])));
        assert_eq!((app.clear_color, app.clear_next), ([1, 2, 3], [7, 8, 9]));
        let nebula = |app: &SpaceApp| {
            let n = &app.nebulae.as_ref().unwrap()[0];
            (n.flashing, n.background_lightning.timer)
        };
        assert_eq!(nebula(&app), (false, 0.1));

        end_scene(&mut app, None);
        assert_eq!(app.clear_color, [7, 8, 9], "the colour before");
        assert_eq!(nebula(&app), (true, 0.2));
    }

    #[test]
    fn the_draw_pass_lowers_the_cameras_cut() {
        use game_sim::object::world::WorldConfig;
        let mut world = game_sim::object::World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            WorldConfig::default(),
        );
        let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
        let _ = app.cameras.switch_mode(b"third_person");
        app.apply_camera_installs(&mut world, None);
        assert!(
            app.cameras.active_camera().is_some_and(|c| c.cut),
            "the install cuts"
        );
        end_draw_pass(&mut app);
        assert!(
            app.cameras.active_camera().is_some_and(|c| !c.cut),
            "the draw lowers it"
        );
    }

    /// `bCameraReady`'s rise drops the camera modes and docking frames asked
    /// for while docked and keeps the script requests; what comes after it
    /// stays for the controller.
    #[test]
    fn the_cameras_ready_drop_only_the_earlier_mode_requests() {
        use crate::space_camera_script::{ScriptRequest, SpaceCameraRequest};
        let script = SpaceCameraRequest::Script(ScriptRequest {
            object: None,
            name: b"missions\\m01a\\m01a_rev2_01.thn".to_vec(),
            transform: None,
        });
        let mut requests = vec![
            SpaceCameraRequest::Mode(b"player"),
            script.clone(),
            SpaceCameraRequest::Docking(
                neuron_core::math::Vector::ZERO,
                neuron_core::math::Matrix::IDENTITY,
            ),
        ];
        camera_ready(&mut requests);
        assert_eq!(requests, std::slice::from_ref(&script));
        // The launch's docking camera, asked for after the rise, is kept.
        let docking = SpaceCameraRequest::Docking(
            neuron_core::math::Vector::new(1.0, 2.0, 3.0),
            neuron_core::math::Matrix::IDENTITY,
        );
        requests.push(docking.clone());
        assert_eq!(requests, [script, docking]);
    }

    /// A mission's `Act_StaticCam`, then its scene script's camera or its
    /// `Act_RevertCam`: the static camera at its frame with the bars in and
    /// the cinematic view on, never finished, both undone as it goes.
    #[test]
    fn the_static_camera_holds_until_the_next_camera() {
        use crate::space_camera_script::ScriptEffect;
        use game_sim::object::world::WorldConfig;
        let mut world = World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            WorldConfig::default(),
        );
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        let mut app = SpaceApp::new(surface, 7);
        let _ = app.cameras.switch_mode(b"player");
        let player = app.cameras.active();
        app.apply_camera_installs(&mut world, None);
        app.script_effects.clear();

        let at = neuron_core::math::Vector::new(1.0, 2.0, 3.0);
        app.set_static_camera_transform(
            &mut world,
            None,
            (at, neuron_core::math::Matrix::IDENTITY),
        );
        assert_eq!(app.cameras.active(), Some(SpaceCameraMode::Static));
        assert_eq!(
            app.cameras.active_camera().map(|c| c.camera.world_pos),
            Some(at)
        );
        assert!(!app.camera_finished(), "it never finishes");
        assert_eq!(
            std::mem::take(&mut app.script_effects),
            [
                ScriptEffect::Letterbox {
                    target: 1.0,
                    speed: 3.0
                },
                ScriptEffect::Cinematic(true),
            ]
        );

        let _ = app.cameras.switch_mode(b"player");
        app.apply_camera_installs(&mut world, None);
        assert_eq!(app.cameras.active(), player);
        assert_eq!(
            app.script_effects,
            [
                ScriptEffect::Cinematic(false),
                ScriptEffect::Letterbox {
                    target: 0.0,
                    speed: 3.0
                },
            ]
        );
    }

    /// `UpdateSpaceDocking`'s launch arm: while the player's ship is held
    /// under control exclusion 4 the docking camera stays; the first free
    /// frame drops `space_ready` and returns the view to `player`, unless
    /// the script latch holds it.
    #[test]
    fn the_launch_camera_returns_to_player_once_the_hold_ends() {
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        world.load_system(7);
        let spawn = ShipSpawn::new(
            0x1234,
            0,
            neuron_core::math::Vector::ZERO,
            neuron_core::math::Matrix::IDENTITY,
        );
        let h = world.spawn_ship(7, &spawn).expect("the ship");
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        for latched in [false, true] {
            let mut app = SpaceApp::new(surface, 7);
            app.space_ready = true;
            let _ = app.cameras.switch_mode(b"player");
            let player = app.cameras.active();
            app.set_docking_camera_transform(
                &mut world,
                Some(h),
                (
                    neuron_core::math::Vector::new(1.0, 2.0, 3.0),
                    neuron_core::math::Matrix::IDENTITY,
                ),
                true,
            );
            assert_eq!(app.cameras.active(), Some(SpaceCameraMode::Docking));
            assert!(!app.camera_finished(), "the docking camera never finishes");
            app.third_person.initialised = false;
            app.script_latch = latched;
            world.set_control_exclusion(h, 7);
            update_space_docking(&mut app, &mut world, Some(h));
            assert!(app.space_ready, "held");
            assert_eq!(
                app.cameras.active_camera().and_then(|c| c.watched),
                Some(h),
                "the install attached it"
            );
            assert_eq!(app.cameras.active(), Some(SpaceCameraMode::Docking));
            world.set_control_exclusion(h, 0);
            update_space_docking(&mut app, &mut world, Some(h));
            assert!(!app.space_ready);
            let expected = if latched {
                Some(SpaceCameraMode::Docking)
            } else {
                player
            };
            assert_eq!(app.cameras.active(), expected, "latched {latched}");
            assert_eq!(
                app.third_person.initialised, !latched,
                "the chase camera attached at once, before its update"
            );
        }
    }

    /// `InstallSpaceCamera`: every camera a switch installs is attached to
    /// the player's ship, whatever target the switch was given, and only
    /// then the cut is tested. A mission's `Act_RevertCam` (a switch to
    /// `player` without a target) so starts the chase camera straight
    /// behind the ship as it stands now, not from the state it had before
    /// the scene; the scene's own camera watches the ship too.
    #[test]
    fn a_reverted_camera_starts_anew_behind_the_ship() {
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        use neuron_core::math::{Matrix, Vector};
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        world.load_system(7);
        let spawn = ShipSpawn::new(0x1234, 0, Vector::ZERO, Matrix::IDENTITY);
        let h = world.spawn_ship(7, &spawn).expect("the ship");
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        let pose = |app: &SpaceApp| {
            let c = app.cameras.active_camera().expect("a camera").camera;
            (c.world, c.world_pos)
        };
        let mut app = SpaceApp::new(surface, 7);
        app.switch_applied(&mut world, b"player", Some(h));
        let before = pose(&app);
        // The state a flight leaves, and the frame's end.
        app.third_person.initialised = false;
        app.third_person.up_axis = Vector::new(1.0, 0.0, 0.0);
        end_draw_pass(&mut app);

        // The scene looks the way the ship will: the cut is judged against
        // the chase camera's new view, not the one before the scene.
        let about = Matrix {
            m: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        };
        app.set_static_camera_transform(&mut world, Some(h), (Vector::ZERO, about));
        assert_eq!(app.cameras.active_camera().and_then(|c| c.watched), Some(h));
        assert!(app.cameras.active_camera().is_some_and(|c| c.cut));
        let engine = &mut world.get_mut(h).expect("the ship").engine;
        engine.position = Vector::new(500.0, 0.0, 0.0);
        engine.orientation = about;

        app.switch_applied(&mut world, b"player", Some(h));
        let after = pose(&app);
        assert_ne!(after, before);
        assert!(app.third_person.initialised, "attached");
        assert_eq!(app.third_person.up_axis, Vector::new(0.0, 1.0, 0.0));
        assert!(
            app.cameras.active_camera().is_some_and(|c| !c.cut),
            "the view did not jump"
        );
        let mut fresh = SpaceApp::new(surface, 7);
        fresh.switch_applied(&mut world, b"player", Some(h));
        assert_eq!(after, pose(&fresh));
        // Its first update leaves it there.
        app.update_camera(&mut world, Some(h), 0.02);
        assert_eq!(pose(&app), after);

        // From a scene that looks the other way the same change cuts.
        end_draw_pass(&mut app);
        app.set_static_camera_transform(&mut world, Some(h), (Vector::ZERO, Matrix::IDENTITY));
        app.switch_applied(&mut world, b"player", Some(h));
        assert_eq!(pose(&app), after);
        assert!(app.cameras.active_camera().is_some_and(|c| c.cut));
    }

    /// The frame a scene's camera finishes in is still drawn with it; after
    /// the draw the view goes back to `player`, attached to the ship where
    /// it is now, and the new camera's cut lasts through the next frame's
    /// updates to the end of its draw (`UpdateSpaceState`'s last block,
    /// PT234). Without the player's ship the message comes once.
    #[test]
    fn a_finished_scene_hands_over_after_its_last_frames_draw() {
        use crate::objects::{ClientObject, ClientObjectKind};
        use crate::space_camera_script::ScriptRequest;
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        use neuron_core::math::{Matrix, Vector};
        struct Local(World);
        impl Session for Local {
            fn world(&mut self) -> &mut World {
                &mut self.0
            }
            fn world_ref(&self) -> &World {
                &self.0
            }
            fn update(&mut self) {}
            fn elapse_time(&mut self, _dt: f32) {}
            fn single_player(&self) -> bool {
                true
            }
        }
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        world.load_system(7);
        let spawn = ShipSpawn::new(0x1234, 0, Vector::ZERO, Matrix::IDENTITY);
        let h = world.spawn_ship(7, &spawn).expect("the ship");
        let mut session = Local(world);
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        let mut app = SpaceApp::new(surface, 7);
        app.switch_applied(&mut session.0, b"player", Some(h));
        let player = app.cameras.active();
        end_draw_pass(&mut app);
        // A scene without a script to load: finished in its first frame.
        app.setup_script_camera(
            &mut session.0,
            Some(h),
            &ScriptRequest {
                object: None,
                name: b"none.thn".to_vec(),
                transform: None,
            },
        );
        assert!(app.camera_finished());
        end_draw_pass(&mut app);
        // The ship flew on and turned while the scene ran.
        let engine = &mut session.0.get_mut(h).expect("the ship").engine;
        engine.position = Vector::new(500.0, 0.0, 0.0);
        engine.orientation = Matrix {
            m: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        };

        let (client, _server) = neuron_core::net::transport::loopback::<ToServer, ToClient>();
        let mut link = ClientLink::new(client, crate::receiver::ClientReceiver::new(true));
        link.receiver.player.character_id = 11;
        let frame = |app: &mut SpaceApp, link: &mut ClientLink<_>, session: &mut Local| {
            update(
                app,
                link,
                Some(session),
                &crate::player_behavior::FlightFrame::default(),
                true,
                1.0 / 30.0,
                WeaponsFrame {
                    options: crate::effect_spawn::SpawnOptions {
                        effects: false,
                        particles: false,
                    },
                    fx: &mut crate::fx_host::no_fx(),
                },
                &mut Default::default(),
            )
        };
        // No ship among the client's objects: the message, once, and the
        // scene's camera stays.
        frame(&mut app, &mut link, &mut session);
        assert!(link.receiver.player.story_events.is_empty(), "not yet");
        for _ in 0..2 {
            assert!(finish_camera(&mut app, &mut link, &mut session.0));
            assert_eq!(link.receiver.player.story_events.len(), 1);
        }
        assert_eq!(app.cameras.active(), Some(SpaceCameraMode::Script));

        link.receiver.objects.register(
            ClientObject {
                id: 11,
                kind: ClientObjectKind::Ship,
                archetype: 0x1234,
                handle: Some(h),
                remote_physics: false,
            },
            &session.0,
        );
        frame(&mut app, &mut link, &mut session);
        assert_eq!(
            app.cameras.active(),
            Some(SpaceCameraMode::Script),
            "the frame is drawn with the scene's camera"
        );
        assert!(app.script_latch);
        end_draw_pass(&mut app);
        assert!(finish_camera(&mut app, &mut link, &mut session.0));
        assert_eq!(app.cameras.active(), player);
        assert!(!app.script_latch);
        let mut fresh = SpaceApp::new(surface, 7);
        fresh.switch_attached(&mut session.0, b"player", Some(h));
        let pose = |app: &SpaceApp| {
            let c = app.cameras.active_camera().expect("a camera").camera;
            (c.world, c.world_pos)
        };
        assert_eq!(pose(&app), pose(&fresh), "right behind the ship");
        assert!(!finish_camera(&mut app, &mut link, &mut session.0));

        let cut = |app: &SpaceApp| app.cameras.active_camera().is_some_and(|c| c.cut);
        assert!(cut(&app));
        frame(&mut app, &mut link, &mut session);
        assert!(cut(&app), "the next frame's updates see it");
        end_draw_pass(&mut app);
        assert!(!cut(&app));
    }

    /// PT34: a script camera set up on a new object reads that object's
    /// pose from its first evaluation, not the pose the previous script's
    /// object left in the sink (`FScriptCamObjectTransform` reads its
    /// object live). The install refreshes the sink before the script
    /// starts; with no script to load the start fails, but the sink is
    /// already the new object's.
    #[test]
    fn a_script_camera_reads_its_own_object_from_the_start() {
        use crate::space_camera_script::ScriptRequest;
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        world.load_system(7);
        let at = |x: f32| {
            ShipSpawn::new(
                0x1234,
                0,
                neuron_core::math::Vector::new(x, 0.0, 0.0),
                neuron_core::math::Matrix::IDENTITY,
            )
        };
        let first = world.spawn_ship(7, &at(100.0)).expect("the first ship");
        let second = world.spawn_ship(7, &at(-5000.0)).expect("the second ship");
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        let mut app = SpaceApp::new(surface, 7);
        app.script.setup(&ScriptRequest {
            object: Some(first),
            name: b"missions\\m01a\\m01a_rev2_03.thn".to_vec(),
            transform: None,
        });
        app.script.refresh_object(&world);
        assert_eq!(app.script.object_position().x, 100.0, "the first object");
        app.setup_script_camera(
            &mut world,
            None,
            &ScriptRequest {
                object: Some(second),
                name: b"missions\\m01a\\m01a_rev2_04.thn".to_vec(),
                transform: None,
            },
        );
        assert_eq!(
            app.script.object_position().x,
            -5000.0,
            "the second object's pose before its script starts"
        );
    }

    /// `GetPlayerStarSystemIdbaseline` returns the player's system at a
    /// base too (the base's, which `SetPlayerBaseIdbaseline` set), and a
    /// jump records its new system (`space_state.cpp:812`).
    #[test]
    fn the_players_system_is_kept_at_a_base_and_follows_a_jump() {
        let (client, _server) = loopback::<ToServer, ToClient>();
        let mut link = ClientLink::new(client, ClientReceiver::new(true));
        link.receiver.login.selected = Some(CharacterRecord {
            base_id: 7,
            system_id: 9,
            ..CharacterRecord::default()
        });
        assert_eq!(player_system(&link), 9, "the base's system");
        let mut world = World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            game_sim::object::world::WorldConfig::default(),
        );
        link.receiver.player.pending_jump_system = 5;
        let mut fields = crate::environment::entry::EntryFields::default();
        assert_eq!(
            process_pending_system_switch(&mut link, &mut world, &mut fields),
            Some(5)
        );
        assert_eq!(player_system(&link), 5, "the jump's system");
    }

    /// The player's ship takes the archetype `SendServerSetShipArch` set
    /// (`GetPlayerShipArchetypeIdbaseline`), as after a purchase, where it
    /// differs from the selected character's record.
    #[test]
    fn the_players_ship_takes_the_archetype_the_server_set() {
        let (client, _server) = loopback::<ToServer, ToClient>();
        let mut link = ClientLink::new(client, ClientReceiver::new(false));
        link.receiver.player.character_id = 11;
        link.receiver.login.selected = Some(CharacterRecord {
            ship_archetype: 0x1111,
            ..CharacterRecord::default()
        });
        link.receiver.player.ship_arch = 0x2222;
        spawn_player_ship::<_, dyn Session>(&mut link, None);
        let (_, ship) = link
            .receiver
            .objects
            .find(11, 1)
            .expect("the player's ship");
        assert_eq!(ship.kind, ClientObjectKind::Ship);
        assert_eq!(ship.archetype, 0x2222);
    }

    /// The player's ship carries the player's equipment list as the
    /// server's equipment calls left it (`GetPlayerEquipDescListbaseline`,
    /// `player_spawn.cpp:423`), where it differs from the selected
    /// character's record: after a load the record's list is not the
    /// ship's (PT16, the status panel's weapon rows).
    #[test]
    fn the_players_ship_takes_the_players_equipment_list() {
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::object::world::WorldConfig;
        use game_sim::protocol::records::EquipRecord;
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x2222, ship);
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        let (client, _server) = loopback::<ToServer, ToClient>();
        let mut link = ClientLink::new(client, ClientReceiver::new(true));
        link.receiver.player.character_id = 11;
        let item = |arch_id, id, hardpoint: &[u8]| EquipRecord {
            count: 1,
            health: 1.0,
            arch_id,
            id,
            equipped: 1,
            field_0f: 0,
            hardpoint: hardpoint.to_vec(),
        };
        link.receiver.login.selected = Some(CharacterRecord {
            ship_archetype: 0x2222,
            equipment: vec![item(0x10, 34, b"")],
            ..CharacterRecord::default()
        });
        link.receiver.player.ship_arch = 0x2222;
        link.receiver
            .player
            .sync_equipment(vec![item(0x20, 35, b"HpWeapon01\0"), item(0x21, 36, b"")]);
        let (_, spawn) =
            player_ship_spawn(&link, &mut world, 11, 0x2222).expect("the ship's parameters");
        let items: Vec<(u32, u16, Vec<u8>)> = spawn
            .equipment
            .iter()
            .map(|d| (d.arch_id, d.id, world.strings().get(d.hardpoint).to_vec()))
            .collect();
        assert_eq!(
            items,
            [
                (0x20, 35, b"HpWeapon01".to_vec()),
                (0x21, 36, b"BAY".to_vec()),
            ]
        );
    }

    /// The frame in which the server destroys the player's ship: the client
    /// hears of it a frame later, and until then everything it keeps of
    /// the ship is there, as in the reference, whose client points at the
    /// object itself (O64, PT304). The chase camera follows the ship and
    /// shakes (two numbers of `rand`), and what is held by the ship's
    /// handle goes over to the new one.
    #[test]
    fn the_client_keeps_a_ship_its_server_destroyed() {
        use crate::weapons_fx::LauncherFx;
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::equip::SubObjId;
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        use neuron_core::math::{Matrix, Vector};
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let config = WorldConfig {
            single_player: true,
            client_hand_over: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        world.load_system(7);
        let spawn = ShipSpawn::new(0x1234, 0, Vector::ZERO, Matrix::IDENTITY);
        let old = world.spawn_ship(7, &spawn).expect("the ship");
        let id = world.get(old).expect("the ship").simple.id;
        let (client, _server) = loopback::<ToServer, ToClient>();
        let mut link = ClientLink::new(client, ClientReceiver::new(true));
        link.receiver.player.character_id = id;
        let record = crate::objects::ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: 0x1234,
            handle: Some(old),
            remote_physics: false,
        };
        let key = link.receiver.objects.register(record, &world);
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        let mut app = SpaceApp::new(surface, 7);
        app.switch_applied(&mut world, b"player", Some(old));
        app.update_camera(&mut world, Some(old), 0.02);
        let gun: SubObjId = 34;
        app.weapons
            .launchers
            .insert((old, gun), LauncherFx::default());
        app.script.watched = Some(old);
        app.hit_effects.ship_hits.insert(old, 1);
        link.receiver.player.hull_warned = Some(old);

        world.hold_for_client(old);
        world.destroy(old, 0);
        world.reap();
        assert!(world.get(old).is_none(), "gone for the server");
        let new = world.client_handle(old);
        assert_eq!(world.held_handle(id), Some(new));
        world.get_mut(new).expect("held").engine.position = Vector::new(50.0, 0.0, 0.0);

        follow_hand_overs(&mut app, &mut link, &mut world);
        assert_eq!(
            link.receiver.objects.get(key).and_then(|o| o.handle),
            Some(new)
        );
        assert_eq!(
            app.cameras.active_camera().and_then(|c| c.watched),
            Some(new)
        );
        assert_eq!(app.script.watched, Some(new));
        assert!(app.weapons.launchers.contains_key(&(new, gun)));
        assert_eq!(app.weapons.launchers.len(), 1);
        assert_eq!(link.receiver.player.hull_warned, Some(new));

        let position = |app: &SpaceApp| app.cameras.active_camera().map(|c| c.camera.world_pos);
        let before = position(&app);
        let numbers = app.rand.clone();
        app.update_camera(&mut world, Some(new), 0.02);
        assert_ne!(position(&app), before, "the camera follows the ship");
        let mut two = numbers;
        two.rand();
        two.rand();
        assert_eq!(app.rand, two, "the hit of that frame shakes it");
        assert!(app.hit_effects.ship_hits.is_empty(), "its bits are read");

        world.release_held(new);
        assert_eq!(world.client_handle(old), old, "and then it is gone");
        assert!(world.get(world.client_handle(old)).is_none());
    }
}
