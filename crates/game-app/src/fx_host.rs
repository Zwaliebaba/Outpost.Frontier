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

use crate::audio::{Silent, SoundArchetypes, SoundLayer, SoundSources};

/// The particle system, the sound sources and the sound archetypes
/// together.
pub trait FxHost: ParticleHost + SoundSources + SoundArchetypes {}

impl<T: ParticleHost + SoundSources + SoundArchetypes + ?Sized> FxHost for T {}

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
        fn reference_vis(&mut self, vis: &ParticleVis) {
            self.$($field)+.reference_vis(vis);
        }
        fn reference_material_file(&mut self, path: &[u8]) -> bool {
            self.$($field)+.reference_material_file(path)
        }
        fn release_material_file(&mut self, path: &[u8]) {
            self.$($field)+.release_material_file(path);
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
    fn create_source_2d(&mut self) -> Option<SourceKey> {
        self.sounds.create_source_2d()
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
    fn set_attenuation(&mut self, source: SourceKey, db: f32) {
        self.sounds.set_attenuation(source, db);
    }
    fn set_pitch(&mut self, source: SourceKey, pitch: f32) {
        self.sounds.set_pitch(source, pitch);
    }
    fn set_start_offset(&mut self, source: SourceKey, offset: i32) {
        self.sounds.set_start_offset(source, offset);
    }
    fn set_cone(&mut self, source: SourceKey, inner: f32, outer: f32, outside: f32) {
        self.sounds.set_cone(source, inner, outer, outside);
    }
    fn set_cone_direction(&mut self, source: SourceKey, direction: [f32; 3]) {
        self.sounds.set_cone_direction(source, direction);
    }
}

impl<P, S: SoundArchetypes> SoundArchetypes for Hosts<P, S> {
    fn arch_attenuation(&self, sound_id: u32) -> i32 {
        self.sounds.arch_attenuation(sound_id)
    }
    fn random_pitch(&mut self, sound_id: u32) -> f32 {
        self.sounds.random_pitch(sound_id)
    }
    fn linked_id(&mut self, sound_id: u32) -> Option<u32> {
        self.sounds.linked_id(sound_id)
    }
    fn preload(&mut self, sound_id: u32) -> bool {
        self.sounds.preload(sound_id)
    }
    fn release_arch(&mut self, sound_id: u32) {
        self.sounds.release_arch(sound_id);
    }
    fn play_2d(&mut self, sound_id: u32) -> bool {
        self.sounds.play_2d(sound_id)
    }
    fn play_positioned(&mut self, sound_id: u32, position: [f32; 3]) -> bool {
        self.sounds.play_positioned(sound_id, position)
    }
    fn is_known(&self, sound_id: u32) -> bool {
        self.sounds.is_known(sound_id)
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
    fn create_source_2d(&mut self) -> Option<SourceKey> {
        self.layer(|l| l.create_source_2d())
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
    fn set_attenuation(&mut self, source: SourceKey, db: f32) {
        self.layer(|l| l.set_attenuation(source, db));
    }
    fn set_pitch(&mut self, source: SourceKey, pitch: f32) {
        self.layer(|l| l.set_pitch(source, pitch));
    }
    fn set_start_offset(&mut self, source: SourceKey, offset: i32) {
        self.layer(|l| l.set_start_offset(source, offset));
    }
    fn set_cone(&mut self, source: SourceKey, inner: f32, outer: f32, outside: f32) {
        self.layer(|l| l.set_cone(source, inner, outer, outside));
    }
    fn set_cone_direction(&mut self, source: SourceKey, direction: [f32; 3]) {
        self.layer(|l| l.set_cone_direction(source, direction));
    }
}

impl<B: Backend + 'static> SoundArchetypes for EngineHosts<'_, B> {
    fn arch_attenuation(&self, sound_id: u32) -> i32 {
        self.0.client_sound().sound_attenuation(sound_id)
    }
    fn random_pitch(&mut self, sound_id: u32) -> f32 {
        self.layer(|l| l.random_pitch(sound_id))
    }
    fn linked_id(&mut self, sound_id: u32) -> Option<u32> {
        self.layer(|l| l.linked_id(sound_id))
    }
    fn preload(&mut self, sound_id: u32) -> bool {
        self.layer(|l| l.preload(sound_id))
    }
    fn release_arch(&mut self, sound_id: u32) {
        self.layer(|l| l.release_arch(sound_id));
    }
    fn play_2d(&mut self, sound_id: u32) -> bool {
        self.layer(|l| l.play_2d(sound_id))
    }
    fn play_positioned(&mut self, sound_id: u32, position: [f32; 3]) -> bool {
        self.layer(|l| l.play_positioned(sound_id, position))
    }
    fn is_known(&self, sound_id: u32) -> bool {
        self.0.client_sound().sound_by_id(sound_id).is_some()
    }
}

/// Sound sources and archetypes that keep what they are told, for tests:
/// each source's references, attach, playing state and looping, the calls
/// in order, and the archetypes that are known (which start, preload and
/// play).
#[derive(Debug, Default)]
pub struct RecordingSounds {
    /// Each source's references, attached instance, playing state and
    /// looping.
    pub sources: Vec<(i32, i32, bool, bool)>,
    /// The known archetypes (by id).
    pub known: Vec<u32>,
    /// Each known archetype's attenuation (slot 6), by id; 0 otherwise.
    pub attenuation: Vec<(u32, i32)>,
    /// The calls, in order.
    pub calls: Vec<String>,
}

impl SoundSources for RecordingSounds {
    fn create_source_3d(&mut self) -> Option<SourceKey> {
        self.sources.push((1, -1, false, false));
        Some(SourceKey(
            u32::try_from(self.sources.len() - 1).unwrap_or(u32::MAX),
        ))
    }
    fn create_source_2d(&mut self) -> Option<SourceKey> {
        let source = self.create_source_3d();
        self.calls.push(format!("2d {}", self.sources.len() - 1));
        source
    }
    fn set_pose(&mut self, s: SourceKey, attach: Option<InstanceId>, local: &[f32; 12]) {
        let attach = attach.map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
        self.sources[s.0 as usize].1 = attach;
        self.calls
            .push(format!("pose {} {attach} {:?}", s.0, &local[9..]));
    }
    fn set_world_position(&mut self, s: SourceKey, world: [f32; 3]) {
        self.calls.push(format!("world {} {world:?}", s.0));
    }
    fn set_velocity(&mut self, s: SourceKey, velocity: [f32; 3]) {
        self.calls.push(format!("velocity {} {velocity:?}", s.0));
    }
    fn set_looping(&mut self, s: SourceKey, looping: bool) {
        self.sources[s.0 as usize].3 = looping;
    }
    fn start(&mut self, s: SourceKey, id: u32, extra: i32) -> bool {
        let ok = self.known.contains(&id);
        self.sources[s.0 as usize].2 = ok;
        self.calls.push(format!("start {} {id:#x} {extra}", s.0));
        ok
    }
    fn is_active(&self, s: SourceKey) -> bool {
        let (refs, _, playing, _) = self.sources[s.0 as usize];
        refs > 0 && playing
    }
    fn stop(&mut self, s: SourceKey) {
        self.sources[s.0 as usize].2 = false;
        self.calls.push(format!("stop {}", s.0));
    }
    fn add_ref(&mut self, s: SourceKey) {
        self.sources[s.0 as usize].0 += 1;
    }
    fn set_instance_frame(&mut self, instance: InstanceId, frame: Option<([f32; 12], [f32; 3])>) {
        self.calls.push(format!(
            "frame {} {:?}",
            instance.index(),
            frame.map(|(t, v)| (t[9], v[2]))
        ));
    }
    fn release(&mut self, s: SourceKey) -> i32 {
        self.sources[s.0 as usize].0 -= 1;
        self.sources[s.0 as usize].0
    }
    fn attach_handle(&self, s: SourceKey) -> i32 {
        self.sources[s.0 as usize].1
    }
    fn set_attenuation(&mut self, s: SourceKey, db: f32) {
        self.calls.push(format!("attenuation {} {db}", s.0));
    }
    fn set_pitch(&mut self, s: SourceKey, pitch: f32) {
        self.calls.push(format!("pitch {} {pitch}", s.0));
    }
    fn set_start_offset(&mut self, s: SourceKey, offset: i32) {
        self.calls.push(format!("rewind {} {offset}", s.0));
    }
    fn set_cone(&mut self, s: SourceKey, inner: f32, outer: f32, outside: f32) {
        self.calls
            .push(format!("cone {} {inner} {outer} {outside}", s.0));
    }
    fn set_cone_direction(&mut self, s: SourceKey, direction: [f32; 3]) {
        self.calls.push(format!("direction {} {direction:?}", s.0));
    }
}

impl SoundArchetypes for RecordingSounds {
    fn arch_attenuation(&self, sound_id: u32) -> i32 {
        self.attenuation
            .iter()
            .find(|(id, _)| *id == sound_id)
            .map_or(0, |(_, a)| *a)
    }
    fn random_pitch(&mut self, _: u32) -> f32 {
        0.0
    }
    fn linked_id(&mut self, sound_id: u32) -> Option<u32> {
        self.known.contains(&sound_id).then_some(sound_id)
    }
    fn preload(&mut self, sound_id: u32) -> bool {
        self.calls.push(format!("preload {sound_id:#x}"));
        self.known.contains(&sound_id)
    }
    fn release_arch(&mut self, sound_id: u32) {
        self.calls.push(format!("release {sound_id:#x}"));
    }
    fn play_2d(&mut self, sound_id: u32) -> bool {
        self.calls.push(format!("play {sound_id:#x}"));
        self.known.contains(&sound_id)
    }
    fn play_positioned(&mut self, sound_id: u32, position: [f32; 3]) -> bool {
        let [x, y, z] = position;
        self.calls
            .push(format!("play {sound_id:#x} at {x} {y} {z}"));
        self.known.contains(&sound_id)
    }
    fn is_known(&self, sound_id: u32) -> bool {
        self.known.contains(&sound_id)
    }
}
