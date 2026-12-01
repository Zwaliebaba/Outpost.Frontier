//! The hosts an effect spawn calls (work package P5.6): the particle
//! system and the client's sound sources ([`FxHost`]), which a spawn uses
//! side by side (`CliCreateEffectOneShotOn` makes a particle and a sound
//! from one archetype).

use neuron_client::audio::client::SourceKey;
use neuron_client::engine::EngineFx;
use neuron_client::render::effects::host::{
    FxCreateError, FxHandle, NoParticles, ParticleHost, ParticleVis,
};
use neuron_client::render::ff::device::Backend;
use neuron_core::scene::InstanceId;

use crate::audio::{Silent, SoundLayer, SoundSources};

/// The particle system and the sound sources together.
pub trait FxHost: ParticleHost + SoundSources {}

impl<T: ParticleHost + SoundSources + ?Sized> FxHost for T {}

/// A particle host and sound sources side by side.
#[derive(Debug, Default)]
pub struct Hosts<P, S> {
    /// The particle system.
    pub particles: P,
    /// The sound sources.
    pub sounds: S,
}

/// The hosts of a client without an engine (the tests): no particle and
/// no sound is made.
pub type NoFx = Hosts<NoParticles, Silent>;

/// [`NoFx`]'s value.
#[must_use]
pub fn no_fx() -> NoFx {
    Hosts {
        particles: NoParticles,
        sounds: Silent::default(),
    }
}

macro_rules! particle_host_via {
    ($($field:tt)+) => {
        fn create(&mut self, vis: &ParticleVis) -> Result<FxHandle, FxCreateError> {
            self.$($field)+.create(vis)
        }
        fn cleanup(&mut self, fx: FxHandle) {
            self.$($field)+.cleanup(fx);
        }
        fn release_vis(&mut self, vis: &ParticleVis) {
            self.$($field)+.release_vis(vis);
        }
        fn dispatch(&mut self, fx: FxHandle, flags: u32) {
            self.$($field)+.dispatch(fx, flags);
        }
        fn finished(&mut self, fx: FxHandle, flags: u32) -> bool {
            self.$($field)+.finished(fx, flags)
        }
        fn set_intensity(&mut self, fx: FxHandle, value: f32) {
            self.$($field)+.set_intensity(fx, value);
        }
        fn set_lod(&mut self, fx: FxHandle, value: f32) {
            self.$($field)+.set_lod(fx, value);
        }
        fn place(&mut self, fx: FxHandle, xform: &[f32; 12]) {
            self.$($field)+.place(fx, xform);
        }
        fn compose(&mut self, fx: FxHandle) {
            self.$($field)+.compose(fx);
        }
        fn update(&mut self, fx: FxHandle, dt: f32) {
            self.$($field)+.update(fx, dt);
        }
        fn draw(&mut self, fx: FxHandle) {
            self.$($field)+.draw(fx);
        }
        fn report(&mut self, text: String) {
            self.$($field)+.report(text);
        }
    };
}

impl<P: ParticleHost, S> ParticleHost for Hosts<P, S> {
    particle_host_via!(particles);
}

impl<P, S: SoundSources> SoundSources for Hosts<P, S> {
    fn create_source_3d(&mut self) -> Option<SourceKey> {
        self.sounds.create_source_3d()
    }
    fn set_pose(&mut self, source: SourceKey, attach: Option<InstanceId>, local: &[f32; 12]) {
        self.sounds.set_pose(source, attach, local);
    }
    fn set_world_position(&mut self, source: SourceKey, world: [f32; 3]) {
        self.sounds.set_world_position(source, world);
    }
    fn set_velocity(&mut self, source: SourceKey, velocity: [f32; 3]) {
        self.sounds.set_velocity(source, velocity);
    }
    fn set_looping(&mut self, source: SourceKey, looping: bool) {
        self.sounds.set_looping(source, looping);
    }
    fn start(&mut self, source: SourceKey, sound_id: u32, extra: i32) -> bool {
        self.sounds.start(source, sound_id, extra)
    }
    fn is_active(&self, source: SourceKey) -> bool {
        self.sounds.is_active(source)
    }
    fn stop(&mut self, source: SourceKey) {
        self.sounds.stop(source);
    }
    fn add_ref(&mut self, source: SourceKey) {
        self.sounds.add_ref(source);
    }
    fn set_instance_frame(&mut self, instance: InstanceId, frame: Option<([f32; 12], [f32; 3])>) {
        self.sounds.set_instance_frame(instance, frame);
    }
    fn release(&mut self, source: SourceKey) -> i32 {
        self.sounds.release(source)
    }
    fn attach_handle(&self, source: SourceKey) -> i32 {
        self.sounds.attach_handle(source)
    }
}

/// The engine's hosts: its particle system, and its client sounds through
/// the same borrow ([`EngineFx::with_client_sound`]).
pub struct EngineHosts<'e, B: Backend + 'static>(pub EngineFx<'e, B>);

impl<B: Backend + 'static> EngineHosts<'_, B> {
    /// `f` on the client's sound layer.
    fn layer<R>(&mut self, f: impl FnOnce(&mut SoundLayer<'_, '_>) -> R) -> R {
        self.0
            .with_client_sound(|sound, env| f(&mut SoundLayer { sound, env }))
    }
}

impl<B: Backend + 'static> ParticleHost for EngineHosts<'_, B> {
    particle_host_via!(0);
}

impl<B: Backend + 'static> SoundSources for EngineHosts<'_, B> {
    fn create_source_3d(&mut self) -> Option<SourceKey> {
        self.layer(|l| l.create_source_3d())
    }
    fn set_pose(&mut self, source: SourceKey, attach: Option<InstanceId>, local: &[f32; 12]) {
        self.layer(|l| l.set_pose(source, attach, local));
    }
    fn set_world_position(&mut self, source: SourceKey, world: [f32; 3]) {
        self.layer(|l| l.set_world_position(source, world));
    }
    fn set_velocity(&mut self, source: SourceKey, velocity: [f32; 3]) {
        self.layer(|l| l.set_velocity(source, velocity));
    }
    fn set_looping(&mut self, source: SourceKey, looping: bool) {
        self.layer(|l| l.set_looping(source, looping));
    }
    fn start(&mut self, source: SourceKey, sound_id: u32, extra: i32) -> bool {
        self.layer(|l| l.start(source, sound_id, extra))
    }
    fn is_active(&self, source: SourceKey) -> bool {
        crate::audio::source_active(self.0.client_sound(), source)
    }
    fn stop(&mut self, source: SourceKey) {
        self.layer(|l| l.stop(source));
    }
    fn add_ref(&mut self, source: SourceKey) {
        self.layer(|l| l.add_ref(source));
    }
    fn set_instance_frame(&mut self, instance: InstanceId, frame: Option<([f32; 12], [f32; 3])>) {
        self.layer(|l| l.set_instance_frame(instance, frame));
    }
    fn release(&mut self, source: SourceKey) -> i32 {
        self.layer(|l| l.release(source))
    }
    fn attach_handle(&self, source: SourceKey) -> i32 {
        crate::audio::source_attach(self.0.client_sound(), source)
    }
}
