//! What the client's ships and solars do when their doors move
//! (`FClientSolarGameobj::notify`, `client_gameobj.cpp:2716`, codes 0 and 1,
//! and `FClientShipGameobj::notify`, `:2645`, code 2; PT108).
//!
//! The world leaves each word a door says to its object's wrapper as a
//! [`DoorNotice`]; the client hears them after the delivery (the bays the
//! server's messages open), after the local server's frame (which updates
//! the solars in single player) and after its own update of its objects.
//! The reference's wrappers hear each inside the door's own update. In
//! multiplayer the client's own world updates its solars and ships and
//! says the same.

use game_sim::data::archetype::ArchetypeDb;
use game_sim::object::{DoorNotice, ObjHandle, World};
use neuron_core::math::Transform;

use crate::cli_arch::DoorSounds;
use crate::effect_arch::EffectArch;
use crate::effect_spawn::{Placement, create_one_shot};
use crate::equip_fx::EquipFxCx;
use crate::space_effects::ObjectEffects;

/// The notices in order, each on the client's object of its handle; one the
/// client doesn't have says nothing.
pub fn hear(notices: &[(ObjHandle, DoorNotice)], cx: &mut EquipFxCx<'_>) {
    for &(h, notice) in notices {
        match notice {
            // Code 0: only with the archetype's `docking_camera`.
            DoorNotice::Dock { open } => {
                if docking_camera(cx.world, h) {
                    solar_sound(cx, h, open);
                }
            }
            // Code 1: 0 the gate starts to open, 2 it starts to close.
            DoorNotice::Gate { code: 0 } => solar_sound(cx, h, true),
            DoorNotice::Gate { code: 2 } => solar_sound(cx, h, false),
            DoorNotice::Gate { .. } => {}
            DoorNotice::Bay { open } => bay_sound(cx, h, open),
        }
    }
}

/// The archetypes and `h`'s own archetype id.
fn archetype(world: &World, h: ObjHandle) -> Option<(&ArchetypeDb, u32)> {
    Some((&world.data().archetypes, world.get(h)?.archetype))
}

/// `Archetype::EqObj::bDockingCamera` of the solar `h`; false for a ship,
/// whose wrapper has no code 0.
fn docking_camera(world: &World, h: ObjHandle) -> bool {
    archetype(world, h)
        .and_then(|(a, id)| a.solars.get(&id))
        .is_some_and(|s| s.eq_obj.docking_camera)
}

/// `SolarDoorSound`: the solar's `open_sound` or `close_sound` at its root.
fn solar_sound(cx: &mut EquipFxCx<'_>, h: ObjHandle, open: bool) {
    let sounds = archetype(cx.world, h)
        .filter(|(a, id)| a.solars.contains_key(id))
        .map(|(_, id)| cx.cli.solar_doors(id));
    if let Some(sounds) = sounds {
        door_sound(cx, h, sounds, open, Transform::IDENTITY);
    }
}

/// `ShipBayDoorSound`: the ship's `bay_doors_open_snd` or
/// `bay_doors_close_snd` at its `HpBaySurface`, at its root without one.
fn bay_sound(cx: &mut EquipFxCx<'_>, h: ObjHandle, open: bool) {
    let Some((sounds, local)) = archetype(cx.world, h).and_then(|(a, id)| {
        let hp = a.ships.get(&id)?.hp_bay_surface;
        let root = cx.world.get(h)?.engine.instance;
        let local = (!hp.is_empty())
            .then(|| {
                cx.world
                    .find_hardpoint_ps(root, cx.world.data().strings.get(hp))
            })
            .flatten()
            .map_or(Transform::IDENTITY, |(_, local)| local);
        Some((cx.cli.ship_bay_doors(id), local))
    }) else {
        return;
    };
    door_sound(cx, h, sounds, open, local);
}

/// `CreateEffectOnGameobj` of an effect archetype that carries only the
/// sound, on the object's own instance and into its effect list.
fn door_sound(
    cx: &mut EquipFxCx<'_>,
    h: ObjHandle,
    sounds: DoorSounds,
    open: bool,
    local: Transform,
) {
    let sound = if open { sounds.open } else { sounds.close };
    let Some(o) = cx.world.get(h) else {
        return;
    };
    let Some((key, _)) = cx.objects.find_by_handle(o.kind, h) else {
        return;
    };
    if !cx.fx.is_known(sound) {
        return;
    }
    let arch = EffectArch {
        snd_effect: Some(sound),
        ..EffectArch::default()
    };
    let engine_index = o
        .engine
        .instance
        .map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let (db, options, fx) = (cx.db, cx.options, &mut *cx.fx);
    cx.effects.with_object_list(key.watch(), |effects, list| {
        let _ = create_one_shot(
            effects,
            db,
            &arch,
            Placement::Attached {
                owner: Some(key.watch()),
                engine_index,
                local,
            },
            Some(list),
            options,
            false,
            &host,
            fx,
        );
    });
}
