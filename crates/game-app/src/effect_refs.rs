//! What an object loads as it is made: the material files of its
//! archetypes' companions (`FCliObj::BuildMaterialCache`, PT300) and the
//! effect archetypes (PT286) its companions' `Load`, its equip-FX wrappers'
//! constructors, its fuses (`Fuse::Load`) and its explosion take with
//! `EffectArchAddRef`, in the reference's order (`client_equip_fx.cpp`'s
//! `EquippedObjRebuildEquipFx`, `client_gameobj.cpp`'s `Slot170`s,
//! `client_cliobj.cpp`'s `Load`s).
//!
//! The first reference of a visual effect loads its `.ale`
//! (`VisEffectArchAddRef`), and of two files that name a node alike the
//! first loaded keeps it, so this order decides how some explosions look.
//! Of two loaded files that name a material alike the first loaded gives
//! it, until both have gone, so the same order decides how some hulls look.
//!
//! A companion keeps what it loaded while anything uses its archetype
//! (`Root::LoadCount`): the world's objects of it and those it is mounted
//! on, a launcher's projectile, the system's `[Archetype]` entries and its
//! asteroid fields. With the last the files go (`Root::free_resources`,
//! `FCliObj::Slot11`), and the next object loads them again. A system's
//! entry holds the last system's until its own are loaded
//! (`G_KeepAliveRoots`). It begins with the material files of the solars
//! its file names (`PreloadSystemObjectArchetypes`), before its
//! `[Archetype]` entries load theirs.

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
    /// The archetypes whose companion has loaded its files
    /// (`CliObjFlagCacheBuilt`).
    companions: BTreeMap<u32, Companion>,
    /// The archetypes each object uses, until the world has lost it.
    users: BTreeMap<ObjHandle, Vec<u32>>,
    /// The system's `[Archetype]` entries (`G_PreloadArchetypes`).
    preloaded: Vec<u32>,
    /// The material and model files of the asteroid fields' archetypes.
    field_files: Vec<Vec<u8>>,
}

/// A loaded companion: how many use its archetype and what it holds.
#[derive(Clone, Debug, Default)]
struct Companion {
    users: usize,
    /// What comes after the files is loaded too (`CliObjFlagSlot12Done`).
    loaded: bool,
    /// `ResolvedEntries`: the material files, then the model's own.
    files: Vec<Vec<u8>>,
    /// The hit effects.
    effects: Vec<u32>,
    /// A launcher's projectile, which uses its archetype too.
    projectile: Option<u32>,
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
                self.use_archetype(o.archetype, cx, fx);
                self.users.insert(rock.handle, vec![o.archetype]);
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
        self.end_users(cx, fx);
    }

    /// The server's reap handed an object over to the client (O64): it is
    /// the same user under its new handle.
    pub fn follow_hand_over(&mut self, old: ObjHandle, new: ObjHandle) {
        if let Some(archetypes) = self.users.remove(&old) {
            self.users.insert(new, archetypes);
        }
    }

    /// The objects the world has lost use their archetypes no more
    /// (`~CObject`'s and `~CAttachedEquip`'s `Root::Release`).
    fn end_users(&mut self, cx: &RefsCx<'_>, fx: &mut dyn ParticleHost) {
        let mut ended = Vec::new();
        self.users.retain(|&h, archetypes| {
            let there = cx.world.get(h).is_some();
            if !there {
                ended.append(archetypes);
            }
            there
        });
        for archetype in ended {
            self.end_use(archetype, &cx.data.effects, fx);
        }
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
        if let Some(h) = objects.get(key).and_then(|o| o.handle)
            && let Some(o) = cx.world.get(h)
        {
            self.make(key, h, o, cx, fx);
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

    /// A system's entry (`StarSysEnter`): the material files of `solars`,
    /// the archetypes of the file's `[Object]` sections
    /// (`PreloadSystemObjectArchetypes`), which hold them until the rest is
    /// loaded; then `StarSysLoadIni`, whose files name their sections in
    /// this order: the `[Archetype]` entries' companions, the asteroid
    /// fields' (every common field's `asteroid` lines with the first field,
    /// `CmnAsteroid::Load`, then each field's `CliDynamicAsteroidParseIni`),
    /// the objects' as [`Self::follow`] does. The last system's entries and
    /// fields go after that.
    pub fn enter_system(
        &mut self,
        solars: &[u32],
        preloads: &[Preload],
        fields: &[ClientAsteroidField],
        objects: &mut ClientObjects,
        cx: &RefsCx<'_>,
        fx: &mut dyn ParticleHost,
    ) {
        let left = std::mem::take(&mut self.preloaded);
        let left_files = std::mem::take(&mut self.field_files);
        for &solar in solars {
            self.use_files(solar, cx, fx);
        }
        for preload in preloads {
            if let Preload::Archetype { id, .. } = preload {
                self.use_archetype(*id, cx, fx);
                self.preloaded.push(*id);
            }
        }
        let cubes = fields.iter().flat_map(|f| &f.cube_rocks);
        let dynamic = fields.iter().flat_map(|f| &f.dynamic);
        let rocks = cubes.chain(dynamic.filter_map(|m| m.model.as_ref()));
        for path in rocks.flat_map(|r| r.materials.iter().chain([&r.path])) {
            if !path.is_empty() && fx.reference_material_file(path) {
                self.field_files.push(path.clone());
            }
        }
        self.follow(objects, cx, fx);
        for &solar in solars {
            self.end_use(solar, &cx.data.effects, fx);
        }
        for archetype in left {
            self.end_use(archetype, &cx.data.effects, fx);
        }
        for path in left_files {
            fx.release_material_file(&path);
        }
    }

    /// The space state's objects go (`~FClientGameobj`), and the system's
    /// entries and fields (`StarSysLeave`): what they hold released.
    pub fn release_all(&mut self, db: &EffectArchDb, fx: &mut dyn ParticleHost) {
        let held = std::mem::take(&mut self.held).into_values();
        let rocks = std::mem::take(&mut self.rocks).into_values();
        for id in held.chain(rocks).flatten() {
            release(db, id, fx);
        }
        let users = std::mem::take(&mut self.users).into_values().flatten();
        let preloaded = std::mem::take(&mut self.preloaded);
        for archetype in users.chain(preloaded) {
            self.end_use(archetype, db, fx);
        }
        for path in std::mem::take(&mut self.field_files) {
            fx.release_material_file(&path);
        }
    }

    /// One object made: its archetype's companion and its mounted
    /// equipment's (`LoadMountedEquipmentCompanions`), then its `Slot170`.
    fn make(
        &mut self,
        key: GameobjKey,
        handle: ObjHandle,
        o: &Object,
        cx: &RefsCx<'_>,
        fx: &mut dyn ParticleHost,
    ) {
        let used: Vec<u32> = [o.archetype]
            .into_iter()
            .chain(mounted(o).map(|equip| equip.arch_id))
            .collect();
        // An object the client lets go and gets again is the same user.
        if !self.users.contains_key(&handle) {
            for &archetype in &used {
                self.use_archetype(archetype, cx, fx);
            }
            self.users.insert(handle, used);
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

    /// One user more of the archetype; the first loads its material files
    /// and its model's own (`BuildMaterialCache`).
    fn use_files(&mut self, archetype: u32, cx: &RefsCx<'_>, fx: &mut dyn ParticleHost) {
        let a = &cx.world.data().archetypes;
        let companion = self.companions.entry(archetype).or_default();
        companion.users += 1;
        if companion.users == 1 {
            let strings = cx.world.strings();
            let paths = root(a, archetype).into_iter().flat_map(|r| {
                let libraries = r.material_paths.iter().map(|(path, _)| *path);
                libraries.chain([r.da_archetype])
            });
            for path in paths.map(|p| strings.get(p)).filter(|p| !p.is_empty()) {
                if fx.reference_material_file(path) {
                    companion.files.push(path.to_vec());
                }
            }
        }
    }

    /// `ICliObj::Load` for one user more of the archetype: its files, then
    /// its hit effects (`Slot12`). A launcher's projectile after it
    /// (`FCliLauncher::Load`).
    fn use_archetype(&mut self, archetype: u32, cx: &RefsCx<'_>, fx: &mut dyn ParticleHost) {
        self.use_files(archetype, cx, fx);
        let equipment = &cx.world.data().archetypes.equipment;
        let projectile = equipment
            .get(&archetype)
            .and_then(|e| e.launcher())
            .map(|l| l.projectile_archetype);
        let companion = self.companions.entry(archetype).or_default();
        if !companion.loaded {
            companion.loaded = true;
            companion.effects = companion_effects(archetype, cx);
            for &id in &companion.effects {
                reference(&cx.data.effects, id, fx);
            }
            companion.projectile = projectile;
        }
        if let Some(projectile) = projectile {
            self.use_archetype(projectile, cx, fx);
        }
    }

    /// One user less; the last frees what the companion holds
    /// (`Root::Release`, `FCliObj::Slot11`).
    fn end_use(&mut self, archetype: u32, db: &EffectArchDb, fx: &mut dyn ParticleHost) {
        let Some(companion) = self.companions.get_mut(&archetype) else {
            return;
        };
        let projectile = companion.projectile;
        companion.users -= 1;
        if companion.users == 0
            && let Some(freed) = self.companions.remove(&archetype)
        {
            for path in &freed.files {
                fx.release_material_file(path);
            }
            for &id in &freed.effects {
                release(db, id, fx);
            }
        }
        if let Some(projectile) = projectile {
            self.end_use(projectile, db, fx);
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
