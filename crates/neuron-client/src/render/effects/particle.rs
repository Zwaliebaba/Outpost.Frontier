//! `FParticleEffect` (`particle_effect.cpp`): an effect whose look is a
//! particle-system effect of the effect library, made on its first
//! visible tick, placed at the effect's world pose and drawn by the
//! particle system ([`ParticleHost`]).
//!
//! The arithmetic is the reference's: unlike the beam's, the visibility
//! keeps its distances on the FPU and stores none of them (decision T11).

// The negated comparisons are the reference's unordered tests: NaN takes
// the branch that `!(a < b)` names.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use neuron_core::math::{Transform, transform_xform};

use super::batch::EffectVertexBatch;
use super::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use super::set::{EffectBase, EffectCamera, EffectId, EffectSet, SpaceEffect, WalkFrame};

/// `Client\space\Effect.cpp`, as the reports name it.
const EFFECT_CPP: &str = "Client\\space\\Effect.cpp";

/// +0x7c bit 0: visible this frame.
const VISIBLE: u8 = 1;
/// +0x7c bit 2: the particle-system effect exists.
const CREATED: u8 = 4;
/// +0x7c bit 3: the visual effect is referenced.
const VIS_REFERENCED: u8 = 8;
/// +0x7c bit 4: started.
const STARTED: u8 = 0x10;

/// An effect archetype's parts a particle effect starts from
/// (`FEffectArch`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticleArch {
    /// +0x00, the effect type.
    pub effect_type: usize,
    /// +0x08 `vis_effect`.
    pub vis_effect: Option<ParticleVis>,
    /// +0x10 `vis_generic`, the cheaper look under a lower performance
    /// level.
    pub vis_generic: Option<ParticleVis>,
}

/// `FParticleEffect` (0x84 bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleEffect {
    /// +0x00..+0x6b.
    pub base: EffectBase,
    /// +0x04 the visual effect `Start` chose.
    pub vis: Option<ParticleVis>,
    /// +0x6c / +0x70: the particle-system effect and its node.
    pub fx: Option<FxHandle>,
    /// +0x74 the type's radius.
    pub radius: f32,
    /// +0x78 the run time left, from the type.
    pub run_time: f32,
    /// +0x7c.
    pub flags: u8,
    /// +0x80 the `PARTICLEFX_LOD` blend.
    pub lod: f32,
    /// `FParticleEffectCruise` (0x90 bytes, an NPC engine's cruise effect,
    /// `ParticleEffectCreateCruise`): its +0x84 intensity, 1.0 from the
    /// constructor; `None` for a plain particle effect.
    pub cruise: Option<f32>,
    /// `FParticleTunnel` (`ParticleTunnelCreate`, the player's trade lane
    /// tunnel): shown in the flight views alone, whatever its place, and
    /// moved to the camera at each tick.
    pub tunnel: bool,
    /// `FJumpParticleEffect` (`ParticleEffectCreateJump`, a jump's
    /// effects): always shown.
    pub jump: bool,
}

/// `ParticleEffectCreateJump`'s type, which the jump tunnel's draw asks for
/// alone.
pub const JUMP_TYPE: usize = 0x25;

impl ParticleEffect {
    /// The constructor (`ParticleEffectCreate` passes type 0).
    #[must_use]
    pub fn new(type_id: usize) -> Self {
        Self {
            base: EffectBase::new(type_id),
            vis: None,
            fx: None,
            radius: 0.0,
            run_time: -1.0,
            flags: 0,
            lod: 1.0,
            cruise: None,
            tunnel: false,
            jump: false,
        }
    }

    /// `ParticleEffectCreateCruise`'s constructor: type 0, the intensity
    /// 1.0.
    #[must_use]
    pub fn new_cruise() -> Self {
        Self {
            cruise: Some(1.0),
            ..Self::new(0)
        }
    }

    /// `ParticleTunnelCreate`'s constructor: type 0.
    #[must_use]
    pub fn new_tunnel() -> Self {
        Self {
            tunnel: true,
            ..Self::new(0)
        }
    }

    /// `ParticleEffectCreateJump`'s constructor: its own type, which the
    /// archetype's does not replace.
    #[must_use]
    pub fn new_jump() -> Self {
        Self {
            jump: true,
            ..Self::new(JUMP_TYPE)
        }
    }

    /// `GetWorldPos`'s radius (slot +0x08): the type's, or for a cruise
    /// effect the intensity times it, at least 10 (the product on the FPU,
    /// strictly below 10.0 giving 10).
    fn world_radius(&self) -> f32 {
        match self.cruise {
            None => self.radius,
            Some(scale) => {
                let product = f64::from(scale) * f64::from(self.radius);
                if product < 10.0 { 10.0 } else { product as f32 }
            }
        }
    }

    fn visible(&self) -> bool {
        self.flags & VISIBLE != 0
    }

    fn nickname(&self) -> String {
        self.vis.as_ref().map_or_else(String::new, |v| {
            String::from_utf8_lossy(&v.nickname).into_owned()
        })
    }

    /// `FParticleEffect::SetLod` (slot +0x24): clamped to [0, 1] (NaN
    /// passes) into the effect; without one, the reference's warning.
    pub fn set_lod(&mut self, lod: f32, fx: &mut dyn ParticleHost) {
        let Some(handle) = self.fx else {
            fx.report(format!(
                "{EFFECT_CPP}(1297) : *** WARNING: Trying to set LOD on effect that does not exist - ADO"
            ));
            return;
        };
        fx.set_lod(handle, clamp_unit(lod));
    }

    /// `FParticleEffect::UpdateVisibility` (slot +0x14).
    fn plain_visibility(&mut self, cam: &EffectCamera, frame: &WalkFrame<'_>) -> bool {
        if !frame.particles {
            return false;
        }
        let host = frame.host;
        if let Some(watch) = self.base.watch
            && host.watched(watch)
            && host.hides_particles(watch, self.base.world_transform(host).translation)
        {
            return false;
        }
        let perf = frame.generic_effect_perf;
        if !(self.base.priority >= perf) {
            return self.visible();
        }
        let position = self.base.world_transform(host).translation;
        let radius = self.world_radius();
        let view = transform_xform(&cam.view, position);
        let neg_z = -view.z;
        let far_edge = (f64::from(neg_z) + f64::from(radius)) as f32;
        if !(cam.z_near < far_edge) {
            return self.visible();
        }
        let info = &frame.types[self.base.type_id];
        let near_distance = f64::from(neg_z) - f64::from(radius);
        let threshold = (f64::from(info.pbubble_far) - f64::from(info.pbubble_near))
            * (1.0 - f64::from(perf))
            + f64::from(info.pbubble_near);
        if !(threshold > near_distance) {
            return self.visible();
        }
        if frame.particle_lod {
            match host.lod_blend(self.base.type_id, neg_z) {
                Some(blend) => self.lod = blend,
                None => {
                    self.lod = 0.0;
                    return self.visible();
                }
            }
        }
        let r = f64::from(radius);
        let dist_x = f64::from(view.x.abs()) * f64::from(cam.plane_x[0])
            + f64::from(view.z) * f64::from(cam.plane_x[2]);
        let inside = dist_x <= r && {
            let dist_y = f64::from(view.y.abs()) * f64::from(cam.plane_y[1])
                + f64::from(view.z) * f64::from(cam.plane_y[2]);
            dist_y <= r
        };
        self.flags = (self.flags & !VISIBLE) | u8::from(inside);
        self.visible()
    }

    /// `ParticleEffectCreateParticleFxNodes`: once started, the
    /// particle-system effect is made on the first call; the answer is
    /// whether it exists.
    fn create_nodes(&mut self, fx: &mut dyn ParticleHost) -> bool {
        if self.flags & CREATED != 0 {
            return true;
        }
        if self.flags & STARTED == 0 {
            return false;
        }
        let Some(vis) = self.vis.clone() else {
            return false;
        };
        let nickname = String::from_utf8_lossy(&vis.nickname).into_owned();
        let path = String::from_utf8_lossy(&vis.particlefx).into_owned();
        match fx.create(&vis) {
            Err(FxCreateError::NoNode) => {
                fx.report(format!(
                    "{EFFECT_CPP}(988) : *** WARNING: ParticleEffect::start_effect: couldnt create ale.tree for {nickname}"
                ));
                self.flags &= !STARTED;
                false
            }
            Err(FxCreateError::NotFound) => {
                self.flags |= VIS_REFERENCED;
                fx.report(format!(
                    "{EFFECT_CPP}(1003) : *** ERROR: could not find particlefx effect ({nickname}) in file ({path})"
                ));
                false
            }
            Err(FxCreateError::Failed) => {
                self.flags |= VIS_REFERENCED;
                fx.report(format!(
                    "{EFFECT_CPP}(1008) : *** ERROR: ParticleEffect::start_effect: couldnt create ale.eff ({nickname}) in file ({path}) ... Effect is most likely corrupted"
                ));
                self.flags &= !STARTED;
                false
            }
            Ok(handle) => {
                self.flags |= VIS_REFERENCED | CREATED;
                self.fx = Some(handle);
                true
            }
        }
    }
}

/// The `[0, 1]` clamp of `SetIntensity` and `SetLod`: strictly below 0
/// is 0, strictly above 1 is 1, NaN passes.
fn clamp_unit(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

/// `FParticleEffect::Start` (slot 0x00). The effect is marked dead and
/// unstarted first; each failure reports and runs the effect's kill. The
/// type is the archetype's unless the effect has one; the visual effect is
/// the generic one when the performance level is below the type's
/// priority but not below its generic priority, and there is a generic
/// one. Then the start bit, the type's run time and radius, and the link.
/// `particle` reaches the particle effect in the caller's kind.
pub fn start_particle<K: SpaceEffect>(
    set: &mut EffectSet<K>,
    id: EffectId,
    arch: Option<&ParticleArch>,
    frame: &WalkFrame<'_>,
    fx: &mut dyn ParticleHost,
    particle: impl Fn(&mut K) -> &mut ParticleEffect,
) -> bool {
    let Some(effect) = set.get_mut(id) else {
        return false;
    };
    let p = particle(effect);
    p.base.flags |= 2;
    p.flags &= !STARTED;
    let failure = |set: &mut EffectSet<K>, fx: &mut dyn ParticleHost, text: Option<String>| {
        if let Some(text) = text {
            fx.report(text);
        }
        set.kill(id, frame, fx);
        false
    };
    let Some(arch) = arch else {
        return failure(
            set,
            fx,
            Some(format!(
                "{EFFECT_CPP}(892) : *** WARNING: ParticleEffect::start_effect: archetype invalid (null archetype passed specified)"
            )),
        );
    };
    if !frame.particles {
        return failure(set, fx, None);
    }
    if p.base.type_id == 0 {
        p.base.type_id = arch.effect_type;
    }
    let info = frame.types[p.base.type_id];
    p.base.priority = info.priority;
    let perf = frame.generic_effect_perf;
    let generic = info.priority < perf && info.generic_priority >= perf;
    match (&arch.vis_generic, generic) {
        (Some(vis), true) => {
            p.vis = Some(vis.clone());
            p.base.priority = info.generic_priority;
        }
        _ => {
            p.vis.clone_from(&arch.vis_effect);
            p.base.priority = info.priority;
        }
    }
    if p.vis.is_none() {
        return failure(
            set,
            fx,
            Some(format!(
                "{EFFECT_CPP}(944) : *** WARNING: ParticleEffect::start_effect: archetype invalid (no visarch specified)"
            )),
        );
    }
    p.flags |= STARTED;
    p.base.flags &= 0xfd;
    p.run_time = info.run_time;
    p.radius = info.radius;
    set.link(id);
    true
}

impl SpaceEffect for ParticleEffect {
    fn particle_fields(&self) -> Option<crate::render::effects::set::ParticleFields<'_>> {
        Some(crate::render::effects::set::ParticleFields {
            vis: self.vis.as_ref().map_or(&[][..], |v| &v.nickname[..]),
            radius: self.radius,
            run_time: self.run_time,
            flags: self.flags,
            lod: self.lod,
        })
    }

    fn base(&self) -> &EffectBase {
        &self.base
    }

    fn base_mut(&mut self) -> &mut EffectBase {
        &mut self.base
    }

    /// `FParticleEffect::Kill`: without a particle-system effect, frozen
    /// and dead. Otherwise it leaves its instance, its run time is pinned
    /// to at most 1 s, and the effect stops emitting (`Slot13(1)`) while
    /// its live particles finish.
    fn kill(&mut self, frame: &WalkFrame<'_>, fx: &mut dyn ParticleHost) {
        let Some(handle) = self.fx else {
            self.base.kill(frame.host);
            return;
        };
        self.base.freeze_to_world(frame.host);
        if self.run_time < 0.0 || self.run_time > 1.0 {
            self.run_time = 1.0;
        }
        fx.dispatch(handle, 1);
    }

    fn is_alive(&self) -> bool {
        true
    }

    /// `FParticleEffect::UpdateVisibility`, or for a cruise effect
    /// `FParticleEffectCruise::UpdateVisibility`: the LOD blend saved
    /// first, the plain answer into bit 0; a hidden cruise effect whose
    /// saved blend was above 0 stays visible while the blend fades by
    /// `dt * 0.5` a tick (strictly below 0 clamped to 0). For a tunnel
    /// (`FParticleTunnel::UpdateVisibility`) bit 0 is whether the camera is
    /// a flight view's; a jump's effect sets it always
    /// (`FJumpParticleEffect::UpdateVisibility`).
    fn update_visibility(&mut self, dt: f32, cam: &EffectCamera, frame: &WalkFrame<'_>) -> bool {
        if self.tunnel {
            self.flags = (self.flags & !VISIBLE) | u8::from(cam.flight_view);
            return self.visible();
        }
        if self.jump {
            self.flags |= VISIBLE;
            return true;
        }
        if self.cruise.is_none() {
            return self.plain_visibility(cam, frame);
        }
        let saved = self.lod;
        let visible = self.plain_visibility(cam, frame);
        self.flags = (self.flags & !VISIBLE) | u8::from(visible);
        if !self.visible() && saved > 0.0 {
            let faded = f64::from(saved) - f64::from(dt) * 0.5;
            self.lod = if faded < 0.0 { 0.0 } else { faded as f32 };
            self.flags |= VISIBLE;
        }
        self.visible()
    }

    /// `FParticleEffect::TickDraw`: an unstarted effect, one whose run time
    /// runs out, or one whose particle-system effect has finished is frozen
    /// and dead. Otherwise, while it is visible or its type updates off
    /// screen, its particle-system effect is made if need be, placed,
    /// given its LOD, composed and stepped. A tunnel first takes its world
    /// orientation and the camera's position for its own transform
    /// (`FParticleTunnel::TickDraw`).
    fn tick_draw(
        &mut self,
        dt: f32,
        cam: &EffectCamera,
        frame: &WalkFrame<'_>,
        fx: &mut dyn ParticleHost,
    ) -> bool {
        if self.tunnel {
            let world = self.base.world_transform(frame.host);
            self.base.local = Transform::new(world.rotation, cam.position);
        }
        if !frame.particles {
            return false;
        }
        if frame.server_paused {
            return true;
        }
        let flags = self.flags;
        let mut finished = true;
        if flags & STARTED != 0 {
            finished = false;
            if self.run_time > 0.0 {
                let left = f64::from(self.run_time) - f64::from(dt);
                self.run_time = left as f32;
                if left <= 0.0 {
                    finished = true;
                }
            }
            if !finished && flags & CREATED != 0 && self.fx.is_some_and(|h| fx.finished(h, 4)) {
                finished = true;
            }
        }
        if finished {
            self.base.freeze_to_world(frame.host);
            self.base.flags |= 2;
            return false;
        }
        let info = &frame.types[self.base.type_id];
        if !info.update_offscreen && !self.visible() {
            return false;
        }
        if !self.create_nodes(fx) {
            self.kill(frame, fx);
            return false;
        }
        if let Some(handle) = self.fx {
            let world: Transform = self.base.world_transform(frame.host);
            let lod = self.lod;
            self.set_lod(lod, fx);
            fx.place(handle, &world.to_words());
            fx.compose(handle);
            fx.update(handle, dt);
        }
        true
    }

    /// `FParticleEffect::BuildGeometry`: the visible bit cleared, then the
    /// particle-system effect draws.
    fn build_geometry(
        &mut self,
        _cam: &EffectCamera,
        frame: &WalkFrame<'_>,
        _batch: &mut EffectVertexBatch,
        fx: &mut dyn ParticleHost,
    ) {
        self.flags &= !VISIBLE;
        if !frame.particles {
            return;
        }
        if let Some(handle) = self.fx {
            fx.draw(handle);
        }
    }

    /// `FParticleEffect::SetIntensity` (slot +0x0c): clamped to [0, 1]
    /// into the particle-system effect, when there is one.
    fn set_intensity(&mut self, intensity: f32, fx: &mut dyn ParticleHost) {
        // `FParticleEffectCruise::SetIntensity`: the raw value kept first.
        if self.cruise.is_some() {
            self.cruise = Some(intensity);
        }
        if let Some(handle) = self.fx {
            fx.set_intensity(handle, clamp_unit(intensity));
        }
    }

    /// `~FParticleEffect`: the particle-system effect cleaned up, then the
    /// visual effect's reference dropped.
    fn destroy(&mut self, fx: &mut dyn ParticleHost) {
        if self.flags & CREATED != 0
            && let Some(handle) = self.fx.take()
        {
            fx.cleanup(handle);
        }
        if self.flags & VIS_REFERENCED != 0
            && let Some(vis) = &self.vis
        {
            fx.release_vis(vis);
        }
    }
}

impl ParticleEffect {
    /// `ParticleEffectCleanupParticleFx`: the particle-system effect stopped
    /// and released with its folder (`Slot13(7)`, `Release`, the node
    /// detached and released), when there is one.
    pub fn cleanup_particle_fx(&mut self, fx: &mut dyn ParticleHost) {
        if let Some(handle) = self.fx.take() {
            fx.cleanup(handle);
        }
    }

    /// The nickname of the chosen visual effect, for the caller's reports.
    #[must_use]
    pub fn vis_nickname(&self) -> String {
        self.nickname()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::effects::set::{EFFECT_TYPE_BUCKETS, EffectHost, EffectTypeParams};
    use neuron_core::math::Vector;

    struct Free;

    impl EffectHost for Free {
        fn instance_transform(&self, _instance: i32) -> Transform {
            Transform::IDENTITY
        }
        fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
            None
        }
        fn watched(&self, _watch: u32) -> bool {
            false
        }
    }

    #[derive(Default)]
    struct Recorder {
        calls: Vec<String>,
        fail: Option<FxCreateError>,
        finished: bool,
    }

    impl ParticleHost for Recorder {
        fn create(&mut self, vis: &ParticleVis) -> Result<FxHandle, FxCreateError> {
            self.calls.push(format!("create {:08x}", vis.effect_crc));
            self.fail.map_or(Ok(FxHandle(7)), Err)
        }
        fn cleanup(&mut self, fx: FxHandle) {
            self.calls.push(format!("cleanup {}", fx.0));
        }
        fn release_vis(&mut self, vis: &ParticleVis) {
            self.calls.push(format!(
                "release {}",
                String::from_utf8_lossy(&vis.nickname)
            ));
        }
        fn dispatch(&mut self, _fx: FxHandle, flags: u32) {
            self.calls.push(format!("dispatch {flags}"));
        }
        fn finished(&mut self, _fx: FxHandle, _flags: u32) -> bool {
            self.finished
        }
        fn set_intensity(&mut self, _fx: FxHandle, value: f32) {
            self.calls.push(format!("intensity {value}"));
        }
        fn set_lod(&mut self, _fx: FxHandle, value: f32) {
            self.calls.push(format!("lod {value}"));
        }
        fn place(&mut self, _fx: FxHandle, xform: &[f32; 12]) {
            self.calls.push(format!("place {}", xform[11]));
        }
        fn compose(&mut self, _fx: FxHandle) {
            self.calls.push("compose".into());
        }
        fn update(&mut self, _fx: FxHandle, dt: f32) {
            self.calls.push(format!("update {dt}"));
        }
        fn draw(&mut self, _fx: FxHandle) {
            self.calls.push("draw".into());
        }
        fn report(&mut self, text: String) {
            self.calls.push(text);
        }
    }

    const TYPE: usize = 11;

    fn types() -> [EffectTypeParams; EFFECT_TYPE_BUCKETS] {
        let mut t = [EffectTypeParams {
            priority: 1.0,
            generic_priority: 0.0,
            radius: 30.0,
            visibility_offscreen: false,
            update_offscreen: false,
            run_time: -1.0,
            pbubble_near: 1000.0,
            pbubble_far: 2000.0,
        }; EFFECT_TYPE_BUCKETS];
        t[TYPE] = EffectTypeParams {
            priority: 0.8,
            generic_priority: 0.95,
            run_time: 0.25,
            ..t[TYPE]
        };
        t
    }

    fn frame<'a>(types: &'a [EffectTypeParams], perf: f32) -> WalkFrame<'a> {
        WalkFrame {
            host: &Free,
            types,
            generic_effect_perf: perf,
            particles: true,
            first_person: false,
            server_paused: false,
            beam_texture: true,
            particle_lod: false,
        }
    }

    const CAM: EffectCamera = EffectCamera {
        view: Transform::IDENTITY,
        z_near: 1.0,
        plane_x: [0.70710677, 0.0, 0.70710677],
        plane_y: [0.0, 0.8, 0.6],
        position: Vector::ZERO,
        flight_view: true,
    };

    fn vis(name: &[u8], crc: u32) -> ParticleVis {
        ParticleVis {
            nickname: name.to_vec(),
            effect_crc: crc,
            particlefx: b"fx\\gun.ale".to_vec(),
            textures: Vec::new(),
        }
    }

    fn arch() -> ParticleArch {
        ParticleArch {
            effect_type: TYPE,
            vis_effect: Some(vis(b"full", 0x1111)),
            vis_generic: Some(vis(b"cheap", 0x2222)),
        }
    }

    /// `FParticleTunnel`: seen in a flight view wherever it is and in no
    /// other; its tick puts it at the camera and keeps its orientation.
    #[test]
    fn a_tunnel_follows_the_flight_camera() {
        let types = types();
        let mut fx = Recorder::default();
        let mut tunnel = ParticleEffect::new_tunnel();
        // Behind the camera, where a plain effect is not seen.
        tunnel.base.local.translation = Vector::new(0.0, 0.0, 100.0);
        tunnel.base.local.rotation.m[2] = [0.0, 0.0, -1.0];
        let rotation = tunnel.base.local.rotation;
        let f = frame(&types, 0.5);
        let mut cam = EffectCamera {
            position: Vector::new(7.0, 8.0, 9.0),
            ..CAM
        };
        assert!(tunnel.update_visibility(0.5, &cam, &f));
        assert!((tunnel.lod - 1.0).abs() < f32::EPSILON);
        cam.flight_view = false;
        assert!(!tunnel.update_visibility(0.5, &cam, &f), "a script's view");
        let _ = tunnel.tick_draw(0.5, &cam, &f, &mut fx);
        assert_eq!(tunnel.base.local, Transform::new(rotation, cam.position));
    }

    /// `FParticleEffectCruise` (D1435): hidden, its LOD blend fades by
    /// `dt * 0.5` while it stays visible, until the blend saved at the
    /// tick's start is 0; its radius is the intensity times the type's,
    /// at least 10, and `SetIntensity` keeps the raw value.
    #[test]
    fn a_hidden_cruise_effect_fades_its_lod_and_stays_visible() {
        let types = types();
        let mut fx = Recorder::default();
        let mut cruise = ParticleEffect::new_cruise();
        cruise.radius = 30.0;
        // Behind the camera: the plain test answers the old bit (0).
        cruise.base.local.translation = Vector::new(0.0, 0.0, 100.0);
        let f = frame(&types, 0.5);
        let mut plain = cruise.clone();
        plain.cruise = None;
        assert!(!plain.update_visibility(0.5, &CAM, &f));
        assert!(
            (plain.lod - 1.0).abs() < f32::EPSILON,
            "a plain one keeps it"
        );
        assert!(cruise.update_visibility(0.5, &CAM, &f), "kept visible");
        assert!((cruise.lod - 0.75).abs() < f32::EPSILON);
        // The bit it set is what the plain test's early answer reads next:
        // still visible, the blend kept.
        assert!(cruise.update_visibility(0.5, &CAM, &f));
        assert!((cruise.lod - 0.75).abs() < f32::EPSILON);
        // From a cleared bit: strictly below 0 is clamped to 0.
        cruise.flags &= !VISIBLE;
        cruise.lod = 0.1;
        assert!(cruise.update_visibility(1.0, &CAM, &f));
        assert!(cruise.lod == 0.0, "clamped at 0");
        // No blend left to fade: hidden.
        cruise.flags &= !VISIBLE;
        assert!(!cruise.update_visibility(0.5, &CAM, &f));
        // The radius: 1.0 * 30, then 0.2 * 30 = 6 raised to 10.
        assert!((cruise.world_radius() - 30.0).abs() < f32::EPSILON);
        cruise.set_intensity(0.2, &mut fx);
        assert_eq!(cruise.cruise, Some(0.2));
        assert!((cruise.world_radius() - 10.0).abs() < f32::EPSILON);
        assert!((plain.world_radius() - 30.0).abs() < f32::EPSILON);
    }

    #[test]
    fn start_picks_the_look_by_the_performance_level() {
        let types = types();
        let mut fx = Recorder::default();
        let mut set = EffectSet::default();
        let full = set.insert(ParticleEffect::new(0));
        assert!(start_particle(
            &mut set,
            full,
            Some(&arch()),
            &frame(&types, 0.5),
            &mut fx,
            |p| p
        ));
        let p = set.get(full).expect("the effect");
        assert_eq!((p.vis_nickname().as_str(), p.base.priority), ("full", 0.8));
        assert_eq!((p.base.type_id, p.run_time, p.radius), (TYPE, 0.25, 30.0));
        assert!(p.base.linked && !p.base.dead());
        // A level above the priority but within the generic one: the cheap
        // look.
        let cheap = set.insert(ParticleEffect::new(0));
        assert!(start_particle(
            &mut set,
            cheap,
            Some(&arch()),
            &frame(&types, 0.9),
            &mut fx,
            |p| p
        ));
        let p = set.get(cheap).expect("the effect");
        assert_eq!(
            (p.vis_nickname().as_str(), p.base.priority),
            ("cheap", 0.95)
        );
        // No archetype: reported, killed, not linked.
        let none = set.insert(ParticleEffect::new(0));
        assert!(!start_particle(
            &mut set,
            none,
            None,
            &frame(&types, 0.5),
            &mut fx,
            |p| p
        ));
        assert!(
            set.get(none)
                .is_some_and(|p| p.base.dead() && !p.base.linked)
        );
        assert!(
            fx.calls
                .last()
                .is_some_and(|c| c.contains("null archetype"))
        );
    }

    /// PT316: the space state's end destroys every effect, whoever still
    /// holds a reference (the client objects' destructors and
    /// `EffectTypeListKillAll`): the particle-system effect of one that was
    /// drawn is cleaned up and its visual effect's reference dropped, and
    /// the set and its buckets are empty.
    #[test]
    fn destroy_all_cleans_up_the_held_effects_too() {
        let types = types();
        let f = frame(&types, 0.5);
        let mut fx = Recorder::default();
        let mut set = EffectSet::default();
        let mut ids = Vec::new();
        for _ in 0..2 {
            let mut effect = ParticleEffect::new(0);
            effect.base.local.translation = Vector::new(0.0, 0.0, -100.0);
            let id = set.insert(effect);
            assert!(start_particle(
                &mut set,
                id,
                Some(&arch()),
                &f,
                &mut fx,
                |p| p
            ));
            // Its object's reference, beside the list's.
            set.add_ref(id);
            ids.push(id);
        }
        // The first is seen and ticked: its particle-system effect is made.
        let drawn = set.get_mut(ids[0]).expect("the effect");
        assert!(drawn.update_visibility(0.1, &CAM, &f));
        assert!(drawn.tick_draw(0.1, &CAM, &f, &mut fx));
        assert!(drawn.fx.is_some());
        assert_eq!(set.bucket(TYPE).len(), 2);
        fx.calls.clear();
        set.destroy_all(&mut fx);
        // The other was never made, so it holds no reference on its look.
        assert_eq!(fx.calls, ["cleanup 7", "release full"]);
        assert_eq!(set.iter().count(), 0);
        assert!(set.bucket(TYPE).is_empty());
        // The set is used again by the next flight.
        let again = set.insert(ParticleEffect::new(0));
        assert!(start_particle(
            &mut set,
            again,
            Some(&arch()),
            &f,
            &mut fx,
            |p| p
        ));
        assert_eq!(set.bucket(TYPE).len(), 1);
    }

    /// With notes on, the walk notes each particle effect it looks at
    /// (the oracle's `fxobj` record, D2036): its bucket, visual effect,
    /// translation, visibility and fields; without, none.
    #[test]
    fn the_walk_notes_its_particle_effects_when_asked() {
        let types = types();
        let mut fx = Recorder::default();
        let mut set = EffectSet::default();
        let mut effect = ParticleEffect::new(0);
        effect.base.local.translation = Vector::new(0.0, 0.0, -100.0);
        let id = set.insert(effect);
        start_particle(
            &mut set,
            id,
            Some(&arch()),
            &frame(&types, 0.5),
            &mut fx,
            |p| p,
        );
        set.release(id, &mut fx);
        let mut batch = EffectVertexBatch::default();
        set.walk(TYPE, 0.1, &CAM, &frame(&types, 0.5), &mut batch, &mut fx);
        assert!(set.notes.is_none());
        // The note is taken after the visibility and before `TickDraw`,
        // as the C++ record is: the fields as the frame begins.
        let effect = set.get(id).expect("running").clone();
        set.notes = Some(Vec::new());
        set.walk(TYPE, 0.1, &CAM, &frame(&types, 0.5), &mut batch, &mut fx);
        let notes = set.notes.take().expect("the notes");
        assert_eq!(notes.len(), 1);
        let note = &notes[0];
        assert_eq!(note.bucket, TYPE);
        assert_eq!(note.pos, [0.0, 0.0, -100.0]);
        assert!(note.visible);
        assert_eq!(
            (note.radius, note.run_time, note.lod),
            (effect.radius, effect.run_time, effect.lod)
        );
        // The visibility answer sets the flags' bit 0 before the note.
        assert_eq!(note.pflags, effect.flags | 1);
        assert_eq!(
            note.vis,
            effect
                .vis
                .as_ref()
                .map(|v| v.nickname.clone())
                .unwrap_or_default()
        );
    }

    #[test]
    fn the_walk_makes_places_draws_and_ends_the_effect() {
        let types = types();
        let mut fx = Recorder::default();
        let mut set = EffectSet::default();
        let mut effect = ParticleEffect::new(0);
        effect.base.local.translation = Vector::new(0.0, 0.0, -100.0);
        let id = set.insert(effect);
        start_particle(
            &mut set,
            id,
            Some(&arch()),
            &frame(&types, 0.5),
            &mut fx,
            |p| p,
        );
        set.release(id, &mut fx);
        let mut batch = EffectVertexBatch::default();
        fx.calls.clear();
        set.walk(TYPE, 0.1, &CAM, &frame(&types, 0.5), &mut batch, &mut fx);
        assert_eq!(
            fx.calls,
            [
                "create 00001111",
                "lod 1",
                "place -100",
                "compose",
                "update 0.1",
                "draw"
            ]
        );
        // The run time (0.25) runs out in the third frame; the destructor
        // cleans up and drops the reference.
        fx.calls.clear();
        set.walk(TYPE, 0.1, &CAM, &frame(&types, 0.5), &mut batch, &mut fx);
        set.walk(TYPE, 0.1, &CAM, &frame(&types, 0.5), &mut batch, &mut fx);
        assert!(set.get(id).is_none());
        assert_eq!(
            &fx.calls[fx.calls.len() - 2..],
            ["cleanup 7", "release full"]
        );
    }

    #[test]
    fn a_missing_effect_is_reported_and_killed_with_its_reference_held() {
        let types = types();
        let mut fx = Recorder {
            fail: Some(FxCreateError::NotFound),
            ..Recorder::default()
        };
        let mut set = EffectSet::default();
        let mut effect = ParticleEffect::new(0);
        effect.base.local.translation = Vector::new(0.0, 0.0, -100.0);
        let id = set.insert(effect);
        start_particle(
            &mut set,
            id,
            Some(&arch()),
            &frame(&types, 0.5),
            &mut fx,
            |p| p,
        );
        set.release(id, &mut fx);
        let mut batch = EffectVertexBatch::default();
        set.walk(TYPE, 0.1, &CAM, &frame(&types, 0.5), &mut batch, &mut fx);
        assert!(set.get(id).is_none());
        let reports: Vec<&String> = fx.calls.iter().filter(|c| c.contains("***")).collect();
        assert_eq!(reports.len(), 1);
        assert!(
            reports[0].contains("could not find particlefx effect (full) in file (fx\\gun.ale)")
        );
        // No cleanup (nothing was made), but the visual effect's reference
        // taken before CreateEffect is dropped.
        assert_eq!(fx.calls.last().map(String::as_str), Some("release full"));
    }

    #[test]
    fn kill_stops_emission_and_pins_the_run_time() {
        assert!(clamp_unit(f32::NAN).is_nan());
        let types = types();
        let mut fx = Recorder::default();
        let mut p = ParticleEffect::new(TYPE);
        p.fx = Some(FxHandle(3));
        p.run_time = -1.0;
        p.kill(&frame(&types, 0.5), &mut fx);
        assert_eq!((p.run_time, p.base.dead()), (1.0, false));
        assert_eq!(fx.calls, ["dispatch 1"]);
        // Intensity and LOD are clamped; NaN passes.
        p.set_intensity(3.0, &mut fx);
        p.set_lod(-1.0, &mut fx);
        assert_eq!(&fx.calls[1..], ["intensity 1", "lod 0"]);
        let mut empty = ParticleEffect::new(TYPE);
        empty.set_lod(0.5, &mut fx);
        assert!(
            fx.calls
                .last()
                .is_some_and(|c| c.contains("Trying to set LOD"))
        );
    }
}
