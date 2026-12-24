//! The client's equipment effects (`client_equip_fx.cpp`; work package
//! P5.6): the wrappers the equip-FX list of a ship or solar holds for its
//! items (`EquippedObjCreateEquipFx`), their per-frame update and their
//! end. The launchers' wrappers are `game-app::weapons_fx`'s.
//!
//! Here: the attached-FX item (`FCliAttachedFxEquipFx`: its
//! `particles` effect on the hardpoint, its intensity following a ship's
//! throttle with `use_throttle`), the internal-FX item
//! (`FCliInternalFxEquipFx`: a looping 3D voice on the host playing its
//! `use_sound`) and the thruster (`FCliThrusterEquipFx`: its exhaust on
//! `hp_particles`, at full intensity while the thruster is active), the
//! engine, the cloak, the shield (`FCliShieldEquipFx`: its collapse and
//! rebuilt sounds and its lines), its generator
//! (`FCliShieldGenEquipFx`: the line of its end) and the tractor
//! (`FCliTractorEquipFx`: its beam, operating effect and sound).
//!
//! That is every kind of `EquippedObjCreateEquipFx` but these: the lights
//! are `game-app::equip_light`'s, the trade lanes' effects
//! `game-app::tradelane`'s. Not ported are the turning of a lane ring's
//! `TLR_Left` and `TLR_Right` parts (`FTradeLaneRingChannel`: no model of
//! the data has them) and the repair droid's wrapper
//! (`FCliRepairDroidEquipFx`: the data has no `[RepairDroid]`).
//!
//! The reference's wrappers hear their item's events at once
//! (`CEquip::Notify`); here each frame compares the item's state with
//! what the wrapper last saw (D1417).

use std::collections::BTreeMap;

use game_sim::equip::{EquipKind, SubObjId};
use game_sim::object::{ObjHandle, World};
use neuron_client::audio::client::SourceKey;
use neuron_client::render::effects::set::SpaceEffect;
use neuron_core::math::Transform;

use crate::cli_arch::{CliArchDb, EqCompanion};
use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{Companion, Placement, SpawnOptions, create_one_shot};
use crate::fx_host::FxHost;
use crate::objects::{ClientObjectKind, ClientObjects};
use crate::space_effects::{ObjectEffects, SpaceEffects};

/// One item's wrapper.
#[derive(Clone, Debug, PartialEq)]
pub enum EquipFxWrapper {
    /// `FCliAttachedFxEquipFx` (0x20 bytes).
    AttachedFx {
        /// +0x10 the effect's companion, when the spawn made one.
        companion: Option<Companion>,
        /// The host's watch, whose effect list holds the effect.
        host: u32,
    },
    /// `FCliThrusterEquipFx` (0x20 bytes).
    Thruster {
        /// +0x10 the exhaust effect's companion, when the spawn made one.
        companion: Option<Companion>,
        /// The host's watch, whose effect list holds the effect.
        host: u32,
        /// The item's active flag as last seen, for its `Activating` and
        /// `Deactivating` edges (D1417).
        active: bool,
        /// The item read as destroyed once (its `EquipDestroying`, D1417).
        destroyed: bool,
    },
    /// `FCliEngineEquipFx`: one slot per exhaust nozzle with its flame and
    /// cruise effects, and the engine's sounds ([`crate::engine_sound`]).
    Engine {
        /// The host's watch, whose effect list holds the effects.
        host: u32,
        /// The nozzles' slots, in the engine's nozzle order.
        nozzles: Vec<EngineNozzleFx>,
        /// `+0x30`: the exhaust's throttle, stepped toward the target.
        fx_throttle: f32,
        /// The item read as destroyed once (its `EquipDestroying`, D1417).
        destroyed: bool,
        /// The engine's sounds.
        sounds: crate::engine_sound::EngineSounds,
    },
    /// `FCliCloakEquipFx` (0x10 bytes): the cloak's effects on its
    /// `Activating` and `Deactivating` edges (D1417).
    Cloak {
        /// The host's watch, whose effect list holds the cloak-out effect.
        host: u32,
        /// The item's active flag as last seen.
        active: bool,
    },
    /// `FCliShieldEquipFx` (0x18 bytes): the shield's collapse and rebuilt
    /// sounds, its going offline (D1417: seen as the item's
    /// `offline_end_time` moving on, and its online flag rising) and the
    /// lines of its switching.
    Shield {
        /// The dominant generator whose companion gave the sounds.
        generator: Option<u32>,
        /// +0x10 the companion's `shield_collapse_sound`, acquired.
        collapse_sound: Option<u32>,
        /// +0x14 the companion's `shield_rebuilt_sound`, acquired.
        rebuilt_sound: Option<u32>,
        /// The item's `offline_end_time` as last seen.
        offline_end: f64,
        /// The item's online flag as last seen.
        online: bool,
        /// The item's active flag as last seen.
        active: bool,
    },
    /// `FCliShieldGenEquipFx` (0x10 bytes): the generator's end.
    ShieldGenerator {
        /// The item read as destroyed once (its `EquipDestroying`, D1417).
        destroyed: bool,
    },
    /// The lines of `FCliGunFx`, `FCliMineDropperFx` and `FCliCmDropperFx`
    /// about their item's end; the rest of them is
    /// [`crate::weapons_fx::WeaponsFx`]'s.
    Launcher {
        /// The item read as destroyed once (its `EquipDestroying`, D1417).
        destroyed: bool,
    },
    /// `FCliTractorEquipFx` (0x38 bytes): the beam and the operating effect
    /// while the tractor is on, and the sound of its switching off. Its
    /// failure lines are the player's update's
    /// ([`crate::space_frame::update_all`]).
    Tractor {
        /// The host's watch, whose effect list holds the operating effect.
        host: u32,
        /// The item's active flag as last seen (D1417).
        active: bool,
        /// The item read as destroyed once (its `EquipDestroying`, D1417).
        destroyed: bool,
        /// +0x10 the beam ([`crate::tractor_beam`]) while it is on: which
        /// of the client's beams it is, the last started being drawn first
        /// (its bucket's order).
        beam: Option<u64>,
        /// +0x20 the operating effect's companion.
        operating: Option<Companion>,
        /// +0x34 `tractor_complete_snd`, acquired.
        complete_sound: Option<u32>,
    },
    /// `FCliInternalFxEquipFx` (0x14 bytes).
    InternalFx {
        /// +0x10 the looping voice, when the sound is known.
        voice: Option<SourceKey>,
    },
}

/// An engine nozzle's slot (`FCliEngineNozzleSlot`): its sub-object and
/// the companions of its flame (`+0x04`, the companion's `flame_effect`)
/// and its cruise effect (`+0x08`, `trail_effect`, or the player's
/// `trail_effect_player`).
#[derive(Clone, Debug, PartialEq)]
pub struct EngineNozzleFx {
    /// `+0x00`.
    pub sub_obj_id: SubObjId,
    /// The flame's companion, when it started.
    pub flame: Option<Companion>,
    /// The cruise effect's companion, when it started.
    pub cruise: Option<Companion>,
}

/// What the wrappers read and change.
pub struct EquipFxCx<'a> {
    /// The session's world.
    pub world: &'a World,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// The space effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The client companions.
    pub cli: &'a CliArchDb,
    /// The game options a spawn reads.
    pub options: SpawnOptions,
    /// The particle system and the sounds.
    pub fx: &'a mut dyn FxHost,
    /// The frame's time (the wrappers' `Update(dt)`).
    pub dt: f32,
    /// `GetPlayerCharacterId`: the player's engine takes the companion's
    /// player trail.
    pub player_id: u32,
    /// The NeuroNet voice lines the wrappers asked for (`NnVoiceEnqueue(id,
    /// 0)`), in order.
    pub voices: &'a mut Vec<(u32, bool)>,
    /// The `[AUDIO]` game option (`kGameOptAudioGroup`), which the engine's
    /// sounds read.
    pub audio: i32,
}

/// The equip-FX wrappers of the client's ships and solars, by host and
/// item id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EquipFx {
    /// The wrappers.
    pub wrappers: BTreeMap<(ObjHandle, SubObjId), EquipFxWrapper>,
    /// Each host's object id, as its wrappers were made: a host the server
    /// hands over to the client (decision O64) is found again under its
    /// new handle by it (PT62).
    hosts: BTreeMap<ObjHandle, u32>,
    /// The tractor beams started so far.
    beams_started: u64,
}

impl EquipFx {
    /// The wrappers follow the equipment (`Slot170`'s rebuild at the
    /// object's creation, a wrapper's `Update` answering false once its
    /// item is gone): every attached-FX and internal-FX item of a
    /// registered ship or solar gets its wrapper, and a wrapper whose item
    /// or host is gone is ended (its `notify(EquipDestroying)` and
    /// destructor).
    pub fn sync(&mut self, cx: &mut EquipFxCx<'_>) {
        self.follow_hand_overs(cx);
        let hosts: Vec<(ObjHandle, u32)> = cx
            .objects
            .iter()
            .filter(|(_, o)| matches!(o.kind, ClientObjectKind::Ship | ClientObjectKind::Solar))
            .filter_map(|(k, o)| o.handle.map(|h| (h, k.watch())))
            .collect();
        for (h, watch) in hosts {
            let items: Vec<(SubObjId, Item)> = cx
                .world
                .get(h)
                .and_then(|o| o.equipped.as_deref())
                .map(|eq| {
                    eq.equipment
                        .iter()
                        .filter_map(|e| match e.kind {
                            EquipKind::AttachedFx => Some((e.id, Item::AttachedFx)),
                            EquipKind::InternalFx => Some((e.id, Item::InternalFx)),
                            EquipKind::Thruster(_) => Some((e.id, Item::Thruster)),
                            EquipKind::Engine(_) => Some((e.id, Item::Engine)),
                            EquipKind::Cloak(_) => Some((e.id, Item::Cloak)),
                            EquipKind::Shield(_) => Some((e.id, Item::Shield)),
                            EquipKind::Tractor(_) => Some((e.id, Item::Tractor)),
                            EquipKind::ShieldGenerator(_) => Some((e.id, Item::ShieldGenerator)),
                            EquipKind::Gun(_)
                            | EquipKind::MineDropper(_)
                            | EquipKind::CmDropper(_) => Some((e.id, Item::Launcher)),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            for (id, kind) in items {
                if self.wrappers.contains_key(&(h, id)) {
                    continue;
                }
                let wrapper = match kind {
                    Item::AttachedFx => attached_fx(cx, h, id, watch),
                    Item::InternalFx => internal_fx(cx, h, id),
                    Item::Thruster => thruster(cx, h, id, watch),
                    Item::Engine => engine(cx, h, id, watch),
                    Item::Cloak => EquipFxWrapper::Cloak {
                        host: watch,
                        active: item(cx.world, h, id).is_some_and(|e| e.active),
                    },
                    Item::Shield => shield(cx, h, id),
                    Item::Tractor => tractor(cx, h, id, watch),
                    Item::Launcher => EquipFxWrapper::Launcher {
                        destroyed: item(cx.world, h, id).is_some_and(|e| e.is_destroyed()),
                    },
                    Item::ShieldGenerator => EquipFxWrapper::ShieldGenerator {
                        destroyed: item(cx.world, h, id).is_some_and(|e| e.is_destroyed()),
                    },
                };
                self.wrappers.insert((h, id), wrapper);
                if let Some(o) = cx.world.get(h) {
                    self.hosts.insert(h, o.simple.id);
                }
            }
        }
        // A host the client let go of while the world keeps it (a ship
        // that left its system) ends its wrappers as a gone host does: its
        // game object and its effect list went first.
        // A host handed over this frame is the client's still, under its id,
        // until the client points its object at the new handle.
        let hosts = &self.hosts;
        let registered = |h: ObjHandle| {
            cx.objects.iter().any(|(_, o)| o.handle == Some(h))
                || hosts.get(&h).is_some_and(|&id| {
                    cx.world.held_handle(id) == Some(h)
                        && cx.objects.iter().any(|(_, o)| o.id == id)
                })
        };
        let gone: Vec<_> = self
            .wrappers
            .keys()
            .filter(|&&(h, id)| item(cx.world, h, id).is_none() || !registered(h))
            .copied()
            .collect();
        let host_present: Vec<bool> = gone
            .iter()
            .map(|key| cx.world.get(key.0).is_some() && registered(key.0))
            .collect();
        for (key, present) in gone.into_iter().zip(host_present) {
            if let Some(w) = self.wrappers.remove(&key) {
                end(w, present, cx);
            }
        }
        let wrappers = &self.wrappers;
        self.hosts
            .retain(|h, _| wrappers.keys().any(|&(wh, _)| wh == *h));
    }

    /// PT62, decision O64: a host the server handed over to the client
    /// leaves the server's handle for a new one with its equipment, as the
    /// reference's client object keeps its equipment effects through the
    /// object's death. Its wrappers follow it to the new handle, where the
    /// next steps find them, instead of ending and being made again for
    /// the dead ship (whose items are no longer attached: a thruster's
    /// hardpoint would not be found).
    fn follow_hand_overs(&mut self, cx: &EquipFxCx<'_>) {
        let moved: Vec<(ObjHandle, ObjHandle, u32)> = self
            .hosts
            .iter()
            .filter(|&(&h, _)| cx.world.get(h).is_none())
            .filter_map(|(&h, &id)| {
                let new = cx.world.held_handle(id)?;
                (new != h && cx.world.get(new).is_some()).then_some((h, new, id))
            })
            .collect();
        for (old, new, id) in moved {
            let keys: Vec<_> = self
                .wrappers
                .keys()
                .filter(|&&(h, _)| h == old)
                .copied()
                .collect();
            for key in keys {
                if let Some(w) = self.wrappers.remove(&key) {
                    self.wrappers.insert((new, key.1), w);
                }
            }
            self.hosts.remove(&old);
            self.hosts.insert(new, id);
        }
    }

    /// The shields', their generators', the launchers' and the thrusters' wrappers of `h`,
    /// of every object without one, hear what was just done to their items
    /// (`FCliShieldEquipFx::notify`): a damage list the client delivers,
    /// before the pieces' debris and their draws, and the damage the local
    /// server's pump wrote to the shared shields, before the server's frame
    /// and its draws. The frame's update would hear both too late (D1417).
    pub fn hear_damage(&mut self, h: Option<ObjHandle>, cx: &mut EquipFxCx<'_>) {
        let mut heard: Vec<_> = self
            .wrappers
            .iter_mut()
            .filter(|(k, _)| h.is_none_or(|h| h == k.0))
            .collect();
        // `CEShieldGenerator::Destroy` leaves its shield, which goes offline
        // without generators, before it tells of its own end.
        for (key, w) in &mut heard {
            shield_events(cx, key.0, key.1, w);
        }
        for (&(host, id), w) in heard {
            destroyed_events(cx, host, id, w);
            attached_fx_events(cx, host, id, w);
            // A nozzle's group goes with this damage: its flame before it.
            if h.is_some()
                && let EquipFxWrapper::Engine {
                    host: watch,
                    nozzles,
                    destroyed,
                    sounds,
                    ..
                } = w
            {
                engine_events(cx, host, id, *watch, nozzles, destroyed, sounds);
            }
        }
    }

    /// The wrappers' per-frame update: an attached-FX item that is not
    /// destroyed, with a particle and `use_throttle`, on a ship, sets the
    /// particle's intensity to the ship's throttle
    /// (`FCliAttachedFxEquipFx::Update`).
    pub fn update(&mut self, cx: &mut EquipFxCx<'_>) {
        // `FCliThrusterEquipFx::notify(EquipActivating / EquipDeactivating)`:
        // the exhaust's intensity 1 on an activation, 0 on a deactivation
        // (the item's edges seen by the frame, D1417).
        for (&(h, id), w) in &mut self.wrappers {
            let EquipFxWrapper::Thruster {
                companion, active, ..
            } = w
            else {
                continue;
            };
            let Some(now) = item(cx.world, h, id).map(|e| e.active) else {
                continue;
            };
            if now == *active {
                continue;
            }
            *active = now;
            if let Some(p) = companion
                .and_then(|c| c.particle)
                .and_then(|id| cx.effects.particles.get_mut(id))
            {
                p.set_intensity(if now { 1.0 } else { 0.0 }, cx.fx);
            }
        }
        // `FCliCloakEquipFx::notify`, which the reference runs inside each
        // switch: the cloaks switched since the last frame, in the order
        // they were (m01a's `fp7_attacker_recloak` cloaks its attackers 1,
        // 3, 2). The effects' order decides their random numbers.
        let mut edges = Vec::new();
        for (&(h, id), w) in &mut self.wrappers {
            let EquipFxWrapper::Cloak { host, active } = w else {
                continue;
            };
            let Some((now, EquipKind::Cloak(cloak))) =
                item(cx.world, h, id).map(|e| (e.active, &e.kind))
            else {
                continue;
            };
            if now == *active {
                continue;
            }
            *active = now;
            edges.push((cloak.switched, h, id, *host, now));
        }
        edges.sort_by_key(|&(switched, ..)| switched);
        for (_, h, id, host, now) in edges {
            cloak_edge(cx, h, id, host, now);
        }
        self.hear_damage(None, cx);
        for (&(h, id), w) in &mut self.wrappers {
            tractor_events(cx, h, id, w, &mut self.beams_started);
        }
        for (&(h, id), w) in &mut self.wrappers {
            if let EquipFxWrapper::Engine {
                host,
                nozzles,
                fx_throttle,
                destroyed,
                sounds,
            } = w
            {
                engine_events(cx, h, id, *host, nozzles, destroyed, sounds);
                engine_sound_events(cx, h, id, *host, sounds);
                let old = *fx_throttle;
                update_engine(cx, h, id, nozzles, fx_throttle);
                update_engine_sound(cx, h, id, sounds, old, *fx_throttle);
            }
        }
        for (&(h, id), w) in &self.wrappers {
            let EquipFxWrapper::AttachedFx {
                companion: Some(companion),
                ..
            } = w
            else {
                continue;
            };
            let Some(particle) = companion.particle else {
                continue;
            };
            let Some(equip) = item(cx.world, h, id) else {
                continue;
            };
            if equip.is_destroyed() {
                continue;
            }
            let use_throttle = matches!(
                cx.cli.equipment(equip.arch_id),
                Some(EqCompanion::AttachedFx {
                    use_throttle: true,
                    ..
                })
            );
            let throttle = cx
                .world
                .get(h)
                .and_then(|o| o.as_ship())
                .map(|s| s.flight.throttle);
            if let (true, Some(throttle)) = (use_throttle, throttle)
                && let Some(p) = cx.effects.particles.get_mut(particle)
            {
                p.set_intensity(throttle, cx.fx);
            }
        }
    }
}

impl EquipFx {
    /// The tractors whose beam is on, the last started first (the order of
    /// the effects' bucket).
    #[must_use]
    pub fn beams(&self) -> Vec<(ObjHandle, SubObjId)> {
        let mut on: Vec<_> = self
            .wrappers
            .iter()
            .filter_map(|(&key, w)| match w {
                EquipFxWrapper::Tractor { beam: Some(at), .. } => Some((*at, key)),
                _ => None,
            })
            .collect();
        on.sort_by_key(|&(at, _)| std::cmp::Reverse(at));
        on.into_iter().map(|(_, key)| key).collect()
    }
}

/// The kinds of item this module wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    AttachedFx,
    InternalFx,
    Thruster,
    Engine,
    Cloak,
    Shield,
    ShieldGenerator,
    Launcher,
    Tractor,
}

/// What a wrapper follows of its shield item.
#[derive(Clone, Copy, Default)]
struct ShieldNow {
    /// The dominant generator.
    generator: Option<u32>,
    /// `offline_end_time`.
    offline_end: f64,
    /// The online flag.
    online: bool,
    /// `IsActive`.
    active: bool,
}

/// The shield item's state now.
fn shield_state(cx: &EquipFxCx<'_>, h: ObjHandle, id: SubObjId) -> Option<ShieldNow> {
    let equip = item(cx.world, h, id)?;
    match &equip.kind {
        EquipKind::Shield(s) => Some(ShieldNow {
            generator: s.dominant.map(|(g, _)| g),
            offline_end: s.offline_end_time,
            online: s.online,
            active: equip.active,
        }),
        _ => None,
    }
}

/// `GetPlayerObjRW()` is the host (a pointer compare).
fn host_is_player(cx: &EquipFxCx<'_>, h: ObjHandle) -> bool {
    cx.world.get(h).is_some_and(|o| o.simple.id == cx.player_id)
}

/// `CliEquipHostIsLivePlayer`: the player's host, not dead, with hit points
/// left.
fn host_is_live_player(cx: &EquipFxCx<'_>, h: ObjHandle) -> bool {
    cx.world
        .get(h)
        .is_some_and(|o| o.simple.id == cx.player_id && !o.dead && o.simple.hit_pts > 0.0)
}

/// `NnVoiceEnqueue(CreateID(line), 0)`.
fn voice(cx: &mut EquipFxCx<'_>, line: &[u8]) {
    cx.voices.push((neuron_core::id::create_id(line), false));
}

/// The line of a launcher's end (`FCliGunFx::notify`: a turret by
/// `auto_turret`, a launcher by its munition's seeker, else a gun;
/// `FCliMineDropperFx::notify`, `FCliCmDropperFx::notify`).
fn launcher_line(cx: &EquipFxCx<'_>, h: ObjHandle, id: SubObjId) -> &'static [u8] {
    match item(cx.world, h, id).map(|e| &e.kind) {
        Some(EquipKind::MineDropper(_)) => b"mine_dropper_destroyed",
        Some(EquipKind::CmDropper(_)) => b"countermeasure_dropper_destroyed",
        Some(EquipKind::Gun(g)) if g.auto_turret => b"turret_destroyed",
        Some(EquipKind::Gun(g)) if g.launcher.projectile.is_some_and(|p| p.seeker != 0) => {
            b"launcher_destroyed"
        }
        _ => b"gun_destroyed",
    }
}

/// `EquipDestroying` of a shield generator (`FCliShieldGenEquipFx::notify`),
/// of a launcher ([`launcher_line`]) and of a thruster
/// (`FCliThrusterEquipFx::notify`), once: the live player's line, and the
/// thruster's exhaust out of its host's list.
fn destroyed_events(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId, w: &mut EquipFxWrapper) {
    let (line, seen, exhaust) = match w {
        EquipFxWrapper::ShieldGenerator { destroyed } => {
            (b"shield_destroyed".as_slice(), destroyed, None)
        }
        EquipFxWrapper::Launcher { destroyed } => (launcher_line(cx, h, id), destroyed, None),
        EquipFxWrapper::Thruster {
            companion,
            host,
            destroyed,
            ..
        } => (
            b"thruster_destroyed".as_slice(),
            destroyed,
            Some((companion, *host)),
        ),
        _ => return,
    };
    if *seen || !item(cx.world, h, id).is_some_and(|e| e.is_destroyed()) {
        return;
    }
    *seen = true;
    if host_is_live_player(cx, h) {
        voice(cx, line);
    }
    if let Some((companion, host)) = exhaust
        && let Some(mut companion) = companion.take()
    {
        remove_from_host(cx, host, &mut companion);
    }
}

/// `FCliAttachedFxEquipFx::notify(EquipDestroying)`: the effect out of the
/// host's list, for an item destroyed or one whose hardpoint's part came off
/// (`CEAttachedFX::NotifyArchGroupDestroyed`, PT133).
fn attached_fx_events(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId, w: &mut EquipFxWrapper) {
    let EquipFxWrapper::AttachedFx { companion, host } = w else {
        return;
    };
    let gone = item(cx.world, h, id).is_some_and(|e| {
        e.is_destroyed() || e.mount.as_ref().is_some_and(|mount| !mount.connected)
    });
    if gone && let Some(mut companion) = companion.take() {
        remove_from_host(cx, *host, &mut companion);
    }
}

/// `CliEffectListRemove` of a wrapper's companion from its host's list.
fn remove_from_host(cx: &mut EquipFxCx<'_>, host: u32, companion: &mut Companion) {
    let objects_host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let fx = &mut *cx.fx;
    let removed = cx.effects.with_object_list(host, |effects, list| {
        list.remove(companion, effects, &objects_host, fx)
    });
    if !removed {
        companion.clear(cx.effects, cx.fx);
    }
}

/// `FCliShieldEquipFx::LoadSounds`: the generator companion's collapse
/// and rebuilt sounds, each named one looked up and acquired.
fn shield_sounds(cx: &mut EquipFxCx<'_>, generator: Option<u32>) -> (Option<u32>, Option<u32>) {
    let Some(EqCompanion::ShieldGenerator {
        collapse_sound,
        rebuilt_sound,
        ..
    }) = generator.and_then(|g| cx.cli.equipment(g))
    else {
        return (None, None);
    };
    let (collapse, rebuilt) = (*collapse_sound, *rebuilt_sound);
    let mut load = |sound: u32| (sound != 0 && cx.fx.preload(sound)).then_some(sound);
    (load(collapse), load(rebuilt))
}

/// `CliShieldEquipFxConstruct`: the wrapper with its sounds loaded, and
/// the item's state as it is now (D1417: what came before is not heard).
fn shield(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId) -> EquipFxWrapper {
    let ShieldNow {
        generator,
        offline_end,
        online,
        active,
    } = shield_state(cx, h, id).unwrap_or_default();
    let (collapse_sound, rebuilt_sound) = shield_sounds(cx, generator);
    EquipFxWrapper::Shield {
        generator,
        collapse_sound,
        rebuilt_sound,
        offline_end,
        online,
        active,
    }
}

/// `CliShieldWorldFrame`: the world frame of the shield's root part
/// (`GetRootIndex`, `GetInstanceTransform`; the identity without one).
fn shield_world_frame(cx: &EquipFxCx<'_>, h: ObjHandle, id: SubObjId) -> Transform {
    let root = item(cx.world, h, id)
        .and_then(|e| e.attached.as_ref())
        .and_then(|a| a.attachment.as_ref())
        .and_then(game_sim::equip::Attachment::root_instance);
    cx.world.scene().instance_transform(root)
}

/// `FCliShieldEquipFx::notify` as the frame sees the item (D1417):
/// `EquipActivating` and `EquipDeactivating` (the active flag's edges)
/// voice `shield_activated` and, off a launch, `shield_deactivated` for
/// the player (the cargo bay's doors switch the shields);
/// `ShieldGeneratorSetChanged` (a new dominant generator) releases and
/// reloads the sounds; `ShieldWentOffline` (the `offline_end_time` moved
/// on) on a host not dead voices `nnv_shield_failed` for the live player,
/// starts the companion's `collapse_particle` in the world at the shield's
/// frame with the host's velocity and plays the collapse sound there;
/// `ShieldCanReactivate` (the online flag rose with the shield switched on
/// all along) voices `shield_restored` for the live player;
/// `ShieldOfflineStateChanged(true)` (the online flag rose) plays the
/// rebuilt sound there.
fn shield_events(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId, w: &mut EquipFxWrapper) {
    let EquipFxWrapper::Shield {
        generator,
        collapse_sound,
        rebuilt_sound,
        offline_end,
        online,
        active,
    } = w
    else {
        return;
    };
    let Some(now) = shield_state(cx, h, id) else {
        return;
    };
    let (now_generator, now_offline_end) = (now.generator, now.offline_end);
    let was_active = std::mem::replace(active, now.active);
    if now.active != was_active && host_is_player(cx, h) {
        if now.active {
            voice(cx, b"shield_activated");
        } else if !cx.world.is_launching(h) {
            voice(cx, b"shield_deactivated");
        }
    }
    // `RemGen` tells of a new dominant generator, not of the last one's end.
    if now_generator.is_some() && now_generator != *generator {
        for sound in [collapse_sound.take(), rebuilt_sound.take()]
            .into_iter()
            .flatten()
        {
            cx.fx.release_arch(sound);
        }
        *generator = now_generator;
        (*collapse_sound, *rebuilt_sound) = shield_sounds(cx, now_generator);
    }
    let went_offline = now_offline_end > *offline_end;
    *offline_end = now_offline_end;
    if went_offline && let Some(o) = cx.world.get(h).filter(|o| !o.dead) {
        let live_player =
            o.simple.id == cx.player_id && o.simple.hit_pts > 0.0 && o.as_ship().is_some();
        if live_player {
            cx.voices
                .push((neuron_core::id::create_id(b"nnv_shield_failed"), false));
        }
        let frame = shield_world_frame(cx, h, id);
        // `CliShieldGenCompanion`: the shield's dominant generator now, none
        // for a shield that went offline with its last one.
        let particle = match now_generator.and_then(|g| cx.cli.equipment(g)) {
            Some(EqCompanion::ShieldGenerator {
                collapse_particle, ..
            }) => *collapse_particle,
            _ => 0,
        };
        let velocity = cx.world.velocity(h);
        if let Some(arch) = (particle != 0).then(|| cx.db.find(particle)).flatten() {
            let host = ObjectEffects {
                objects: cx.objects,
                view: cx.world,
                lod: None,
                fields: None,
            };
            let _ = create_one_shot(
                cx.effects,
                cx.db,
                arch,
                Placement::World {
                    local: frame,
                    velocity,
                },
                None,
                cx.options,
                false,
                &host,
                cx.fx,
            );
        }
        if let Some(sound) = *collapse_sound {
            let _ = cx.fx.play_positioned(sound, frame.translation.to_words());
        }
    }
    let rose = now.online && !*online;
    *online = now.online;
    if rose && was_active && host_is_live_player(cx, h) {
        voice(cx, b"shield_restored");
    }
    if rose && let Some(sound) = *rebuilt_sound {
        let frame = shield_world_frame(cx, h, id);
        let _ = cx.fx.play_positioned(sound, frame.translation.to_words());
    }
}

/// `CliTractorEquipFxConstruct`: the wrapper with its complete sound looked
/// up and acquired. The reference has made it before its tractor can switch
/// on; a tractor found on gets its beam in the next update.
fn tractor(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId, watch: u32) -> EquipFxWrapper {
    let equip = item(cx.world, h, id);
    let sound = match equip.and_then(|e| cx.cli.equipment(e.arch_id)) {
        Some(EqCompanion::Tractor { complete_sound, .. }) => *complete_sound,
        _ => 0,
    };
    EquipFxWrapper::Tractor {
        host: watch,
        active: false,
        destroyed: equip.is_some_and(|e| e.is_destroyed()),
        beam: None,
        operating: None,
        complete_sound: (sound != 0 && cx.fx.preload(sound)).then_some(sound),
    }
}

/// `FCliTractorEquipFx::notify` as the frame sees the item (D1417):
/// `EquipActivating` starts the beam and the companion's
/// `operating_effect` on the host at its root; `EquipDeactivating` plays
/// the complete sound at the beam's source and ends both;
/// `EquipDestroying` only ends both.
fn tractor_events(
    cx: &mut EquipFxCx<'_>,
    h: ObjHandle,
    id: SubObjId,
    w: &mut EquipFxWrapper,
    started: &mut u64,
) {
    let EquipFxWrapper::Tractor {
        host,
        active,
        destroyed,
        beam,
        operating,
        complete_sound,
    } = w
    else {
        return;
    };
    let Some((now, gone, arch)) =
        item(cx.world, h, id).map(|e| (e.active, e.is_destroyed(), e.arch_id))
    else {
        return;
    };
    let was = std::mem::replace(active, now);
    let ended = gone && !std::mem::replace(destroyed, gone);
    if now && !was && !gone {
        *started += 1;
        *beam = Some(*started);
        let effect = match cx.cli.equipment(arch) {
            Some(EqCompanion::Tractor {
                operating_effect, ..
            }) => *operating_effect,
            _ => 0,
        };
        if effect != 0 {
            // `GetIndex` of the host.
            let root = cx
                .world
                .get(h)
                .and_then(|o| o.engine.instance)
                .and_then(|i| i32::try_from(i.index()).ok())
                .unwrap_or(-1);
            *operating = spawn_on_host(cx, effect, *host, root, Transform::IDENTITY);
        }
    }
    let off = was && !now;
    if off
        && let Some(sound) = *complete_sound
        && let Some(source) = cx.world.tractor_source_pos(h, id)
    {
        let _ = cx.fx.play_positioned(sound, source.to_words());
    }
    if off || ended {
        *beam = None;
        if let Some(mut companion) = operating.take() {
            remove_from_host(cx, *host, &mut companion);
        }
    }
}

/// `FCliCloakEquipFx::notify`: on `EquipActivating` (the cloak engages)
/// its `cloakout_fx` as a one-shot on the host at the device's root
/// (`GetRootIndex`) with an identity frame; on `EquipDeactivating` its
/// `cloakin_fx` as a world one-shot at the host's frame with the host's
/// velocity. (The instance value the deactivation removes is the space
/// scene's, which stores and clears it with the cloak.)
fn cloak_edge(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId, watch: u32, active: bool) {
    let Some(equip) = item(cx.world, h, id) else {
        return;
    };
    let fx_ids = match cx
        .world
        .data()
        .archetypes
        .equipment
        .get(&equip.arch_id)
        .map(|a| &a.kind)
    {
        Some(game_sim::data::archetype::equipment::EquipmentKind::CloakingDevice {
            cloakin_fx,
            cloakout_fx,
            ..
        }) => (*cloakin_fx, *cloakout_fx),
        _ => return,
    };
    if active {
        let root = equip
            .attached
            .as_ref()
            .and_then(|a| a.attachment.as_ref())
            .and_then(game_sim::equip::Attachment::root_instance)
            .and_then(|i| i32::try_from(i.index()).ok())
            .unwrap_or(-1);
        if fx_ids.1 != 0 {
            let _ = spawn_on_host(cx, fx_ids.1, watch, root, Transform::IDENTITY);
        }
        return;
    }
    let Some(arch) = (fx_ids.0 != 0).then(|| cx.db.find(fx_ids.0)).flatten() else {
        return;
    };
    let Some(o) = cx.world.get(h) else {
        return;
    };
    let (orientation, position) = (o.engine.orientation, o.engine.position);
    let velocity = cx.world.velocity(h);
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let _ = create_one_shot(
        cx.effects,
        cx.db,
        arch,
        Placement::World {
            local: Transform::new(orientation, position),
            velocity,
        },
        None,
        cx.options,
        false,
        &host,
        cx.fx,
    );
}

/// `CliThrusterEquipFxConstruct`: with `hp_particles` and `particles`
/// named, the hardpoint looked up under the item's root
/// (`FindHardpoint_PS`; a miss is reported) and the exhaust effect started
/// there on the host, into the host's effect list and the wrapper's
/// companion.
fn thruster(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId, watch: u32) -> EquipFxWrapper {
    let active = item(cx.world, h, id).is_some_and(|e| e.active);
    let mut wrapper = EquipFxWrapper::Thruster {
        companion: None,
        host: watch,
        active,
        destroyed: item(cx.world, h, id).is_some_and(|e| e.is_destroyed()),
    };
    let Some(equip) = item(cx.world, h, id) else {
        return wrapper;
    };
    let (particles, hp) = match cx.cli.equipment(equip.arch_id) {
        Some(EqCompanion::Thruster {
            particles,
            hp_particles,
        }) => (*particles, hp_particles.clone()),
        _ => (0, Vec::new()),
    };
    if hp.is_empty() || particles == 0 {
        return wrapper;
    }
    let root = equip
        .attached
        .as_ref()
        .and_then(|a| a.attachment.as_ref())
        .and_then(game_sim::equip::Attachment::root_instance);
    let Some((found, local)) = cx.world.find_hardpoint_ps(root, &hp) else {
        neuron_core::diag::dump(
            neuron_core::diag::DumpFlags::WARNING,
            &format!(
                "Client\\Space\\CliThruster.cpp(44) : *** WARNING: Thruster hardpoint not found: {}\n",
                String::from_utf8_lossy(&hp)
            ),
        );
        return wrapper;
    };
    let engine_index = i32::try_from(found.index()).unwrap_or(-1);
    if let EquipFxWrapper::Thruster { companion, .. } = &mut wrapper {
        *companion = spawn_on_host(cx, particles, watch, engine_index, local);
    }
    wrapper
}

/// `FCliEngineEquipFx`'s construction (`CliEngineAttachExhaustEffects`):
/// with the engine companion's `flame_effect`, or its cruise effect
/// (`trail_effect` on another's engine, `trail_effect_player` on the
/// player's), one slot per nozzle whose sub-object is known
/// (`GetHardpointOffset_NS`), each effect started on the host's part
/// where the nozzle's hardpoint is, at the hardpoint's frame.
fn engine(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId, watch: u32) -> EquipFxWrapper {
    let mut nozzles = Vec::new();
    let mut sounds = crate::engine_sound::EngineSounds::default();
    let wrapper = |nozzles, sounds| EquipFxWrapper::Engine {
        host: watch,
        nozzles,
        fx_throttle: 0.0,
        destroyed: false,
        sounds,
    };
    let Some(equip) = item(cx.world, h, id) else {
        return wrapper(nozzles, sounds);
    };
    let Some(EqCompanion::Engine(companion)) = cx.cli.equipment(equip.arch_id) else {
        return wrapper(nozzles, sounds);
    };
    // The ship's speed at full engine throttle (`get_speed(1, engine)`, the
    // thrusters' with `[AUDIO]` at 2).
    {
        use game_sim::ai::world::{AiWorld, ThrustEquipType};
        let kind = if cx.audio == 2 {
            ThrustEquipType::Thrusters
        } else {
            ThrustEquipType::Engine
        };
        sounds.cruise_speed = cx.world.motion(h).map_or(0.0, |m| m.speed(1.0, kind));
    }
    sounds.active = equip.active;
    if let game_sim::equip::EquipKind::Engine(state) = &equip.kind {
        let at = nozzle_average(cx, h, state);
        let instance = cx.world.get(h).and_then(|o| o.engine.instance);
        sounds.init(cx.fx, companion, state, at, instance);
        sounds.cruise_state = 0;
        sounds.seen_cruise = crate::engine_sound::cruise_state(state, 0).unwrap_or(0);
    }
    let flame = companion.flame_effect;
    let player = cx.world.get(h).is_some_and(|o| o.simple.id == cx.player_id);
    let cruise = if player {
        companion.trail_effect_player
    } else {
        companion.trail_effect
    };
    if flame == 0 && cruise == 0 {
        return wrapper(nozzles, sounds);
    }
    let game_sim::equip::EquipKind::Engine(state) = &equip.kind else {
        return wrapper(nozzles, sounds);
    };
    for (sub_obj_id, part, local) in nozzle_parts(state) {
        let flame = (flame != 0)
            .then(|| spawn_on_host_in(cx, flame, watch, part, local, false))
            .flatten();
        let cruise = (cruise != 0)
            .then(|| spawn_on_host_in(cx, cruise, watch, part, local, false))
            .flatten();
        // An NPC's `trail_effect` is the 0x90 cruise effect
        // (`ParticleEffectCreateCruise`, its intensity 1.0); the player's
        // `trail_effect_player` a plain one (D1435).
        if !player
            && let Some(id) = cruise.and_then(|c| c.particle)
            && let Some(p) = cx.effects.particles.get_mut(id)
        {
            p.cruise = Some(1.0);
        }
        nozzles.push(EngineNozzleFx {
            sub_obj_id,
            flame,
            cruise,
        });
    }
    wrapper(nozzles, sounds)
}

/// `FCliEngineEquipFx::notify`'s events as the frame sees them (D1417).
/// `EquipDestroying` (the item reads destroyed, once): every nozzle's
/// flame and cruise effect killed and released, the slots cleared, and on
/// the live player's ship (not dead, its hit points above 0) the
/// `engine_destroyed` line voiced. Event 0xd (a nozzle the engine no
/// longer has, its group destroyed): that slot's effects killed and
/// released.
fn engine_events(
    cx: &mut EquipFxCx<'_>,
    h: ObjHandle,
    id: SubObjId,
    host: u32,
    nozzles: &mut Vec<EngineNozzleFx>,
    destroyed: &mut bool,
    sounds: &mut crate::engine_sound::EngineSounds,
) {
    let Some(equip) = item(cx.world, h, id) else {
        return;
    };
    let _ = host;
    let kill = |slot: EngineNozzleFx, cx: &mut EquipFxCx<'_>| kill_nozzle(slot, cx);
    if equip.is_destroyed() {
        if *destroyed {
            return;
        }
        *destroyed = true;
        for slot in std::mem::take(nozzles) {
            kill(slot, cx);
        }
        sounds.release(cx.fx);
        let live_player = cx
            .world
            .get(h)
            .is_some_and(|o| o.simple.id == cx.player_id && !o.dead && o.simple.hit_pts > 0.0);
        if live_player {
            cx.voices
                .push((neuron_core::id::create_id(b"engine_destroyed"), false));
        }
        return;
    }
    let game_sim::equip::EquipKind::Engine(state) = &equip.kind else {
        return;
    };
    let lost: Vec<usize> = nozzles
        .iter()
        .enumerate()
        .filter(|(_, slot)| {
            !state
                .nozzles
                .iter()
                .any(|n| n.sub_obj_id == slot.sub_obj_id)
        })
        .map(|(i, _)| i)
        .collect();
    let any_lost = !lost.is_empty();
    for i in lost.into_iter().rev() {
        let slot = nozzles.remove(i);
        kill(slot, cx);
    }
    // `CliEngineRepositionSounds` after the lost nozzles' effects.
    if any_lost {
        let (at, count) = nozzle_sum(cx, h, state);
        let instance = cx.world.get(h).and_then(|o| o.engine.instance);
        sounds.reposition(
            cx.fx,
            crate::engine_sound::average(at, count),
            count == 0,
            state.arch.indestructible,
            instance,
        );
    }
}

/// The nozzles the engine still has, summed in the host's frame
/// ([`crate::engine_sound::nozzle_sum`]) with their count.
fn nozzle_sum(
    cx: &EquipFxCx<'_>,
    h: ObjHandle,
    state: &game_sim::equip::flight::EngineState,
) -> ([f32; 3], usize) {
    use neuron_client::render::effects::set::EffectHost;
    let Some(o) = cx.world.get(h) else {
        return ([0.0; 3], 0);
    };
    let host = Transform::new(o.engine.orientation, o.engine.position);
    let effects = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    crate::engine_sound::nozzle_sum(
        &host,
        state.nozzles.iter().filter(|n| n.sub_obj_id != 0).map(|n| {
            let part = n
                .instance
                .and_then(|i| i32::try_from(i.index()).ok())
                .unwrap_or(-1);
            (
                effects.instance_transform(part),
                Transform::new(n.orientation, n.position),
            )
        }),
    )
}

/// `CliEngineSoundInit`'s point: the nozzles' average, or `None` when no
/// nozzle resolved and the engine is not indestructible.
fn nozzle_average(
    cx: &EquipFxCx<'_>,
    h: ObjHandle,
    state: &game_sim::equip::flight::EngineState,
) -> Option<[f32; 3]> {
    let (sum, count) = nozzle_sum(cx, h, state);
    if count == 0 && !state.arch.indestructible {
        return None;
    }
    Some(crate::engine_sound::average(sum, count))
}

/// The engine's `EquipActivating`, `EquipDeactivating` and
/// `EngineCruiseStateChanged` as the frame sees them (D1417): the active
/// flag's edges (`CliEngineSetActiveSounds`) and the cruise state's
/// changes (`CliEngineSetCruiseState`: the sounds, and at a disruption the
/// companion's `cruise_disrupt_effect` once on each of the engine's
/// nozzles).
fn engine_sound_events(
    cx: &mut EquipFxCx<'_>,
    h: ObjHandle,
    id: SubObjId,
    watch: u32,
    sounds: &mut crate::engine_sound::EngineSounds,
) {
    let Some(equip) = item(cx.world, h, id) else {
        return;
    };
    if equip.is_destroyed() {
        return;
    }
    if equip.active != sounds.active {
        sounds.active = equip.active;
        sounds.set_active(cx.fx, !equip.active);
    }
    let game_sim::equip::EquipKind::Engine(state) = &equip.kind else {
        return;
    };
    if let Some(now) = crate::engine_sound::cruise_state(state, sounds.seen_cruise) {
        sounds.seen_cruise = now;
        let effect = match cx.cli.equipment(equip.arch_id) {
            Some(EqCompanion::Engine(c)) if now == CRUISE_DISRUPTED => c.cruise_disrupt_effect,
            _ => 0,
        };
        let nozzles = if effect == 0 {
            Vec::new()
        } else {
            nozzle_parts(state)
        };
        sounds.set_cruise_state(cx.fx, now);
        for (_, part, local) in nozzles {
            let _ = spawn_on_host(cx, effect, watch, part, local);
        }
    }
}

/// `EngineCruiseStateChanged`'s state of a disrupted cruise.
const CRUISE_DISRUPTED: i32 = 1;

/// The engine's nozzles whose hardpoint resolved
/// (`ExhaustNozzleInfo::GetHardpointOffset_NS`): each one's carrier, part
/// and frame on it.
fn nozzle_parts(state: &game_sim::equip::flight::EngineState) -> Vec<(SubObjId, i32, Transform)> {
    state
        .nozzles
        .iter()
        .filter(|n| n.sub_obj_id != 0)
        .map(|n| {
            let part = n
                .instance
                .and_then(|i| i32::try_from(i.index()).ok())
                .unwrap_or(-1);
            (
                n.sub_obj_id,
                part,
                Transform::new(n.orientation, n.position),
            )
        })
        .collect()
}

/// `FCliEngineEquipFx::Update`'s sound half: the steady time (counted up
/// while the exhaust's throttle holds, reset when it moves), then
/// `UpdateSound(new throttle, dt)`.
fn update_engine_sound(
    cx: &mut EquipFxCx<'_>,
    h: ObjHandle,
    id: SubObjId,
    sounds: &mut crate::engine_sound::EngineSounds,
    old: f32,
    new: f32,
) {
    let Some(equip) = item(cx.world, h, id) else {
        return;
    };
    let game_sim::equip::EquipKind::Engine(state) = &equip.kind else {
        return;
    };
    sounds.throttle_steady = if new == old {
        (f64::from(cx.dt) + f64::from(sounds.throttle_steady)) as f32
    } else {
        0.0
    };
    let Some(EqCompanion::Engine(companion)) = cx.cli.equipment(equip.arch_id) else {
        return;
    };
    let Some(o) = cx.world.get(h) else {
        return;
    };
    let v = cx.world.velocity(h);
    let speed = (f64::from(v.x) * f64::from(v.x)
        + f64::from(v.y) * f64::from(v.y)
        + f64::from(v.z) * f64::from(v.z))
    .sqrt();
    let in_lane = o.as_ship().is_some_and(|s| s.using_tradelane);
    let frame = crate::engine_sound::SoundFrame {
        engine: state,
        active: equip.active,
        companion,
        speed,
        in_lane,
        audio: cx.audio,
        consts: &cx.world.data().constants.engine,
    };
    sounds.update(cx.fx, &frame, new, cx.dt);
}

/// `FCliEngineEquipFx::Update`'s exhaust: the target throttle (0 with the
/// engine off, 1 in cruise, else the ship's throttle), the exhaust's
/// throttle stepped toward it by at most `dt * MAX_DELTA_FX_THROTTLE`, and
/// every nozzle's flame and cruise effect at the intensity
/// (`throttle * MAX_ENGINE_FX_THROTTLE`, in cruise blended toward 1 over
/// the charge time), floored at 0.
fn update_engine(
    cx: &mut EquipFxCx<'_>,
    h: ObjHandle,
    id: SubObjId,
    nozzles: &[EngineNozzleFx],
    fx_throttle: &mut f32,
) {
    let Some(equip) = item(cx.world, h, id) else {
        return;
    };
    let game_sim::equip::EquipKind::Engine(state) = &equip.kind else {
        return;
    };
    let consts = &cx.world.data().constants.engine;
    let ship_throttle = cx
        .world
        .get(h)
        .and_then(|o| o.as_ship())
        .map_or(0.0, |s| s.flight.throttle);
    let target = if !equip.active {
        0.0
    } else if state.cruise_active {
        1.0
    } else {
        f64::from(ship_throttle)
    };
    let dt = f64::from(cx.dt);
    let diff = ((target - f64::from(*fx_throttle)) * dt) as f32;
    let step_x87 = dt * f64::from(consts.max_delta_fx_throttle);
    let step = step_x87 as f32;
    let new = if step_x87 > f64::from(diff.abs()) {
        target as f32
    } else if diff > 0.0 {
        (f64::from(step) + f64::from(*fx_throttle)) as f32
    } else {
        (f64::from(*fx_throttle) - f64::from(step)) as f32
    };
    let max_fx = f64::from(consts.max_engine_fx_throttle);
    let intensity = if state.cruise_active && state.cruise_charge_elapsed > 0.0 {
        let charge = state.arch.cruise_charge_time;
        if charge > 0.0 {
            (f64::from(new) * max_fx
                + (f64::from(state.cruise_charge_elapsed) / f64::from(charge)) * (1.0 - max_fx))
                as f32
        } else {
            new
        }
    } else {
        (f64::from(new) * max_fx) as f32
    };
    let value = if intensity > 0.0 { intensity } else { 0.0 };
    for slot in nozzles {
        for companion in [slot.flame, slot.cruise].into_iter().flatten() {
            if let Some(p) = companion
                .particle
                .and_then(|pid| cx.effects.particles.get_mut(pid))
            {
                p.set_intensity(value, cx.fx);
            }
        }
    }
    *fx_throttle = new;
}

/// `CliCreateEffectOneShot(FindEffectArch(id), host, part, local,
/// companion)`: the effect on the host's part, into the host's effect
/// list; the companion when one was made.
pub(crate) fn spawn_on_host(
    cx: &mut EquipFxCx<'_>,
    effect: u32,
    watch: u32,
    engine_index: i32,
    local: Transform,
) -> Option<Companion> {
    spawn_on_host_in(cx, effect, watch, engine_index, local, true)
}

/// [`spawn_on_host`], into the host's effect list only `in_list`: an
/// engine nozzle's flame and cruise effects are made, attached and
/// started on their own (`ParticleEffectCreate`, `ParticleEffectAttach`,
/// slot 0; `client_equip_fx.cpp:1765-1797`) and kept in the nozzle's
/// slot alone, so `GameobjSweepEffectList` never reaches them.
fn spawn_on_host_in(
    cx: &mut EquipFxCx<'_>,
    effect: u32,
    watch: u32,
    engine_index: i32,
    local: Transform,
    in_list: bool,
) -> Option<Companion> {
    let arch = cx.db.find(effect)?;
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let (db, options, fx) = (cx.db, cx.options, &mut *cx.fx);
    let placement = Placement::Attached {
        owner: Some(watch),
        engine_index,
        local,
    };
    if !in_list {
        return create_one_shot(
            cx.effects, db, arch, placement, None, options, true, &host, fx,
        )
        .flatten();
    }
    cx.effects
        .with_object_list(watch, |effects, list| {
            create_one_shot(
                effects,
                db,
                arch,
                placement,
                Some(list),
                options,
                true,
                &host,
                fx,
            )
        })
        .flatten()
}

/// The host's item `id`.
pub(crate) fn item(world: &World, h: ObjHandle, id: SubObjId) -> Option<&game_sim::equip::Equip> {
    world.get(h)?.equipped.as_deref()?.equipment.by_id(id)
}

/// `FCliAttachedFxEquipFx`'s constructor: with `particles` named, the
/// effect (`CliCreateEffectOneShot`) on the host at the item's parent
/// connector (`GetParentConnector(false)`), the hardpoint's frame as the
/// local one, into the host's effect list and the wrapper's companion.
fn attached_fx(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId, watch: u32) -> EquipFxWrapper {
    let mut wrapper = EquipFxWrapper::AttachedFx {
        companion: None,
        host: watch,
    };
    let Some(equip) = item(cx.world, h, id) else {
        return wrapper;
    };
    let particles = match cx.cli.equipment(equip.arch_id) {
        Some(EqCompanion::AttachedFx { particles, .. }) => *particles,
        _ => 0,
    };
    if particles == 0 {
        return wrapper;
    }
    let mount = equip.mount.clone().unwrap_or_default();
    let local = Transform::new(mount.orientation, mount.position);
    let engine_index = mount
        .instance
        .and_then(|i| i32::try_from(i.index()).ok())
        .unwrap_or(-1);
    if let EquipFxWrapper::AttachedFx { companion, .. } = &mut wrapper {
        *companion = spawn_on_host(cx, particles, watch, engine_index, local);
    }
    wrapper
}

/// `CliInternalFxEquipFxConstruct`: with a known `use_sound`, a looping
/// 3D voice posed on the host's instance with an identity frame, started.
fn internal_fx(cx: &mut EquipFxCx<'_>, h: ObjHandle, id: SubObjId) -> EquipFxWrapper {
    let mut voice = None;
    let sound = item(cx.world, h, id)
        .and_then(|e| match cx.cli.equipment(e.arch_id) {
            Some(EqCompanion::InternalFx { use_sound, .. }) => Some(*use_sound),
            _ => None,
        })
        .unwrap_or(0);
    if sound != 0
        && cx.fx.is_known(sound)
        && let Some(v) = cx.fx.create_source_3d()
    {
        cx.fx.set_looping(v, true);
        let instance = cx.world.get(h).and_then(|o| o.engine.instance);
        cx.fx.set_pose(v, instance, &Transform::IDENTITY.to_words());
        cx.fx.start(v, sound, 0);
        voice = Some(v);
    }
    EquipFxWrapper::InternalFx { voice }
}

/// A nozzle's flame, then its cruise effect, killed (`CliEngineKillParticle`,
/// slot 1) and released; they are in no effect list. The reference's
/// `~FCliEngineEquipFx` runs before its host's base destructor, with the
/// host still there; when the port ends the wrapper after the host went,
/// an effect still on its instance is first put in the world where the
/// last walk saw it, as the host's list's effects are (D1416).
fn kill_nozzle(slot: EngineNozzleFx, cx: &mut EquipFxCx<'_>) {
    for mut companion in [slot.flame, slot.cruise].into_iter().flatten() {
        let objects_host = ObjectEffects {
            objects: cx.objects,
            view: cx.world,
            lod: None,
            fields: None,
        };
        if let Some(p) = companion
            .particle
            .and_then(|id| cx.effects.particles.get_mut(id))
            && p.base.instance != -1
            && p.base.watch.is_some()
            && !p.base.watching(&objects_host)
        {
            p.base.detach_at_last_world();
        }
        companion.arm_stop(cx.effects, &objects_host, cx.fx);
        companion.clear(cx.effects, cx.fx);
    }
}

/// A wrapper whose item is gone: `notify(EquipDestroying)` then the
/// destructor (only the destructor when the host is gone too). The attached effect leaves the host's list
/// (`CliEffectListRemove`, which stops it) and its companion is cleared;
/// the internal voice is stopped, then stopped and released.
fn end(wrapper: EquipFxWrapper, host_present: bool, cx: &mut EquipFxCx<'_>) {
    match wrapper {
        EquipFxWrapper::AttachedFx {
            companion: Some(mut companion),
            ..
        }
        | EquipFxWrapper::Thruster {
            companion: Some(mut companion),
            ..
        } if !host_present => {
            // The host itself is gone: the destructor alone runs (the
            // host's list is cleared with the host, D1416).
            companion.clear(cx.effects, cx.fx);
        }
        EquipFxWrapper::AttachedFx {
            companion: Some(mut companion),
            host,
        }
        | EquipFxWrapper::Thruster {
            companion: Some(mut companion),
            host,
            ..
        } => {
            remove_from_host(cx, host, &mut companion);
        }
        EquipFxWrapper::AttachedFx {
            companion: None, ..
        }
        | EquipFxWrapper::Thruster {
            companion: None, ..
        } => {}
        EquipFxWrapper::Engine {
            host,
            nozzles,
            mut sounds,
            ..
        } => {
            // The destructor's `CliEngineReleaseSoundEmitters`.
            sounds.release(cx.fx);
            // `~FCliEngineEquipFx`: each nozzle's flame, then its cruise
            // effect, killed (slot 1) and released. They are in no list
            // (`spawn_on_host_in`).
            let _ = (host, host_present);
            for slot in nozzles {
                kill_nozzle(slot, cx);
            }
        }
        // `~FCliCloakEquipFx`'s `RemoveAppearanceInstanceValue` is the
        // space scene's: the value goes with the cloak or the model.
        EquipFxWrapper::Cloak { .. }
        | EquipFxWrapper::ShieldGenerator { .. }
        | EquipFxWrapper::Launcher { .. } => {}
        EquipFxWrapper::Shield {
            collapse_sound,
            rebuilt_sound,
            ..
        } => {
            for sound in [collapse_sound, rebuilt_sound].into_iter().flatten() {
                cx.fx.release_arch(sound);
            }
        }
        // `~FCliTractorEquipFx`: the sound released, the effects' references
        // dropped; the host's list goes with the host.
        EquipFxWrapper::Tractor {
            host,
            operating,
            complete_sound,
            ..
        } => {
            if let Some(sound) = complete_sound {
                cx.fx.release_arch(sound);
            }
            if let Some(mut companion) = operating {
                if host_present {
                    remove_from_host(cx, host, &mut companion);
                } else {
                    companion.clear(cx.effects, cx.fx);
                }
            }
        }
        EquipFxWrapper::InternalFx { voice } => {
            if let Some(v) = voice {
                cx.fx.stop(v);
                cx.fx.stop(v);
                cx.fx.release(v);
            }
        }
    }
}
