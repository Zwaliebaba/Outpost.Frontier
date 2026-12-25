//! Weapons and damage in the world: firing guns (`EqObj::slot_34`,
//! `SrvGun::fire`, `launch_bullets`), moving bullets (`CBeam::move`), the
//! collision pass (`StarSystem_ProcessCollisions`: beam hits,
//! `GameObject::on_collision`, `StarSystem::collision_damage`,
//! `munition_collision`) and the application of a damage list
//! (`EqObj::apply_damage_list`). The server's bookkeeping around these
//! (fuses, loot drops, controller messages) belongs to P3.3.

use neuron_core::math::{Transform, Vector};
use neuron_core::physics::{BeamQuery, calc_collision_damage_scaled};

use crate::equip::launcher::{FireResult, LaunchContext, ProjLaunchInfo, ProjectileArch};
use crate::equip::{EquipKind, Fate, SUBOBJ_ID_POWER, SUBOBJ_ID_ROOT, SubObjId, types};
use crate::object::csys::launch_spin;
use crate::object::damage::{self, CAUSE_GUN, DamageEntry, DamageList, DamageTarget, GroupState};
use crate::object::{KindData, ObjHandle, ObjectKind, class};
use neuron_core::scene::InstanceId;

use super::spawn::ProjectileSpawn;
use super::{DamageState, Hit, HitRule, NoServerHooks, ServerHooks, TickList, World, WorldEvent};

/// An attached item split off its owner by the client's explosion of it
/// (`CAttachedEquip::Disconnect` with `FATE_DEBRIS`, the owner's
/// `notify(5)`): what the client's `SpawnPartDebris` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EquipSeparation {
    /// The owner.
    pub owner: ObjHandle,
    /// The item's sub-object id.
    pub equip: SubObjId,
    /// The piece (`RetrieveDebrisObject`).
    pub piece: ObjHandle,
    /// The archetype's `debris_type`.
    pub debris_type: u32,
    /// The archetype's `separation_explosion`.
    pub separation_explosion: u32,
}

/// A collision group split off its owner (`CArchGroup::Destroy` with the
/// separated fate, the owner's `notify(7)`): what the client's
/// `SpawnPartDebris` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupSeparation {
    /// The owner.
    pub owner: ObjHandle,
    /// The group's sub-object id.
    pub group: SubObjId,
    /// The piece (`RetreiveDestroyedObj`).
    pub piece: ObjHandle,
    /// The group's `debris_type`.
    pub debris_type: u32,
    /// The group's `separation_explosion`.
    pub separation_explosion: u32,
}

/// A destroyed group whose parts go in place (fate 3, 4 or 5 on a
/// separable group with a live root, `CArchGroup::Destroy`): the owner's
/// `notify(8)`, which comes before `DetachInstanceInPlace`, so the owner's
/// effects on the parts are stopped while the parts still stand. Each
/// instance of the group's tree with its world transform then.
#[derive(Clone, Debug, PartialEq)]
pub struct InPlaceDetach {
    /// The owner.
    pub owner: ObjHandle,
    /// The group's root first, then its descendants, each with its world
    /// transform.
    pub instances: Vec<(InstanceId, Transform)>,
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// One collision event of a system, resolved (`ResolveCollisionSide` on
/// each side): the objects and the sub-objects hit, the contact point, the
/// surface normal toward `a` and `a`'s velocity relative to `b`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// The first side.
    pub a: ObjHandle,
    /// Its sub-object.
    pub sub_a: SubObjId,
    /// The second side.
    pub b: ObjHandle,
    /// Its sub-object.
    pub sub_b: SubObjId,
    /// The contact point.
    pub point: Vector,
    /// The surface normal, from `a` to `b`.
    pub normal: Vector,
    /// `b`'s velocity relative to `a` at the contact.
    pub relative_velocity: Vector,
}

impl World {
    /// The launch context of one launcher of an equipped object.
    pub(crate) fn launch_context(&self, h: ObjHandle, id: SubObjId) -> Option<LaunchContext> {
        let o = self.objects.get(h)?;
        let eq = o.equipped.as_deref()?;
        let equip = eq.equipment.by_id(id)?;
        let launcher = match &equip.kind {
            EquipKind::Gun(g) => &g.launcher,
            EquipKind::MineDropper(l) | EquipKind::CmDropper(l) => l,
            _ => return None,
        };
        let ammo = match launcher.projectile {
            Some(p) if p.requires_ammo => eq
                .equipment
                .traverse(types::CARGO, false)
                .into_iter()
                .filter_map(|s| eq.equipment.get(s))
                .find(|c| c.arch_id == p.nickname)
                .map_or(0, |c| match &c.kind {
                    EquipKind::Cargo(cargo) => i32::try_from(cargo.count).unwrap_or(i32::MAX),
                    _ => 0,
                }),
            _ => -1,
        };
        let ship = o.as_ship();
        let cruise_active = eq
            .equipment
            .first(types::ENGINE)
            .is_some_and(|e| matches!(&e.kind, EquipKind::Engine(s) if s.cruise_active));
        Some(LaunchContext {
            destroyed: equip.is_destroyed(),
            disabled: equip.is_disabled(eq.weapons_offline),
            owner_power: eq.power,
            ammo,
            cloak_percent: eq.cloak_percent,
            using_tradelane: ship.is_some_and(|s| s.using_tradelane),
            cruise_active: ship.is_some() && cruise_active,
            owner_velocity: self.velocity(h),
            barrel_frames: launcher
                .barrels
                .iter()
                .map(|b| self.instance_frame(b.instance))
                .collect(),
            muzzle_cone_angle: self.data.constants.general.muzzle_cone_angle,
        })
    }

    /// The body core's pending speed and rotation speed changes, for the
    /// oracle (`PhySys::OracleGetCoreChanges`); zero without a body.
    #[must_use]
    pub fn oracle_core_changes(&self, h: ObjHandle) -> ([f32; 3], [f32; 3]) {
        let Some(o) = self.objects.get(h) else {
            return ([0.0; 3], [0.0; 3]);
        };
        match (o.physical.body, self.physics.world(o.physical.system)) {
            (Some(body), Some(w)) => w.core_changes(body),
            _ => ([0.0; 3], [0.0; 3]),
        }
    }

    /// `get_velocity` of an object: its body's (outside single player a
    /// remotely corrected body reports its dead reckoning), a bullet's own,
    /// zero for solars and asteroids.
    #[must_use]
    pub fn velocity(&self, h: ObjHandle) -> Vector {
        let Some(o) = self.objects.get(h) else {
            return Vector::ZERO;
        };
        match &o.data {
            KindData::Beam(b) => return b.velocity,
            KindData::Solar(_) | KindData::Asteroid(_) => return Vector::ZERO,
            _ => {}
        }
        match (o.physical.body, self.physics.world(o.physical.system)) {
            (Some(body), Some(w)) => w.velocity(body, self.config.single_player),
            _ => Vector::ZERO,
        }
    }

    /// `get_mass`: the body's, a bullet's 0, a solar's archetype mass.
    #[must_use]
    pub fn mass(&self, h: ObjHandle) -> f32 {
        let Some(o) = self.objects.get(h) else {
            return 0.0;
        };
        match &o.data {
            KindData::Beam(_) => return 0.0,
            KindData::Solar(_) => return o.arch_mass,
            _ => {}
        }
        match (o.physical.body, self.physics.world(o.physical.system)) {
            (Some(body), Some(w)) => w.mass(body).unwrap_or(o.arch_mass),
            _ => o.arch_mass,
        }
    }

    /// `EqObj::slot_34` with `SrvGun::fire`: each listed gun fires at the
    /// aim point (`CELauncher::Fire`, `ConsumeFireResources`); an unguided
    /// munition goes out as bullets (`launch_bullets`), a guided one as
    /// missiles (`launch_guided`). Without an aim point, or for a
    /// projectile with `force_gun_ori`, a gun fires forward
    /// (`SrvGun::fire_forward`: the barrels' average position plus their
    /// average direction scaled to 1e10). Returns each gun's result.
    pub fn fire(
        &mut self,
        h: ObjHandle,
        guns: &[SubObjId],
        aim: Option<Vector>,
    ) -> Vec<(SubObjId, FireResult)> {
        self.fire_made(h, guns, aim, false).0
    }

    /// [`World::fire`] from the AI (`AiCommand::FireGuns`): the shot, then
    /// the server's part of it after the behaviour tick
    /// ([`super::ServerRequest::Fired`]). In single player the bullets are
    /// left to the client, which makes its own from the fire notice
    /// (`SrvGun::fire` launches them only outside single player, D651).
    ///
    /// A mine or counter-measure dropper fires, pays and draws its
    /// munition's spin here too (`SrvMineDropper::fire`; `slot_34` fires it
    /// forward without an aim point); the server creates the munition and
    /// tells the players after the tick ([`super::ServerRequest::Dropped`]).
    pub(crate) fn fire_for_ai(&mut self, h: ObjHandle, items: &[SubObjId], aim: Option<Vector>) {
        let is_dropper = |world: &Self, id: SubObjId| {
            let equipped = world.objects.get(h).and_then(|o| o.equipped.as_deref());
            let item = equipped.and_then(|eq| eq.equipment.by_id(id));
            matches!(
                item.map(|e| &e.kind),
                Some(EquipKind::MineDropper(_) | EquipKind::CmDropper(_))
            )
        };
        let (droppers, guns): (Vec<SubObjId>, Vec<SubObjId>) =
            items.iter().partition(|&&id| is_dropper(self, id));
        for id in droppers {
            self.drop_for_ai(h, id, aim);
        }
        if guns.is_empty() {
            return;
        }
        let guns = guns.as_slice();
        let client_bullets = self.config.single_player;
        let (results, guided) = self.fire_made(h, guns, aim, client_bullets);
        self.push_server_request(super::ServerRequest::Fired {
            ship: h,
            aim,
            results,
            guided,
        });
    }

    /// One dropper of [`World::fire_for_ai`].
    fn drop_for_ai(&mut self, h: ObjHandle, id: SubObjId, aim: Option<Vector>) {
        if self.objects.get(h).is_none_or(|o| o.dead) {
            return;
        }
        let forced = self
            .launcher_projectile(h, id)
            .is_some_and(|p| p.force_gun_ori);
        let target = match aim.filter(|_| !forced) {
            Some(t) => t,
            None => {
                let (Some(cx), Some(l)) = (self.launch_context(h, id), self.launcher_of(h, id))
                else {
                    return;
                };
                cx.forward_target(&l.barrels)
            }
        };
        if self.launcher_fire(h, id, target) != Some(FireResult::Ok) {
            return;
        }
        self.launcher_consume_fire_resources(h, id);
        let shots = self.launcher_launch_info(h, id, target);
        let shots = shots
            .into_iter()
            .map(|shot| {
                let spin = launch_spin(shot.velocity, &mut self.rng);
                (shot, spin)
            })
            .collect();
        self.push_server_request(super::ServerRequest::Dropped {
            ship: h,
            equip: id,
            shots,
        });
    }

    /// [`World::fire`] with the guided munitions it made and their guns;
    /// with `client_bullets` an unguided munition launches nothing.
    #[allow(clippy::type_complexity)]
    fn fire_made(
        &mut self,
        h: ObjHandle,
        guns: &[SubObjId],
        aim: Option<Vector>,
        client_bullets: bool,
    ) -> (Vec<(SubObjId, FireResult)>, Vec<(SubObjId, ObjHandle)>) {
        let mut out = Vec::new();
        let mut made_guided = Vec::new();
        let Some(o) = self.objects.get(h) else {
            return (out, made_guided);
        };
        if o.dead {
            return (out, made_guided);
        }
        let system = o.physical.system;
        let owner_id = o.simple.id;
        for &id in guns {
            let Some(cx) = self.launch_context(h, id) else {
                continue;
            };
            let forward = self
                .objects
                .get(h)
                .and_then(|o| o.equipped.as_deref())
                .and_then(|eq| eq.equipment.by_id(id))
                .and_then(|e| match &e.kind {
                    EquipKind::Gun(g) => Some(g),
                    _ => None,
                })
                .map(|g| {
                    (
                        g.launcher.projectile.is_some_and(|p| p.force_gun_ori),
                        cx.forward_target(&g.launcher.barrels),
                    )
                });
            let target = match (aim, forward) {
                (Some(t), Some((false, _))) => t,
                (_, Some((_, f))) => f,
                (Some(t), None) => t,
                (None, None) => continue,
            };
            let mut shots: Vec<ProjLaunchInfo> = Vec::new();
            let mut munition: Option<ProjectileArch> = None;
            let mut result = FireResult::Destroyed;
            let mut rng = std::mem::take(&mut self.rng);
            if let Some(eq) = self
                .objects
                .get_mut(h)
                .and_then(|o| o.equipped.as_deref_mut())
            {
                let crate::object::Equipped {
                    equipment, power, ..
                } = eq;
                let ammo_arch = equipment.by_id(id).and_then(|e| match &e.kind {
                    EquipKind::Gun(g) => g.launcher.projectile,
                    _ => None,
                });
                if let Some(equip) = equipment.by_id_mut(id)
                    && let EquipKind::Gun(g) = &mut equip.kind
                {
                    result = g.fire(&cx, target);
                    if result == FireResult::Ok {
                        g.launcher.draw_power(power);
                        g.lock_elapsed = 0.0;
                        shots = g.launch_info(&cx, target, &mut rng);
                        munition = g.launcher.projectile;
                    }
                }
                // `DrawAmmoFromCargo`.
                if result == FireResult::Ok
                    && let Some(p) = ammo_arch
                    && p.requires_ammo
                {
                    let count = shots.len() as u32;
                    for slot in equipment.traverse(types::CARGO, false) {
                        if let Some(c) = equipment.get_mut(slot)
                            && c.arch_id == p.nickname
                        {
                            let max = c.arch.hit_pts;
                            if let EquipKind::Cargo(cargo) = &mut c.kind {
                                cargo.remove_from_stack(count, max);
                            }
                            break;
                        }
                    }
                }
            }
            self.rng = rng;
            out.push((id, result));
            let Some(m) = munition else {
                continue;
            };
            if client_bullets && m.seeker == 0 {
                continue;
            }
            for shot in shots {
                let spawn = ProjectileSpawn {
                    archetype: m.nickname,
                    owner: owner_id,
                    position: shot.pos,
                    orientation: shot.orient,
                    velocity: shot.velocity,
                    target: shot.lock,
                    angular_velocity: Vector::ZERO,
                };
                let made = if m.seeker != 0 {
                    self.create_guided(system, &spawn)
                } else {
                    self.create_bullet(system, &spawn)
                };
                if let Ok(b) = made {
                    if m.seeker != 0 {
                        made_guided.push((id, b));
                    }
                    let bullet = self.objects.get(b).map_or(0, |o| o.simple.id);
                    self.events.push(WorldEvent::Fired {
                        shooter: owner_id,
                        equip: id,
                        bullet,
                    });
                }
            }
        }
        if let Some(log) = self.fire_log.as_mut() {
            log.push((owner_id, out.clone()));
        }
        (out, made_guided)
    }

    /// `CELauncher::cast(equip)->GetAmmoCount()`: the ammunition of one
    /// launcher (a gun or a dropper) of an equipped object, -1 for a
    /// projectile that needs none; `None` when the item is no launcher.
    #[must_use]
    pub fn launcher_ammo_count(&self, h: ObjHandle, id: SubObjId) -> Option<i32> {
        self.launch_context(h, id).map(|cx| cx.ammo)
    }

    /// The launcher part of an object's gun or dropper.
    fn launcher_of(&self, h: ObjHandle, id: SubObjId) -> Option<&crate::equip::launcher::Launcher> {
        let equip = self
            .objects
            .get(h)?
            .equipped
            .as_deref()?
            .equipment
            .by_id(id)?;
        match &equip.kind {
            EquipKind::Gun(g) => Some(&g.launcher),
            EquipKind::MineDropper(l) | EquipKind::CmDropper(l) => Some(l),
            _ => None,
        }
    }

    /// `CELauncher::Projectile`: what a gun, mine dropper or
    /// counter-measure dropper fires.
    #[must_use]
    pub fn launcher_projectile(&self, h: ObjHandle, id: SubObjId) -> Option<ProjectileArch> {
        self.launcher_of(h, id)?.projectile
    }

    /// `CELauncher::Fire` of one launcher (vt +0x90; `CEGun::CanFire` with
    /// its muzzle cone for a gun, `CEMineDropper::CanFire` with its cruise
    /// test for a mine dropper): the refire clock restarts unless the
    /// refire delay refused the shot. `None` for an item that is no
    /// launcher.
    pub fn launcher_fire(
        &mut self,
        h: ObjHandle,
        id: SubObjId,
        target: Vector,
    ) -> Option<FireResult> {
        let cx = self.launch_context(h, id)?;
        let equip = self
            .objects
            .get_mut(h)?
            .equipped
            .as_deref_mut()?
            .equipment
            .by_id_mut(id)?;
        let (launcher, result) = match &mut equip.kind {
            EquipKind::Gun(g) => return Some(g.fire(&cx, target)),
            EquipKind::MineDropper(l) => {
                let result = l.can_fire(&cx);
                let result = if result == FireResult::Ok && cx.cruise_active {
                    FireResult::Cruise
                } else {
                    result
                };
                (l, result)
            }
            EquipKind::CmDropper(l) => {
                let result = l.can_fire(&cx);
                (l, result)
            }
            _ => return None,
        };
        if result != FireResult::RefireDelay {
            launcher.refire_elapsed = 0.0;
        }
        Some(result)
    }

    /// `CELauncher::AmmoNeedsMet`: the ammunition for every barrel is in
    /// the hold (always for a projectile that needs none).
    #[must_use]
    pub fn launcher_ammo_needs_met(&self, h: ObjHandle, id: SubObjId) -> bool {
        match (self.launch_context(h, id), self.launcher_of(h, id)) {
            (Some(cx), Some(l)) => l.ammo_needs_met(cx.ammo),
            _ => false,
        }
    }

    /// `ConsumeFireResources` (`CELauncher`'s, and `CEGun`'s, which also
    /// restarts the lock clock): `DrawAmmoFromCargo` (the first cargo stack
    /// of the projectile loses one unit per barrel when the projectile
    /// needs ammunition), then `DrawPower` per barrel.
    pub fn launcher_consume_fire_resources(&mut self, h: ObjHandle, id: SubObjId) {
        let Some(l) = self.launcher_of(h, id) else {
            return;
        };
        let count = l.barrel_count() as u32;
        let projectile = l.projectile;
        let Some(eq) = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
        else {
            return;
        };
        let crate::object::Equipped {
            equipment, power, ..
        } = eq;
        if let Some(p) = projectile
            && p.requires_ammo
        {
            for slot in equipment.traverse(types::CARGO, false) {
                if let Some(c) = equipment.get_mut(slot)
                    && c.arch_id == p.nickname
                {
                    let max = c.arch.hit_pts;
                    if let EquipKind::Cargo(cargo) = &mut c.kind {
                        cargo.remove_from_stack(count, max);
                    }
                    break;
                }
            }
        }
        if let Some(equip) = equipment.by_id_mut(id) {
            match &mut equip.kind {
                EquipKind::Gun(g) => {
                    g.launcher.draw_power(power);
                    g.lock_elapsed = 0.0;
                }
                EquipKind::MineDropper(l) | EquipKind::CmDropper(l) => l.draw_power(power),
                _ => {}
            }
        }
    }

    /// `CELauncher::ComputeLaunchInfo` (vt +0x98): one record per barrel, a
    /// gun's with its dispersion (`rand()` draws) and its lock.
    pub fn launcher_launch_info(
        &mut self,
        h: ObjHandle,
        id: SubObjId,
        target: Vector,
    ) -> Vec<ProjLaunchInfo> {
        let Some(cx) = self.launch_context(h, id) else {
            return Vec::new();
        };
        let mut rng = std::mem::take(&mut self.rng);
        let shots = match self
            .objects
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .and_then(|eq| eq.equipment.by_id(id))
            .map(|e| &e.kind)
        {
            Some(EquipKind::Gun(g)) => g.launch_info(&cx, target, &mut rng),
            Some(EquipKind::MineDropper(l) | EquipKind::CmDropper(l)) => (0..l.barrel_count())
                .map(|b| l.launch_info_one_barrel(&cx, b, target))
                .collect(),
            _ => Vec::new(),
        };
        self.rng = rng;
        shots
    }

    /// `GetAvgBarrelPosWS` and `GetAvgBarrelDirWS` of a launcher.
    #[must_use]
    pub fn launcher_barrel_average(&self, h: ObjHandle, id: SubObjId) -> Option<(Vector, Vector)> {
        let cx = self.launch_context(h, id)?;
        let barrels = &self.launcher_of(h, id)?.barrels;
        Some((
            cx.barrel_average(barrels, false),
            cx.barrel_average(barrels, true),
        ))
    }

    /// `GetProjectilesPerFire` of a launcher: its barrel count
    /// (`CountLauncherBarrels`).
    #[must_use]
    pub fn launcher_projectiles_per_fire(&self, h: ObjHandle, id: SubObjId) -> Option<usize> {
        Some(self.launcher_of(h, id)?.barrel_count())
    }

    /// `GetBarrelPosWS(index)` of a launcher: the barrel's muzzle in world
    /// space (zero when the launcher is destroyed or the barrel unbound).
    #[must_use]
    pub fn launcher_barrel_pos(&self, h: ObjHandle, id: SubObjId, index: usize) -> Option<Vector> {
        let cx = self.launch_context(h, id)?;
        Some(cx.barrel_pos(&self.launcher_of(h, id)?.barrels, index))
    }

    /// `CEGun::GetTarget`: the gun's lock target (while it exists) and
    /// sub-target; `None` for an item that is no gun.
    #[must_use]
    pub fn gun_target(&self, h: ObjHandle, id: SubObjId) -> Option<(Option<ObjHandle>, SubObjId)> {
        let equip = self
            .objects
            .get(h)?
            .equipped
            .as_deref()?
            .equipment
            .by_id(id)?;
        match &equip.kind {
            EquipKind::Gun(g) => Some((g.target.filter(|t| self.objects.contains(*t)), g.lock_sub)),
            _ => None,
        }
    }

    /// Starts (or stops) keeping every [`World::fire`] call's results
    /// (diagnostic): the shooter's id and each gun's result.
    pub fn set_fire_log(&mut self, on: bool) {
        self.fire_log = on.then(Vec::new);
    }

    /// The fire results kept since the last call.
    pub fn take_fire_log(&mut self) -> Vec<super::FireCall> {
        self.fire_log
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// The objects a bullet's ray started inside since the last call
    /// (diagnostic): the ray does not hit them, as IVP's ray solver does
    /// not.
    pub fn take_beam_starts_inside(&mut self, system: u32) -> Vec<ObjHandle> {
        self.physics
            .world_mut(system)
            .map(|w| {
                w.take_beam_starts_inside()
                    .into_iter()
                    .map(ObjHandle::from_key)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The objects a bullet's ray crossed since the last call that IVP's
    /// OV sphere test kept it from hitting (diagnostic): their core at the
    /// start of the PSI was out of the test's reach.
    pub fn take_beam_ov_culled(&mut self, system: u32) -> Vec<ObjHandle> {
        self.physics
            .world_mut(system)
            .map(|w| {
                w.take_beam_ov_culled()
                    .into_iter()
                    .map(ObjHandle::from_key)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Drops the beam diagnostics of `system` since the last call (both
    /// lists of [`World::take_beam_starts_inside`] and
    /// [`World::take_beam_ov_culled`]), which a running server does not
    /// read: they would otherwise grow with every bullet.
    pub fn discard_beam_diagnostics(&mut self, system: u32) {
        if let Some(w) = self.physics.world_mut(system) {
            let _ = w.take_beam_starts_inside();
            let _ = w.take_beam_ov_culled();
        }
    }

    /// The beam pass: `CBeam::move` on every bullet, after the physics step
    /// (the multiplayer server's step; in single player the client's space
    /// frame, `ClientObjDb_MoveBeams`).
    pub fn move_beams(&mut self, system: u32, step: f32) {
        for h in self.list(system, TickList::Beams) {
            if let Some(o) = self.objects.get_mut(h)
                && let KindData::Beam(b) = &mut o.data
            {
                b.advance(step, &mut o.engine.position);
            }
            // `CBeam::move` puts the bullet's instance at its new
            // position (`UpdateInstance`).
            self.sync_instance(h);
        }
    }

    /// `StarSystem_ProcessCollisions`: every bullet's ray
    /// (`PhySys::GenerateCollisions`), then every collision event, each side
    /// reporting itself (`on_collision`). An event with a side that is no
    /// `CSimple` is dropped (`StarSystem_ResolveCollisionSide`: the server
    /// has no object for it), as one with a piece split off a ship (D1083).
    pub(crate) fn process_collisions(&mut self, system: u32, hooks: &mut dyn ServerHooks) {
        self.generate_beam_collisions(system, false);
        for c in self.resolved_contacts(system) {
            let known = |h| self.objects.get(h).is_some_and(|o| o.is(class::SIMPLE));
            if !known(c.a) || !known(c.b) {
                continue;
            }
            self.on_collision(c.a, c.sub_a, c.b, c.sub_b, c.point, hooks);
            self.on_collision(c.b, c.sub_b, c.a, c.sub_a, c.point, hooks);
        }
    }

    /// The single-player client's collision pass
    /// (`ClientObjDb_ProcessCollisions`): every live bullet's ray, then the
    /// collision events resolved to their objects and sub-objects, which
    /// the client's objects answer (`Slot194` on each side). Nothing acts
    /// here.
    pub fn client_contacts(&mut self, system: u32) -> Vec<Contact> {
        self.generate_beam_collisions(system, true);
        self.resolved_contacts(system)
    }

    /// `PhySys::GenerateCollisions` of every bullet of the system that is
    /// not dead: its ray from where it last was to where it is, and a hit
    /// takes the bullet back to its point. The client (`client`) also skips
    /// a bullet whose life is below 0 or NaN.
    fn generate_beam_collisions(&mut self, system: u32, client: bool) {
        for h in self.list(system, TickList::Beams) {
            let Some(o) = self.objects.get(h) else {
                continue;
            };
            let KindData::Beam(b) = &o.data else {
                continue;
            };
            if o.dead || (client && !b.projectile.is_alive()) {
                continue;
            }
            let pos = o.engine.position;
            let source = b.last_pos(pos);
            let dx = r(e(pos.x) - e(source.x));
            let dy = r(e(pos.y) - e(source.y));
            let dz_exact = e(pos.z) - e(source.z);
            let dz = r(dz_exact);
            let length_x87 = ((dz_exact * e(dz) + e(dx) * e(dx)) + e(dy) * e(dy)).sqrt();
            let length = r(length_x87);
            if !(length_x87 > 0.0001) {
                continue;
            }
            let inv = 1.0 / e(length);
            let direction = Vector::new(r(e(dx) * inv), r(e(dy) * inv), r(e(dz) * inv));
            let query = BeamQuery {
                user_key: h.to_key(),
                start: source,
                direction,
                length,
                collision_group: b.collision_group.clone(),
                velocity: b.velocity,
            };
            let hit = self
                .physics
                .world_mut(system)
                .and_then(|world| world.generate_beam_collision(&query));
            // The hit point becomes the bullet's `WorldPosition`, so what
            // it leaves behind (its trail) stays there and not where the
            // move had put it, through what it hit.
            if let Some(hit) = hit
                && let Some(o) = self.objects.get_mut(h)
            {
                o.engine.position = hit.point;
                self.sync_instance(h);
            }
        }
    }

    /// The system's collision events (`PhySys::GetCollisions`), each side
    /// resolved to its object and sub-object (`ResolveCollisionSide`); an
    /// event with a side the world does not know, or with one object on
    /// both sides, is dropped.
    fn resolved_contacts(&self, system: u32) -> Vec<Contact> {
        let events: Vec<_> = self
            .physics
            .world(system)
            .map(|w| w.collisions().to_vec())
            .unwrap_or_default();
        let mut out = Vec::with_capacity(events.len());
        for ev in events {
            let (Some((a, sub_a)), Some((b, sub_b))) = (
                self.part_sub_obj(ev.object_a, ev.part_id_a),
                self.part_sub_obj(ev.object_b, ev.part_id_b),
            ) else {
                continue;
            };
            if a == b {
                continue;
            }
            // IVP reports a contact's sides in its mindist's synapse order:
            // first the object whose OV element found the other when it was
            // re-filed (`IVP_Mindist_Manager::RecheckOvElement`,
            // `delegate_collisions_for_object(Object, NewObj)`). A guided
            // munition, small and fast, re-files far more often than what
            // it closes on and is the first side; the port's contact pass
            // has no OV tree (decision O19) and puts it first (D1085), so
            // its hit (`Guided::on_collision`) comes before the other
            // side's collision damage destroys and detonates it.
            let guided = |w: &Self, h: ObjHandle| {
                w.objects
                    .get(h)
                    .is_some_and(|o| o.kind == ObjectKind::Guided)
            };
            let swap = guided(self, b) && !guided(self, a);
            let ev = if swap { ev.turned() } else { ev };
            let ((a, sub_a), (b, sub_b)) = if swap {
                ((b, sub_b), (a, sub_a))
            } else {
                ((a, sub_a), (b, sub_b))
            };
            out.push(Contact {
                a,
                sub_a,
                b,
                sub_b,
                point: ev.point,
                normal: ev.surface_normal,
                relative_velocity: ev.relative_velocity,
            });
        }
        out
    }

    /// A bullet's hit on the client (`FClientBeamGameobj::Slot194`'s
    /// zeroed velocity and its end, `Slot1b0` without an explosion): the
    /// bullet stops and is dead, so it neither moves nor hits again; the
    /// beam list's update lets it go. False for anything but a live bullet.
    pub fn end_bullet(&mut self, h: ObjHandle) -> bool {
        let Some(o) = self.objects.get_mut(h) else {
            return false;
        };
        let KindData::Beam(b) = &mut o.data else {
            return false;
        };
        if o.dead || !b.projectile.is_alive() {
            return false;
        }
        b.velocity = Vector::ZERO;
        b.projectile.set_dead();
        true
    }

    /// `FClientGameobj::Slot1ac`'s damage: the speed of `own` relative to
    /// `other` (`sqrt((x*x + z*z) + y*y)`, stored to a float), then
    /// `Collision::CalcCollisionDamage(speed, other's mass, own mass)`.
    #[must_use]
    pub fn contact_damage(&self, own: ObjHandle, other: ObjHandle) -> f32 {
        let other_vel = self.velocity(other);
        let own_vel = self.velocity(own);
        let rx = r(e(own_vel.x) - e(other_vel.x));
        let ry = r(e(own_vel.y) - e(other_vel.y));
        let rz = r(e(own_vel.z) - e(other_vel.z));
        let own_mass = self.mass(own);
        let other_mass = self.mass(other);
        let speed = r(((e(rx) * e(rx) + e(rz) * e(rz)) + e(ry) * e(ry)).sqrt());
        let factor = self.data.constants.general.collision_damage_factor;
        calc_collision_damage_scaled(factor, speed, other_mass, own_mass)
    }

    /// `StarSystem_ResolveCollisionSide` (`Server/IServerImpl.cpp:3610`):
    /// the object and the sub-object of a body's part. A solar's free part
    /// stands for the solar (`GetRoot`, PT229). An equipped object
    /// hit anywhere but on its shield gives the hit to its first shield
    /// while that shield is functioning (`:3667-3678`).
    fn part_sub_obj(&self, key: u64, part_id: u32) -> Option<(ObjHandle, SubObjId)> {
        let h = ObjHandle::from_key(key);
        let o = self
            .objects
            .get(self.free_part(key).map_or(h, |(owner, _)| owner))?;
        if o.is(class::BEAM) {
            return Some((h, SUBOBJ_ID_ROOT));
        }
        // A physically attached item's body stands for its owner's item,
        // and a damage cap's for the part of the ship it sits on (PT137).
        let (owner, sub) = if let KindData::EquipmentObject {
            owner: Some(owner),
            equip,
        } = o.data
        {
            (owner, equip)
        } else {
            let instance = self.instance_of_key(key, part_id);
            let root = self.root_of_key(key);
            (root, self.inst_to_sub_obj_id(root, instance))
        };
        if neuron_core::id::sub_object::is_shield_equip_id(sub) {
            return Some((owner, sub));
        }
        let shield = self
            .objects
            .get(owner)
            .and_then(|o| o.equipped.as_deref())
            .and_then(|eq| eq.equipment.first(types::SHIELD))
            .filter(|e| match &e.kind {
                EquipKind::Shield(s) => s.is_functioning(super::spawn::shield_status(e)),
                _ => false,
            });
        Some((owner, shield.map_or(sub, |e| e.id)))
    }

    /// `GameObject::on_collision` (and `Bullet::on_collision`): a bullet
    /// hits the other object with its munition and dies; anything else
    /// deals the collision damage of the relative speed to the other.
    fn on_collision(
        &mut self,
        h: ObjHandle,
        sub: SubObjId,
        other: ObjHandle,
        other_sub: SubObjId,
        point: Vector,
        hooks: &mut dyn ServerHooks,
    ) {
        let (Some(o), Some(other_obj)) = (self.objects.get(h), self.objects.get(other)) else {
            return;
        };
        // A dynamic asteroid is the client's own object in the shared
        // `PhySys` (PT75): the server has no game object for it, so its
        // contacts make no server collision.
        if o.kind == ObjectKind::DynamicAsteroid || other_obj.kind == ObjectKind::DynamicAsteroid {
            return;
        }
        // `Guided::on_collision` runs whether or not the other side's
        // report destroyed the missile first.
        if o.kind == ObjectKind::Guided {
            self.guided_collision(h, other, other_sub, hooks);
            return;
        }
        if o.dead {
            return;
        }
        if let KindData::Beam(b) = &o.data {
            let (munition, shooter) = (b.munition, b.projectile.owner_id);
            let target_id = other_obj.simple.id;
            self.munition_collision_hooked(other, shooter, munition, other_sub, point, hooks);
            self.destroy_hooked(h, 1, target_id, hooks);
            return;
        }
        let other_id = other_obj.simple.id;
        if other_id == 0 || other_obj.simple.owner_player != 0 {
            return;
        }
        let own_vel = self.velocity(h);
        let other_vel = self.velocity(other);
        let rx = own_vel.x - other_vel.x;
        let ry = own_vel.y - other_vel.y;
        let rz = own_vel.z - other_vel.z;
        let own_mass = self.mass(h);
        let other_mass = self.mass(other);
        let speed = r(((e(rx) * e(rx) + e(rz) * e(rz)) + e(ry) * e(ry)).sqrt());
        let factor = self.data.constants.general.collision_damage_factor;
        let amount = calc_collision_damage_scaled(factor, speed, other_mass, own_mass);
        let id = self.objects.get(h).map_or(0, |o| o.simple.id);
        self.events.push(WorldEvent::Collision {
            a: id,
            b: other_id,
            speed,
            damage: amount,
        });
        let _ = sub;
        self.collision_damage_hooked(id, Some(h), other, other_sub, amount, hooks);
    }

    /// `StarSystem::collision_damage`: unless the PvP gate holds it, a live
    /// target's `damage_sub_obj` takes `amount` on `other_sub` in a cause-1
    /// list from `source`, owned by the source object's owner player (0
    /// without one), which is then applied. `source_object` is the object
    /// the caller found for the id (`find_object` in the target's system):
    /// the colliding object in the world's collision pass, the system's
    /// object or none for a client's report (`IServerImpl::SPObjCollision`).
    pub fn collision_damage_hooked(
        &mut self,
        source: u32,
        source_object: Option<ObjHandle>,
        other: ObjHandle,
        other_sub: SubObjId,
        amount: f32,
        hooks: &mut dyn ServerHooks,
    ) {
        if hooks.pvp_blocked(self, source_object, other) {
            return;
        }
        let inflictor_owner = source_object
            .and_then(|s| self.objects.get(s))
            .map_or(0, |o| o.simple.owner_player);
        let Some(target) = self.objects.get(other) else {
            return;
        };
        if target.dead {
            return;
        }
        let mut list = DamageList::new(CAUSE_GUN, source, inflictor_owner);
        match target.kind {
            // `Bullet::damage_sub_obj` does nothing.
            ObjectKind::Beam => return,
            // `Guided::damage_sub_obj` (and `Mine`'s) destroys.
            ObjectKind::Guided | ObjectKind::Mine => list.destroyed = true,
            _ => match hooks.hit_rule(self, other, Hit::SubObj) {
                HitRule::Ignore => {}
                HitRule::Destroy => list.destroyed = true,
                rule => {
                    let mut state = hooks.damage_state(self, other, inflictor_owner);
                    state.root_immune = rule == HitRule::RootImmune;
                    self.with_damage_target_state(other, state, |t, in_group, mount_of| {
                        damage_sub_obj(t, other_sub, amount, &mut list, in_group, mount_of);
                    });
                }
            },
        }
        self.apply_damage_list_hooked(other, &list, hooks);
    }

    /// `StarSystem::munition_collision`: the target's `munition_hit` fills a
    /// damage list (cause 1 for guns, 2 for missiles, 3 for mines), which is
    /// then applied.
    pub fn munition_collision(
        &mut self,
        target: ObjHandle,
        shooter: u32,
        munition: u32,
        sub: SubObjId,
        point: Vector,
    ) {
        self.munition_collision_hooked(target, shooter, munition, sub, point, &mut NoServerHooks);
    }

    /// [`World::munition_collision`] with the server's hooks; the shooter is
    /// the world's object with the id ([`World::munition_collision_from`]).
    pub fn munition_collision_hooked(
        &mut self,
        target: ObjHandle,
        shooter: u32,
        munition: u32,
        sub: SubObjId,
        point: Vector,
        hooks: &mut dyn ServerHooks,
    ) {
        // `find_object` in the target's system (PT273).
        let system = self.get(target).map_or(0, |o| o.physical.system);
        let shooter_object = self.find_in_system(system, shooter);
        self.munition_collision_from(target, shooter, shooter_object, munition, sub, point, hooks);
    }

    /// [`World::munition_collision_hooked`] with the shooter's object as the
    /// caller found it (`find_object` in the target's system for a client's
    /// report, `IServerImpl::SPMunitionCollision`): none is no shooter, so
    /// the PvP gate does not hold the damage and the list names no owner
    /// player; the list's inflictor is the id either way.
    #[allow(clippy::too_many_arguments)]
    pub fn munition_collision_from(
        &mut self,
        target: ObjHandle,
        shooter: u32,
        shooter_object: Option<ObjHandle>,
        munition: u32,
        sub: SubObjId,
        point: Vector,
        hooks: &mut dyn ServerHooks,
    ) {
        if hooks.pvp_blocked(self, shooter_object, target) {
            return;
        }
        let Some(t) = self.objects.get(target) else {
            return;
        };
        if t.dead {
            return;
        }
        let target_id = t.simple.id;
        let Some(arch) = self.data.archetypes.equipment.get(&munition).cloned() else {
            return;
        };
        let cause = match arch.root.object_type {
            0x200_0000 => damage::CAUSE_MISSILE,
            0x100_0000 => damage::CAUSE_MINE,
            _ => CAUSE_GUN,
        };
        let inflictor_owner = shooter_object
            .and_then(|s| self.objects.get(s))
            .map_or(0, |s| s.simple.owner_player);
        let mut list = DamageList::new(cause, shooter, inflictor_owner);
        let m = ProjectileArch::of(&arch).unwrap_or_default();
        let _ = point;
        match hooks.hit_rule(
            self,
            target,
            Hit::Munition {
                seeker: m.seeker != 0,
            },
        ) {
            HitRule::Ignore => {}
            HitRule::Destroy => list.destroyed = true,
            rule => {
                let immune = rule == HitRule::RootImmune;
                if immune && sub == SUBOBJ_ID_ROOT {
                    hooks.root_hit_ignored(self, target, &list);
                }
                let mut state = hooks.damage_state(self, target, inflictor_owner);
                state.root_immune = immune;
                self.with_damage_target_state(target, state, |t, in_group, mount_of| {
                    damage::munition_hit(t, &m, sub, &mut list, in_group, mount_of);
                });
            }
        }
        let (hull_before, shield_before) = self.objects.get(target).map_or((0.0, None), |t| {
            let shield = t.equipped.as_deref().and_then(|eq| {
                eq.equipment
                    .first(crate::equip::types::SHIELD)
                    .and_then(|e| match &e.kind {
                        crate::equip::EquipKind::Shield(s) => Some((e.id, s.hit_pts)),
                        _ => None,
                    })
            });
            (t.simple.hit_pts, shield)
        });
        self.events.push(WorldEvent::MunitionHit {
            target: target_id,
            shooter,
            munition,
            sub,
            damage: list.clone(),
            hull_before,
            shield_before,
        });
        self.apply_damage_list_hooked(target, &list, hooks);
    }

    /// Builds the [`DamageTarget`] of an object, without server state, and
    /// runs `f` with it.
    pub fn with_damage_target(
        &self,
        h: ObjHandle,
        f: impl FnOnce(
            &DamageTarget<'_>,
            &dyn Fn(&damage::ArchGroup, Option<neuron_core::scene::InstanceId>) -> bool,
            &dyn Fn(SubObjId) -> Option<neuron_core::scene::InstanceId>,
        ),
    ) {
        self.with_damage_target_state(h, DamageState::default(), f);
    }

    /// [`World::with_damage_target`] with the server's state of the object
    /// ([`ServerHooks::damage_state`]): its invincibility, the difficulty
    /// scale and whether its death fuse burns.
    pub fn with_damage_target_state(
        &self,
        h: ObjHandle,
        state: DamageState,
        f: impl FnOnce(
            &DamageTarget<'_>,
            &dyn Fn(&damage::ArchGroup, Option<neuron_core::scene::InstanceId>) -> bool,
            &dyn Fn(SubObjId) -> Option<neuron_core::scene::InstanceId>,
        ),
    ) {
        let Some(o) = self.objects.get(h) else {
            return;
        };
        let empty = crate::equip::EquipManager::default();
        let (equipment, groups, power, max_power, weapons_offline) = match o.equipped.as_deref() {
            Some(eq) => (
                &eq.equipment,
                &eq.arch_groups[..],
                eq.power,
                eq.max_power,
                eq.weapons_offline,
            ),
            None => (&empty, &[][..], 0.0, 0.0, false),
        };
        let mods = &self.data.weapon_mods;
        let shield_types = |shield: SubObjId| -> Vec<u32> {
            let Some(EquipKind::Shield(s)) = equipment.by_id(shield).map(|e| &e.kind) else {
                return Vec::new();
            };
            s.generators
                .iter()
                .filter_map(|g| match equipment.by_id(*g).map(|e| &e.kind) {
                    Some(EquipKind::ShieldGenerator(g)) => Some(g.shield_type),
                    _ => None,
                })
                .collect()
        };
        let modifier = |shield: SubObjId, weapon: u32| -> f64 {
            match equipment.by_id(shield).map(|e| &e.kind) {
                Some(EquipKind::Shield(s)) => {
                    s.weapon_modifier(weapon, &shield_types(shield), mods)
                }
                _ => 1.0,
            }
        };
        let g = &self.data.constants.general;
        let t = DamageTarget {
            hit_pts: o.simple.hit_pts,
            max_hit_pts: o.simple.max_hit_pts,
            owner_player: o.simple.owner_player,
            difficulty_scale: state.difficulty_scale,
            invincible: state.invincible,
            equipment,
            groups,
            power,
            max_power,
            weapons_offline,
            single_player: self.config.single_player,
            player_attached_equip_scale: g.player_attached_equip_hit_pts_scale,
            player_group_scale: g.player_collision_group_hit_pts_scale,
            shield_hull_damage_factor: self.data.constants.shield.hull_damage_factor,
            death_fuse_burning: state.death_fuse_burning,
            root_immune: state.root_immune,
            explosion_resistance: self
                .data
                .archetypes
                .ships
                .get(&o.archetype)
                .map(|a| a.eq_obj.root.explosion_resistance)
                .or_else(|| {
                    self.data
                        .archetypes
                        .solars
                        .get(&o.archetype)
                        .map(|a| a.eq_obj.root.explosion_resistance)
                })
                .or_else(|| {
                    // A loot container's, a mine's, a counter-measure's or
                    // a guided munition's archetype (`Root`).
                    self.data
                        .archetypes
                        .equipment
                        .get(&o.archetype)
                        .map(|a| a.root.explosion_resistance)
                })
                .unwrap_or(1.0),
            shield_modifier: &modifier,
        };
        let in_group = |g: &damage::ArchGroup, i: Option<neuron_core::scene::InstanceId>| {
            g.is_inst_in_group(i)
        };
        let mount_of = |id: SubObjId| -> Option<neuron_core::scene::InstanceId> {
            equipment
                .by_id(id)
                .and_then(|e| e.mount.as_ref())
                .and_then(|m| m.instance)
        };
        f(&t, &in_group, &mount_of);
    }

    /// `EqObj::apply_damage_list` (and `GameObject`'s for objects without
    /// equipment): the root, power, group and equipment entries, then the
    /// object's destruction when the list says so.
    pub fn apply_damage_list(&mut self, h: ObjHandle, list: &DamageList) {
        self.apply_damage_list_hooked(h, list, &mut NoServerHooks);
    }

    /// [`World::apply_damage_list`] with the server's hooks: the server
    /// sees the list first and may keep it (`is_damage_blocked`, the
    /// damage-callback latch), then the entries are written, then outside
    /// single player the destroyed sub-objects go at once
    /// (`World::destroy_sub_objs`), then the server's part runs (its
    /// dispatches), then a destroyed object is destroyed (`destroy(1,
    /// inflictor)`). In single player an item or group whose entry
    /// destroys it is marked destroyed as its entry is written.
    pub fn apply_damage_list_hooked(
        &mut self,
        h: ObjHandle,
        list: &DamageList,
        hooks: &mut dyn ServerHooks,
    ) {
        if self.objects.get(h).is_none_or(|o| o.dead) {
            return;
        }
        let mut owned = list.clone();
        if !hooks.before_damage_list(self, h, &mut owned) {
            return;
        }
        let now = self.time;
        let stack_rule = hooks.cargo_stack_rule(self, h);
        if self.objects.get(h).is_none_or(|o| o.dead) {
            return;
        }
        let single_player = self.config.single_player;
        for index in 0..owned.entries.len() {
            // The server's part of the entry (`EqObj::apply_*_entry`'s
            // event, behaviour notice and fuses) before it is written.
            hooks.damage_entry(self, h, &mut owned, index);
            let entry = &owned.entries[index];
            let Some(o) = self.objects.get_mut(h) else {
                break;
            };
            let id = entry.sub_obj_id;
            if id == SUBOBJ_ID_ROOT {
                o.set_hit_pts(entry.hit_pts);
                continue;
            }
            let Some(eq) = o.equipped.as_deref_mut() else {
                continue;
            };
            if id == SUBOBJ_ID_POWER {
                eq.power = entry.hit_pts;
            } else if neuron_core::id::sub_object::is_arch_group_id(id) {
                // `EqObj::apply_group_entry`: the hit points only; in
                // single player the client destroys the group
                // ([`World::client_destroy_groups`]).
                if let Some(g) = eq.arch_groups.iter_mut().find(|g| g.id == id) {
                    g.hit_pts = entry.hit_pts;
                }
            } else if neuron_core::id::sub_object::is_equip_id(id)
                && let Some(equip) = eq.equipment.by_id_mut(id)
            {
                if equip.is_destroyed() {
                    continue;
                }
                let status = super::spawn::shield_status(equip);
                let max = equip.arch.hit_pts;
                let crate::equip::Equip { kind, events, .. } = equip;
                if let EquipKind::Shield(s) = kind {
                    if owned.cause == damage::CAUSE_SHIELD_BATTERY {
                        s.battery_boost(entry.hit_pts, status, now, events);
                    } else {
                        s.set_hit_points(entry.hit_pts, status, now, events);
                    }
                } else if let EquipKind::Cargo(c) = kind
                    && stack_rule
                    && c.count > 1
                {
                    // `EqObj::apply_equip_entry`: a spent unit of a stack
                    // leaves it.
                    if entry.hit_pts == 0.0 {
                        c.remove_from_stack(1, max);
                    } else {
                        c.hit_pts = entry.hit_pts;
                    }
                } else {
                    equip.set_hit_points(entry.hit_pts);
                }
                if single_player && entry.hit_pts <= 0.0 && entry.fate != Fate::None {
                    if let Some(a) = &mut equip.attached {
                        a.fate = entry.fate;
                    }
                    equip.destroy();
                }
            }
        }
        if !single_player && !owned.entries.is_empty() {
            self.destroy_sub_objs(h, &owned);
        }
        let weapons_offline = self
            .objects
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .is_some_and(|e| e.weapons_offline);
        self.sync_shield_collisions(h);
        hooks.after_damage_list(self, h, &mut owned);
        if owned.destroyed && !weapons_offline {
            self.kill(h, owned.inflictor_id, hooks);
        }
        hooks.damage_list_done(self, h);
    }

    /// The entries of a damage list written to a remote client's own object
    /// (the damage slot's multiplayer arm, `client_gameobj.cpp:978-992`,
    /// `:1352-1409` and `:5206-5233`): the root's are the hull's; on an
    /// equipped object the power's, an item's and a group's too, where a
    /// list of a shield battery (`battery`, cause 0x13) brings a shield
    /// back at once, and a spent unit of a cargo stack leaves it; on a
    /// container any other entry is its contents', a spent one costing a
    /// unit. The items and groups the list destroys are
    /// [`World::client_destroy_equipment`]'s and
    /// [`World::client_destroy_groups`]'.
    pub fn client_apply_damage_entries(
        &mut self,
        h: ObjHandle,
        entries: &[DamageEntry],
        battery: bool,
    ) {
        let now = self.time;
        let refill = self
            .objects
            .get(h)
            .and_then(|o| match &o.data {
                KindData::Loot(l) => self.data.archetypes.equipment.get(&l.contents_arch),
                _ => None,
            })
            .map_or(0.0, |arch| arch.root.hit_pts);
        let Some(o) = self.objects.get_mut(h) else {
            return;
        };
        for entry in entries {
            let id = entry.sub_obj_id;
            if id == SUBOBJ_ID_ROOT {
                o.set_hit_pts(entry.hit_pts);
                continue;
            }
            if let KindData::Loot(l) = &mut o.data {
                if entry.hit_pts > 0.0 {
                    l.contents_hit_pts = entry.hit_pts;
                } else {
                    l.units = l.units.wrapping_sub(1);
                    l.contents_hit_pts = refill;
                }
                continue;
            }
            let Some(eq) = o.equipped.as_deref_mut() else {
                continue;
            };
            if id == SUBOBJ_ID_POWER {
                eq.power = entry.hit_pts;
            } else if neuron_core::id::sub_object::is_equip_id(id) {
                let Some(equip) = eq.equipment.by_id_mut(id) else {
                    continue;
                };
                let status = super::spawn::shield_status(equip);
                let max = equip.arch.hit_pts;
                let crate::equip::Equip { kind, events, .. } = equip;
                match kind {
                    EquipKind::Shield(s) => {
                        if battery {
                            s.battery_boost(entry.hit_pts, status, now, events);
                        } else {
                            s.set_hit_points(entry.hit_pts, status, now, events);
                        }
                    }
                    EquipKind::Cargo(c) if c.count > 1 && entry.hit_pts == 0.0 => {
                        c.remove_from_stack(1, max);
                    }
                    _ => equip.set_hit_points(entry.hit_pts),
                }
            } else if let Some(g) = eq.arch_groups.iter_mut().find(|g| g.id == id) {
                g.hit_pts = entry.hit_pts;
            }
        }
        self.sync_shield_collisions(h);
    }

    /// What an item's `Destroy` does to its shield links before the item
    /// goes. A generator leaves its shield (`CEShieldGenerator::Destroy`:
    /// `RemGen` on the linked shield, `Common/common_ceshield.cpp:127`),
    /// which without a generator left has no capacity and goes offline; a
    /// shield unlinks its generators (`CEShield::Destroy`), whose own
    /// destruction then finds none. Nothing for any other item, or for one
    /// already unlinked.
    fn unlink_shield(&mut self, h: ObjHandle, id: SubObjId) {
        let now = self.time;
        let Some(eq) = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
        else {
            return;
        };
        let shield = match eq.equipment.by_id_mut(id).map(|e| &mut e.kind) {
            Some(EquipKind::ShieldGenerator(g)) => g.linked_shield.take(),
            Some(EquipKind::Shield(s)) => {
                for generator in std::mem::take(&mut s.generators) {
                    if let Some(EquipKind::ShieldGenerator(g)) =
                        eq.equipment.by_id_mut(generator).map(|e| &mut e.kind)
                    {
                        g.linked_shield = None;
                    }
                }
                return;
            }
            _ => None,
        };
        let Some(shield) = shield else {
            return;
        };
        let linked = match eq.equipment.by_id(shield).map(|e| &e.kind) {
            Some(EquipKind::Shield(s)) => s.generators.clone(),
            _ => return,
        };
        let remaining: Vec<_> = linked
            .into_iter()
            .filter_map(|g| match &eq.equipment.by_id(g)?.kind {
                EquipKind::ShieldGenerator(state) => Some((g, state.clone())),
                _ => None,
            })
            .collect();
        let remaining: Vec<_> = remaining.iter().map(|(g, state)| (*g, state)).collect();
        if let Some(e) = eq.equipment.by_id_mut(shield) {
            let status = super::spawn::shield_status(e);
            let crate::equip::Equip { kind, events, .. } = e;
            if let EquipKind::Shield(s) = kind {
                s.rem_gen(id, &remaining, status, now, events);
            }
        }
        self.sync_shield_collisions(h);
    }

    /// `CEqObj::destroy_sub_objs(List, false)`, then `CEquipManager::
    /// CleanUp` (`Common/common_ceqobj.cpp:1508-1566`,
    /// `common_carchgroup.cpp:836-920`), which a multiplayer server's
    /// `EqObj::apply_damage_list` runs once the entries are written
    /// (`Server/server_gameobject.cpp:1433-1441`). Each entry with a fate,
    /// in the list's order: an item is destroyed (`CEquip::Destroy`), an
    /// attached one first taking the entry's fate, a separated one the
    /// health proxy's (it vanishes: no debris on a server), and disconnected
    /// ([`World::disconnect_destroyed`]); a group's entry tells every item
    /// ([`World::notify_arch_group_destroyed`]). Then
    /// `DestroyGroups`: each group an entry gives a fate is killed with it,
    /// and every killed group destroys its lower groups and itself
    /// ([`World::destroy_group_state`]). Then the destroyed items leave the
    /// lists (not on a solar). The owner's `notify` events (3 to 8) have no
    /// listener on a server.
    pub(crate) fn destroy_sub_objs(&mut self, h: ObjHandle, list: &DamageList) {
        for entry in &list.entries {
            if entry.fate == Fate::None {
                continue;
            }
            let id = entry.sub_obj_id;
            if neuron_core::id::sub_object::is_equip_id(id) {
                let Some(equip) = self
                    .objects
                    .get_mut(h)
                    .and_then(|o| o.equipped.as_deref_mut())
                    .and_then(|eq| eq.equipment.by_id_mut(id))
                else {
                    continue;
                };
                if let Some(a) = &mut equip.attached {
                    a.fate = if entry.fate == Fate::Separated {
                        Fate::HealthProxy
                    } else {
                        entry.fate
                    };
                }
                // `IsConnected`: mounted, with an attachment on a live root.
                let connected = equip.mount.as_ref().is_some_and(|m| m.connected)
                    && equip
                        .attached
                        .as_ref()
                        .and_then(|a| a.attachment)
                        .is_some_and(|a| a.root_instance().is_some());
                let fate = equip.attached.as_ref().map(|a| a.fate);
                let attachment = if connected {
                    equip.attached.as_mut().and_then(|a| a.attachment.take())
                } else {
                    None
                };
                equip.destroy();
                self.unlink_shield(h, id);
                if let (Some(fate), Some(attachment)) = (fate, attachment) {
                    self.disconnect_destroyed(h, attachment, fate);
                }
            } else if neuron_core::id::sub_object::is_arch_group_id(id) {
                self.notify_arch_group_destroyed(h, id);
            }
        }
        let _ = self.destroy_groups(h, list);
        let solar = self
            .objects
            .get(h)
            .is_some_and(|o| o.kind == ObjectKind::Solar);
        if let Some(eq) = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
        {
            eq.equipment.clean_up(solar);
        }
    }

    /// The client's part of a damage list in single player
    /// (`FClientEquippedObj`'s damage slot, `client_gameobj.cpp:1411`,
    /// `CEqObj::destroy_sub_objs(Damage, true)`), as far as the collision
    /// groups go ([`World::destroy_groups`]): the groups the entries give a
    /// fate are killed and destroyed, and each separation is answered for
    /// the client's `notify(7)` (`SpawnPartDebris`); each group whose parts
    /// go in place is answered for its `notify(8)` ([`InPlaceDetach`]). The
    /// items' part is [`World::client_destroy_equipment`].
    pub fn client_destroy_groups(
        &mut self,
        h: ObjHandle,
        list: &DamageList,
    ) -> (Vec<GroupSeparation>, Vec<InPlaceDetach>) {
        if self.objects.get(h).is_none_or(|o| o.equipped.is_none()) {
            return (Vec::new(), Vec::new());
        }
        self.in_place_sink = Some(Vec::new());
        let separations = self.destroy_groups(h, list);
        (separations, self.in_place_sink.take().unwrap_or_default())
    }

    /// The end of a remote client's damage list on its own object
    /// (`CEqObj::destroy_sub_objs(Damage, true)`): the destroyed items leave
    /// the lists (`CEquipManager::CleanUp`), not on a solar. In single
    /// player the object is the server's too, and keeps them (D1429).
    pub fn client_clean_up(&mut self, h: ObjHandle) {
        let Some(o) = self.objects.get_mut(h) else {
            return;
        };
        let solar = o.kind == ObjectKind::Solar;
        let Some(eq) = o.equipped.as_deref_mut() else {
            return;
        };
        eq.equipment.clean_up(solar);
    }

    /// `CEquip::NotifyArchGroupDestroyed(group)` on every item, while the
    /// group's parts are still in place: an engine loses the nozzles on it
    /// (`CEEngine`), and a light or an attached effect whose hardpoint is on
    /// one of its parts disconnects and tells its listener that it goes
    /// (`CELightEquip`, `CEAttachedFX`), without being destroyed.
    fn notify_arch_group_destroyed(&mut self, h: ObjHandle, group: SubObjId) {
        let root = self.sub_obj_id_to_inst(h, group);
        let Some(eq) = self.get(h).and_then(|o| o.equipped.as_deref()) else {
            return;
        };
        let on_group: Vec<SubObjId> = eq
            .equipment
            .iter()
            .filter(|e| matches!(e.type_bits, types::LIGHT | types::ATTACHED_FX))
            .filter(|e| {
                let mount = e.mount.as_ref().filter(|m| m.connected);
                root.is_some() && mount.is_some_and(|m| self.is_descendant(root, m.instance))
            })
            .map(|e| e.id)
            .collect();
        let Some(eq) = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
        else {
            return;
        };
        for e in eq.equipment.iter_mut() {
            let gone = on_group.contains(&e.id);
            let crate::equip::Equip {
                kind,
                events,
                mount,
                ..
            } = e;
            if let EquipKind::Engine(engine) = kind {
                engine.arch_group_destroyed(group, events);
            }
            if gone && let Some(mount) = mount {
                mount.connected = false;
                mount.instance = None;
                events.push(crate::equip::EquipEvent::Destroying);
            }
        }
    }

    /// The items' part of the client's damage list in single player
    /// (`CEqObj::destroy_equipment(Damage, true)`, `common_ceqobj.cpp:
    /// 1503`, from `FClientEquippedObj`'s damage slot). The server's
    /// single-player branch already marked each item its entry gives a
    /// fate destroyed (the client and server share the object, decision
    /// O64) but left it on its owner; here each such attached item takes
    /// the entry's fate (with `true`, a separated one stays separated) and
    /// disconnects ([`World::disconnect_attached`]), in the list's order. A
    /// group's entry tells every item, as on a server
    /// ([`World::notify_arch_group_destroyed`], PT133).
    /// The separations (`notify(5)`).
    pub fn client_destroy_equipment(
        &mut self,
        h: ObjHandle,
        list: &DamageList,
    ) -> (Vec<EquipSeparation>, Vec<InPlaceDetach>) {
        self.in_place_sink = Some(Vec::new());
        let mut out = Vec::new();
        for entry in &list.entries {
            if entry.fate == Fate::None {
                continue;
            }
            if neuron_core::id::sub_object::is_arch_group_id(entry.sub_obj_id) {
                self.notify_arch_group_destroyed(h, entry.sub_obj_id);
            }
            if !neuron_core::id::sub_object::is_equip_id(entry.sub_obj_id) {
                continue;
            }
            let Some(equip) = self
                .objects
                .get_mut(h)
                .and_then(|o| o.equipped.as_deref_mut())
                .and_then(|eq| eq.equipment.by_id_mut(entry.sub_obj_id))
            else {
                continue;
            };
            let (id, arch_id) = (equip.id, equip.arch_id);
            let Some(a) = equip.attached.as_mut() else {
                if !equip.is_destroyed() {
                    equip.destroy();
                }
                self.unlink_shield(h, id);
                continue;
            };
            a.fate = entry.fate;
            // Still on a live root: not yet disconnected.
            let attachment = a
                .attachment
                .filter(|x| x.root_instance().is_some())
                .and_then(|_| a.attachment.take());
            if !equip.is_destroyed() {
                equip.destroy();
            }
            self.unlink_shield(h, id);
            if let Some(attachment) = attachment
                && let Some(separation) =
                    self.disconnect_attached(h, id, arch_id, attachment, entry.fate)
            {
                out.push(separation);
            }
        }
        (out, self.in_place_sink.take().unwrap_or_default())
    }

    /// The world's part of the client's explosion of an equipped object
    /// (`FClientEquippedObj::Slot1b0`, `client_gameobj.cpp:1540`). Every
    /// item not yet destroyed (the default `CEquipTraverser`), in the
    /// traversal's order: an attached one other than a shield takes the
    /// separated fate, and each is destroyed (`CEquip::Destroy`; an
    /// external one disconnects, [`World::disconnect_attached`]), so each
    /// connected attached item with that fate comes off as a piece the
    /// owner's `notify(5)` answers. Then every collision group not yet
    /// destroyed is killed with the destroyed fate (`CArchGroup::Kill(1)`)
    /// and the dead groups are destroyed (`DestroyDeadGroups`), which
    /// separates none. The separations, in order.
    pub fn client_explode_equipped(&mut self, h: ObjHandle) -> Vec<EquipSeparation> {
        let mut out = Vec::new();
        let Some(slots) = self
            .objects
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .map(|eq| eq.equipment.traverse(types::ALL, false))
        else {
            return out;
        };
        for slot in slots {
            let Some(equip) = self
                .objects
                .get_mut(h)
                .and_then(|o| o.equipped.as_deref_mut())
                .and_then(|eq| eq.equipment.get_mut(slot))
            else {
                continue;
            };
            let (id, arch_id, shield) = (equip.id, equip.arch_id, equip.type_bits == types::SHIELD);
            if let Some(a) = &mut equip.attached
                && !shield
            {
                a.fate = Fate::Separated;
            }
            // `IsConnected`: mounted, with an attachment on a live root.
            let connected = equip.mount.as_ref().is_some_and(|m| m.connected)
                && equip
                    .attached
                    .as_ref()
                    .and_then(|a| a.attachment)
                    .is_some_and(|a| a.root_instance().is_some());
            let fate = equip.attached.as_ref().map(|a| a.fate);
            let attachment = if connected {
                equip.attached.as_mut().and_then(|a| a.attachment.take())
            } else {
                None
            };
            equip.destroy();
            self.unlink_shield(h, id);
            if let (Some(fate), Some(attachment)) = (fate, attachment)
                && let Some(separation) = self.disconnect_attached(h, id, arch_id, attachment, fate)
            {
                out.push(separation);
            }
        }
        if let Some(eq) = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
        {
            for g in &mut eq.arch_groups {
                if g.state != GroupState::Destroyed {
                    g.state = GroupState::Killed;
                    g.fate = Fate::Destroyed;
                }
            }
        }
        self.destroy_dead_groups(h);
        out
    }

    /// `CAttachedEquip::Disconnect` of a connected item on the client
    /// (`Common/common_cattachedequip.cpp:160-205`). With the separated
    /// fate (`FATE_DEBRIS`): `ComputeExplosiveImpulses` of its root scaled
    /// by the archetype's `parent_impulse` and `child_impulse`, the
    /// attachment's disconnect into a piece ([`World::attachment_debris`]),
    /// the child push on the piece and the parent push on the owner at the
    /// point; the piece is the owner's `notify(5)`. Any other fate goes as
    /// on a server ([`World::disconnect_destroyed`]).
    fn disconnect_attached(
        &mut self,
        h: ObjHandle,
        id: SubObjId,
        arch_id: u32,
        attachment: crate::equip::Attachment,
        fate: Fate,
    ) -> Option<EquipSeparation> {
        if fate != Fate::Separated {
            // `notify(6)` before the attachment lets go, unless the item
            // stays on its owner (`FATE_STAY`).
            if fate != Fate::Destroyed
                && let Some(root) = attachment.root_instance()
            {
                self.note_in_place(h, root);
            }
            self.disconnect_destroyed(h, attachment, fate);
            return None;
        }
        let arch = self.data.archetypes.equipment.get(&arch_id).cloned()?;
        let attached = arch.attached().copied().unwrap_or_default();
        let root = attachment.root_instance()?;
        let (parent, child, point) = self.explosive_impulses(root);
        let scale =
            |v: Vector, k: f32| Vector::new(r(e(v.x) * e(k)), r(e(v.y) * e(k)), r(e(v.z) * e(k)));
        let (parent, child) = (
            scale(parent, attached.parent_impulse),
            scale(child, attached.child_impulse),
        );
        let piece = self.attachment_debris(h, attachment, &arch);
        if let Some(piece) = piece {
            self.add_impulse_at_point(piece, child, point);
        }
        self.add_impulse_at_point(h, parent, point);
        piece.map(|piece| EquipSeparation {
            owner: h,
            equip: id,
            piece,
            debris_type: attached.debris_type,
            separation_explosion: attached.separation_explosion,
        })
    }

    /// The attachment's `Disconnect(Equip, true)`
    /// (`Common/common_cattachment.cpp`). A physical one
    /// (`CPhysAttachment`): `DetachInstance` of its root, which is the
    /// equipment object's own, so the object's body leaves the owner's
    /// core (`PhySys::Detach`: the default damping, the archetype's mass
    /// and rotation inertia) and the object is the piece. A non-physical
    /// one (`CNonPhysAttachment`): the owner's first part-map entry of the
    /// hardpoint goes, the joint goes, and the item's instance becomes a
    /// new equipment object of the archetype where it was, with a body of
    /// its model (`BuildIVP_Real`: the archetype's mass, no damping, the
    /// owner's id in base 24, collisions on, the rotation inertia) that
    /// takes the owner's velocity; without a body it is released.
    fn attachment_debris(
        &mut self,
        h: ObjHandle,
        attachment: crate::equip::Attachment,
        arch: &crate::data::archetype::equipment::Equipment,
    ) -> Option<ObjHandle> {
        use crate::object::{EngineObject, Object, PartMapEntry, Physical};
        let inertia = arch
            .root
            .has_rotation_inertia
            .then(|| Vector::from_words(arch.root.rotation_inertia));
        match attachment {
            crate::equip::Attachment::Physical { object, instance } => {
                self.scene.destroy_joint(instance);
                let constants = self.physics.constants().clone();
                let parms = neuron_core::physics::DetachParms {
                    linear_damping: constants.default_linear_damping,
                    angular_damping: constants.default_angular_damping,
                    name: Vec::new(),
                    mass: arch.root.mass,
                    inertia,
                };
                if let Some((system, body)) = self.body(object)
                    && let Some(world) = self.physics.world_mut(system)
                {
                    let split = world.detach(body, &parms).unwrap_or(body);
                    if let Some(o) = self.objects.get_mut(object) {
                        o.physical.body = Some(split);
                    }
                }
                if let Some(o) = self.objects.get_mut(object)
                    && let KindData::EquipmentObject { owner, .. } = &mut o.data
                {
                    *owner = None;
                }
                self.objects.get(object).is_some().then_some(object)
            }
            crate::equip::Attachment::NonPhysical {
                instance, hp_crc, ..
            } => {
                let instance = instance?;
                if let Some(o) = self.objects.get_mut(h)
                    && let Some(i) = o.physical.part_map.iter().position(|p| p.part_id == hp_crc)
                {
                    o.physical.part_map.remove(i);
                }
                let (orientation, position) = self.instance_frame(Some(instance));
                self.scene.destroy_joint(Some(instance));
                self.scene.set_instance_matrix(
                    Some(instance),
                    &neuron_core::math::Transform::new(orientation, position),
                );
                self.scene.update_instance(Some(instance), 0);
                let o = self.objects.get(h)?;
                let (system, owner_id) = (o.physical.system, o.simple.id);
                let tree = self.instance_tree(Some(instance));
                let mut physical = Physical {
                    system,
                    ..Physical::default()
                };
                for i in &tree {
                    let (_, crc) = self.scene.instance_name(Some(*i));
                    physical.part_map.push(PartMapEntry {
                        part_id: crc,
                        instance: Some(*i),
                        shield_part: false,
                    });
                }
                let obj = Object {
                    kind: ObjectKind::EquipmentObject,
                    archetype: arch.root.nickname,
                    arch_mass: arch.root.mass,
                    engine: EngineObject {
                        instance: Some(instance),
                        orientation,
                        position,
                        ..EngineObject::default()
                    },
                    physical,
                    simple: super::spawn::simple_for(&arch.root),
                    equipped: None,
                    data: KindData::EquipmentObject {
                        owner: None,
                        equip: 0,
                    },
                    dead: false,
                    transit: None,
                };
                let piece = self.insert(system, obj);
                for i in &tree {
                    self.instances.insert(*i, piece);
                }
                self.refresh_parts(h);
                let parms = neuron_core::physics::CreateParms {
                    mass: arch.root.mass,
                    linear_damping: 0.0,
                    angular_damping: Vector::ZERO,
                    name: crate::object::projectile::itoa_radix24(owner_id),
                    enable_collisions: true,
                    inertia,
                };
                self.build_body(piece, parms, None, false);
                if self.body(piece).is_none() {
                    self.destroy(piece, 0);
                    return None;
                }
                let velocity = self.velocity(h);
                self.add_to_velocity(piece, velocity);
                Some(piece)
            }
        }
    }

    /// `CArchGroupManager::DestroyGroups(List)` (`common_carchgroup.cpp:
    /// 834-866`): each entry for a group with a fate kills that group with
    /// it unless it is dead already, then every killed group ends the
    /// owner's animations (`flush_animations`), destroys its lower groups
    /// and itself. The separations, in order.
    pub(crate) fn destroy_groups(
        &mut self,
        h: ObjHandle,
        list: &DamageList,
    ) -> Vec<GroupSeparation> {
        let mut out = Vec::new();
        if let Some(eq) = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
        {
            for entry in &list.entries {
                if !neuron_core::id::sub_object::is_arch_group_id(entry.sub_obj_id)
                    || entry.fate == Fate::None
                {
                    continue;
                }
                if let Some(g) = eq
                    .arch_groups
                    .iter_mut()
                    .find(|g| g.id == entry.sub_obj_id)
                    .filter(|g| !g.is_dead())
                {
                    g.state = GroupState::Killed;
                    g.fate = entry.fate;
                }
            }
        }
        out.extend(self.destroy_dead_groups(h));
        out
    }

    /// `CArchGroupManager::DestroyDeadGroups` (`common_carchgroup.cpp:
    /// 818-834`): every killed group destroys its lower groups and itself.
    /// The separations, in order.
    pub(crate) fn destroy_dead_groups(&mut self, h: ObjHandle) -> Vec<GroupSeparation> {
        let mut out = Vec::new();
        for id in self.group_ids(h) {
            let killed = self
                .group(h, id)
                .is_some_and(|g| g.state == GroupState::Killed);
            if killed {
                self.flush_bay_animation(h);
                self.destroy_lower_groups(h, id, &mut out);
                out.extend(self.destroy_group_state(h, id));
            }
        }
        out
    }

    /// The object's collision groups' ids in the group map's order (by id).
    fn group_ids(&self, h: ObjHandle) -> Vec<SubObjId> {
        let mut ids: Vec<SubObjId> = self
            .objects
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .map(|eq| eq.arch_groups.iter().map(|g| g.id).collect())
            .unwrap_or_default();
        ids.sort_unstable();
        ids
    }

    fn group(&self, h: ObjHandle, id: SubObjId) -> Option<&damage::ArchGroup> {
        self.objects
            .get(h)?
            .equipped
            .as_deref()?
            .arch_groups
            .iter()
            .find(|g| g.id == id)
    }

    /// `CArchGroupManager::DestroyLowerGroups(Dead)` (`common_carchgroup.cpp:
    /// 881-930`): every other group whose root instance is in the dead
    /// group's, in id order, destroys its own lower groups and itself when
    /// it is killed or destroyed; a living one is deleted (the C++ warns).
    /// When the deleted group was the first, the walk resumes at the last
    /// one, as the C++ port's iterator does.
    fn destroy_lower_groups(
        &mut self,
        h: ObjHandle,
        dead: SubObjId,
        out: &mut Vec<GroupSeparation>,
    ) {
        let Some(dead_group) = self.group(h, dead).cloned() else {
            return;
        };
        let ids = self.group_ids(h);
        let mut index = 0;
        while index < ids.len() {
            let id = ids[index];
            index += 1;
            let Some(g) = self.group(h, id) else {
                continue;
            };
            if id == dead || !dead_group.is_inst_in_group(g.root_instance) {
                continue;
            }
            if g.is_dead() {
                self.destroy_lower_groups(h, id, out);
                out.extend(self.destroy_group_state(h, id));
            } else {
                let first = self.group_ids(h).first() == Some(&id);
                if let Some(eq) = self
                    .objects
                    .get_mut(h)
                    .and_then(|o| o.equipped.as_deref_mut())
                {
                    eq.arch_groups.retain(|x| x.id != id);
                }
                if first {
                    index = ids.len().saturating_sub(1).max(index);
                }
            }
        }
    }

    /// `CArchGroup::Destroy` (`common_carchgroup.cpp:186-256`): a separable
    /// group on a live root instance leaves the object's body. Separated
    /// (fate 2): `ComputeExplosiveImpulses` of its root, `DetachInstance`
    /// (`PhySys_SplitInstance`, [`World::split_instance`]) into a piece with
    /// the group's mass and inertia named after the owner's id, the child
    /// push on the piece and the parent push on the owner at the point, and
    /// the owner's `notify(7)`: the separation is answered. A client's pass
    /// takes the piece over (`RetreiveDestroyedObj`); on a server nobody
    /// does, and the group keeps it until the owner goes
    /// (`~CArchGroup`, [`World::remove_now`]). With the health
    /// proxy's or a loot fate the parts go in place (`DetachInstanceInPlace`,
    /// `notify(8)`). The group is destroyed (state 3).
    pub(crate) fn destroy_group_state(
        &mut self,
        h: ObjHandle,
        id: SubObjId,
    ) -> Option<GroupSeparation> {
        let g = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
            .and_then(|eq| eq.arch_groups.iter_mut().find(|g| g.id == id))?;
        let root = if g.separable {
            g.root_instance.take()
        } else {
            None
        };
        let fate = g.fate;
        let arch = (
            g.mass,
            g.rotation_inertia,
            g.parent_impulse,
            g.child_impulse,
            g.debris_type,
            g.separation_explosion,
        );
        let (dmg_objs, group_dmg_objs) = (g.dmg_objs.clone(), g.group_dmg_objs.clone());
        g.state = GroupState::Destroyed;
        let root = root?;
        // `AttachDamageObjs(Owner, ParentDamageObjs())`, whatever the fate.
        self.attach_damage_objs(h, h, &dmg_objs);
        match fate {
            Fate::Separated => {
                let (mass, inertia, parent_impulse, child_impulse, debris_type, explosion) = arch;
                let (parent, child, point) = self.explosive_impulses(root);
                let scale = |v: Vector, k: f32| {
                    Vector::new(r(e(v.x) * e(k)), r(e(v.y) * e(k)), r(e(v.z) * e(k)))
                };
                let (parent, child) = (scale(parent, parent_impulse), scale(child, child_impulse));
                let owner_id = self.objects.get(h).map_or(0, |o| o.simple.id);
                let parms = neuron_core::physics::CreateParms {
                    mass,
                    linear_damping: 0.0,
                    angular_damping: Vector::ZERO,
                    name: crate::object::projectile::itoa_radix24(owner_id),
                    enable_collisions: false,
                    inertia: inertia.map(Vector::from_words),
                };
                let piece = self.split_instance(h, root, parms)?;
                // `AttachDamageObjs(DestroyedObj, GroupDamageObjs())`.
                self.attach_damage_objs(h, piece, &group_dmg_objs);
                if self.in_place_sink.is_none()
                    && let Some(g) = self
                        .objects
                        .get_mut(h)
                        .and_then(|o| o.equipped.as_deref_mut())
                        .and_then(|eq| eq.arch_groups.iter_mut().find(|g| g.id == id))
                {
                    g.destroyed_obj = Some(piece);
                }
                self.add_impulse_at_point(piece, child, point);
                self.add_impulse_at_point(h, parent, point);
                Some(GroupSeparation {
                    owner: h,
                    group: id,
                    piece,
                    debris_type,
                    separation_explosion: explosion,
                })
            }
            Fate::HealthProxy | Fate::Loot | Fate::LootSilent => {
                // `notify(8)` before `DetachInstanceInPlace`.
                self.note_in_place(h, root);
                self.detach_instance_in_place(h, root);
                None
            }
            _ => None,
        }
    }

    /// `CArchGroup::AttachDamageObjs(target, list)` (`common_carchgroup.cpp:
    /// 96-153`): each entry whose hardpoint is on `target`'s instance tree
    /// and not yet marked on the group's owner `owner` (its
    /// `attached_damage_objs`) is marked, and its `[Simple]` archetype's
    /// model becomes an object of its own (`CObject::Alloc(ClassObject)`,
    /// `create_instance`, `open`) whose `DpConnect` is joined to the
    /// hardpoint (`ConnectHardpoints`). When the join holds, the object gets
    /// a body (the archetype's mass, the default damping, collisions on,
    /// `target`'s collision group) merged into `target`'s (`PhySys::Attach`).
    /// An entry whose archetype the data does not have is passed over (the
    /// reference reads through the null), and one whose join fails makes
    /// no object (the reference's is left unconnected and unlisted).
    pub(crate) fn attach_damage_objs(
        &mut self,
        owner: ObjHandle,
        target: ObjHandle,
        list: &[crate::data::archetype::eq_obj::DamageObj],
    ) {
        for info in list {
            let Some(root) = self.objects.get(target).and_then(|o| o.engine.instance) else {
                return;
            };
            let name = self.strings.get(info.hardpoint).to_vec();
            let Some((parent, _)) = self.find_hardpoint(Some(root), &name) else {
                continue;
            };
            let Some(eq) = self
                .objects
                .get_mut(owner)
                .and_then(|o| o.equipped.as_deref_mut())
            else {
                return;
            };
            if !eq.attached_damage_objs.insert(info.hardpoint) {
                continue;
            }
            let Some(simple) = self.data.archetypes.simples.get(&info.arch).cloned() else {
                continue;
            };
            let path = self.strings.get(simple.da_archetype).to_vec();
            let Some(model) = self.create_scene_instance(&path) else {
                continue;
            };
            if !super::spawn::connect_attached_hardpoints(
                &mut self.scene,
                parent,
                neuron_core::hash::name_crc32(&name),
                model,
                neuron_core::hash::name_crc32(b"DpConnect"),
            ) {
                self.scene.destroy_instance(model);
                continue;
            }
            self.scene.update_instance(Some(model), 0);
            let system = self.objects.get(target).map_or(0, |o| o.physical.system);
            let mut physical = crate::object::Physical {
                system,
                ..crate::object::Physical::default()
            };
            for i in self.instance_tree(Some(model)) {
                let (_, crc) = self.scene.instance_name(Some(i));
                physical.part_map.push(crate::object::PartMapEntry {
                    part_id: crc,
                    instance: Some(i),
                    shield_part: false,
                });
            }
            let (orientation, position) = self.instance_frame(Some(model));
            let obj = crate::object::Object {
                kind: crate::object::ObjectKind::Object,
                archetype: info.arch,
                arch_mass: simple.mass,
                engine: crate::object::EngineObject {
                    instance: Some(model),
                    orientation,
                    position,
                    ..crate::object::EngineObject::default()
                },
                physical,
                simple: crate::object::Simple::default(),
                equipped: None,
                data: crate::object::KindData::Object,
                dead: false,
                transit: None,
            };
            let h = self.insert(system, obj);
            let constants = self.physics.constants().clone();
            let group = self
                .body(target)
                .and_then(|(s, b)| self.physics.world(s).map(|w| w.collision_group(b)))
                .unwrap_or_default();
            let parms = neuron_core::physics::CreateParms {
                mass: simple.mass,
                linear_damping: constants.default_linear_damping,
                angular_damping: constants.default_angular_damping,
                name: group,
                enable_collisions: true,
                inertia: None,
            };
            self.build_body(h, parms, None, false);
            if let (Some((_, parent_body)), Some((_, child))) = (self.body(target), self.body(h))
                && let Some(world) = self.physics.world_mut(system)
            {
                world.attach(parent_body, child);
                // `PhySys_LinkBodies`: the child's control mode becomes 2.
                if let Some(o) = self.objects.get_mut(h) {
                    o.physical.control_mode = 2;
                }
            }
        }
    }

    /// `ComputeExplosiveImpulses(instance)` (`Common/common_misc.cpp:
    /// 1272-1329`): the parent's push, the child's push and the point. For
    /// a joint of types 1 to 4 the point is the joint's offset turned by
    /// the instance's orientation and added to its position, the child's
    /// push its origin turned by the parent's orientation, the parent's
    /// the direction from the position to the point; otherwise the point
    /// is the position, the child's push the offset turned by the parent's
    /// orientation and the parent's its opposite. Both pushes are
    /// normalised (a zero one stays).
    pub(crate) fn explosive_impulses(&self, instance: InstanceId) -> (Vector, Vector, Vector) {
        fn normalised(v: Vector) -> Vector {
            let len = ((e(v.x) * e(v.x) + e(v.y) * e(v.y)) + e(v.z) * e(v.z)).sqrt();
            if len == 0.0 {
                return v;
            }
            let inv = 1.0 / len;
            Vector::new(r(inv * e(v.x)), r(inv * e(v.y)), r(inv * e(v.z)))
        }
        let parent = self.scene.instance_parent(Some(instance));
        let relative = self
            .scene
            .instance_relative(Some(instance))
            .copied()
            .unwrap_or_default();
        let count = i32::from_ne_bytes(relative.code().to_ne_bytes());
        let position = self.scene.instance_position(Some(instance));
        if count > 0 && count <= 4 {
            let orient = self.scene.instance_orientation(Some(instance));
            let local = neuron_core::math::transform_matrix(&orient, relative.offset());
            let point = Vector::new(
                r(e(position.x) + e(local.x)),
                r(e(position.y) + e(local.y)),
                r(e(position.z) + e(local.z)),
            );
            let parent_orient = self.scene.instance_orientation(parent);
            let child = normalised(neuron_core::math::transform_matrix(
                &parent_orient,
                relative.origin(),
            ));
            let position = self.scene.instance_position(Some(instance));
            let linear = normalised(Vector::new(
                r(e(point.x) - e(position.x)),
                r(e(point.y) - e(position.y)),
                r(e(point.z) - e(position.z)),
            ));
            return (linear, child, point);
        }
        let parent_orient = self.scene.instance_orientation(parent);
        let child = normalised(neuron_core::math::transform_matrix(
            &parent_orient,
            relative.offset(),
        ));
        (Vector::new(-child.x, -child.y, -child.z), child, position)
    }

    /// `DetachInstance(instance, parms)` on a part of `owner`
    /// (`PhySys_SplitInstance`, `Common/common_physys_build.cpp:1019-1105`):
    /// the joint to its parent goes, and the instance becomes a plain
    /// object of the owner's archetype at the instance's frame, with a
    /// polygon body of its own part (the default part without one) made
    /// from `parms`; the instances below it and their part-map entries
    /// move to it (the owner's body drops those parts), its collisions are
    /// on when the owner's are, and it takes the owner's velocity.
    ///
    /// The part of a solar that hangs free is an object of its own in the
    /// reference: `PhySys::Detach` deletes its golem and that object is the
    /// piece, with the body, the mass and the damping it had.
    pub(crate) fn split_instance(
        &mut self,
        owner: ObjHandle,
        instance: InstanceId,
        parms: neuron_core::physics::CreateParms,
    ) -> Option<ObjHandle> {
        use crate::object::{EngineObject, Object, Physical, Simple};
        let o = self.objects.get(owner)?;
        let (system, archetype, kind) = (o.physical.system, o.archetype, o.kind);
        let (orientation, position) = self.instance_frame(Some(instance));
        self.scene.destroy_joint(Some(instance));
        self.scene.set_instance_matrix(
            Some(instance),
            &neuron_core::math::Transform::new(orientation, position),
        );
        self.scene.update_instance(Some(instance), 0);
        if let Some(k) = self.free_part_of(owner, instance) {
            let piece = self.promote_free_part(owner, k)?;
            if let Some((system, body)) = self.body(piece)
                && let Some(world) = self.physics.world_mut(system)
            {
                world.end_golem(body);
            }
            return Some(piece);
        }
        let (_, crc) = self.scene.instance_name(Some(instance));
        let tree = self.instance_tree(Some(instance));
        let mut moved = Vec::new();
        if let Some(o) = self.objects.get_mut(owner) {
            o.physical.part_map.retain(|p| {
                if p.instance.is_some_and(|i| tree.contains(&i)) {
                    moved.push(*p);
                    false
                } else {
                    true
                }
            });
        }
        let obj = Object {
            kind: ObjectKind::Object,
            archetype,
            arch_mass: 0.0,
            engine: EngineObject {
                instance: Some(instance),
                orientation,
                position,
                ..EngineObject::default()
            },
            physical: Physical {
                system,
                part_map: moved,
                ..Physical::default()
            },
            simple: Simple::default(),
            equipped: None,
            data: KindData::Object,
            dead: false,
            transit: None,
        };
        let piece = self.insert(system, obj);
        for i in &tree {
            if self.instances.get(i) == Some(&owner) {
                self.instances.insert(*i, piece);
            }
        }
        let path = self.archetype_path(kind, archetype);
        let parts = self.surface_parts(archetype, &path);
        let (geometry, _) = World::part_geometry(parts.as_ref(), crc);
        let mass_center = geometry.mass_center;
        let mut ledge_parts: Vec<u32> = geometry.ledges.iter().map(|l| l.part_id).collect();
        ledge_parts.sort_unstable();
        ledge_parts.dedup();
        let pin = !self.config.single_player;
        let owner_body = self.body(owner);
        let velocity = self.velocity(owner);
        let world = self.physics.world_mut(system)?;
        let body = world.create_body(neuron_core::physics::BodyDesc {
            user_key: piece.to_key(),
            geometry,
            parms,
            position,
            orientation,
            pin_mass_center: pin,
        });
        world.set_client_class(body, ObjectKind::Object.class());
        if let Some(o) = self.objects.get_mut(piece) {
            o.physical.body = Some(body);
            o.physical.mass_center = mass_center;
            o.physical.ledge_parts = ledge_parts;
        }
        // `PhySys_LinkAllDirectChildren(New, New)`: the other objects
        // under the instance (a damage cap on one of its hardpoints) join
        // the piece's core, which takes their core's limit with them.
        self.link_all_direct_children(piece, piece);
        if let Some(world) = self.physics.world_mut(system) {
            match owner_body {
                Some((_, owner_body)) => world.copy_collision_state(owner_body, body),
                None => world.set_collision_state(body, false),
            }
        }
        self.refresh_parts(piece);
        self.refresh_parts(owner);
        self.add_to_velocity(piece, velocity);
        Some(piece)
    }

    /// The free part of `owner` whose own instance is `instance`.
    fn free_part_of(&self, owner: ObjHandle, instance: InstanceId) -> Option<usize> {
        let parts = &self.objects.get(owner)?.physical.free_parts;
        parts.iter().position(|p| {
            let own = p.part_map.first();
            own.is_some_and(|e| e.instance == Some(instance))
        })
    }

    /// `PhySys_LinkAllDirectChildren(new_parent, container)`
    /// (`Common/common_physys_build.cpp:552-574`): the direct children of
    /// the container's instance, each linked onto `new_parent` unless it is
    /// the container's own (or nobody's), then `PhySys_ReparentSubtree`
    /// below it.
    fn link_all_direct_children(&mut self, new_parent: ObjHandle, container: ObjHandle) {
        let Some(root) = self.objects.get(container).and_then(|o| o.engine.instance) else {
            return;
        };
        self.reparent_subtree(root, new_parent, container);
    }

    /// `PhySys_ReparentSubtree(instance, new_parent, prev_ref)`
    /// (`Common/common_physys_build.cpp:525-546`): every child of the
    /// instance that belongs to another object than `prev_ref` is linked
    /// onto `new_parent` and becomes the reference for its own subtree;
    /// any other child is descended into with the reference unchanged.
    fn reparent_subtree(
        &mut self,
        instance: InstanceId,
        new_parent: ObjHandle,
        prev_ref: ObjHandle,
    ) {
        let mut children = Vec::new();
        let mut cursor = None;
        while let Some(c) = self.scene.related_instance(Some(instance), 1, cursor) {
            children.push(c);
            cursor = Some(c);
        }
        for child in children {
            match self.instances.get(&child).copied() {
                Some(object) if object != prev_ref => {
                    self.link_bodies(new_parent, object);
                    self.reparent_subtree(child, new_parent, object);
                }
                _ => self.reparent_subtree(child, new_parent, prev_ref),
            }
        }
    }

    /// `PhySys_LinkBodies(parent, child)` (`Common/common_physys_build.cpp:
    /// 464-481`): with both bodies, the child takes the parent's collision
    /// group name and joins its core (`IVP_Merge_Object_Into_Core`), and its
    /// control mode becomes 2.
    fn link_bodies(&mut self, parent: ObjHandle, child: ObjHandle) {
        let (Some((system, parent_body)), Some((_, child_body))) =
            (self.body(parent), self.body(child))
        else {
            return;
        };
        if let Some(world) = self.physics.world_mut(system) {
            let group = world.collision_group(parent_body);
            world.set_collision_group(child_body, &group);
            world.attach(parent_body, child_body);
        }
        if let Some(o) = self.objects.get_mut(child) {
            o.physical.control_mode = 2;
        }
    }

    /// `CAttachedEquip::Disconnect` for a destroyed item on a server
    /// (`Common/common_cattachedequip.cpp:160-205`): with a fate other than
    /// `FATE_STAY` (1) the attachment disconnects without debris
    /// (`DetachInstanceInPlace`: a non-physical item's parts leave its
    /// owner's part map and its instances go; a physical item's equipment
    /// object is released); with `FATE_STAY` the item stays on its owner,
    /// but a physical attachment's deletion releases its object all the
    /// same (`~CPhysAttachment`). The attachment is gone either way.
    pub(crate) fn disconnect_destroyed(
        &mut self,
        h: ObjHandle,
        attachment: crate::equip::Attachment,
        fate: Fate,
    ) {
        match attachment {
            crate::equip::Attachment::Physical { object, .. } => {
                // `Release` of the equipment object: off its joint and out of
                // the physics now, out of the world's lists and the instance
                // tree with the reap.
                if let Some(instance) = self.objects.get(object).and_then(|o| o.engine.instance) {
                    self.scene.destroy_joint(Some(instance));
                }
                if let Some(o) = self.objects.get_mut(object) {
                    o.dead = true;
                    let system = o.physical.system;
                    if let (Some(body), Some(world)) =
                        (o.physical.body.take(), self.physics.world_mut(system))
                    {
                        world.destroy_body(body);
                    }
                }
            }
            crate::equip::Attachment::NonPhysical { instance, .. } => {
                if fate != Fate::Destroyed
                    && let Some(instance) = instance
                {
                    self.detach_instance_in_place(h, instance);
                }
            }
        }
    }

    /// The owner's `notify(6)` or `notify(8)` in a client's pass: the tree
    /// of `root` as it stands, for the effects on it ([`InPlaceDetach`]).
    fn note_in_place(&mut self, h: ObjHandle, root: InstanceId) {
        if self.in_place_sink.is_none() {
            return;
        }
        let instances = self
            .instance_tree(Some(root))
            .into_iter()
            .map(|i| (i, self.scene.instance_transform(Some(i))))
            .collect();
        if let Some(sink) = self.in_place_sink.as_mut() {
            sink.push(InPlaceDetach {
                owner: h,
                instances,
            });
        }
    }

    /// `DetachInstanceInPlace(instance)` on a part of `h`
    /// (`Common/common_physys_build.cpp:1110-1131`): the joint to its
    /// parent goes, every part-map entry of its subtree is erased and the
    /// subtree is destroyed. A free part is an object of its own there,
    /// which goes with its body (`CObject::Release`).
    fn detach_instance_in_place(&mut self, h: ObjHandle, instance: InstanceId) {
        let tree = self.instance_tree(Some(instance));
        if let Some(o) = self.objects.get_mut(h) {
            o.physical
                .part_map
                .retain(|p| p.instance.is_none_or(|i| !tree.contains(&i)));
        }
        if let Some(k) = self.free_part_of(h, instance)
            && let Some(o) = self.objects.get_mut(h)
        {
            let part = o.physical.free_parts.remove(k);
            if let Some(world) = self.physics.world_mut(o.physical.system) {
                world.destroy_body(part.body);
            }
        }
        self.scene.destroy_joint(Some(instance));
        for i in &tree {
            self.instances.remove(i);
        }
        self.scene.destroy_instance(instance);
        self.refresh_parts(h);
    }

    /// The sphere of an object's body (centre of mass and the core's
    /// radius); without one, the sphere around its instance tree
    /// (`get_physical_radius_r`, `common_cobject.cpp:548`: the extent
    /// placed by the object's own frame), and without an instance either,
    /// the object's own radius at its position.
    pub(crate) fn body_sphere(&self, h: ObjHandle) -> (f32, Vector) {
        let Some(o) = self.objects.get(h) else {
            return (0.0, Vector::ZERO);
        };
        if let (Some(body), Some(w)) = (o.physical.body, self.physics.world(o.physical.system))
            && let (Some(core), Some(center)) = (w.core(body), w.center_of_mass(body))
        {
            return (core.upper_limit_radius, center);
        }
        if let Some((radius, centre)) = self.scene.subtree_extent(o.engine.instance) {
            let frame = neuron_core::math::Transform::new(o.engine.orientation, o.engine.position);
            return (radius, neuron_core::math::transform_xform(&frame, centre));
        }
        (o.engine.radius, o.engine.position)
    }

    /// Whether the blast's sphere query can find `h`: not while its body's
    /// collisions are off (`PhysicsWorld::in_queries`), as for a missile
    /// that has had its contact in the step whose collisions set off the
    /// blast, and not an object without a body, which the physics does not
    /// know.
    fn blast_finds(&self, h: ObjHandle) -> bool {
        self.body(h).is_some_and(|(system, body)| {
            self.physics
                .world(system)
                .is_none_or(|w| w.in_queries(body))
        })
    }

    /// The sphere of an instance subtree (`GetInstanceExtent`), in world
    /// space.
    pub(crate) fn instance_sphere(
        &mut self,
        instance: Option<neuron_core::scene::InstanceId>,
    ) -> Option<(f32, Vector)> {
        let instance = instance?;
        let (radius, center) = self.scene.instance_extent(Some(instance), 0);
        if radius < 0.0 {
            return None;
        }
        let t = self.scene.instance_transform(Some(instance));
        Some((radius, neuron_core::math::transform_xform(&t, center)))
    }

    /// `StarSystem::explode`'s damage part: every equipped object whose
    /// body sphere meets the blast takes `EqObj::explosion_hit`, the
    /// spheres taken from its body and instance tree (divergence
    /// register), and the list is applied.
    pub fn explode(
        &mut self,
        system: u32,
        blast: &damage::Blast,
        inflictor: u32,
        skip: Option<ObjHandle>,
    ) {
        self.explode_caused(system, blast, damage::CAUSE_EXPLOSION, inflictor, skip, 0.0);
    }

    /// [`World::explode`] with the damage lists' cause, then the impulse
    /// pass: every object not owned by a player whose body sphere meets
    /// the blast is pushed away from it at the blast's centre
    /// (`PhySys::AddImpulseAtPoint`) by `impulse` (none when it is 0).
    pub fn explode_caused(
        &mut self,
        system: u32,
        blast: &damage::Blast,
        cause: damage::DamageCause,
        inflictor: u32,
        skip: Option<ObjHandle>,
        impulse: f32,
    ) {
        self.explode_caused_hooked(
            system,
            blast,
            cause,
            inflictor,
            skip,
            impulse,
            &mut NoServerHooks,
        );
    }

    /// [`World::explode_caused`] with the server's hooks.
    #[allow(clippy::too_many_arguments)]
    pub fn explode_caused_hooked(
        &mut self,
        system: u32,
        blast: &damage::Blast,
        cause: damage::DamageCause,
        inflictor: u32,
        skip: Option<ObjHandle>,
        impulse: f32,
        hooks: &mut dyn ServerHooks,
    ) {
        self.explode_passes(
            system,
            blast,
            cause,
            inflictor,
            (skip, skip),
            impulse,
            hooks,
        );
    }

    /// `StarSystem::explode` for a blast an object sets off on itself (a
    /// server fuse's `impulse`): inflicted by the object, whose damage pass
    /// skips it (`ExplodingObjId`) and whose impulse pass pushes it too.
    #[allow(clippy::too_many_arguments)]
    pub fn explode_self_hooked(
        &mut self,
        system: u32,
        blast: &damage::Blast,
        cause: damage::DamageCause,
        exploding: ObjHandle,
        impulse: f32,
        hooks: &mut dyn ServerHooks,
    ) {
        let inflictor = self.objects.get(exploding).map_or(0, |o| o.simple.id);
        self.explode_passes(
            system,
            blast,
            cause,
            inflictor,
            (Some(exploding), None),
            impulse,
            hooks,
        );
    }

    /// The damage pass skipping `skip.0`, then the impulse pass skipping
    /// `skip.1`.
    #[allow(clippy::too_many_arguments)]
    fn explode_passes(
        &mut self,
        system: u32,
        blast: &damage::Blast,
        cause: damage::DamageCause,
        inflictor: u32,
        skip: (Option<ObjHandle>, Option<ObjHandle>),
        impulse: f32,
        hooks: &mut dyn ServerHooks,
    ) {
        self.explode_damage(system, blast, cause, inflictor, skip.0, hooks);
        if impulse == 0.0 {
            return;
        }
        let skip = skip.1;
        let pushed: Vec<ObjHandle> = self
            .objects_in(system)
            .into_iter()
            .filter(|h| Some(*h) != skip)
            .filter(|h| self.blast_finds(*h))
            // A root that is no `CSimple` (`(ObjectClass & 3) != 3`: a
            // plain object, a piece of debris, a dynamic asteroid or an
            // equipment body) is not pushed (PT48).
            .filter(|h| {
                self.objects.get(*h).is_some_and(|o| {
                    o.kind.is(crate::object::class::SIMPLE)
                        && o.simple.owner_player == 0
                        && o.physical.body.is_some()
                })
            })
            .collect();
        for h in pushed {
            let (radius, center) = self.body_sphere(h);
            let reach = f64::from(blast.radius) + f64::from(radius);
            let d = [
                f64::from(center.x) - f64::from(blast.position.x),
                f64::from(center.y) - f64::from(blast.position.y),
                f64::from(center.z) - f64::from(blast.position.z),
            ];
            if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > reach * reach {
                continue;
            }
            // Float arithmetic, as the reference stores each step.
            let dir = Vector::new(r(d[0]), r(d[1]), r(d[2]));
            let length_sq = r((e(dir.y) * e(dir.y) + e(dir.z) * e(dir.z)) + e(dir.x) * e(dir.x));
            if length_sq == 0.0 {
                // `random_on_unit_sphere` is not drawn (D176).
                continue;
            }
            let inverse = r(1.0 / e(length_sq).sqrt());
            let push = Vector::new(
                r(e(r(e(dir.x) * e(inverse))) * e(impulse)),
                r(e(r(e(dir.y) * e(inverse))) * e(impulse)),
                r(e(r(e(dir.z) * e(inverse))) * e(impulse)),
            );
            if let Some((system, body)) = self.body(h)
                && let Some(world) = self.physics.world_mut(system)
            {
                world.add_impulse_at_point(body, push, blast.position);
            }
        }
    }

    fn explode_damage(
        &mut self,
        system: u32,
        blast: &damage::Blast,
        cause: damage::DamageCause,
        inflictor: u32,
        skip: Option<ObjHandle>,
        hooks: &mut dyn ServerHooks,
    ) {
        let candidates: Vec<ObjHandle> = self
            .objects_in(system)
            .into_iter()
            .filter(|h| Some(*h) != skip)
            .filter(|h| self.blast_finds(*h))
            .filter(|h| {
                self.objects
                    .get(*h)
                    .is_some_and(|o| !o.dead && (o.equipped.is_some() || takes_blast(o.kind)))
            })
            .collect();
        // `find_object(Blast.InflictorId)` in the blast's own system: whoever
        // has left it owns the damage no more, and the PvP gate does not
        // hold it (PT273).
        let source = self.find_in_system(system, inflictor);
        let inflictor_owner = source
            .and_then(|i| self.objects.get(i))
            .map_or(0, |o| o.simple.owner_player);
        for h in candidates {
            if hooks.pvp_blocked(self, source, h) {
                continue;
            }
            if self.objects.get(h).is_some_and(|o| o.equipped.is_none()) {
                self.explode_object(h, blast, cause, inflictor, inflictor_owner, hooks);
                continue;
            }
            let hull = self.body_sphere(h);
            let reach = f64::from(blast.radius) + f64::from(hull.0);
            let d = [
                f64::from(blast.position.x) - f64::from(hull.1.x),
                f64::from(blast.position.y) - f64::from(hull.1.y),
                f64::from(blast.position.z) - f64::from(hull.1.z),
            ];
            if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > reach * reach {
                continue;
            }
            let (mounts, groups): (Vec<_>, Vec<_>) =
                match self.objects.get(h).and_then(|o| o.equipped.as_deref()) {
                    Some(eq) => (
                        eq.equipment
                            .iter()
                            .map(|e| {
                                (
                                    e.id,
                                    e.attached
                                        .as_ref()
                                        .and_then(|a| a.attachment)
                                        .and_then(|a| a.root_instance()),
                                )
                            })
                            .collect(),
                        eq.arch_groups.iter().map(|g| g.id).collect(),
                    ),
                    None => (Vec::new(), Vec::new()),
                };
            // `get_explosion_dmg_bounding_sphere` for the hull's passes.
            let explosion = self.explosion_dmg_bounding_sphere(h).filter(|s| s.0 >= 0.0);
            let mut spheres = damage::BlastSpheres {
                hull: explosion.unwrap_or(hull),
                physical: hull,
                ..damage::BlastSpheres::default()
            };
            for (id, instance) in mounts {
                if let Some((r, c)) = self.instance_sphere(instance) {
                    spheres.equipment.push((id, r, c));
                }
            }
            for id in groups {
                if let Some((r, c)) = self.group_bounding_sphere(h, id) {
                    spheres.groups.push((id, r, c));
                }
            }
            let mut list = DamageList::new(cause, inflictor, inflictor_owner);
            let rule = hooks.hit_rule(self, h, Hit::Explosion);
            if rule == HitRule::Ignore {
                continue;
            }
            let mut state = hooks.damage_state(self, h, inflictor_owner);
            state.root_immune = rule == HitRule::RootImmune;
            let mut hull_reached = false;
            self.with_damage_target_state(h, state, |t, in_group, mount_of| {
                hull_reached =
                    damage::explosion_hit(t, blast, &spheres, &mut list, in_group, mount_of);
            });
            if hull_reached && state.root_immune {
                hooks.root_hit_ignored(self, h, &list);
            }
            if rule == HitRule::Destroy {
                list.destroyed = true;
            }
            self.apply_damage_list_hooked(h, &list, hooks);
        }
    }

    /// `StarSystem::explode`'s damage pass on an object without equipment
    /// that its sphere query finds (the body sphere against the blast, as
    /// for an equipped object, D128): `GameObject::explosion_hit`
    /// ([`damage::object_explosion_hit`]) fills a list of the blast's
    /// cause from the inflictor, which is then applied
    /// (`GameObject::apply_damage_list`, destroyed when the hull reaches
    /// 0).
    fn explode_object(
        &mut self,
        h: ObjHandle,
        blast: &damage::Blast,
        cause: damage::DamageCause,
        inflictor: u32,
        inflictor_owner: u32,
        hooks: &mut dyn ServerHooks,
    ) {
        let hull = self.body_sphere(h);
        let reach = f64::from(blast.radius) + f64::from(hull.0);
        let d = [
            f64::from(blast.position.x) - f64::from(hull.1.x),
            f64::from(blast.position.y) - f64::from(hull.1.y),
            f64::from(blast.position.z) - f64::from(hull.1.z),
        ];
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > reach * reach {
            return;
        }
        let rule = hooks.hit_rule(self, h, Hit::Explosion);
        if rule == HitRule::Ignore {
            return;
        }
        let mut list = DamageList::new(cause, inflictor, inflictor_owner);
        let state = hooks.damage_state(self, h, inflictor_owner);
        let physical = self.physical_radius_r(h);
        self.with_damage_target_state(h, state, |t, _, _| {
            damage::object_explosion_hit(t, blast, physical, &mut list);
        });
        if rule == HitRule::Destroy {
            list.destroyed = true;
        }
        self.apply_damage_list_hooked(h, &list, hooks);
    }

    /// The equipped object's kind tests for an equipment slot list by type,
    /// for the scenario harness's fire command: every unguided, intact gun.
    #[must_use]
    pub fn unguided_guns(&self, h: ObjHandle) -> Vec<SubObjId> {
        let Some(eq) = self.objects.get(h).and_then(|o| o.equipped.as_deref()) else {
            return Vec::new();
        };
        eq.equipment
            .traverse(types::ALL, false)
            .into_iter()
            .filter_map(|s| eq.equipment.get(s))
            .filter(|e| matches!(&e.kind, EquipKind::Gun(g) if !g.is_guided()))
            .map(|e| e.id)
            .collect()
    }

    /// Whether an object is a projectile kind.
    #[must_use]
    pub fn is_projectile(&self, h: ObjHandle) -> bool {
        self.objects.get(h).is_some_and(|o| {
            matches!(
                o.kind,
                ObjectKind::Beam
                    | ObjectKind::Guided
                    | ObjectKind::Mine
                    | ObjectKind::CounterMeasure
            )
        })
    }
}

/// The kinds without equipment whose server object takes a blast with
/// `GameObject::explosion_hit`: `Loot`, `Guided`, `Mine` and
/// `CounterMeasure` do not override it (`Server/server_loot.cpp`,
/// `server_guided.cpp`, `server_mine.cpp`, `server_countermeasure.cpp`).
/// A bullet's (`Bullet::explosion_hit`) and an asteroid field's rocks' and
/// mines' (`MedAsteroid`, `MedMine`) do nothing, and a dynamic asteroid or
/// an equipment body is no `CSimple` the damage pass reads
/// (`(ObjectClass & 3) != 3`).
fn takes_blast(kind: ObjectKind) -> bool {
    matches!(
        kind,
        ObjectKind::Loot | ObjectKind::Guided | ObjectKind::Mine | ObjectKind::CounterMeasure
    )
}

/// `EqObj::damage_sub_obj` (`GameObject::damage_sub_obj` for the root):
/// damage on a sub-object.
pub fn damage_sub_obj(
    t: &DamageTarget<'_>,
    sub: SubObjId,
    amount: f32,
    list: &mut DamageList,
    in_group: &dyn Fn(&damage::ArchGroup, Option<neuron_core::scene::InstanceId>) -> bool,
    mount_of: &dyn Fn(SubObjId) -> Option<neuron_core::scene::InstanceId>,
) {
    if sub == SUBOBJ_ID_ROOT || sub == crate::equip::SUBOBJ_ID_NONE {
        // `Solar::damage_sub_obj` ignores a root hit on an indestructible
        // solar.
        if !(t.root_immune && sub == SUBOBJ_ID_ROOT) {
            damage::damage_hull(t, amount, list);
        }
        return;
    }
    if neuron_core::id::sub_object::is_arch_group_id(sub) {
        damage::damage_group(t, sub, amount, list, in_group, mount_of);
        return;
    }
    if neuron_core::id::sub_object::is_equip_id(sub)
        && let Some(e) = t.equipment.by_id(sub)
    {
        if e.type_bits == types::SHIELD {
            damage::damage_shield(t, sub, amount, list);
        } else {
            damage::damage_equip(t, sub, amount, list);
        }
    }
}
