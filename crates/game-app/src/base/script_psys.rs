//! The scene scripts' particle systems on the engine
//! (`Client\GF\ScriptPsys.cpp`, `FSceneScriptPsys`): the commands the
//! sequences' PSYS components queue ([`PsysCommand`]) applied to the
//! engine's particle effects.
//!
//! The components live with the sequences, which see no engine; the
//! client applies their commands after each step that ran them. Each
//! component's visual effect is bound when it spawns
//! (`BindVisEffect`), its effect made by `Start`, placed, composed and
//! updated by each `Tick` (`Slot3(1, local)`, `Slot7(dt)`, `Slot8(dt)`),
//! given its `sparam` (`Slot6`), and stopped and its visual effect
//! released by `Stop`. The commands keep the order the scene's entity
//! updates made them in, sub-steps and closing zero steps included; the
//! engine's frame only draws the effects, those of the current room in
//! `RoomControlDraw`'s order.

use std::collections::BTreeMap;

use neuron_client::render::effects::host::ParticleVis;
use neuron_core::diag::{self, DumpFlags};

use super::scene_components::PsysCommand;
use crate::effect_arch::EffectArchDb;

const SCRIPT_PSYS_CPP: &str = "Client\\GF\\ScriptPsys.cpp";
const OBJECT_SHIP_CPP: &str = "Client\\Gf\\ObjectShip.cpp";

/// The engine's particle effects as the scripts' particle systems use
/// them.
pub trait PsysEngine {
    /// `VisEffectArchAddRef`: the reports, in order.
    fn vis_add_ref(&mut self, vis: &ParticleVis) -> Vec<String>;
    /// `VisEffectArchRelease`.
    fn vis_release(&mut self, vis: &ParticleVis);
    /// `ParticleEffectCreateParticleFx`: the effect of the key, which the
    /// engine's frame draws; `None` when the libraries have no such
    /// effect.
    fn create(&mut self, effect_crc: u32) -> Option<usize>;
    /// `IFxEffect::Slot3(slot, xform)`.
    fn place(&mut self, fx: usize, slot: u32, xform: &[f32; 12]);
    /// `IFxEffect::Slot7(dt)` then `Slot8(dt)`: composed, then updated.
    fn step(&mut self, fx: usize, dt: f32);
    /// `IFxEffect::Slot6`, the outer time.
    fn set_outer_time(&mut self, fx: usize, value: f32);
    /// `ParticleEffectCleanupParticleFx`.
    fn destroy(&mut self, fx: usize);
    /// `IFxEffect::Slot13(flags)`.
    fn dispatch(&mut self, fx: usize, flags: u32);
    /// `IFxEffect::Slot11(flags)`: whether the effect has finished.
    fn finished(&mut self, fx: usize, flags: u32) -> bool;
    /// The effects the frame draws, in order (`RoomControlDraw`'s effects
    /// pass).
    fn set_draws(&mut self, effects: Vec<usize>);
}

/// One component's visual effect and effect.
#[derive(Clone, Debug, Default)]
struct Live {
    /// `+0x74`, the bound visual effect.
    vis: Option<ParticleVis>,
    /// `Particles.Effect`.
    fx: Option<usize>,
}

/// The live particle systems of the scripts, by component serial.
#[derive(Debug, Default)]
pub struct ScriptPsysRunner {
    live: BTreeMap<u32, Live>,
}

impl ScriptPsysRunner {
    /// The number of components with an effect.
    #[must_use]
    pub fn effects(&self) -> usize {
        self.live.values().filter(|l| l.fx.is_some()).count()
    }

    /// Whether the particle system of `serial` has an effect.
    #[must_use]
    pub fn has_effect(&self, serial: u32) -> bool {
        self.live.get(&serial).is_some_and(|l| l.fx.is_some())
    }

    /// The visual effects of the components with an effect.
    pub fn effect_names(&self) -> impl Iterator<Item = &[u8]> {
        self.live
            .values()
            .filter(|l| l.fx.is_some())
            .filter_map(|l| l.vis.as_ref().map(|v| v.nickname.as_slice()))
    }

    /// The effects of the particle systems `serials` names, in its order: a
    /// system without an effect draws nothing (`FLightsCameraParticles::Draw`
    /// with none).
    #[must_use]
    pub fn draws(&self, serials: &[u32]) -> Vec<usize> {
        serials
            .iter()
            .filter_map(|serial| self.live.get(serial)?.fx)
            .collect()
    }

    /// The commands applied in order. Without an engine the visual
    /// effects are still looked up (and a missing one reported), but no
    /// effect is made.
    pub fn apply(
        &mut self,
        commands: Vec<PsysCommand>,
        db: &EffectArchDb,
        mut engine: Option<&mut dyn PsysEngine>,
    ) {
        for command in commands {
            match command {
                PsysCommand::Bind { serial, nickname } => {
                    let vis = db
                        .vis_effect(&nickname)
                        .map(crate::effect_spawn::particle_vis);
                    match &vis {
                        Some(vis) => {
                            if let Some(engine) = engine.as_deref_mut() {
                                for report in engine.vis_add_ref(vis) {
                                    diag::dump(DumpFlags::ERROR, &report);
                                }
                            }
                        }
                        None => diag::dump(
                            DumpFlags::ERROR,
                            &format!(
                                "{SCRIPT_PSYS_CPP}({}) : *** ERROR: SceneScript_Psys: Failed to find [VisEffect] {}.",
                                0x4c,
                                String::from_utf8_lossy(&nickname)
                            ),
                        ),
                    }
                    self.live.insert(serial, Live { vis, fx: None });
                }
                PsysCommand::Start { serial } => {
                    let Some(live) = self.live.get_mut(&serial) else {
                        continue;
                    };
                    if let (Some(vis), Some(engine)) = (&live.vis, engine.as_deref_mut()) {
                        // `Particles.Create`: an effect already made is
                        // cleaned up first.
                        if let Some(fx) = live.fx.take() {
                            engine.destroy(fx);
                        }
                        live.fx = engine.create(vis.effect_crc);
                    }
                }
                PsysCommand::Tick { serial, xform, dt } => {
                    if let (Some(fx), Some(engine)) = (
                        self.live.get(&serial).and_then(|l| l.fx),
                        engine.as_deref_mut(),
                    ) {
                        engine.place(fx, 1, &xform);
                        engine.step(fx, dt);
                    }
                }
                PsysCommand::Sparam { serial, value } => {
                    if let (Some(fx), Some(engine)) = (
                        self.live.get(&serial).and_then(|l| l.fx),
                        engine.as_deref_mut(),
                    ) {
                        engine.set_outer_time(fx, value);
                    }
                }
                PsysCommand::Stop { serial } => {
                    if let Some(fx) = self.live.get_mut(&serial).and_then(|l| l.fx.take())
                        && let Some(engine) = engine.as_deref_mut()
                    {
                        engine.destroy(fx);
                    }
                }
                PsysCommand::Flame { serial, effect_id } => {
                    // `FindEffectArch(flame)`, then `Particles.Create` on
                    // its visual effect (which takes its reference).
                    let Some(arch) = db.find(effect_id) else {
                        diag::dump(
                            DumpFlags::ERROR,
                            &format!(
                                "{OBJECT_SHIP_CPP}({}) : *** ERROR: Cannot load engine flame effect ID={effect_id}, name=\n",
                                0x84
                            ),
                        );
                        continue;
                    };
                    let vis = arch
                        .vis_effect
                        .as_deref()
                        .and_then(|n| db.vis_effect(n))
                        .map(crate::effect_spawn::particle_vis);
                    let mut live = Live { vis, fx: None };
                    if let (Some(vis), Some(engine)) = (&live.vis, engine.as_deref_mut()) {
                        for report in engine.vis_add_ref(vis) {
                            diag::dump(DumpFlags::ERROR, &report);
                        }
                        live.fx = engine.create(vis.effect_crc);
                    }
                    self.live.insert(serial, live);
                }
                PsysCommand::FlameTick { serial, xform, dt } => {
                    if let (Some(fx), Some(engine)) = (
                        self.live.get(&serial).and_then(|l| l.fx),
                        engine.as_deref_mut(),
                    ) {
                        engine.place(fx, 0, &xform);
                        engine.step(fx, dt);
                    }
                }
                PsysCommand::Dispatch { serial, flags } => {
                    if let (Some(fx), Some(engine)) = (
                        self.live.get(&serial).and_then(|l| l.fx),
                        engine.as_deref_mut(),
                    ) {
                        engine.dispatch(fx, flags);
                    }
                }
                PsysCommand::Poll { serial, flags } => {
                    let (Some(fx), Some(engine)) = (
                        self.live.get(&serial).and_then(|l| l.fx),
                        engine.as_deref_mut(),
                    ) else {
                        continue;
                    };
                    if engine.finished(fx, flags)
                        && let Some(live) = self.live.remove(&serial)
                    {
                        engine.destroy(fx);
                        if let Some(vis) = &live.vis {
                            engine.vis_release(vis);
                        }
                    }
                }
                // The host's: turned into the flames' commands before the
                // queue reaches the client.
                PsysCommand::EngineStart
                | PsysCommand::EngineStop
                | PsysCommand::EngineSparam { .. } => {}
                PsysCommand::Release { serial } => {
                    let Some(live) = self.live.remove(&serial) else {
                        continue;
                    };
                    if let Some(engine) = engine.as_deref_mut() {
                        if let Some(fx) = live.fx {
                            engine.destroy(fx);
                        }
                        if let Some(vis) = &live.vis {
                            engine.vis_release(vis);
                        }
                    }
                }
            }
        }
    }
}

impl<B: neuron_client::render::ff::device::Backend + 'static> PsysEngine
    for neuron_client::engine::Engine<B>
{
    fn vis_add_ref(&mut self, vis: &ParticleVis) -> Vec<String> {
        neuron_client::engine::Engine::vis_add_ref(self, vis)
    }
    fn vis_release(&mut self, vis: &ParticleVis) {
        neuron_client::engine::Engine::vis_release(self, vis);
    }
    fn create(&mut self, effect_crc: u32) -> Option<usize> {
        self.create_effect_crc(effect_crc)
            .ok()
            .map(neuron_client::engine::EffectId::index)
    }
    fn place(&mut self, fx: usize, slot: u32, xform: &[f32; 12]) {
        self.set_effect_transform_slot(
            neuron_client::engine::EffectId::from_index(fx),
            slot,
            xform,
        );
    }
    fn step(&mut self, fx: usize, dt: f32) {
        self.tick_effect(neuron_client::engine::EffectId::from_index(fx), dt);
    }
    fn set_outer_time(&mut self, fx: usize, value: f32) {
        self.set_effect_outer_time(neuron_client::engine::EffectId::from_index(fx), value);
    }
    fn destroy(&mut self, fx: usize) {
        self.destroy_effect(neuron_client::engine::EffectId::from_index(fx));
    }
    fn dispatch(&mut self, fx: usize, flags: u32) {
        self.dispatch_effect(neuron_client::engine::EffectId::from_index(fx), flags);
    }
    fn finished(&mut self, fx: usize, flags: u32) -> bool {
        self.effect_finished(neuron_client::engine::EffectId::from_index(fx), flags)
    }
    fn set_draws(&mut self, effects: Vec<usize>) {
        self.set_room_effects(
            effects
                .into_iter()
                .map(neuron_client::engine::EffectId::from_index)
                .collect(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An engine that logs its calls; effects numbered from 0.
    #[derive(Default)]
    struct Log {
        calls: Vec<String>,
        next: usize,
    }

    impl PsysEngine for Log {
        fn vis_add_ref(&mut self, vis: &ParticleVis) -> Vec<String> {
            self.calls
                .push(format!("addref {}", String::from_utf8_lossy(&vis.nickname)));
            Vec::new()
        }
        fn vis_release(&mut self, vis: &ParticleVis) {
            self.calls.push(format!(
                "release {}",
                String::from_utf8_lossy(&vis.nickname)
            ));
        }
        fn create(&mut self, effect_crc: u32) -> Option<usize> {
            self.calls.push(format!("create {effect_crc:#x}"));
            self.next += 1;
            Some(self.next - 1)
        }
        fn place(&mut self, fx: usize, slot: u32, xform: &[f32; 12]) {
            self.calls.push(format!("place {fx} {slot} {}", xform[9]));
        }
        fn step(&mut self, fx: usize, dt: f32) {
            self.calls.push(format!("step {fx} {dt}"));
        }
        fn set_outer_time(&mut self, fx: usize, value: f32) {
            self.calls.push(format!("sparam {fx} {value}"));
        }
        fn destroy(&mut self, fx: usize) {
            self.calls.push(format!("destroy {fx}"));
        }
        fn dispatch(&mut self, fx: usize, flags: u32) {
            self.calls.push(format!("dispatch {fx} {flags}"));
        }
        fn finished(&mut self, fx: usize, flags: u32) -> bool {
            self.calls.push(format!("finished {fx} {flags}"));
            self.calls.iter().any(|c| c.starts_with("dispatch"))
        }
        fn set_draws(&mut self, effects: Vec<usize>) {
            self.calls.push(format!("draws {effects:?}"));
        }
    }

    /// An engine flame's life (`FObjectShipEngineFx`): its archetype's
    /// visual effect referenced and its effect made, placed through slot 0
    /// and stepped, its emitters stopped (`Slot13(1)`), then destroyed with
    /// its visual effect once `Slot11(4)` says it has finished; an unknown
    /// archetype makes nothing.
    #[test]
    fn an_engine_flame_starts_ticks_stops_and_ends() {
        let mut reader = neuron_core::ini::IniReader::new();
        assert!(reader.open_memory(
            b"[VisEffect]\nnickname = vfx_flame\nparticlefx = fx\\flame.ale\neffect_crc = 99\n\
              [Effect]\nnickname = eng_flame\neffect_type = EFT_ENGINE_FLAME\nvis_effect = vfx_flame\n"
        ));
        let mut db = EffectArchDb::default();
        db.read(
            &mut reader,
            &|_| false,
            &mut game_sim::data::string_cache::StringCache::new(),
        );
        let flame = neuron_core::id::create_id(b"eng_flame");
        let mut xform = [0.0; 12];
        xform[9] = 5.0;
        let mut engine = Log::default();
        let mut runner = ScriptPsysRunner::default();
        runner.apply(
            vec![
                PsysCommand::Flame {
                    serial: 1,
                    effect_id: flame,
                },
                PsysCommand::FlameTick {
                    serial: 1,
                    xform,
                    dt: 0.0,
                },
                PsysCommand::Poll {
                    serial: 1,
                    flags: 4,
                },
                PsysCommand::Dispatch {
                    serial: 1,
                    flags: 1,
                },
                PsysCommand::Poll {
                    serial: 1,
                    flags: 4,
                },
                PsysCommand::FlameTick {
                    serial: 1,
                    xform,
                    dt: 0.5,
                },
                PsysCommand::Flame {
                    serial: 2,
                    effect_id: 7,
                },
            ],
            &db,
            Some(&mut engine),
        );
        assert_eq!(
            engine.calls,
            [
                "addref vfx_flame",
                "create 0x63",
                "place 0 0 5",
                "step 0 0",
                "finished 0 4",
                "dispatch 0 1",
                "finished 0 4",
                "destroy 0",
                "release vfx_flame",
            ]
        );
        assert_eq!(runner.effects(), 0);
    }

    /// The effects the frame draws follow the serials' order, not their
    /// making's; a system without an effect and an unknown one are left out.
    #[test]
    fn the_draws_follow_the_rooms_order() {
        let mut engine = Log::default();
        let mut runner = ScriptPsysRunner::default();
        let bind = |serial| PsysCommand::Bind {
            serial,
            nickname: b"vfx_smoke".to_vec(),
        };
        runner.apply(
            vec![
                bind(1),
                bind(2),
                bind(3),
                PsysCommand::Start { serial: 1 },
                PsysCommand::Start { serial: 3 },
            ],
            &db(),
            Some(&mut engine),
        );
        assert_eq!(runner.draws(&[3, 2, 9, 1]), [1, 0]);
        assert!(runner.draws(&[]).is_empty());
    }

    fn db() -> EffectArchDb {
        let mut reader = neuron_core::ini::IniReader::new();
        assert!(reader.open_memory(
            b"[VisEffect]\nnickname = vfx_smoke\nparticlefx = fx\\smoke.ale\neffect_crc = 77\n"
        ));
        let mut db = EffectArchDb::default();
        db.read(
            &mut reader,
            &|_| false,
            &mut game_sim::data::string_cache::StringCache::new(),
        );
        db
    }

    /// A script particle system's life: bound, started, placed and stepped
    /// by its tick, given its sparam, stopped and released; a missing
    /// visual effect makes nothing.
    #[test]
    fn a_script_particle_system_runs_on_the_engine() {
        let mut runner = ScriptPsysRunner::default();
        let mut engine = Log::default();
        let mut xform = [0.0; 12];
        xform[9] = 2.5;
        runner.apply(
            vec![
                PsysCommand::Bind {
                    serial: 1,
                    nickname: b"VFX_Smoke".to_vec(),
                },
                PsysCommand::Bind {
                    serial: 2,
                    nickname: b"vfx_none".to_vec(),
                },
                PsysCommand::Start { serial: 1 },
                PsysCommand::Start { serial: 2 },
                PsysCommand::Tick {
                    serial: 1,
                    xform,
                    dt: 0.033,
                },
                PsysCommand::Tick {
                    serial: 2,
                    xform,
                    dt: 0.033,
                },
                PsysCommand::Sparam {
                    serial: 1,
                    value: 0.5,
                },
            ],
            &db(),
            Some(&mut engine),
        );
        assert_eq!(runner.effects(), 1);
        runner.apply(
            vec![
                PsysCommand::Stop { serial: 1 },
                PsysCommand::Release { serial: 1 },
                PsysCommand::Stop { serial: 2 },
                PsysCommand::Release { serial: 2 },
            ],
            &db(),
            Some(&mut engine),
        );
        assert_eq!(runner.effects(), 0);
        assert_eq!(
            engine.calls,
            [
                "addref vfx_smoke",
                "create 0x4d",
                "place 0 1 2.5",
                "step 0 0.033",
                "sparam 0 0.5",
                "destroy 0",
                "release vfx_smoke",
            ]
        );
    }
}
