//! What the client's ships and solars do when their doors move
//! (`FClientSolarGameobj::notify`, `client_gameobj.cpp:2716`, codes 0 and 1,
//! and `FClientShipGameobj::notify`, `:2645`, code 2; PT108): their sounds,
//! and a jump gate's glow rings (`FJumpGateEffect`, `jump_effect.cpp:80`,
//! D1425).
//!
//! The world leaves each word a door says to its object's wrapper as a
//! [`DoorNotice`]; the client hears them after the delivery (the bays the
//! server's messages open), after the local server's frame (which updates
//! the solars in single player) and after its own update of its objects.
//! The reference's wrappers hear each inside the door's own update. In
//! multiplayer the client's own world updates its solars and ships and
//! says the same.

use std::collections::BTreeMap;

use game_sim::data::archetype::ArchetypeDb;
use game_sim::object::{DoorNotice, KindData, ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Transform, Vector};

use crate::cli_arch::DoorSounds;
use crate::effect_arch::EffectArch;
use crate::effect_spawn::{Companion, Placement, create_one_shot};
use crate::equip_fx::EquipFxCx;
use crate::jump::{JUMP_TYPE_BITS, JumpEffectDesc};
use crate::space_effects::ObjectEffects;

/// The jump gates' glow rings (`FClientSolarGameobj::Field_0x204`), by gate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GateRings {
    gates: BTreeMap<ObjHandle, GateEffect>,
}

/// `FJumpGateEffect`: the rings of a gate that opens.
#[derive(Clone, Debug, Default, PartialEq)]
struct GateEffect {
    /// The seconds since the gate started to open, stopped once it closes.
    clock: f32,
    /// `bFire`: the gate started to close.
    fired: bool,
    rings: Vec<Ring>,
}

/// `FJumpGateRingFx`.
#[derive(Clone, Debug, PartialEq)]
struct Ring {
    effect: u32,
    create_time: f32,
    position: Vector,
    created: bool,
    companion: Option<Companion>,
}

impl GateEffect {
    /// `FJumpGateEffect`'s constructor: the rings of the gate's
    /// `jump_effect` (`jump_effect_default` without one) at its hardpoints;
    /// a hardpoint that isn't found takes the last one's place. Without the
    /// descriptor, which the reference reports and then reads, there are
    /// no rings.
    fn new(world: &World, h: ObjHandle, descs: &[JumpEffectDesc]) -> Self {
        let Some(o) = world.get(h) else {
            return Self::default();
        };
        let wanted = match &o.data {
            KindData::Solar(s) if s.jump_effect != 0 => s.jump_effect,
            _ => create_id(b"jump_effect_default"),
        };
        let Some(desc) = descs.iter().find(|d| d.nickname == wanted) else {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::ERROR,
                &format!(
                    "Client\\Space\\JumpEffect.cpp(248) : *** ERROR: Missing jump effect: {wanted:#x}\n"
                ),
            );
            return Self::default();
        };
        let mut position = Vector::ZERO;
        let rings = desc
            .rings
            .iter()
            .map(|r| {
                if let Some((_, local)) = world.find_hardpoint_ps(o.engine.instance, &r.hardpoint) {
                    position = local.translation;
                }
                Ring {
                    effect: r.effect,
                    create_time: r.create_time,
                    position,
                    created: false,
                    companion: None,
                }
            })
            .collect();
        Self {
            clock: 0.0,
            fired: false,
            rings,
        }
    }
}

impl GateRings {
    /// Code 1 on a jump gate or hole: 0 makes its rings' effect if it has
    /// none, 2 stops its clock, 3 takes the rings away.
    fn gate(&mut self, h: ObjHandle, code: i32, descs: &[JumpEffectDesc], cx: &mut EquipFxCx<'_>) {
        let gate = cx
            .world
            .get(h)
            .is_some_and(|o| o.simple.type_bits & JUMP_TYPE_BITS != 0);
        if !gate {
            return;
        }
        match code {
            0 => {
                let world = cx.world;
                self.gates
                    .entry(h)
                    .or_insert_with(|| GateEffect::new(world, h, descs));
            }
            2 => {
                if let Some(g) = self.gates.get_mut(&h) {
                    g.fired = true;
                }
            }
            3 => {
                if let Some(g) = self.gates.remove(&h) {
                    end(h, g, cx);
                }
            }
            _ => {}
        }
    }

    /// `FJumpGateEffect::Update` of every gate the client has, by `cx.dt`:
    /// a ring starts once the clock is above its time, its effect a
    /// one-shot on the gate's own instance at the ring's place. A gate the
    /// client let go of takes its rings along, as its effect list went.
    pub fn update(&mut self, cx: &mut EquipFxCx<'_>) {
        let objects = cx.objects;
        let world = cx.world;
        self.gates.retain(|&h, gate| {
            let there = world
                .get(h)
                .is_some_and(|o| objects.find_by_handle(o.kind, h).is_some());
            if !there {
                for companion in gate.rings.iter_mut().filter_map(|r| r.companion.as_mut()) {
                    companion.clear(cx.effects, cx.fx);
                }
            }
            there
        });
        for (&h, gate) in &mut self.gates {
            if !gate.fired {
                gate.clock += cx.dt;
            }
            let clock = gate.clock;
            for ring in &mut gate.rings {
                if !ring.created && clock > ring.create_time {
                    ring.created = true;
                    ring.companion = start_ring(cx, h, ring);
                }
            }
        }
    }

    /// How many rings of the gate `h` have started; `None` without an
    /// effect.
    #[must_use]
    pub fn started(&self, h: ObjHandle) -> Option<usize> {
        let gate = self.gates.get(&h)?;
        Some(gate.rings.iter().filter(|r| r.created).count())
    }
}

/// `CliCreateEffectOneShot` of a ring on its gate; a ring that does not
/// start is reported.
fn start_ring(cx: &mut EquipFxCx<'_>, h: ObjHandle, ring: &Ring) -> Option<Companion> {
    let local = Transform::new(Matrix::IDENTITY, ring.position);
    let made = cx
        .db
        .find(ring.effect)
        .and_then(|arch| on_object(cx, h, arch, local, true));
    if made.is_none() {
        neuron_core::diag::dump(
            neuron_core::diag::DumpFlags::WARNING,
            &format!(
                "Client\\Space\\JumpEffect.cpp(300) : *** WARNING: jump gate effect named ({:#x}) did not create.\n",
                ring.effect
            ),
        );
    }
    made.flatten()
}

/// `~FJumpGateEffect`: every ring's effect leaves the gate's list and stops
/// (`CliEffectListRemove`).
fn end(h: ObjHandle, gate: GateEffect, cx: &mut EquipFxCx<'_>) {
    let Some((key, _)) = cx
        .world
        .get(h)
        .and_then(|o| cx.objects.find_by_handle(o.kind, h))
    else {
        return;
    };
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let fx = &mut *cx.fx;
    cx.effects.with_object_list(key.watch(), |effects, list| {
        for mut companion in gate.rings.into_iter().filter_map(|r| r.companion) {
            if !list.remove(&mut companion, effects, &host, fx) {
                companion.clear(effects, fx);
            }
        }
    });
}

/// The notices in order, each on the client's object of its handle; one the
/// client doesn't have says nothing. `rings` are the gates', of `descs`.
pub fn hear(
    notices: &[(ObjHandle, DoorNotice)],
    rings: &mut GateRings,
    descs: &[JumpEffectDesc],
    cx: &mut EquipFxCx<'_>,
) {
    for &(h, notice) in notices {
        match notice {
            // Code 0: only with the archetype's `docking_camera`.
            DoorNotice::Dock { open } => {
                if docking_camera(cx.world, h) {
                    solar_sound(cx, h, open);
                }
            }
            // Code 1: 0 the gate starts to open, 2 it starts to close, 3 it
            // is closed; the sound first.
            DoorNotice::Gate { code } => {
                if code == 0 || code == 2 {
                    solar_sound(cx, h, code == 0);
                }
                rings.gate(h, code, descs, cx);
            }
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
    if cx.fx.is_known(sound) {
        let arch = EffectArch {
            snd_effect: Some(sound),
            ..EffectArch::default()
        };
        let _ = on_object(cx, h, &arch, local, false);
    }
}

/// `CliCreateEffectOneShot` on the client's object of `h`: at `local` on
/// its own instance, into its effect list; the companion when
/// `want_companion`.
fn on_object(
    cx: &mut EquipFxCx<'_>,
    h: ObjHandle,
    arch: &EffectArch,
    local: Transform,
    want_companion: bool,
) -> Option<Option<Companion>> {
    let o = cx.world.get(h)?;
    let (key, _) = cx.objects.find_by_handle(o.kind, h)?;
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
        create_one_shot(
            effects,
            db,
            arch,
            Placement::Attached {
                owner: Some(key.watch()),
                engine_index,
                local,
            },
            Some(list),
            options,
            want_companion,
            &host,
            fx,
        )
    })
}
