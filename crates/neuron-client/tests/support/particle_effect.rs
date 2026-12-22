//! The lines of `CppSource/Oracle/oracle_particle_effect.cpp`: the space
//! particle effects (`render::effects::particle`) on the suite's particle
//! system, through a [`ParticleHost`] over it and the recording services of
//! the particle suites (`support::particles`).

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::render::effects::batch::EffectVertexBatch;
use neuron_client::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use neuron_client::render::effects::particle::{ParticleArch, ParticleEffect, start_particle};
use neuron_client::render::effects::set::{
    EFFECT_TYPE_BUCKETS, EffectCamera, EffectHost, EffectId, EffectSet, EffectTypeParams,
    SpaceEffect, WalkFrame,
};
use neuron_client::render::particles::{Effect, EffectError, NodeId, ParticleFx};
use neuron_core::fx_data::NodeClass;
use neuron_core::math::{Transform, Vector};

use super::input_lines;
use super::particles::{Log, POOLS, Textures, code, hex_float, load, xform};

/// No engine instance and no watched object.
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

/// The suite's particle system as the effects call it.
struct SuiteFx<'a> {
    fx: &'a mut ParticleFx,
    tex: &'a mut Textures,
    effects: &'a mut Vec<Option<(NodeId, Effect)>>,
    reports: &'a mut usize,
}

impl ParticleHost for SuiteFx<'_> {
    fn create(&mut self, vis: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        let parent = self.fx.create_node(NodeClass::Node);
        match self.fx.create_effect(parent, vis.effect_crc, self.tex) {
            Ok(effect) => {
                self.effects.push(Some((parent, effect)));
                Ok(FxHandle(self.effects.len() - 1))
            }
            Err(e) => {
                self.fx.release(parent, self.tex);
                Err(match e {
                    EffectError::UnknownEffect => FxCreateError::NotFound,
                    EffectError::UnknownNode(_) => FxCreateError::Failed,
                })
            }
        }
    }
    fn cleanup(&mut self, h: FxHandle) {
        if let Some((parent, mut effect)) = self.effects.get_mut(h.0).and_then(Option::take) {
            effect.dispatch(self.fx, 7, self.tex);
            effect.release(self.fx, self.tex);
            self.fx.detach(parent, self.tex);
            self.fx.release(parent, self.tex);
        }
    }
    fn release_vis(&mut self, _vis: &ParticleVis) {}
    fn dispatch(&mut self, h: FxHandle, flags: u32) {
        let (fx, tex) = (&mut *self.fx, &mut *self.tex);
        if let Some(Some((_, e))) = self.effects.get_mut(h.0) {
            e.dispatch(fx, flags, tex);
        }
    }
    fn finished(&mut self, h: FxHandle, flags: u32) -> bool {
        let fx = &*self.fx;
        self.effects
            .get(h.0)
            .and_then(Option::as_ref)
            .is_none_or(|(_, e)| e.finished(fx, flags))
    }
    fn set_intensity(&mut self, h: FxHandle, value: f32) {
        let fx = &mut *self.fx;
        if let Some(Some((_, e))) = self.effects.get(h.0) {
            e.set_outer_time(fx, value);
        }
    }
    fn set_lod(&mut self, h: FxHandle, value: f32) {
        let fx = &mut *self.fx;
        if let Some(Some((_, e))) = self.effects.get(h.0) {
            e.set_lod_input(fx, value);
        }
    }
    fn place(&mut self, h: FxHandle, x: &[f32; 12]) {
        let fx = &mut *self.fx;
        if let Some(Some((_, e))) = self.effects.get(h.0) {
            e.set_transform(fx, 0, x);
        }
    }
    fn compose(&mut self, h: FxHandle) {
        let (fx, tex) = (&mut *self.fx, &mut *self.tex);
        if let Some(Some((_, e))) = self.effects.get(h.0) {
            e.compose(fx, tex);
        }
    }
    fn update(&mut self, h: FxHandle, dt: f32) {
        let (fx, tex) = (&mut *self.fx, &mut *self.tex);
        if let Some(Some((_, e))) = self.effects.get(h.0) {
            e.update(fx, dt, tex);
        }
    }
    /// Not reached: the cases keep walked effects off screen.
    fn draw(&mut self, _h: FxHandle) {}
    fn report(&mut self, _text: String) {
        *self.reports += 1;
    }
}

const DEFAULT_TYPE: EffectTypeParams = EffectTypeParams {
    priority: 0.0,
    generic_priority: 0.0,
    radius: 0.0,
    visibility_offscreen: false,
    update_offscreen: false,
    run_time: 0.0,
    pbubble_near: 0.0,
    pbubble_far: 0.0,
};

fn floats<const N: usize>(text: &str) -> [f32; N] {
    let v: Vec<f32> = text.split(',').map(hex_float).collect();
    v.try_into()
        .unwrap_or_else(|v: Vec<f32>| panic!("{N} floats expected, {} read", v.len()))
}

fn f(v: f32) -> String {
    format!("{:08x}", v.to_bits())
}

/// The lines of `RunParticleEffectSuite`.
#[allow(clippy::too_many_lines)]
pub fn lines() -> Vec<String> {
    let mut out = Vec::new();
    for (case, line) in input_lines("particle_effect.list").iter().enumerate() {
        let head = format!("{{\"case\":\"{case}\",");
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let mut fx = ParticleFx::new();
        let mut tex = Textures::new(&head, &log);
        let mut effects: Vec<Option<(NodeId, Effect)>> = Vec::new();
        let mut set: EffectSet<ParticleEffect> = EffectSet::default();
        let mut slots: [Option<(EffectId, bool)>; 8] = [None; 8];
        let mut looks: [Option<ParticleVis>; 8] = Default::default();
        let mut types = [DEFAULT_TYPE; EFFECT_TYPE_BUCKETS];
        let mut cam = EffectCamera {
            view: Transform::IDENTITY,
            z_near: 0.0,
            plane_x: [0.0; 3],
            plane_y: [0.0; 3],
            position: neuron_core::math::Vector::ZERO,
            flight_view: true,
        };
        let mut batch = EffectVertexBatch::default();
        for op in line.split(" ; ") {
            let p: Vec<&str> = op.split(' ').collect();
            let i: usize = p.get(1).and_then(|w| w.parse().ok()).unwrap_or(0);
            let mut reports = 0;
            let mut r = "-".to_owned();
            {
                let mut host = SuiteFx {
                    fx: &mut fx,
                    tex: &mut tex,
                    effects: &mut effects,
                    reports: &mut reports,
                };
                let frame = WalkFrame {
                    host: &Free,
                    types: &types,
                    generic_effect_perf: 1.0,
                    particles: true,
                    first_person: false,
                    server_paused: false,
                    beam_texture: true,
                    particle_lod: false,
                };
                let id = || slots[i].map(|(id, _)| id).expect("a particle effect");
                match p[0] {
                    "ale" => {
                        let ale = load(p[1], p[2]);
                        host.fx.load(&ale);
                        r = format!("{},{}", code(&ale.nodes_result), code(&ale.effects_result));
                    }
                    "pool" => {
                        if let Some((_, kind)) = POOLS.iter().find(|(n, _)| *n == p[1]) {
                            host.fx.pools.reallocate(*kind, p[2].parse().unwrap_or(0));
                        }
                    }
                    "seed" => {
                        host.fx.rand.state = p[1].parse().unwrap_or(0);
                        host.fx.rand.counter = p[2].parse().unwrap_or(0);
                    }
                    "cam" => {
                        cam.view = Transform::from_words(floats(p[1]));
                        cam.z_near = hex_float(p[2]);
                        cam.plane_x = floats(p[3]);
                        cam.plane_y = floats(p[4]);
                    }
                    "look" => {
                        looks[i] = Some(ParticleVis {
                            nickname: super::unhex(p[2]),
                            effect_crc: u32::from_str_radix(p[3], 16).expect("a crc"),
                            particlefx: Vec::new(),
                            textures: Vec::new(),
                        });
                    }
                    "pe" => {
                        let mut effect = ParticleEffect::new(0);
                        effect.base.local = Transform::from_words(xform(p[2]));
                        let id = set.insert(effect);
                        for slot in slots.iter_mut() {
                            if slot.is_some_and(|(e, _)| e == id) {
                                *slot = None;
                            }
                        }
                        slots[i] = Some((id, true));
                    }
                    "start" => {
                        let look = |w: &str| {
                            (w != "-")
                                .then(|| looks[w.parse::<usize>().expect("a look")].clone())
                                .flatten()
                        };
                        let arch = ParticleArch {
                            effect_type: p[2].parse().expect("a type"),
                            vis_effect: look(p[3]),
                            vis_generic: look(p[4]),
                        };
                        let started =
                            start_particle(&mut set, id(), Some(&arch), &frame, &mut host, |e| e);
                        r = u8::from(started).to_string();
                    }
                    "visible" => {
                        let e = set.get_mut(id()).expect("a live effect");
                        r = u8::from(e.update_visibility(0.0, &cam, &frame)).to_string();
                    }
                    "tick" => {
                        let e = set.get_mut(id()).expect("a live effect");
                        let ticked = e.tick_draw(hex_float(p[2]), &cam, &frame, &mut host);
                        r = u8::from(ticked).to_string();
                    }
                    "walk" => set.walk(i, hex_float(p[2]), &cam, &frame, &mut batch, &mut host),
                    "kill" => set.kill(id(), &frame, &mut host),
                    "release" => {
                        r = set.release(id(), &mut host).to_string();
                        if let Some((_, held)) = slots[i].as_mut() {
                            *held = false;
                        }
                    }
                    "intensity" => {
                        let e = set.get_mut(id()).expect("a live effect");
                        e.set_intensity(hex_float(p[2]), &mut host);
                    }
                    "lod" => {
                        let e = set.get_mut(id()).expect("a live effect");
                        e.set_lod(hex_float(p[2]), &mut host);
                    }
                    "type" => {
                        types[i] = EffectTypeParams {
                            visibility_offscreen: p[2] != "0",
                            update_offscreen: p[3] != "0",
                            pbubble_near: hex_float(p[4]),
                            pbubble_far: hex_float(p[5]),
                            priority: hex_float(p[6]),
                            generic_priority: hex_float(p[7]),
                            radius: hex_float(p[8]),
                            run_time: hex_float(p[9]),
                        };
                    }
                    other => panic!("particle_effect.list: unknown operation {other}"),
                }
            }
            out.append(&mut log.borrow_mut());
            out.push(format!(
                "{head}\"op\":\"{}\",\"r\":\"{r}\",\"d\":\"{reports}\"}}",
                p[0]
            ));
            for (index, slot) in slots.iter_mut().enumerate() {
                let Some((id, _)) = *slot else { continue };
                let Some(e) = set.get(id) else {
                    // Deleted with its last reference.
                    *slot = None;
                    continue;
                };
                let counts =
                    e.fx.and_then(|h| effects.get(h.0).and_then(Option::as_ref))
                        .map_or_else(
                            || "-,-".to_owned(),
                            |(_, fxe)| format!("{},{}", fxe.records().len(), fxe.root_count()),
                        );
                out.push(format!(
                    "{head}\"pe\":\"{index}\",\"v\":\"{},{},{},{},{},{},{},{},{},{counts}\"}}",
                    e.base.flags,
                    e.flags,
                    f(e.run_time),
                    f(e.lod),
                    f(e.base.priority),
                    // The reference's constructor leaves the radius as the
                    // heap held it until Start sets it (+0x7c bit 4).
                    if e.flags & 0x10 != 0 {
                        f(e.radius)
                    } else {
                        "-".to_owned()
                    },
                    e.base.type_id,
                    e.base.ref_count,
                    u8::from(e.base.linked),
                ));
            }
        }
        // EffectTypeListKillAll, as the C++ case's end.
        let mut reports = 0;
        let mut host = SuiteFx {
            fx: &mut fx,
            tex: &mut tex,
            effects: &mut effects,
            reports: &mut reports,
        };
        let frame = WalkFrame {
            host: &Free,
            types: &types,
            generic_effect_perf: 1.0,
            particles: true,
            first_person: false,
            server_paused: false,
            beam_texture: true,
            particle_lod: false,
        };
        set.kill_all(&frame, &mut host);
        log.borrow_mut().clear();
    }
    out
}
