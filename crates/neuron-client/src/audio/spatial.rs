//! What the device hands X3DAudio for a voice of a 3D archetype (owner
//! decision O26, divergence D220): the listener's frame, the emitter, the
//! distance curve and the Doppler inputs, derived from the mixer's
//! [`Listener`] and [`Emitter`] without platform code.
//!
//! The reference set these on DirectSound 3D buffers, whose model the port
//! keeps where X3DAudio has a counterpart (divergence D275):
//!
//! - Vectors are the stored ones, already in the left-handed frame both
//!   DirectSound 3D and X3DAudio use (the listener's Z scale did that). The
//!   stored front and up go in as the listener's front and top, made
//!   orthonormal as X3DAudio requires.
//! - Minimum and maximum distance are clamped to `1..=1e9` as
//!   `ClampDsDistance` clamps them. The volume curve is DirectSound 3D's
//!   rolloff law, `min / (min + rolloff * (d - min))` beyond the minimum
//!   distance, full volume inside it and no further attenuation beyond the
//!   maximum, sampled as a piecewise-linear X3DAudio curve over
//!   `0..=max`.
//! - Velocities are in units per second; the distance factor (metres per
//!   unit) turns them into metres per second for X3DAudio's speed of sound,
//!   and the Doppler factor scales the shift.

use super::listener::Listener;
use super::mixer::{Emitter, EmitterCone};

/// X3DAudio's speed of sound in metres per second
/// (`X3DAUDIO_SPEED_OF_SOUND`).
pub const SPEED_OF_SOUND: f32 = 343.5;

/// `ClampDsDistance`'s limits.
pub const DISTANCE_RANGE: (f32, f32) = (1.0, 1.0e9);

/// The points of the volume curve between the minimum and the maximum
/// distance (both included).
pub const CURVE_SEGMENTS: usize = 16;

/// An orthonormal listener frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// `OrientFront`.
    pub front: [f32; 3],
    /// `OrientTop`.
    pub top: [f32; 3],
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalised(v: [f64; 3]) -> Option<[f64; 3]> {
    let len = dot(v, v).sqrt();
    (len.is_finite() && len > 1.0e-12).then(|| v.map(|c| c / len))
}

/// The listener's front and top for X3DAudio, by [`orthonormal`].
#[must_use]
pub fn listener_frame(listener: &Listener) -> Frame {
    orthonormal(listener.front, listener.up)
}

/// `front` normalised, `up` with its component along the front removed
/// and normalised. A front or up of no length, or an up along the front,
/// gives the default frame (front +Z, top +Y).
fn orthonormal(front: [f32; 3], up: [f32; 3]) -> Frame {
    let default = Frame {
        front: [0.0, 0.0, 1.0],
        top: [0.0, 1.0, 0.0],
    };
    let Some(front) = normalised(front.map(f64::from)) else {
        return default;
    };
    let up = up.map(f64::from);
    let along = dot(up, front);
    let Some(top) = normalised([
        up[0] - front[0] * along,
        up[1] - front[1] * along,
        up[2] - front[2] * along,
    ]) else {
        return default;
    };
    Frame {
        front: front.map(|c| c as f32),
        top: top.map(|c| c as f32),
    }
}

/// `ClampDsDistance`; NaN takes the minimum.
#[must_use]
pub fn clamp_distance(value: f32) -> f32 {
    if value.is_nan() {
        return DISTANCE_RANGE.0;
    }
    value.clamp(DISTANCE_RANGE.0, DISTANCE_RANGE.1)
}

/// DirectSound 3D's rolloff law: the amplitude at `distance` for a source
/// of `min` and `max` distance and the listener's `rolloff` factor.
#[must_use]
pub fn rolloff_gain(distance: f32, min: f32, max: f32, rolloff: f32) -> f32 {
    let d = f64::from(distance.min(max));
    let min = f64::from(min);
    if d <= min {
        return 1.0;
    }
    let rolloff = f64::from(rolloff.max(0.0));
    (min / (min + rolloff * (d - min))) as f32
}

/// One point of an X3DAudio distance curve
/// (`X3DAUDIO_DISTANCE_CURVE_POINT`): a distance normalised to the curve's
/// scaler and the gain there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePoint {
    /// Normalised distance, `0..=1`.
    pub distance: f32,
    /// The gain.
    pub gain: f32,
}

/// The volume curve and its distance scaler (`CurveDistanceScaler`) for
/// an emitter: full volume to the minimum distance, then the rolloff law
/// at [`CURVE_SEGMENTS`] distances spaced evenly in their logarithm up to
/// the maximum; beyond the scaler X3DAudio keeps the last gain.
#[must_use]
pub fn volume_curve(min: f32, max: f32, rolloff: f32) -> (f32, Vec<CurvePoint>) {
    let min = clamp_distance(min);
    let max = clamp_distance(max);
    if max <= min {
        let flat = vec![
            CurvePoint {
                distance: 0.0,
                gain: 1.0,
            },
            CurvePoint {
                distance: 1.0,
                gain: 1.0,
            },
        ];
        return (max, flat);
    }
    let mut points = Vec::with_capacity(CURVE_SEGMENTS + 2);
    points.push(CurvePoint {
        distance: 0.0,
        gain: 1.0,
    });
    let ratio = f64::from(max) / f64::from(min);
    for i in 0..=CURVE_SEGMENTS {
        let d = if i == CURVE_SEGMENTS {
            f64::from(max)
        } else {
            f64::from(min) * ratio.powf(i as f64 / CURVE_SEGMENTS as f64)
        };
        let distance = if i == CURVE_SEGMENTS {
            1.0
        } else {
            (d / f64::from(max)) as f32
        };
        points.push(CurvePoint {
            distance,
            gain: rolloff_gain(d as f32, min, max, rolloff),
        });
    }
    (max, points)
}

/// The emitter X3DAudio receives, apart from the curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmitterInputs {
    /// `Position`.
    pub position: [f32; 3],
    /// `Velocity`, metres per second.
    pub velocity: [f32; 3],
    /// `DopplerScaler`.
    pub doppler_scaler: f32,
    /// `OrientFront` and `OrientTop`: the cone's direction and any top.
    pub frame: Frame,
    /// `pCone`; None for a source that sounds alike in every direction.
    pub cone: Option<ConeInputs>,
}

/// The cone X3DAudio receives (`X3DAUDIO_CONE`): the gain is 1 inside the
/// inner angle and `outer_volume` outside the outer one, linear in the
/// angle between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConeInputs {
    /// `InnerAngle` and `OuterAngle`, whole angles in radians.
    pub inner_angle: f32,
    pub outer_angle: f32,
    /// `OuterVolume`.
    pub outer_volume: f32,
}

/// The cone of an emitter. DirectSound refuses an inner angle above the
/// outer (`DSERR_INVALIDPARAM`) and keeps its default of 360 degrees, which
/// is no cone.
fn cone_inputs(cone: &EmitterCone) -> Option<ConeInputs> {
    if cone.inside > cone.outside || cone.outside > 360 || cone.inside == 360 {
        return None;
    }
    let radians = |degrees: u32| (f64::from(degrees).to_radians()) as f32;
    Some(ConeInputs {
        inner_angle: radians(cone.inside),
        outer_angle: radians(cone.outside),
        outer_volume: 10.0_f64.powf(f64::from(cone.outside_volume) / 2000.0) as f32,
    })
}

/// The frame of a cone's direction: the top is the axis furthest from it.
fn cone_frame(cone: &EmitterCone) -> Frame {
    let [x, y, _] = cone.direction;
    let up = if y.abs() > x.abs() {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    orthonormal(cone.direction, up)
}

/// The listener X3DAudio receives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListenerInputs {
    /// `OrientFront` and `OrientTop`.
    pub frame: Frame,
    /// `Position`.
    pub position: [f32; 3],
    /// `Velocity`, metres per second.
    pub velocity: [f32; 3],
}

/// A velocity in units per second as metres per second.
fn metres_per_second(velocity: [f32; 3], distance_factor: f32) -> [f32; 3] {
    let factor = if distance_factor.is_finite() {
        f64::from(distance_factor)
    } else {
        1.0
    };
    velocity.map(|v| (f64::from(v) * factor) as f32)
}

/// The listener inputs.
#[must_use]
pub fn listener_inputs(listener: &Listener) -> ListenerInputs {
    ListenerInputs {
        frame: listener_frame(listener),
        position: listener.position,
        velocity: metres_per_second(listener.velocity, listener.distance_factor),
    }
}

/// The emitter inputs.
#[must_use]
pub fn emitter_inputs(listener: &Listener, emitter: &Emitter) -> EmitterInputs {
    let doppler = listener.doppler_factor;
    EmitterInputs {
        position: emitter.position,
        velocity: metres_per_second(emitter.velocity, listener.distance_factor),
        doppler_scaler: if doppler.is_finite() {
            doppler.max(0.0)
        } else {
            0.0
        },
        frame: emitter.cone.as_ref().map_or(
            Frame {
                front: [0.0, 0.0, 1.0],
                top: [0.0, 1.0, 0.0],
            },
            cone_frame,
        ),
        cone: emitter.cone.as_ref().and_then(cone_inputs),
    }
}

/// A voice's frequency ratio: its pitch ratio times the Doppler factor,
/// within what the voice was created for. A non-finite product plays at
/// the pitch ratio.
#[must_use]
pub fn voice_ratio(pitch_ratio: f32, doppler: f32, max_ratio: f32) -> f32 {
    let r = f64::from(pitch_ratio) * f64::from(doppler);
    let r = if r.is_finite() && r > 0.0 {
        r
    } else {
        f64::from(pitch_ratio)
    };
    (r as f32).clamp(1.0 / 1024.0, max_ratio)
}

/// The `SPEAKER_FRONT_LEFT` bit of a channel mask.
pub const SPEAKER_FRONT_LEFT: u32 = 0x1;
/// The `SPEAKER_FRONT_RIGHT` bit of a channel mask.
pub const SPEAKER_FRONT_RIGHT: u32 = 0x2;

/// The output channels of the front left and right speakers of a
/// mastering voice with `mask` and `channels` channels (channels follow
/// the mask's bits in order, so these are the first two); for an unknown
/// layout (mask 0), the first two channels when there are two.
#[must_use]
pub fn front_pair(mask: u32, channels: u32) -> Option<(usize, usize)> {
    let both = SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT;
    (mask & both == both || (mask == 0 && channels >= 2)).then_some((0, 1))
}

/// `SPEAKER_FRONT_CENTER`, the mono layout's only speaker.
pub const SPEAKER_MONO: u32 = 0x4;

/// The output matrix (`destination * sources + source`, as
/// `SetOutputMatrix` takes it) of a 2D voice of `sources` channels at
/// `pan` hundredths of a decibel (divergence D229's pan law): the first
/// source channel to the front left speaker, the second (or the only one)
/// to the front right, further channels to the output of the same number.
/// Without a front pair every source goes to every output at the mean of
/// the two gains, shared among the sources.
#[must_use]
pub fn pan_matrix(sources: u32, destinations: u32, mask: u32, pan: i32) -> Vec<f32> {
    let (s, d) = (sources.max(1) as usize, destinations.max(1) as usize);
    let mut m = vec![0.0f32; s * d];
    let [left, right] = super::mix::pan_to_amplitudes(pan);
    match front_pair(mask, destinations) {
        Some((fl, fr)) => {
            m[fl * s] = left;
            m[fr * s + (s - 1).min(1)] = right;
            for i in 2..s.min(d) {
                m[i * s + i] = 1.0;
            }
        }
        None => {
            let gain = ((f64::from(left) + f64::from(right)) / 2.0 / s as f64) as f32;
            m.fill(gain);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_is_orthonormal() {
        let mut l = Listener {
            front: [0.0, 0.0, 2.0],
            up: [0.0, 1.0, 1.0],
            ..Listener::default()
        };
        let f = listener_frame(&l);
        assert_eq!(f.front, [0.0, 0.0, 1.0]);
        assert_eq!(f.top, [0.0, 1.0, 0.0]);
        l.up = [0.0, 0.0, 3.0];
        assert_eq!(listener_frame(&l).top, [0.0, 1.0, 0.0]);
        l.front = [0.0; 3];
        assert_eq!(listener_frame(&l).front, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn the_curve_follows_the_rolloff_law() {
        assert_eq!(rolloff_gain(5.0, 10.0, 100.0, 1.0), 1.0);
        assert_eq!(rolloff_gain(20.0, 10.0, 100.0, 1.0), 0.5);
        assert_eq!(rolloff_gain(1000.0, 10.0, 100.0, 1.0), 0.1);
        assert_eq!(rolloff_gain(20.0, 10.0, 100.0, 0.0), 1.0);
        let (scaler, points) = volume_curve(10.0, 100.0, 1.0);
        assert_eq!(scaler, 100.0);
        assert_eq!(points.len(), CURVE_SEGMENTS + 2);
        assert_eq!(
            points[0],
            CurvePoint {
                distance: 0.0,
                gain: 1.0
            }
        );
        assert_eq!(points[1].gain, 1.0);
        assert!((points[1].distance - 0.1).abs() < 1e-6);
        assert_eq!(
            points.last().copied(),
            Some(CurvePoint {
                distance: 1.0,
                gain: 0.1
            })
        );
        assert!(points.windows(2).all(|w| w[0].distance < w[1].distance));
        assert!(points.windows(2).all(|w| w[0].gain >= w[1].gain));
        // Clamped as DirectSound clamps, and flat when max is not beyond min.
        let (scaler, points) = volume_curve(0.0, f32::NAN, 1.0);
        assert_eq!((scaler, points.len()), (1.0, 2));
        assert_eq!(clamp_distance(2.0e9), 1.0e9);
    }

    #[test]
    fn pan_matrices() {
        // Mono to stereo at the centre, then hard right.
        assert_eq!(pan_matrix(1, 2, 0x3, 0), [1.0, 1.0]);
        assert_eq!(pan_matrix(1, 2, 0x3, 10000), [0.0, 1.0]);
        // Stereo to 5.1: left to FL, right to FR, nothing elsewhere.
        let m = pan_matrix(2, 6, 0x3F, 0);
        assert_eq!(&m[..4], &[1.0, 0.0, 0.0, 1.0]);
        assert!(m[4..].iter().all(|g| *g == 0.0));
        // Mono (the voice lines, 2D) to 5.1 and to 7.1 at the centre: the
        // front pair at full gain, nothing elsewhere (the owner's surround
        // device, 2026-12-03).
        assert_eq!(pan_matrix(1, 6, 0x3F, 0), [1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        let m = pan_matrix(1, 8, 0x63F, 0);
        assert_eq!(&m[..2], &[1.0, 1.0]);
        assert!(m[2..].iter().all(|g| *g == 0.0));
        // A mono device takes the mean.
        assert_eq!(pan_matrix(1, 1, SPEAKER_MONO, 10000), [0.5]);
        assert_eq!(pan_matrix(2, 1, SPEAKER_MONO, 0), [0.5, 0.5]);
        assert_eq!(front_pair(0, 2), Some((0, 1)));
        assert_eq!(front_pair(0x3F, 6), Some((0, 1)));
        assert_eq!(front_pair(SPEAKER_MONO, 1), None);
    }

    /// A thruster's cone, pointing up, right and nowhere.
    #[test]
    fn a_cone_has_radians_a_gain_and_a_frame() {
        let mut e = Emitter {
            position: [0.0; 3],
            velocity: [0.0; 3],
            min_distance: 10.0,
            max_distance: 100.0,
            mute_at_max_distance: false,
            cone: None,
        };
        let l = Listener::default();
        let front = |e: &Emitter| emitter_inputs(&l, e).frame.front;
        assert_eq!(emitter_inputs(&l, &e).cone, None);
        assert_eq!(front(&e), [0.0, 0.0, 1.0]);
        let mut cone = EmitterCone {
            inside: 60,
            outside: 220,
            direction: [0.0, 2.0, 0.0],
            outside_volume: -1000,
        };
        e.cone = Some(cone);
        let i = emitter_inputs(&l, &e);
        let c = i.cone.unwrap();
        assert!((c.inner_angle - core::f32::consts::FRAC_PI_3).abs() < 1e-6);
        assert!((c.outer_angle - 3.839_724_4).abs() < 1e-6);
        assert!((c.outer_volume - 0.316_227_77).abs() < 1e-6);
        assert_eq!(
            (i.frame.front, i.frame.top),
            ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        );
        cone.direction = [3.0, 0.0, 0.0];
        e.cone = Some(cone);
        let f = emitter_inputs(&l, &e).frame;
        assert_eq!((f.front, f.top), ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        cone.direction = [0.0; 3];
        e.cone = Some(cone);
        assert_eq!(front(&e), [0.0, 0.0, 1.0]);
        // An inner angle beyond the outer is refused.
        cone.inside = 230;
        e.cone = Some(cone);
        assert_eq!(emitter_inputs(&l, &e).cone, None);
    }

    #[test]
    fn doppler_inputs() {
        let l = Listener {
            velocity: [1.0, 2.0, 3.0],
            distance_factor: 2.0,
            doppler_factor: 0.1,
            ..Listener::default()
        };
        assert_eq!(listener_inputs(&l).velocity, [2.0, 4.0, 6.0]);
        let e = Emitter {
            position: [1.0, 0.0, 0.0],
            velocity: [0.5, 0.0, 0.0],
            min_distance: 10.0,
            max_distance: 100.0,
            mute_at_max_distance: false,
            cone: None,
        };
        let i = emitter_inputs(&l, &e);
        assert_eq!((i.velocity, i.doppler_scaler), ([1.0, 0.0, 0.0], 0.1));
        assert_eq!(voice_ratio(2.0, 1.5, 4.0), 3.0);
        assert_eq!(voice_ratio(2.0, 3.0, 4.0), 4.0);
        assert_eq!(voice_ratio(2.0, f32::NAN, 4.0), 2.0);
    }
}
