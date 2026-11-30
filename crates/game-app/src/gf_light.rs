//! The Gf light wrapper and its engine light (`gf_script.cpp`'s
//! `GfLightWrapperCreate`, `engine_light.cpp`'s `EngineLightCreate`; work
//! package P5.9, shared with the equipment and engine lights of P5.6).
//!
//! An [`EngineLight`] is the engine light's state as its creation leaves
//! it: the `D3DLIGHT8` the pipeline would get, the position and
//! orientation, the colour mirror, the kept type and the flags. A
//! [`GfLightWrapper`] holds one with its light group. Nothing here knows
//! where the light comes from (a room, a scene script, a ship's
//! equipment).
//!
//! The pipeline's part (`AddLight`, `UpdateLight`) belongs to the frame's
//! light pass; here the light is only marked registered and enabled, as
//! `EngineLightRegister` marks it.

use game_sim::ai::dock::look_matrix_yup;
use neuron_core::math::{Matrix, Vector, transform_matrix};

/// `0x40490fdb`, the `float` nearest pi.
const PI: f32 = std::f32::consts::PI;

/// The words of a `D3DLIGHT8` (0x1a dwords).
pub type D3dLight8 = [u32; 26];

/// Word indices of a `D3DLIGHT8`.
mod word {
    pub const TYPE: usize = 0;
    pub const DIFFUSE: usize = 1;
    pub const POSITION: usize = 13;
    pub const DIRECTION: usize = 16;
    pub const ATTENUATION1: usize = 22;
    pub const THETA: usize = 24;
    pub const PHI: usize = 25;
}

/// `FEngineLight`'s state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineLight {
    /// `+0x0c`: the `D3DLIGHT8`.
    pub d3d: D3dLight8,
    /// `+0x74`: the 3x3, row by row.
    pub orient: [f32; 9],
    /// `+0x98`.
    pub position: [f32; 3],
    /// `+0xa4`: the diffuse colour's mirror.
    pub color: [f32; 3],
    /// `+0xb0`: 1, 2 or 3 kept, -2 kept, anything else -1.
    pub kind: i32,
    /// `+0xb4`: bit 2 registered, bit 3 enabled, bit 5 a light was set.
    pub flags: u8,
}

fn float(words: &D3dLight8, i: usize) -> f32 {
    f32::from_bits(words[i])
}

fn set_float(words: &mut D3dLight8, i: usize, value: f32) {
    words[i] = value.to_bits();
}

impl EngineLight {
    /// `FEngineLight(-1)`: identity orientation at the origin, the light
    /// zeroed but its first attenuation 1, the colour 1, type -1.
    #[must_use]
    pub fn new() -> EngineLight {
        let mut d3d = [0; 26];
        set_float(&mut d3d, word::ATTENUATION1, 1.0);
        EngineLight {
            d3d,
            orient: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            position: [0.0; 3],
            color: [1.0; 3],
            kind: -1,
            flags: 0,
        }
    }

    /// `StoreType`: 1 to 3 kept (and written to the light's type when
    /// `d3d_too`), -2 kept, anything else -1.
    fn store_type(&mut self, kind: i32, d3d_too: bool) {
        self.kind = match kind {
            1..=3 => {
                if d3d_too {
                    self.d3d[word::TYPE] = kind.cast_unsigned();
                }
                kind
            }
            -2 => -2,
            _ => -1,
        };
    }

    /// `EngineLightSetLight`: the type (while not registered), the colours,
    /// range, falloff, attenuations and cone from `source`; the colour
    /// mirror; a non-directional light's phi capped at pi and an all-zero
    /// attenuation set to 0.1 (both reported).
    pub fn set_light(&mut self, source: &D3dLight8) {
        let was = self.flags;
        self.flags = was | 0x20;
        if was & 4 == 0 {
            self.flags = (was & 0xfe) | 0x20;
            self.store_type(source[word::TYPE].cast_signed(), true);
        }
        self.d3d[word::DIFFUSE..word::POSITION]
            .copy_from_slice(&source[word::DIFFUSE..word::POSITION]);
        self.d3d[19..26].copy_from_slice(&source[19..26]);
        self.color = [
            float(&self.d3d, word::DIFFUSE),
            float(&self.d3d, word::DIFFUSE + 1),
            float(&self.d3d, word::DIFFUSE + 2),
        ];
        if self.d3d[word::TYPE] != 3 {
            if float(&self.d3d, word::PHI) > PI {
                neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::WARNING,
                    "Client\\cmn\\EngineLight.cpp(571) : WARNING:General:invalid light detected: phi > pi",
                );
                set_float(&mut self.d3d, word::PHI, PI);
            }
            if (21..24).all(|i| float(&self.d3d, i) <= 0.0) {
                neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::WARNING,
                    "Client\\cmn\\EngineLight.cpp(577) : WARNING:General:invalid light detected: atten all zero",
                );
                set_float(&mut self.d3d, 21, 0.1);
            }
        }
    }

    /// `EngineLightSetPosition`: the position, and a non-directional
    /// light's `D3DLIGHT8` position with z negated.
    pub fn set_position(&mut self, position: [f32; 3]) {
        self.position = position;
        if self.kind != 3 {
            set_float(&mut self.d3d, word::POSITION, position[0]);
            set_float(&mut self.d3d, word::POSITION + 1, position[1]);
            set_float(&mut self.d3d, word::POSITION + 2, -position[2]);
        }
    }

    /// `EngineLightSetOrientation`: the orientation, and for anything but
    /// a point light the `D3DLIGHT8` direction (`EngineLightComputeDirection`
    /// without a point: the third column negated) with z negated.
    pub fn set_orientation(&mut self, orient: [f32; 9]) {
        self.orient = orient;
        if self.kind != 1 {
            let dir = [-orient[2], -orient[5], -orient[8]];
            set_float(&mut self.d3d, word::DIRECTION, dir[0]);
            set_float(&mut self.d3d, word::DIRECTION + 1, dir[1]);
            set_float(&mut self.d3d, word::DIRECTION + 2, -dir[2]);
        }
    }

    /// `EngineLightRegister` without the pipeline: registered and enabled.
    pub fn enable(&mut self) {
        self.flags |= 4;
        self.flags |= 8;
    }

    /// `EngineLightCreate(Frame12, Source, Direction3)`: a new light with
    /// `source` (a point light's cone forced to pi first), at the frame's
    /// position, looking along `direction` turned by the frame's
    /// orientation (`LookMatrixYup`), enabled.
    #[must_use]
    pub fn create(frame: &[f32; 12], source: &D3dLight8, direction: [f32; 3]) -> EngineLight {
        let mut light = EngineLight::new();
        let mut local = *source;
        if local[word::TYPE] == 1 {
            set_float(&mut local, word::THETA, PI);
            set_float(&mut local, word::PHI, PI);
        }
        light.set_light(&local);
        light.set_position([frame[0], frame[1], frame[2]]);
        let m = Matrix::from_rows([
            [frame[3], frame[4], frame[5]],
            [frame[6], frame[7], frame[8]],
            [frame[9], frame[10], frame[11]],
        ]);
        let rotated = transform_matrix(
            &m,
            Vector {
                x: direction[0],
                y: direction[1],
                z: direction[2],
            },
        );
        let look = look_matrix_yup(rotated);
        let mut orient = [0.0; 9];
        for (row, values) in look.m.iter().enumerate() {
            orient[row * 3..row * 3 + 3].copy_from_slice(values);
        }
        light.set_orientation(orient);
        light.enable();
        light
    }
}

impl Default for EngineLight {
    fn default() -> Self {
        EngineLight::new()
    }
}

/// `FGfLightWrapper`: an engine light and its group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GfLightWrapper {
    /// `+0x00`.
    pub light: EngineLight,
    /// `+0x04`.
    pub group: u8,
}

impl GfLightWrapper {
    /// `GfLightWrapperCreate(Frame12, Source, Direction3, Group)`.
    #[must_use]
    pub fn create(
        frame: &[f32; 12],
        source: &D3dLight8,
        direction: [f32; 3],
        group: u8,
    ) -> GfLightWrapper {
        GfLightWrapper {
            light: EngineLight::create(frame, source, direction),
            group,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(kind: u32) -> D3dLight8 {
        let mut d = [0; 26];
        d[word::TYPE] = kind;
        for i in 1..4 {
            set_float(&mut d, i, 0.5);
        }
        set_float(&mut d, 21, 1.0);
        set_float(&mut d, word::THETA, 0.3);
        set_float(&mut d, word::PHI, 0.6);
        d
    }

    const FRAME: [f32; 12] = [1.0, 2.0, 3.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

    #[test]
    fn a_point_light_gets_a_full_cone_and_a_mirrored_position() {
        let w = GfLightWrapper::create(&FRAME, &light(1), [0.0, 0.0, -1.0], 7);
        let l = w.light;
        assert_eq!(w.group, 7);
        assert_eq!((l.kind, l.flags), (1, 0x2c), "set, registered, enabled");
        assert_eq!(float(&l.d3d, word::THETA), PI);
        assert_eq!(float(&l.d3d, word::PHI), PI);
        assert_eq!(l.position, [1.0, 2.0, 3.0]);
        assert_eq!(
            [13, 14, 15].map(|i| float(&l.d3d, i)),
            [1.0, 2.0, -3.0],
            "the D3D position's z is negated"
        );
        assert_eq!(l.color, [0.5; 3]);
        // A point light keeps no direction.
        assert_eq!([16, 17, 18].map(|i| l.d3d[i]), [0; 3]);
    }

    #[test]
    fn a_directional_light_keeps_no_position_and_looks_along_the_direction() {
        let l = EngineLight::create(&FRAME, &light(3), [0.0, 0.0, -1.0]);
        assert_eq!(l.kind, 3);
        assert_eq!([13, 14, 15].map(|i| l.d3d[i]), [0; 3]);
        // Looking down -z: the direction's z, negated for D3D, is +1.
        assert_eq!(float(&l.d3d, 18), 1.0);
        assert_eq!(
            float(&l.d3d, word::THETA),
            0.3,
            "only a point light's cone is forced"
        );
    }
}
