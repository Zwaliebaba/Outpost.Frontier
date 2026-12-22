//! The player's cockpit file (`cockpit_load.cpp`, `InitPlayerCockpitSlice`;
//! P5.7, D2046): the ship archetype's client companion names it (the
//! `cockpit` key; the stock `cockpits\cockpit.ini` with a warning when it
//! names none), and the four cockpit cameras read it in turn
//! (`SpaceCameraLoadCockpit`, `space_camera.cpp:554`):
//!
//! - the first person's (`FirstPersonCameraLoad`): `[Cockpit]`'s `mesh`,
//!   `material_library` and `head_turn`; the mesh placed at the origin and
//!   its part whose name contains `cam` (the last such part of the walk,
//!   `CompoundInstanceAnalyze`) gives the head's position and orientation;
//! - the third person's (`ThirdPersonCameraLoad`): only the warnings;
//! - the turret's (`TurretCameraLoad`): `[TurretCamera]`'s `tether`,
//!   `yaw_rotate_speed`, `pitch_rotate_speed` and `accel_speed`;
//! - the rear view's (`RearViewCameraLoad`): `[RearViewCamera]`'s
//!   `view_position`;
//!
//! with the reference's warnings (a missing file, an obsolete section, a
//! camera whose field of view is not 4:3). The cockpit mesh's draw is
//! [`crate::cockpit_pass`]'s.

use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};

/// `kDefaultCockpitIniRel`: the stock cockpit.
pub const DEFAULT_COCKPIT: &[u8] = b"cockpits\\cockpit.ini";

/// `kCockpitCpp`, the warnings' file.
const COCKPIT_CPP: &str = r"Client\space\Cockpit.cpp";
/// `kSpaceCpp`, the missing definition's file.
const SPACE_CPP: &str = r"Client\space\space.cpp";

/// `kDegreesToRadians` (`.rdata 0x005c77f4`).
const DEGREES_TO_RADIANS: f32 = 0.017_453_292;
/// The 4:3 the aspect check expects, and its tolerance.
const EXPECTED_ASPECT: f64 = 1.333;
const ASPECT_TOLERANCE: f64 = 0.05;

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `FTurretCamera`'s cockpit settings, as `TurretCameraConstruct` sets them
/// and `[TurretCamera]` moves them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurretSettings {
    /// +0x100 `tether`.
    pub tether: Vector,
    /// `yaw_rotate_speed`.
    pub yaw_rotate_speed: f32,
    /// `pitch_rotate_speed`.
    pub pitch_rotate_speed: f32,
    /// `accel_speed`.
    pub accel_speed: f32,
}

impl Default for TurretSettings {
    /// `TurretCameraConstruct`: the tether (0, 5, 25), the yaw speed 2, the
    /// pitch speed 1.5 and the acceleration 5.
    fn default() -> Self {
        Self {
            tether: Vector::new(0.0, 5.0, 25.0),
            yaw_rotate_speed: 2.0,
            pitch_rotate_speed: 1.5,
            accel_speed: 5.0,
        }
    }
}

/// What the four loaders took from the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Cockpit {
    /// `[Cockpit]` `mesh`, when its stored length is not zero.
    pub mesh: Option<Vec<u8>>,
    /// `[Cockpit]` `material_library` (empty without one).
    pub material_library: Vec<u8>,
    /// `G_CockpitHeadTurnX` and `Y` (30 and 25 until `head_turn` sets them).
    pub head_turn: [f32; 2],
    /// The turret's settings.
    pub turret: TurretSettings,
    /// The rear view's `view_position` (the constructor's (0, 5, 20)).
    pub rear_view_position: Vector,
}

impl Default for Cockpit {
    fn default() -> Self {
        Self {
            mesh: None,
            material_library: Vec::new(),
            head_turn: [30.0, 25.0],
            turret: TurretSettings::default(),
            rear_view_position: Vector::new(0.0, 5.0, 20.0),
        }
    }
}

/// The camera fields of view the aspect checks read
/// (`GetHalfFovXDeg`, `GetFovYDeg`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fov {
    pub half_x_deg: f32,
    pub y_deg: f32,
}

/// `InitPlayerCockpitSlice`'s path: the companion's `cockpit`, else the
/// stock cockpit and the warning `ship has no cockpit definition`.
pub fn cockpit_path(companion: Option<&[u8]>, warn: &mut dyn FnMut(String)) -> Vec<u8> {
    match companion.filter(|p| p.first().is_some_and(|&c| c != 0)) {
        Some(path) => path.to_vec(),
        None => {
            warn(format!(
                "{SPACE_CPP}(1493) : *** WARNING: ship has no cockpit definition"
            ));
            DEFAULT_COCKPIT.to_vec()
        }
    }
}

/// `SpaceCameraLoadCockpit(path)`: the four loaders over the file's
/// `contents` (`None` when it does not open), `full_path` naming it in the
/// warnings. `first` and `third` are the first- and third-person cameras'
/// fields of view.
pub fn load(
    full_path: &[u8],
    contents: Option<&[u8]>,
    first: Fov,
    third: Fov,
    warn: &mut dyn FnMut(String),
) -> Cockpit {
    let path = String::from_utf8_lossy(full_path).into_owned();
    let open = |reader: &mut IniReader| contents.is_some_and(|c| reader.open_memory(c));
    let mut cockpit = Cockpit::default();

    // `FirstPersonCameraLoad`.
    let mut reader = IniReader::new();
    if !open(&mut reader) {
        warn(format!(
            "{COCKPIT_CPP}(228) : *** WARNING: cockpit file not found '{path}'\n"
        ));
    }
    let mut mesh = Vec::new();
    while reader.read_header() {
        if reader.is_header(b"Cockpit") {
            while reader.read_value() {
                if reader.is_value(b"mesh") {
                    mesh = bounded(reader.value_string());
                } else if reader.is_value(b"material_library") {
                    cockpit.material_library = bounded(reader.value_string());
                } else if reader.is_value(b"head_turn") {
                    cockpit.head_turn = [r(reader.value_float(0)), r(reader.value_float(1))];
                }
            }
            continue;
        }
        if reader.is_header(b"Camera") {
            warn(format!(
                "{COCKPIT_CPP}(249) : *** WARNING: header [Camera] is no longer supported, found in file ({path})\n"
            ));
        }
    }
    cockpit.mesh = (!mesh.is_empty()).then_some(mesh);
    aspect_check(first, 275, warn);

    // `ThirdPersonCameraLoad`.
    let mut reader = IniReader::new();
    if !open(&mut reader) {
        warn(format!(
            "{COCKPIT_CPP}(839) : *** WARNING: third person cockpit file not found '{path}'\n"
        ));
    }
    while reader.read_header() {
        if reader.is_header(b"ThirdPerson") {
            warn(format!(
                "{COCKPIT_CPP}(846) : *** WARNING: [ThirdPerson] is obsolete in file {path}\n"
            ));
        }
    }
    aspect_check(third, 862, warn);

    // `TurretCameraLoad`.
    let mut reader = IniReader::new();
    if !open(&mut reader) {
        warn(format!(
            "{COCKPIT_CPP}(1440) : *** WARNING: turret camera file not found '{path}'\n"
        ));
    }
    while reader.read_header() {
        if reader.is_header(b"Turret") {
            warn(format!(
                "{COCKPIT_CPP}(1447) : *** WARNING: [Turret] is obsolete in file {path}\n"
            ));
            continue;
        }
        if !reader.is_header(b"TurretCamera") {
            continue;
        }
        let t = &mut cockpit.turret;
        while reader.read_value() {
            if reader.is_value(b"tether") {
                t.tether = Vector::new(
                    r(reader.value_float(0)),
                    r(reader.value_float(1)),
                    r(reader.value_float(2)),
                );
            } else if reader.is_value(b"yaw_rotate_speed") {
                t.yaw_rotate_speed = r(reader.value_float(0));
            } else if reader.is_value(b"pitch_rotate_speed") {
                t.pitch_rotate_speed = r(reader.value_float(0));
            } else if reader.is_value(b"accel_speed") {
                t.accel_speed = r(reader.value_float(0));
            }
        }
    }

    // `RearViewCameraLoad`.
    let mut reader = IniReader::new();
    if !open(&mut reader) {
        warn(format!(
            "{COCKPIT_CPP}(1763) : *** WARNING: rearview camera file not found '{path}'\n"
        ));
    }
    while reader.read_header() {
        if reader.is_header(b"RearView") {
            warn(format!(
                "{COCKPIT_CPP}(1770) : *** WARNING: [RearView] is obsolete in file {path}\n"
            ));
            continue;
        }
        if !reader.is_header(b"RearViewCamera") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"view_position") {
                cockpit.rear_view_position = Vector::new(
                    r(reader.value_float(0)),
                    r(reader.value_float(1)),
                    r(reader.value_float(2)),
                );
            }
        }
    }
    cockpit
}

/// The INI strings' copy into a 0x104-byte buffer: at most 0x103 bytes.
fn bounded(mut value: Vec<u8>) -> Vec<u8> {
    value.truncate(0x103);
    value
}

/// The loaders' closing check: the tangents of the half horizontal and the
/// vertical angle in 4:3 within 0.05, else `cockpit aspect (%f) is not
/// PC-compatible?` (a NaN ratio is silent).
fn aspect_check(fov: Fov, line: u32, warn: &mut dyn FnMut(String)) {
    let tan_x = (f64::from(fov.half_x_deg) * f64::from(DEGREES_TO_RADIANS)).tan();
    let tan_y = (f64::from(fov.y_deg) * f64::from(DEGREES_TO_RADIANS)).tan();
    let aspect = tan_x / tan_y;
    if (aspect - EXPECTED_ASPECT).abs() >= ASPECT_TOLERANCE {
        warn(format!(
            "{COCKPIT_CPP}({line}) : *** WARNING: cockpit aspect ({aspect:.6}) is not PC-compatible?\n"
        ));
    }
}

/// `FirstPersonCameraLoad`'s head: the mesh (`ClientMeshHolderLoad`) made
/// in its own engine, placed at the origin and updated, then walked parents
/// first (`CompoundInstanceAnalyze`); the last part whose name contains
/// `cam` gives the head's position and orientation. `None` without a mesh,
/// a model or such a part.
#[must_use]
pub fn head_from_mesh(path: &[u8], bytes: Vec<u8>) -> Option<(Vector, Matrix)> {
    let mut fs = neuron_core::vfs::UtfFileSystem::from_bytes(bytes, path).ok()?;
    let mut engine = neuron_core::scene::Engine::new();
    let archetype = engine
        .create_archetype_handle(path, Some(&mut fs))
        .ok()
        .flatten()?;
    let root = engine.create_instance(archetype)?;
    engine.set_instance_position(Some(root), Vector::ZERO);
    engine.update_instance(Some(root), 0);
    let is_cam = |engine: &neuron_core::scene::Engine, id| {
        engine
            .instance_name(Some(id))
            .0
            .is_some_and(|n| n.windows(3).any(|w| w == b"cam"))
    };
    let mut found = is_cam(&engine, root).then_some(root);
    let mut node = None;
    while let Some(next) = engine.related_instance(Some(root), 0, node) {
        if is_cam(&engine, next) {
            found = Some(next);
        }
        node = Some(next);
    }
    let part = found?;
    Some((
        engine.instance_position(Some(part)),
        engine.instance_orientation(Some(part)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOV: Fov = Fov {
        half_x_deg: 35.0,
        y_deg: 27.7,
    };

    #[test]
    fn a_ship_without_a_cockpit_takes_the_stock_one() {
        let mut warnings = Vec::new();
        assert_eq!(
            cockpit_path(None, &mut |w| warnings.push(w)),
            DEFAULT_COCKPIT
        );
        assert_eq!(
            cockpit_path(Some(b""), &mut |w| warnings.push(w)),
            DEFAULT_COCKPIT
        );
        assert_eq!(warnings.len(), 2);
        assert_eq!(
            cockpit_path(Some(b"cockpits\\x.ini"), &mut |w| warnings.push(w)),
            b"cockpits\\x.ini"
        );
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn the_loaders_read_their_sections() {
        let text = b"[Cockpit]\nmesh = cockpits\\m.cmp\nhead_turn = 50, 40\n\
            [TurretCamera]\ntether = 0, 5.78000021, 22.8740005\nyaw_rotate_speed = 3\n\
            [RearViewCamera]\nview_position = 1, 2, 3\n";
        let mut warnings = Vec::new();
        let c = load(b".\\data\\c.ini", Some(text), FOV, FOV, &mut |w| {
            warnings.push(w)
        });
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(c.mesh.as_deref(), Some(&b"cockpits\\m.cmp"[..]));
        assert_eq!(c.head_turn, [50.0, 40.0]);
        assert_eq!(c.turret.tether, Vector::new(0.0, 5.78, 22.874));
        assert_eq!(c.turret.yaw_rotate_speed, 3.0);
        assert_eq!(c.turret.pitch_rotate_speed, 1.5, "the constructor's");
        assert_eq!(c.rear_view_position, Vector::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn a_missing_file_warns_four_times_and_keeps_the_defaults() {
        let mut warnings = Vec::new();
        let c = load(b".\\data\\c.ini", None, FOV, FOV, &mut |w| warnings.push(w));
        assert_eq!(c, Cockpit::default());
        assert_eq!(
            warnings,
            [
                "Client\\space\\Cockpit.cpp(228) : *** WARNING: cockpit file not found '.\\data\\c.ini'\n",
                "Client\\space\\Cockpit.cpp(839) : *** WARNING: third person cockpit file not found '.\\data\\c.ini'\n",
                "Client\\space\\Cockpit.cpp(1440) : *** WARNING: turret camera file not found '.\\data\\c.ini'\n",
                "Client\\space\\Cockpit.cpp(1763) : *** WARNING: rearview camera file not found '.\\data\\c.ini'\n",
            ]
        );
    }

    /// The Liberty fighter's cockpit from the committed game data: its
    /// `cam` part gives a head.
    #[test]
    fn the_liberty_fighter_cockpit_has_a_head() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../outdir/data/COCKPITS/LIBERTY/MODELS/li_fighter_cockpit.cmp"
        );
        let Ok(bytes) = std::fs::read(path) else {
            println!("{path} not found; skipped");
            return;
        };
        let head = head_from_mesh(b"cockpits\\liberty\\models\\li_fighter_cockpit.cmp", bytes);
        let (position, orientation) = head.expect("the cam part");
        println!("head {position:?} {orientation:?}");
        assert!(position.x.is_finite() && orientation.m[0][0].is_finite());
    }

    #[test]
    fn obsolete_sections_and_a_wide_camera_warn() {
        let text = b"[Camera]\n[ThirdPerson]\n[Turret]\n[RearView]\n";
        let wide = Fov {
            half_x_deg: 45.0,
            y_deg: 27.7,
        };
        let mut warnings = Vec::new();
        let _ = load(b"p", Some(text), wide, FOV, &mut |w| warnings.push(w));
        let lines: Vec<&str> = warnings
            .iter()
            .map(|w| &w[w.find('(').unwrap() + 1..w.find(')').unwrap()])
            .collect();
        assert_eq!(lines, ["249", "275", "846", "1447", "1770"]);
    }
}
