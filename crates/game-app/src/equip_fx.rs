//! The client's equipment effects (`client_equip_fx.cpp`; work package
//! P5.6): the wrappers the equip-FX list of a ship or solar holds for its
//! items (`EquippedObjCreateEquipFx`), their per-frame update and their
//! end. The launchers' wrappers are `game-app::weapons_fx`'s.
//!
//! Here so far: the attached-FX item (`FCliAttachedFxEquipFx`: its
//! `particles` effect on the hardpoint, its intensity following a ship's
//! throttle with `use_throttle`), the internal-FX item
//! (`FCliInternalFxEquipFx`: a looping 3D voice on the host playing its
//! `use_sound`) and the thruster (`FCliThrusterEquipFx`: its exhaust on
//! `hp_particles`, at full intensity while the thruster is active). The
//! other wrappers come with later increments.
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
    },
    /// `FCliInternalFxEquipFx` (0x14 bytes).
    InternalFx {
        /// +0x10 the looping voice, when the sound is known.
        voice: Option<SourceKey>,
    },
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
}

/// The equip-FX wrappers of the client's ships and solars, by host and
/// item id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EquipFx {
    /// The wrappers.
    pub wrappers: BTreeMap<(ObjHandle, SubObjId), EquipFxWrapper>,
}

impl EquipFx {
    /// The wrappers follow the equipment (`Slot170`'s rebuild at the
    /// object's creation, a wrapper's `Update` answering false once its
    /// item is gone): every attached-FX and internal-FX item of a
    /// registered ship or solar gets its wrapper, and a wrapper whose item
    /// or host is gone is ended (its `notify(EquipDestroying)` and
    /// destructor).
    pub fn sync(&mut self, cx: &mut EquipFxCx<'_>) {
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
                };
                self.wrappers.insert((h, id), wrapper);
            }
        }
        let gone: Vec<_> = self
            .wrappers
            .keys()
            .filter(|&&(h, id)| item(cx.world, h, id).is_none())
            .copied()
            .collect();
        for key in gone {
            if let Some(w) = self.wrappers.remove(&key) {
                let host_present = cx.world.get(key.0).is_some();
                end(w, host_present, cx);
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

/// The kinds of item this module wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    AttachedFx,
    InternalFx,
    Thruster,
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

/// `CliCreateEffectOneShot(FindEffectArch(id), host, part, local,
/// companion)`: the effect on the host's part, into the host's effect
/// list; the companion when one was made.
fn spawn_on_host(
    cx: &mut EquipFxCx<'_>,
    effect: u32,
    watch: u32,
    engine_index: i32,
    local: Transform,
) -> Option<Companion> {
    let arch = cx.db.find(effect)?;
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let (db, options, fx) = (cx.db, cx.options, &mut *cx.fx);
    cx.effects
        .with_object_list(watch, |effects, list| {
            create_one_shot(
                effects,
                db,
                arch,
                Placement::Attached {
                    owner: Some(watch),
                    engine_index,
                    local,
                },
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
fn item(world: &World, h: ObjHandle, id: SubObjId) -> Option<&game_sim::equip::Equip> {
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
            let objects_host = ObjectEffects {
                objects: cx.objects,
                view: cx.world,
                lod: None,
                fields: None,
            };
            let fx = &mut *cx.fx;
            let removed = cx.effects.with_object_list(host, |effects, list| {
                list.remove(&mut companion, effects, &objects_host, fx)
            });
            if !removed {
                companion.clear(cx.effects, cx.fx);
            }
        }
        EquipFxWrapper::AttachedFx {
            companion: None, ..
        }
        | EquipFxWrapper::Thruster {
            companion: None, ..
        } => {}
        EquipFxWrapper::InternalFx { voice } => {
            if let Some(v) = voice {
                cx.fx.stop(v);
                cx.fx.stop(v);
                cx.fx.release(v);
            }
        }
    }
}
