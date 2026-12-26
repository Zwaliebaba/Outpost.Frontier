//! The space client's game lights (`engine_light.cpp`'s `FGameLight`,
//! `G_GameLightHead`) and their animations (`fx\lightanim.ini`,
//! `LightAnimationLoad`); work package P5.6, the effects' lights (D1406).
//!
//! A game light is an engine light the effects make: an effect
//! archetype's light (`lgt_radius`, `lgt_color`, `lgt_effect`) and the
//! launcher's muzzle light from the cockpit. Enabled, it joins the list
//! the frame's light grid files after the system's `[LightSource]` lights;
//! each frame it follows its engine instance (or drifts with its
//! free-motion velocity) and runs its animation, whose end disables it.
//! References are counted as the reference counts them: the creator's,
//! the list's while enabled, the animation's while bound, and each
//! companion's.

use std::collections::BTreeMap;

use neuron_client::engine::light::EngineLight;
use neuron_client::render::effects::set::EffectHost;
use neuron_core::ini::IniReader;
use neuron_core::math::{Transform, mul_transform};
use neuron_core::num::trunc_to_i32;

/// `fx\lightanim.ini`, read at each space entry.
pub const LIGHT_ANIM_PATH: &[u8] = b"fx\\lightanim.ini";

/// One `frame` of a `[LightAnim]` (`Light::AnimFrame`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightAnimFrame {
    /// Its time.
    pub time: f32,
    /// Its colour.
    pub rgb: [u8; 3],
    /// Its intensity, the share of the light's range (0.01 for one not
    /// above 0).
    pub intensity: f32,
    /// -1 on the section's last frame.
    pub end_marker: i32,
}

/// A `[LightAnim]` (`Light::AnimationArch`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightAnimArch {
    /// `name`, at most 31 bytes.
    pub name: Vec<u8>,
    /// The frames in file order.
    pub frames: Vec<LightAnimFrame>,
}

/// The light animations (`G_LightAnimations`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightAnimDb {
    /// The animations in file order.
    pub anims: Vec<LightAnimArch>,
}

/// `get_value_float(i)` through `(unsigned char)(int)`: truncated, the low
/// byte kept.
fn channel(value: f32) -> u8 {
    let [low, ..] = trunc_to_i32(f64::from(value)).to_le_bytes();
    low
}

impl LightAnimDb {
    /// `LightAnimationLoad`: every `[LightAnim]` section (the others
    /// skipped), each `frame = time, r, g, b, intensity`, the last frame
    /// of a section marked as the end.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn load(path: &[u8], contents: Vec<u8>) -> Self {
        let mut db = Self::default();
        let mut reader = IniReader::new();
        if !reader.open(path, contents) || !reader.read_header() {
            return db;
        }
        loop {
            if reader.is_header(b"LightAnim") {
                let mut anim = LightAnimArch::default();
                while reader.read_value() {
                    if reader.is_value(b"name") {
                        let mut name = reader.value_string();
                        name.truncate(0x1f);
                        anim.name = name;
                    } else if reader.is_value(b"frame") {
                        // `get_value_float`'s `float` results.
                        let mut num = |i| reader.value_float(i) as f32;
                        let time = num(0);
                        let rgb = [channel(num(1)), channel(num(2)), channel(num(3))];
                        let mut intensity = num(4);
                        if intensity <= 0.0 {
                            intensity = 0.01;
                        }
                        anim.frames.push(LightAnimFrame {
                            time,
                            rgb,
                            intensity,
                            end_marker: 0,
                        });
                    }
                }
                if let Some(last) = anim.frames.last_mut() {
                    last.end_marker = -1;
                }
                db.anims.push(anim);
            }
            if !reader.read_header() {
                break;
            }
        }
        db
    }

    /// `GameLightFindAnimByName`: the first animation of that name, any
    /// case.
    #[must_use]
    pub fn find(&self, name: &[u8]) -> Option<usize> {
        self.anims
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(name))
    }
}

/// A game light's bound animation (`FGameLightAnimSlot`): its own copy of
/// the frames, scaled.
#[derive(Clone, Debug, PartialEq)]
struct AnimSlot {
    keys: Vec<LightAnimFrame>,
    current: i32,
    elapsed: f32,
    range_scale: f32,
}

/// A game light (`FGameLight`).
#[derive(Clone, Debug, PartialEq)]
pub struct GameLight {
    /// Its engine light.
    pub light: EngineLight,
    /// +0xd0 its references.
    pub refs: i32,
    anim: Option<AnimSlot>,
    /// +0xec the engine instance it follows, -1 for none.
    pub engine_index: i32,
    /// +0xf0 its frame relative to that instance.
    pub local: Transform,
    /// +0x120 its free-motion velocity (without an instance).
    pub velocity: [f32; 3],
}

impl GameLight {
    /// `FGameLight::FGameLight`: an engine light of no type, one
    /// reference, no animation, no instance, an identity frame.
    fn new() -> Self {
        Self {
            light: EngineLight::new(-1),
            refs: 1,
            anim: None,
            engine_index: -1,
            local: Transform::IDENTITY,
            velocity: [0.0; 3],
        }
    }

    /// Whether an animation is bound (`Anim.Keys` not null).
    #[must_use]
    pub fn animating(&self) -> bool {
        self.anim.is_some()
    }

    /// `EngineLightSetTransform` with a world frame.
    fn set_world(&mut self, world: &Transform) {
        let words = world.to_words();
        let mut orient = [0.0; 9];
        orient.copy_from_slice(&words[..9]);
        self.light
            .set_transform(orient, [words[9], words[10], words[11]]);
    }
}

/// A game light's handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GameLightId(u32);

/// The game lights and their enabled list (`G_GameLightHead`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameLights {
    lights: BTreeMap<u32, GameLight>,
    next: u32,
    /// The enabled lights in enable order.
    list: Vec<GameLightId>,
}

impl GameLights {
    /// `CreateEffectGameLight` (the factories' slot 2): a new light with
    /// its creator's reference.
    pub fn create(&mut self) -> GameLightId {
        let id = self.next;
        self.next += 1;
        self.lights.insert(id, GameLight::new());
        GameLightId(id)
    }

    /// The light, while it lives.
    #[must_use]
    pub fn get(&self, id: GameLightId) -> Option<&GameLight> {
        self.lights.get(&id.0)
    }

    /// The light, while it lives.
    pub fn get_mut(&mut self, id: GameLightId) -> Option<&mut GameLight> {
        self.lights.get_mut(&id.0)
    }

    /// How many lights live.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lights.len()
    }

    /// Whether no light lives.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lights.is_empty()
    }

    /// `GameLightAddRef`.
    pub fn add_ref(&mut self, id: GameLightId) {
        if let Some(l) = self.lights.get_mut(&id.0) {
            l.refs += 1;
        }
    }

    /// `GameLightRelease`: one reference fewer, the light deleted at none;
    /// the count left.
    pub fn release(&mut self, id: GameLightId) -> i32 {
        let Some(l) = self.lights.get_mut(&id.0) else {
            return 0;
        };
        l.refs -= 1;
        let left = l.refs;
        if left <= 0 {
            self.lights.remove(&id.0);
            self.list.retain(|&x| x != id);
        }
        left
    }

    /// `GameLightEnable`: registered and appended to the list with its
    /// reference (once).
    pub fn enable(&mut self, id: GameLightId) -> bool {
        let Some(l) = self.lights.get_mut(&id.0) else {
            return false;
        };
        if l.light.enabled() {
            return true;
        }
        l.light.enable();
        l.refs += 1;
        self.list.push(id);
        true
    }

    /// `GameLightDisable`: unregistered, out of the list, the list's
    /// reference dropped.
    pub fn disable(&mut self, id: GameLightId) {
        let Some(l) = self.lights.get_mut(&id.0) else {
            return;
        };
        if !l.light.enabled() {
            return;
        }
        l.light.disable();
        self.list.retain(|&x| x != id);
        self.release(id);
    }

    /// `GameLightCreatePoint(pos, rgb, range)`: a point light (type 1 with
    /// bit 0) at `pos`, enabled, with its creator's reference.
    pub fn create_point(&mut self, pos: [f32; 3], rgb: [u8; 3], range: f32) -> GameLightId {
        let id = self.create();
        if let Some(l) = self.get_mut(id) {
            l.light.set_type(1, true);
            l.light.set_position(pos);
            l.light.set_color_bytes(rgb);
            l.light.set_radius(range);
        }
        self.enable(id);
        id
    }

    /// `GameLightAttachAnim(anim, intensity scale, time scale, start)`
    /// (`GameLightBindAnimKeys` with the light's range): the frames
    /// copied, their times and intensities scaled, the frame before the
    /// start current (none when the last frame is at or before it); the
    /// binding's reference. False for an animation without frames.
    pub fn attach_anim(
        &mut self,
        id: GameLightId,
        anim: &LightAnimArch,
        intensity_scale: f32,
        time_scale: f32,
        start: f32,
    ) -> bool {
        let Some(l) = self.lights.get_mut(&id.0) else {
            return false;
        };
        if anim.frames.is_empty() {
            return false;
        }
        let keys: Vec<LightAnimFrame> = anim
            .frames
            .iter()
            .map(|f| LightAnimFrame {
                time: narrow(f64::from(f.time) * f64::from(time_scale)),
                intensity: narrow(f64::from(f.intensity) * f64::from(intensity_scale)),
                ..*f
            })
            .collect();
        let mut current = 0;
        let end = keys.last().map_or(0.0, |k| k.time);
        if end <= start {
            current = -1;
        } else {
            for (i, k) in keys.iter().enumerate() {
                if k.time < start {
                    current = i32::try_from(i).unwrap_or(i32::MAX);
                }
            }
        }
        l.anim = Some(AnimSlot {
            keys,
            current,
            elapsed: start,
            range_scale: l.light.d3d.range,
        });
        l.refs += 1;
        true
    }

    /// `GameLightAnimDetach`: the animation unbound, the light disabled
    /// and the binding's reference dropped.
    pub fn anim_detach(&mut self, id: GameLightId) {
        let Some(l) = self.lights.get_mut(&id.0) else {
            return;
        };
        if l.anim.take().is_none() {
            return;
        }
        self.disable(id);
        self.release(id);
    }

    /// `CliExplosionAttachLocalXform(engine index, local)`: the instance
    /// and frame kept, the light placed at the instance's transform times
    /// the frame, its free-motion velocity cleared.
    pub fn attach_local(
        &mut self,
        id: GameLightId,
        engine_index: i32,
        local: Transform,
        host: &dyn EffectHost,
    ) {
        let Some(l) = self.lights.get_mut(&id.0) else {
            return;
        };
        l.engine_index = engine_index;
        l.local = local;
        let world = mul_transform(&host.instance_transform(engine_index), &local);
        l.set_world(&world);
        l.velocity = [0.0; 3];
    }

    /// `CliCreateEffectWorldOneShotOn`'s light: without an instance placed
    /// at `local` (else the frame kept), then given the free-motion
    /// velocity (`GameLightSetFreeMotionOffset`).
    pub fn place_world(&mut self, id: GameLightId, local: Transform, velocity: [f32; 3]) {
        let Some(l) = self.lights.get_mut(&id.0) else {
            return;
        };
        if l.engine_index == -1 {
            l.set_world(&local);
        } else {
            l.local = local;
        }
        l.velocity = velocity;
    }

    /// `EngineLightSetTransform` with a world frame (an equipment light's
    /// tick, `FCliEquipGameLight::Tick`).
    pub fn set_world(&mut self, id: GameLightId, world: &Transform) {
        if let Some(l) = self.lights.get_mut(&id.0) {
            l.set_world(world);
        }
    }

    /// `GameLightSetFreeMotionOffset`.
    pub fn set_velocity(&mut self, id: GameLightId, velocity: [f32; 3]) {
        if let Some(l) = self.lights.get_mut(&id.0) {
            l.velocity = velocity;
        }
    }

    /// `GameLightTickAll(dt)`: each enabled light in list order
    /// (`GameLightTick`): moved by its velocity, or to its instance's
    /// transform times its frame; then its animation run.
    pub fn tick_all(&mut self, dt: f32, host: &dyn EffectHost) {
        for id in self.list.clone() {
            self.tick(id, dt, host);
        }
    }

    fn tick(&mut self, id: GameLightId, dt: f32, host: &dyn EffectHost) {
        let Some(l) = self.lights.get_mut(&id.0) else {
            return;
        };
        if !l.light.enabled() {
            return;
        }
        if l.engine_index == -1 {
            let d = f64::from(dt);
            let v = l.velocity;
            let p = l.light.position;
            let z = narrow(d * f64::from(v[2]));
            let pos = [
                narrow(d * f64::from(v[0]) + f64::from(p[0])),
                narrow(d * f64::from(v[1]) + f64::from(p[1])),
                narrow(f64::from(z) + f64::from(p[2])),
            ];
            l.light.set_position(pos);
        } else {
            let world = mul_transform(&host.instance_transform(l.engine_index), &l.local);
            l.set_world(&world);
        }
        if l.anim.is_some() && tick_anim(l, dt) {
            self.anim_detach(id);
        }
    }

    /// The enabled lights' engine lights in list order, for the frame's
    /// light grid.
    #[must_use]
    pub fn enabled_lights(&self) -> Vec<EngineLight> {
        self.list
            .iter()
            .filter_map(|id| self.lights.get(&id.0))
            .map(|l| l.light.clone())
            .collect()
    }

    /// `GameLightLeaveSystem` for the effects' lights, each held by a
    /// reference of the walk's own: an animating light loses its animation
    /// (unbound, disabled, the binding's reference dropped), every light is
    /// disabled, and the ones something still holds are enabled again in
    /// their order. So a light the list or its animation alone kept is gone,
    /// and one whose effect lives stays lit as its animation left it.
    pub fn leave_system(&mut self) {
        let mut kept = Vec::new();
        for id in self.list.clone() {
            self.add_ref(id);
            self.anim_detach(id);
            self.disable(id);
            if self.release(id) > 0 {
                kept.push(id);
            }
        }
        for id in kept {
            self.enable(id);
        }
    }
}

/// `GameLightTickAnim(dt)`: the elapsed time advanced, the frame before it
/// found, the colour and the range (the intensity times the range scale)
/// blended toward the next frame; past the last frame its values held, or
/// for a last frame marked as the end, true (the caller detaches).
fn tick_anim(l: &mut GameLight, dt: f32) -> bool {
    let Some(slot) = l.anim.as_mut() else {
        return false;
    };
    if slot.current < 0 {
        return false;
    }
    let count = slot.keys.len();
    let last = slot.keys[count - 1];
    let elapsed = f64::from(dt) + f64::from(slot.elapsed);
    slot.elapsed = narrow(elapsed);
    if elapsed >= f64::from(last.time) {
        slot.current = -1;
    } else {
        let start = usize::try_from(slot.current).unwrap_or(0);
        for (i, k) in slot.keys.iter().enumerate().skip(start) {
            if elapsed > f64::from(k.time) {
                slot.current = i32::try_from(i).unwrap_or(i32::MAX);
            }
        }
    }
    let range_scale = f64::from(slot.range_scale);
    if let Ok(current) = usize::try_from(slot.current) {
        let from = slot.keys[current];
        let to = slot.keys[current + 1];
        let blend =
            narrow((elapsed - f64::from(from.time)) / (f64::from(to.time) - f64::from(from.time)));
        let mut rgb = [0u8; 3];
        for (c, out) in rgb.iter_mut().enumerate() {
            let delta = i32::from(to.rgb[c]) - i32::from(from.rgb[c]);
            *out = channel_f64(f64::from(delta) * f64::from(blend) + f64::from(from.rgb[c]));
        }
        l.light.set_color_bytes(rgb);
        let intensity = (f64::from(to.intensity) - f64::from(from.intensity)) * f64::from(blend)
            + f64::from(from.intensity);
        l.light.set_radius(narrow(intensity * range_scale));
        return false;
    }
    if last.end_marker == -1 {
        return true;
    }
    l.light.set_color_bytes(last.rgb);
    l.light
        .set_radius(narrow(f64::from(last.intensity) * range_scale));
    false
}

/// `_ftol` of a blended channel, the low byte kept.
fn channel_f64(value: f64) -> u8 {
    let [low, ..] = trunc_to_i32(value).to_le_bytes();
    low
}

/// A store to a `float`.
#[allow(clippy::cast_possible_truncation)]
fn narrow(value: f64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_core::math::Vector;

    const ANIMS: &[u8] = b"[LightAnim]\nname = gun_flash\n\
frame = 0, 255, 255, 255, 0.800000012\nframe = 0.300000012, 255, 200, 128, 0\n\
[Other]\nname = x\n\
[LightAnim]\nname = steady\nframe = 0, 10, 20, 30, 1\n";

    struct Host;
    impl EffectHost for Host {
        fn instance_transform(&self, instance: i32) -> Transform {
            let mut t = Transform::IDENTITY;
            if instance == 7 {
                t.translation = Vector::new(100.0, 0.0, 0.0);
            }
            t
        }
        fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
            None
        }
        fn watched(&self, _watch: u32) -> bool {
            true
        }
    }

    #[test]
    fn the_animations_load_with_their_end_marked() {
        let db = LightAnimDb::load(b"lightanim.ini", ANIMS.to_vec());
        assert_eq!(db.anims.len(), 2);
        let flash = &db.anims[db.find(b"GUN_FLASH").expect("gun_flash")];
        assert_eq!(flash.frames.len(), 2);
        assert_eq!(flash.frames[0].rgb, [255, 255, 255]);
        assert_eq!(flash.frames[0].end_marker, 0);
        // An intensity not above 0 reads as 0.01.
        assert_eq!(flash.frames[1].intensity, 0.01);
        assert_eq!(flash.frames[1].end_marker, -1);
        assert!(db.find(b"x").is_none());
    }

    #[test]
    fn an_animated_light_blends_then_ends_and_goes() {
        let db = LightAnimDb::load(b"lightanim.ini", ANIMS.to_vec());
        let mut lights = GameLights::default();
        let id = lights.create();
        {
            let l = lights.get_mut(id).expect("light");
            l.light.set_type(1, true);
            l.light.set_color_bytes([255, 0, 0]);
            l.light.set_radius(50.0);
        }
        assert!(lights.enable(id));
        let anim = &db.anims[db.find(b"gun_flash").expect("anim")];
        assert!(lights.attach_anim(id, anim, 1.0, 1.0, 0.0));
        // The creator's, the list's and the animation's references.
        assert_eq!(lights.get(id).expect("light").refs, 3);
        assert_eq!(lights.release(id), 2);
        lights.tick_all(0.15, &Host);
        let l = lights.get(id).expect("light");
        // Halfway: (255, 227, 191), the range 50 * (0.8 + (0.01 - 0.8) / 2).
        let rgb = l.light.color.map(|c| (c * 255.0).round() as u8);
        assert_eq!(rgb, [255, 227, 191]);
        assert!(
            (l.light.d3d.range - 20.25).abs() < 1e-3,
            "{}",
            l.light.d3d.range
        );
        assert_eq!(lights.enabled_lights().len(), 1);
        lights.tick_all(0.2, &Host);
        assert!(
            lights.get(id).is_none(),
            "the ended animation releases the light"
        );
        assert!(lights.enabled_lights().is_empty());
    }

    #[test]
    fn a_light_follows_its_instance_or_drifts() {
        let mut lights = GameLights::default();
        let attached = lights.create();
        lights.enable(attached);
        let mut local = Transform::IDENTITY;
        local.translation = Vector::new(0.0, 5.0, 0.0);
        lights.attach_local(attached, 7, local, &Host);
        assert_eq!(
            lights.get(attached).expect("light").light.position,
            [100.0, 5.0, 0.0]
        );
        let free = lights.create_point([1.0, 2.0, 3.0], [255; 3], 10.0);
        lights.set_velocity(free, [10.0, 0.0, -10.0]);
        lights.tick_all(0.5, &Host);
        assert_eq!(
            lights.get(free).expect("light").light.position,
            [6.0, 2.0, -2.0]
        );
        // A point light's pipeline position has Z negated.
        assert_eq!(
            lights.get(free).expect("light").light.d3d.position,
            [6.0, 2.0, 2.0]
        );
        assert_eq!(lights.enabled_lights().len(), 2);
    }

    /// `GameLightLeaveSystem`: a light its effect still holds stays on the
    /// list at its place, without its animation; one that only the list and
    /// its animation held goes.
    #[test]
    fn leaving_a_system_ends_the_animations_and_keeps_the_held_lights() {
        let db = LightAnimDb::load(b"lightanim.ini", ANIMS.to_vec());
        let anim = &db.anims[db.find(b"gun_flash").expect("anim")];
        let mut lights = GameLights::default();
        let held = lights.create();
        lights.enable(held);
        assert!(lights.attach_anim(held, anim, 1.0, 1.0, 0.0));
        let plain = lights.create_point([1.0, 2.0, 3.0], [255; 3], 10.0);
        let dropped = lights.create();
        lights.enable(dropped);
        assert!(lights.attach_anim(dropped, anim, 1.0, 1.0, 0.0));
        // Its creator lets go: the list's and the animation's are left.
        assert_eq!(lights.release(dropped), 2);
        let listed_only = lights.create();
        lights.enable(listed_only);
        assert_eq!(lights.release(listed_only), 1);

        lights.leave_system();

        assert_eq!(lights.list, vec![held, plain]);
        let l = lights.get(held).expect("held");
        assert!(!l.animating());
        assert!(l.light.enabled());
        // The creator's and the list's.
        assert_eq!(l.refs, 2);
        assert_eq!(lights.get(plain).expect("plain").refs, 2);
        assert!(lights.get(dropped).is_none());
        assert!(lights.get(listed_only).is_none());
        // Nothing ticks the held light's animation any more.
        let before = lights.get(held).expect("held").light.color;
        lights.tick_all(0.15, &Host);
        assert_eq!(lights.get(held).expect("held").light.color, before);
    }
}
