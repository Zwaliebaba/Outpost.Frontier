//! The interface's fade while the player looks around (walk mode,
//! `base_walk_math.h`): a colour at the pass's opacity.

use neuron_core::num::trunc_to_i32;

/// `FBaseWalkInterfaceFade::FadeColor`: an ARGB colour at `opacity`: its
/// alpha times it, and for an additive draw its channels too, which the
/// alpha does not weaken there.
#[must_use]
pub fn fade_color(argb: u32, opacity: f32, additive: bool) -> u32 {
    let faded = |shift: u32| {
        let channel = f64::from((argb >> shift) & 0xff) * f64::from(opacity);
        trunc_to_i32(channel).cast_unsigned() << shift
    };
    let color = if additive {
        faded(0) | faded(8) | faded(16)
    } else {
        argb & 0x00ff_ffff
    };
    color | faded(24)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_fades_by_its_alpha_and_an_additive_one_by_its_channels() {
        assert_eq!(fade_color(0x80ff_4020, 0.5, false), 0x40ff_4020);
        assert_eq!(fade_color(0x80ff_4020, 0.5, true), 0x407f_2010);
        assert_eq!(fade_color(0xffff_ffff, 1.0, true), 0xffff_ffff);
        assert_eq!(fade_color(0xffff_ffff, 0.0, true), 0);
    }
}
