//! The client's debris (`FClientDebrisGameobj`, `client_debris.cpp`; work
//! package P5.6): a piece an explosion broke off or spawned, which lives in
//! the session's world as a plain object (decision O63) and which the
//! client counts down to its end.
//!
//! - **Its making** ([`DebrisObject::for_object`] over a world object,
//!   `CreateDebrisGameobjForObject`; [`DebrisObject::from_simple`] from a
//!   `[Simple]` archetype at a point, `CreateDebrisGameobjFromArch`): the
//!   client object (bucket 10) and `Init`, which takes the debris record's
//!   death method, lifetimes and explosion, draws the countdown, starts the
//!   trail at the centre of mass along the velocity, and divides the drag by
//!   the mass and the moment of inertia.
//! - **Each update** ([`DebrisObject::update`]): the object's own update,
//!   then the countdown. At its end an exploding piece with an explosion
//!   explodes at its position (the caller makes the `Action_Explode`), an
//!   exploding one without one takes the game object's default death, and a
//!   vanishing one is finished.
//!
//! The LOD pick that lets a far vanishing piece go early (slot 0x17c, which
//! clears +0xbc, [`DebrisObject::lod_near`]) is the space scene's: it notes
//! the pieces `GameobjPickLod` finds out of view or past their `LodPick`.

use game_sim::object::{ObjHandle, World};
use neuron_core::math::{
    Matrix, Transform, Vector, look_matrix, mul_transform, transpose_transform,
};
use neuron_core::rng::CrtRand;

use crate::debris_arch::{DeathMethod, DebrisArch};
use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{Placement, SpawnOptions, create_one_shot};
use crate::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey};
use crate::space_effects::{ObjectEffects, SpaceEffects};

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// `kRandScale`, 1/32768.
const RAND_SCALE: f32 = 3.051_757_8e-5;

/// What the debris reads and changes.
pub struct DebrisCx<'a> {
    /// The session's world.
    pub world: &'a mut World,
    /// The client's objects.
    pub objects: &'a mut ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The engine's particle system.
    pub fx: &'a mut dyn crate::fx_host::FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
    /// The client's `rand()`.
    pub rng: &'a mut CrtRand,
}

/// What an update asks of its caller.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DebrisOutcome {
    /// The piece's explosion goes off at this point (`Action_Explode` on
    /// the piece).
    pub explode: Option<(u32, Vector)>,
    /// The piece is finished (slot 87, a vanishing piece) or dies the game
    /// object's default death (slot 108 without an explosion).
    pub finished: bool,
}

/// `FClientDebrisGameobj`.
#[derive(Clone, Debug, PartialEq)]
pub struct DebrisObject {
    /// Its client object.
    pub key: GameobjKey,
    /// The world's object.
    pub handle: ObjHandle,
    /// +0xa8.
    pub death_method: DeathMethod,
    /// +0xac.
    pub lifetime_min: f32,
    /// +0xb0.
    pub lifetime_max: f32,
    /// +0xb4 the explosion's id, 0 for none.
    pub explosion: u32,
    /// +0xb8 the countdown.
    pub remaining: f32,
    /// +0xbc, 1 until the LOD pick clears it (`Slot17c`: the space scene
    /// saw the piece out of view or past its `LodPick`).
    pub lod_near: bool,
    /// A piece split off an object (a separated group or a shatter's
    /// piece): the object it left and the CRC of its part's name, which
    /// the scene detaches from the owner's model (`DetachInstance`).
    pub split: Option<(ObjHandle, u32)>,
}

impl DebrisObject {
    /// `CreateDebrisGameobjForObject(object, arch)`: a world object (a
    /// shatter's piece) as debris.
    pub fn for_object(handle: ObjHandle, arch: &DebrisArch, cx: &mut DebrisCx<'_>) -> Self {
        let archetype = cx.world.get(handle).map_or(0, |o| o.archetype);
        let key = cx.objects.register(
            ClientObject {
                id: 0,
                kind: ClientObjectKind::Object,
                archetype,
                handle: Some(handle),
                remote_physics: false,
            },
            &*cx.world,
        );
        let mut debris = Self {
            key,
            handle,
            death_method: DeathMethod::Vanishing,
            lifetime_min: 0.0,
            lifetime_max: 0.0,
            explosion: 0,
            remaining: 0.0,
            lod_near: true,
            split: None,
        };
        debris.init(arch, cx);
        debris
    }

    /// `CreateDebrisGameobjFromArch(simple, arch, pos)`: a `[Simple]`
    /// archetype's object at `position` with its body, as debris; `None`
    /// for an unknown archetype or system.
    pub fn from_simple(
        system: u32,
        simple: u32,
        arch: &DebrisArch,
        position: Vector,
        cx: &mut DebrisCx<'_>,
    ) -> Option<Self> {
        let handle = cx
            .world
            .create_simple_object(system, simple, position)
            .ok()?;
        Some(Self::for_object(handle, arch, cx))
    }

    /// The piece as split off `owner`: its part's name CRC from the world's
    /// instance (none for an instance that is no part).
    pub fn split_from(&mut self, owner: ObjHandle, world: &World) {
        let instance = world.get(self.handle).and_then(|o| o.engine.instance);
        let (_, crc) = world.scene().instance_name(instance);
        self.split = (crc != 0).then_some((owner, crc));
    }

    /// `FClientDebrisGameobj::Init(arch)`.
    fn init(&mut self, arch: &DebrisArch, cx: &mut DebrisCx<'_>) {
        self.death_method = arch.death_method;
        self.lifetime_min = arch.lifetime_min;
        self.lifetime_max = arch.lifetime_max;
        self.explosion = if arch.explosion != 0
            && cx
                .world
                .data()
                .archetypes
                .explosions
                .contains_key(&arch.explosion)
        {
            arch.explosion
        } else {
            0
        };
        if self.explosion != 0 {
            cx.objects.note_debris_explosion(self.key, self.explosion);
        }
        self.remaining = r(f64::from(cx.rng.rand())
            * e(RAND_SCALE)
            * (e(self.lifetime_max) - e(self.lifetime_min))
            + e(self.lifetime_min));
        if arch.trail != 0 {
            self.start_trail(arch.trail, cx);
        }
        if cx.world.body(self.handle).is_some() {
            let linear = r(e(arch.linear_drag) / e(cx.world.mass(self.handle)));
            let inertia = cx
                .world
                .moment_of_inertia(self.handle)
                .unwrap_or(Vector::ZERO);
            let angular = Vector::new(
                r(e(arch.angular_drag.x) / e(inertia.x)),
                r(e(arch.angular_drag.y) / e(inertia.y)),
                r(e(arch.angular_drag.z) / e(inertia.z)),
            );
            cx.world.set_damping(self.handle, linear, angular);
        }
    }

    /// `Init`'s trail: a one-shot on the piece at its centre of mass (its
    /// position without a body), pointing along its velocity
    /// (`LookMatrix`), in the piece's frame: the inverse of its frame
    /// times that.
    fn start_trail(&mut self, trail: u32, cx: &mut DebrisCx<'_>) {
        let Some(o) = cx.world.get(self.handle) else {
            return;
        };
        let (orientation, position) = (o.engine.orientation, o.engine.position);
        let instance = o.engine.instance;
        let at = if cx.world.body(self.handle).is_some() {
            cx.world.center_of_mass(self.handle)
        } else {
            position
        };
        let world = Transform::new(look_matrix(cx.world.velocity(self.handle)), at);
        let rotated = transpose_transform(&orientation, position);
        let m = orientation.m;
        let inverse = Transform::new(
            Matrix::from_rows([
                [m[0][0], m[1][0], m[2][0]],
                [m[0][1], m[1][1], m[2][1]],
                [m[0][2], m[1][2], m[2][2]],
            ]),
            Vector::new(-rotated.x, -rotated.y, -rotated.z),
        );
        let local = mul_transform(&inverse, &world);
        let Some(arch) = cx.db.find(trail) else {
            return;
        };
        let engine_index = instance.map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
        let host = ObjectEffects {
            objects: &*cx.objects,
            view: &*cx.world,
            lod: None,
            fields: None,
        };
        let (db, options, fx) = (cx.db, cx.options, &mut *cx.fx);
        cx.effects
            .with_object_list(self.key.watch(), |effects, list| {
                create_one_shot(
                    effects,
                    db,
                    arch,
                    Placement::Attached {
                        owner: Some(self.key.watch()),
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

    /// `FClientDebrisGameobj::update(dt)`: the object's update
    /// (`UPDATE_DEFAULT`), then the countdown to the piece's end.
    pub fn update(&mut self, dt: f32, world: &mut World) -> DebrisOutcome {
        let mut out = DebrisOutcome::default();
        world.update_object(self.handle, dt, crate::space_frame::UPDATE_DEFAULT);
        if self.remaining.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return out;
        }
        self.remaining = r(e(self.remaining) - e(dt));
        if self.death_method == DeathMethod::Vanishing
            && !self.lod_near
            // The difference stays on the x87 for the comparison.
            && e(self.lifetime_max) - e(self.remaining) > e(self.lifetime_min)
        {
            self.remaining = 0.0;
        }
        if self.remaining <= 0.0 {
            match self.death_method {
                DeathMethod::Exploding => {
                    if self.explosion == 0 {
                        out.finished = true;
                    } else {
                        let at = world
                            .get(self.handle)
                            .map_or(Vector::ZERO, |o| o.engine.position);
                        out.explode = Some((self.explosion, at));
                    }
                }
                DeathMethod::Vanishing => out.finished = true,
            }
        }
        out
    }
}
