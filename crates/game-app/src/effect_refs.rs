//! The effect archetypes an object references as it is made (PT286): what
//! its companions' `Load`, its equip-FX wrappers' constructors, its fuses
//! (`Fuse::Load`) and its explosion take with `EffectArchAddRef`, in the
//! reference's order (`client_equip_fx.cpp`'s `EquippedObjRebuildEquipFx`,
//! `client_gameobj.cpp`'s `Slot170`s, `client_cliobj.cpp`'s `Load`s).
//!
//! The first reference of a visual effect loads its `.ale`
//! (`VisEffectArchAddRef`), and of two files that name a node alike the
//! first loaded keeps it, so this order decides how some explosions look.

use std::collections::{BTreeMap, BTreeSet};

use game_sim::data::archetype::ArchetypeDb;
use game_sim::data::archetype::root::Root;
use game_sim::equip::{Equip, EquipKind, types};
use game_sim::object::{ObjHandle, Object, ObjectKind, World};
use neuron_client::render::effects::host::ParticleHost;

use crate::cli_arch::EqCompanion;
use crate::client_fuse::{ClientActionKind, ClientFuseDb};
use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::particle_vis;
use crate::environment::billboards::ClientAsteroidField;
use crate::objects::{ClientObjects, GameobjKey, Made};
use crate::star_system::Preload;
use crate::weapons_fx::WeaponData;

/// The references the client's objects hold.
#[derive(Clone, Debug, Default)]
pub struct EffectRefs {
    /// Each object's effects, until it goes.
    held: BTreeMap<GameobjKey, Vec<u32>>,
    /// Each drifting asteroid's effects, until the world has lost it.
    rocks: BTreeMap<ObjHandle, Vec<u32>>,
    /// The archetypes whose companion is loaded (`CliObjFlagSlot12Done`);
    /// their references stay.
    companions: BTreeSet<u32>,
}

/// What the references read.
pub struct RefsCx<'a> {
    /// The session's world.
    pub world: &'a World,
    /// The client's archetypes.
    pub data: &'a WeaponData,
}

impl EffectRefs {
    /// The objects made since the last call reference their effects, in the
    /// order they were made; those gone since release theirs.
    pub fn follow(
        &mut self,
        objects: &mut ClientObjects,
        cx: &RefsCx<'_>,
        fx: &mut dyn ParticleHost,
    ) {
        for made in objects.take_made() {
            self.made(made, objects, cx, fx);
        }
        self.end_gone(objects, cx, fx);
    }

    /// The asteroid fields' update (`CliAsteroidUpdate`): the rocks and
    /// mines of the cubes that filled reference their explosions
    /// (`FCliAsteroidCube::ApplyEvent`), then the drifting asteroids it made
    /// theirs (`CliDynamicAsteroidSpawn`), field by field. Before the
    /// effects those carry start.
    pub fn follow_fields(
        &mut self,
        fields: &[ClientAsteroidField],
        objects: &mut ClientObjects,
        cx: &RefsCx<'_>,
        fx: &mut dyn ParticleHost,
    ) {
        let made = objects.take_made();
        let mut of_field = vec![Vec::new(); fields.len()];
        if !made.is_empty() {
            let field_of: BTreeMap<GameobjKey, usize> = fields
                .iter()
                .enumerate()
                .flat_map(|(at, f)| f.rocks.keys().map(move |key| (key, at)))
                .collect();
            for m in made {
                match field_of.get(&m.key()) {
                    Some(&at) => of_field[at].push(m),
                    None => self.made(m, objects, cx, fx),
                }
            }
        }
        for (field, made) in fields.iter().zip(of_field) {
            for m in made {
                self.made(m, objects, cx, fx);
            }
            for rock in field.dynamic.iter().flat_map(|m| &m.placed) {
                if self.rocks.contains_key(&rock.handle) {
                    continue;
                }
                let Some(o) = cx.world.get(rock.handle) else {
                    continue;
                };
                let effects = object_effects(o, cx);
                for &id in &effects {
                    reference(&cx.data.effects, id, fx);
                }
                self.rocks.insert(rock.handle, effects);
            }
        }
        self.rocks.retain(|&rock, effects| {
            let there = cx.world.get(rock).is_some();
            if !there {
                for &id in effects.iter() {
                    release(&cx.data.effects, id, fx);
                }
            }
            there
        });
        self.end_gone(objects, cx, fx);
    }

    /// What one object's making references.
    fn made(
        &mut self,
        made: Made,
        objects: &ClientObjects,
        cx: &RefsCx<'_>,
        fx: &mut dyn ParticleHost,
    ) {
        let key = match made {
            Made::Object(key) => key,
            Made::DebrisExplosion(key, explosion) => {
                let mut effects = Vec::new();
                explosion_effects(&cx.world.data().archetypes, explosion, &mut effects);
                self.hold(key, effects, cx, fx);
                return;
            }
        };
        // One that is gone already has no record to read.
        if let Some(o) = objects
            .get(key)
            .and_then(|o| o.handle)
            .and_then(|h| cx.world.get(h))
        {
            self.make(key, o, cx, fx);
        }
    }

    /// The objects gone since the last call release theirs.
    fn end_gone(
        &mut self,
        objects: &mut ClientObjects,
        cx: &RefsCx<'_>,
        fx: &mut dyn ParticleHost,
    ) {
        for key in objects.take_gone() {
            for id in self.held.remove(&key).unwrap_or_default() {
                release(&cx.data.effects, id, fx);
            }
        }
    }

    /// `StarSysLoadIni`'s `[Archetype]` entries: each archetype's companion
    /// loaded.
    pub fn preload(&mut self, preloads: &[Preload], cx: &RefsCx<'_>, fx: &mut dyn ParticleHost) {
        for preload in preloads {
            if let Preload::Archetype { id, .. } = preload {
                self.load_companion(*id, cx, fx);
            }
        }
    }

    /// The space state's objects go (`~FClientGameobj`): their references
    /// released.
    pub fn release_all(&mut self, db: &EffectArchDb, fx: &mut dyn ParticleHost) {
        let held = std::mem::take(&mut self.held).into_values();
        let rocks = std::mem::take(&mut self.rocks).into_values();
        for id in held.chain(rocks).flatten() {
            release(db, id, fx);
        }
    }

    /// One object made: its archetype's companion and its mounted
    /// equipment's (`LoadMountedEquipmentCompanions`), then its `Slot170`.
    fn make(&mut self, key: GameobjKey, o: &Object, cx: &RefsCx<'_>, fx: &mut dyn ParticleHost) {
        self.load_companion(o.archetype, cx, fx);
        for equip in mounted(o) {
            self.load_companion(equip.arch_id, cx, fx);
        }
        self.hold(key, object_effects(o, cx), cx, fx);
    }

    /// `effects` referenced in order, until the object goes.
    fn hold(
        &mut self,
        key: GameobjKey,
        effects: Vec<u32>,
        cx: &RefsCx<'_>,
        fx: &mut dyn ParticleHost,
    ) {
        for &id in &effects {
            reference(&cx.data.effects, id, fx);
        }
        self.held.entry(key).or_default().extend(effects);
    }

    /// `ICliObj::Load`, once per archetype.
    fn load_companion(&mut self, archetype: u32, cx: &RefsCx<'_>, fx: &mut dyn ParticleHost) {
        if !self.companions.insert(archetype) {
            return;
        }
        for id in companion_effects(archetype, cx) {
            reference(&cx.data.effects, id, fx);
        }
        // `FCliLauncher::Load`: its projectile's companion after its own.
        if let Some(launcher) = cx
            .world
            .data()
            .archetypes
            .equipment
            .get(&archetype)
            .and_then(|e| e.launcher())
        {
            self.load_companion(launcher.projectile_archetype, cx, fx);
        }
    }
}

/// `EffectArchAddRef`'s visual effect; nothing for an unknown effect
/// (`FindEffectArch`).
fn reference(db: &EffectArchDb, id: u32, fx: &mut dyn ParticleHost) {
    if let Some(vis) = vis_of(db, id) {
        fx.reference_vis(&particle_vis(vis));
    }
}

/// `EffectArchRelease`'s.
fn release(db: &EffectArchDb, id: u32, fx: &mut dyn ParticleHost) {
    if let Some(vis) = vis_of(db, id) {
        fx.release_vis(&particle_vis(vis));
    }
}

fn vis_of(db: &EffectArchDb, id: u32) -> Option<&crate::effect_arch::VisEffectArch> {
    db.vis_effect(db.find(id)?.vis_effect.as_deref()?)
}

/// The items `LoadMountedEquipmentCompanions` loads: the mounted ones, not
/// the internal ones.
fn mounted(o: &Object) -> impl Iterator<Item = &Equip> {
    o.equipped
        .as_deref()
        .into_iter()
        .flat_map(|eq| eq.equipment.iter())
        .filter(|e| e.mount.is_some())
}

fn root(a: &ArchetypeDb, id: u32) -> Option<&Root> {
    None.or_else(|| a.ships.get(&id).map(|s| &s.eq_obj.root))
        .or_else(|| a.solars.get(&id).map(|s| &s.eq_obj.root))
        .or_else(|| a.equipment.get(&id).map(|e| &e.root))
        .or_else(|| a.asteroids.get(&id).map(|s| &s.root))
        .or_else(|| a.dynamic_asteroids.get(&id))
        .or_else(|| a.simples.get(&id))
}

/// `FCliObj::Slot12`'s surface hit effects, then a shield generator's
/// shield hit effects or a munition's hit effects.
fn companion_effects(archetype: u32, cx: &RefsCx<'_>) -> Vec<u32> {
    let mut out: Vec<u32> = root(&cx.world.data().archetypes, archetype)
        .into_iter()
        .flat_map(|r| r.surface_hit_effects.iter())
        .flat_map(|(_, ids)| ids.iter().copied())
        .collect();
    if let Some(EqCompanion::ShieldGenerator { hit_effects, .. }) = cx.data.cli.equipment(archetype)
    {
        out.extend(hit_effects.iter().flat_map(|(_, ids)| ids));
    }
    if let Some(hits) = cx
        .data
        .cli
        .projectile(archetype)
        .and_then(|p| p.hit_effects.as_ref())
    {
        out.extend(hits);
    }
    out
}

/// The effects the object's `Slot170` references, in its order: an equipped
/// object's equip-FX wrappers, its fuses and its archetype's explosion
/// (`EquippedObjRebuildEquipFx`); any other's explosion, and a container's
/// `tractored_explosion`. A piece of debris runs no `Slot170`
/// ([`explosion_effects`] of its own explosion).
fn object_effects(o: &Object, cx: &RefsCx<'_>) -> Vec<u32> {
    let a = &cx.world.data().archetypes;
    let mut out = Vec::new();
    match o.kind {
        ObjectKind::Object => return out,
        ObjectKind::Ship | ObjectKind::Solar => {
            if let Some(eq) = o.equipped.as_deref() {
                for slot in eq.equipment.traverse(types::ALL, false) {
                    if let Some(equip) = eq.equipment.get(slot) {
                        equip_effects(equip, cx, &mut out);
                    }
                }
            }
            let eq_obj = match o.kind {
                ObjectKind::Ship => a.ships.get(&o.archetype).map(|s| &s.eq_obj),
                _ => a.solars.get(&o.archetype).map(|s| &s.eq_obj),
            };
            if let Some(eq_obj) = eq_obj {
                // `EquippedObjScanFuseIgnitions`: the archetype's fuses,
                // then each group's.
                let groups = eq_obj.collision_groups.iter().flat_map(|g| &g.fuses);
                let mut lit = BTreeSet::new();
                for f in eq_obj.fuses.iter().chain(groups) {
                    fuse_effects(a, &cx.data.fuses, f.fuse, &mut lit, &mut out);
                }
            }
        }
        _ => {}
    }
    if let Some(root) = root(a, o.archetype) {
        explosion_effects(a, root.explosion_arch, &mut out);
    }
    if o.kind == ObjectKind::Loot
        && let Some(e) = a.equipment.get(&o.archetype)
    {
        explosion_effects(a, e.tractored_explosion, &mut out);
    }
    out
}

/// `ExplosionArchAddRef`: the explosion's effects in order.
fn explosion_effects(a: &ArchetypeDb, explosion: u32, out: &mut Vec<u32>) {
    if let Some(e) = a.explosions.get(&explosion) {
        out.extend(e.effects.iter().map(|e| e.fx));
    }
}

/// `Fuse::Load`: each action's reference by its time. An `ignite_fuse`
/// loads its fuse the first time only (`bFuseLoaded`).
fn fuse_effects(
    a: &ArchetypeDb,
    fuses: &ClientFuseDb,
    fuse: u32,
    lit: &mut BTreeSet<(u32, usize)>,
    out: &mut Vec<u32>,
) {
    let Some(proto) = fuses.find(fuse) else {
        return;
    };
    for (index, (_, action)) in proto.actions.iter().enumerate() {
        match &action.kind {
            ClientActionKind::StartExplosion { explosion, .. } => {
                explosion_effects(a, *explosion, out);
            }
            ClientActionKind::StartCameraParticles { effect }
            | ClientActionKind::StartEffect { effect, .. } => out.push(*effect),
            ClientActionKind::IgniteFuse { fuse: target } => {
                if lit.insert((fuse, index)) {
                    fuse_effects(a, fuses, *target, lit, out);
                }
            }
            ClientActionKind::Impulse { .. } => {}
        }
    }
}

/// The wrapper `EquippedObjCreateEquipFx` makes of an item: its
/// `separation_explosion`, then its class's own references.
fn equip_effects(equip: &Equip, cx: &RefsCx<'_>, out: &mut Vec<u32>) {
    let a = &cx.world.data().archetypes;
    let Some(arch) = a.equipment.get(&equip.arch_id) else {
        return;
    };
    if matches!(
        equip.kind,
        EquipKind::Power(_)
            | EquipKind::Cargo(_)
            | EquipKind::CargoPod(_)
            | EquipKind::Armor(_)
            | EquipKind::Scanner(_)
    ) {
        return;
    }
    if let Some(attached) = arch.attached() {
        explosion_effects(a, attached.separation_explosion, out);
    }
    if let Some(launcher) = arch.launcher() {
        // `CliLauncherFxBaseFill`.
        let munition = launcher.projectile_archetype;
        out.extend(cx.data.cli.projectile(munition).map(|p| p.const_effect));
        if let Some(m) = a.equipment.get(&munition) {
            explosion_effects(a, m.root.explosion_arch, out);
        }
        out.push(neuron_core::id::create_id(b"multi_sparks02"));
        return;
    }
    // The effects a constructor starts (an attached FX's, a thruster's, the
    // nozzles', a ring's own) take theirs only as their nodes are made, at
    // the first walk that sees them (`ParticleEffectCreateParticleFxNodes`).
    match cx.data.cli.equipment(equip.arch_id) {
        Some(EqCompanion::Tractor {
            operating_effect, ..
        }) => out.push(*operating_effect),
        Some(EqCompanion::Engine(c)) => out.push(c.cruise_disrupt_effect),
        Some(EqCompanion::TradeLane(c)) => {
            // `AddEffectRef`: the player's five, a ship's where the player's
            // is unknown.
            let known = |id: u32| cx.data.effects.find(id).is_some();
            for (player, ship) in [
                (c.player_enter, c.ship_enter),
                (c.player_travel, c.ship_travel),
                (c.player_splash, c.ship_splash),
                (c.player_exit, c.ship_exit),
                (c.player_disrupt, c.ship_disrupt),
            ] {
                out.push(if known(player) { player } else { ship });
            }
        }
        _ => {}
    }
}
