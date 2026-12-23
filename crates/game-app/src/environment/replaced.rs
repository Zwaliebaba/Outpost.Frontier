//! What of the plain nebulae the volumetric nebula draws in their place in
//! a frame (`nebula_volume.h`'s `Replaces*` and the answers beside them;
//! work package P6.4). Empty without the feature `volumetric-nebula`, and
//! then nothing changes.

use neuron_core::math::Vector;

/// One nebula the volume draws: which of its parts stay out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplacedNebula {
    /// Its index in the system.
    pub nebula: usize,
    /// The fog of the objects in it (`ReplacesObjectFog`).
    pub object_fog: bool,
    /// The fog overlay (`ReplacesFogOverlay`).
    pub overlay: bool,
    /// The cloud puffs (`ReplacesClouds`).
    pub clouds: bool,
    /// The exterior billboards (`ReplacesExteriorBits`).
    pub bolts: bool,
    /// The fill sheets (`ReplacesFillSheets`).
    pub sheets: bool,
}

/// How far out asteroids are seen through a drawn nebula
/// (`AsteroidSpawnReach`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AsteroidReach {
    /// The nebula's sphere, which the field has to touch.
    pub centre: Vector,
    pub radius: f32,
    /// The view depth the cubes go out to.
    pub reach: f32,
    /// The part of it they fade over.
    pub fade: f32,
}

/// The volume's answers for a frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Replaced {
    /// The nebulae it draws.
    pub nebulae: Vec<ReplacedNebula>,
    /// From inside, the star sphere and the space colour stay behind it
    /// (`ShowsRealBackground`).
    pub real_background: bool,
    /// From inside, the far plane it wants (`InsideFarPlane`).
    pub far_plane: Option<f32>,
    /// The asteroid fields' reaches.
    pub asteroids: Vec<AsteroidReach>,
}

/// The cube walk of a field under a drawn nebula, past its `fill_dist`:
/// the view depth where the cubes end and the band they fade over
/// (`CliAsteroidTickOne`'s `ExtFill` and `ExtFadeBand`), and the whole
/// reach, which the billboards take over from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedFill {
    pub fill: f64,
    pub band: f64,
    pub reach: f32,
}

impl Replaced {
    /// What stays out of the nebula at `index`; nothing when the volume
    /// does not draw it.
    #[must_use]
    pub fn of(&self, index: usize) -> ReplacedNebula {
        self.nebulae
            .iter()
            .copied()
            .find(|r| r.nebula == index)
            .unwrap_or_default()
    }

    /// The longer cube walk of a field about `centre`, when a drawn nebula
    /// touches it and shows more than `fill` metres of it.
    #[must_use]
    pub fn asteroid_fill(
        &self,
        centre: Vector,
        radius: f32,
        cube: i32,
        fill: f64,
    ) -> Option<ExtendedFill> {
        let w = f64::from;
        let best = self
            .asteroids
            .iter()
            .filter(|a| {
                let d = [
                    w(centre.x) - w(a.centre.x),
                    w(centre.y) - w(a.centre.y),
                    w(centre.z) - w(a.centre.z),
                ];
                let touch = w(radius) + w(a.radius);
                d.iter().map(|v| v * v).sum::<f64>() <= touch * touch
            })
            .max_by(|a, b| a.reach.total_cmp(&b.reach))?;
        let cube = f64::from(cube);
        let out = w(best.reach) - cube * 1.25;
        (out > fill).then(|| ExtendedFill {
            fill: out,
            band: (w(best.reach) * w(best.fade)).max(cube * 0.5),
            reach: best.reach,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_the_nebula_touches_goes_out_farther() {
        let at = |x| Vector::new(x, 0.0, 0.0);
        let r = Replaced {
            asteroids: vec![AsteroidReach {
                centre: at(0.0),
                radius: 1000.0,
                reach: 4000.0,
                fade: 0.25,
            }],
            ..Replaced::default()
        };
        let out = r.asteroid_fill(at(1500.0), 600.0, 400, 2000.0).unwrap();
        assert_eq!((out.fill, out.band, out.reach), (3500.0, 1000.0, 4000.0));
        assert_eq!(
            r.asteroid_fill(at(1700.0), 600.0, 400, 2000.0),
            None,
            "apart"
        );
        assert_eq!(
            r.asteroid_fill(at(1500.0), 600.0, 400, 3500.0),
            None,
            "enough"
        );
        assert_eq!(r.of(0), ReplacedNebula::default());
    }
}
