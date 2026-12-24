//! `effects.jsonl` (P5.6): the `fire` script command's records of the
//! player's ship and its guns, and a `bolt` record per bolt
//! `CliLauncherFireProjectiles` makes (`OracleOnBoltFired`), written as the
//! C++ client writes them (design/reference-build.md section 8).

use neuron_core::math::{Matrix, Vector};

use super::json::OracleJson;
use crate::weapons_fx::BoltRecord;

fn head(frame: u32, rec: &str) -> OracleJson {
    let mut j = OracleJson::new();
    j.uint("frame", frame).str("rec", rec);
    j
}

fn v3(v: Vector) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn m9(m: &Matrix) -> [f32; 9] {
    let m = m.m;
    [
        m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
    ]
}

/// The ship as the `fire` command found it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireShip {
    /// Its id.
    pub id: u32,
    /// `CObject` +0x2c.
    pub position: Vector,
    /// `CObject` +0x08.
    pub orientation: Matrix,
    /// `get_velocity`.
    pub velocity: Vector,
    /// `get_angular_velocity`.
    pub angular_velocity: Vector,
    /// The aim point.
    pub aim: Vector,
}

/// One gun of the ship as the `fire` command found it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireGun {
    /// The equipment id.
    pub id: u32,
    /// `IsActive`.
    pub active: bool,
    /// The yaw joint's current angle.
    pub yaw: f32,
    /// The pitch joint's.
    pub pitch: f32,
    /// `GetBarrelPosWS(0)`.
    pub barrel_pos: Vector,
    /// `GetBarrelDirWS(0)`.
    pub barrel_dir: Vector,
}

/// The `fire` record.
#[must_use]
pub fn fire_line(frame: u32, ship: &FireShip) -> String {
    let mut j = head(frame, "fire");
    j.uint("ship", ship.id)
        .float_array("pos", &v3(ship.position))
        .float_array("ori", &m9(&ship.orientation))
        .float_array("vel", &v3(ship.velocity))
        .float_array("angvel", &v3(ship.angular_velocity))
        .float_array("aim", &v3(ship.aim));
    j.finish()
}

/// The `rock` command's record (PT94): the moved rock's manager's zone, its
/// slot (-1 without an active rock) and the place.
#[must_use]
pub fn rock_line(frame: u32, zone: u32, slot: i32, at: Vector) -> String {
    let mut j = head(frame, "rock");
    j.uint("zone", zone)
        .int("slot", slot)
        .float_array("at", &v3(at));
    j.finish()
}

/// An `aleload` record (PT286): an effect file loaded for its first
/// reference, by its name in the archetype (`OracleOnAleLoad`).
#[must_use]
pub fn ale_load_line(frame: u32, file: &[u8]) -> String {
    let mut j = head(frame, "aleload");
    j.str("file", &String::from_utf8_lossy(file).to_ascii_lowercase());
    j.finish()
}

/// A `gun` record.
#[must_use]
pub fn gun_line(frame: u32, gun: &FireGun) -> String {
    let mut j = head(frame, "gun");
    j.uint("id", gun.id)
        .bool("active", gun.active)
        .float("yaw", gun.yaw)
        .float("pitch", gun.pitch)
        .float_array("barrelpos", &v3(gun.barrel_pos))
        .float_array("barreldir", &v3(gun.barrel_dir));
    j.finish()
}

/// A `bolt` record.
#[must_use]
pub fn bolt_line(frame: u32, bolt: &BoltRecord) -> String {
    let mut j = head(frame, "bolt");
    j.uint("barrel", bolt.barrel)
        .uint("owner", bolt.owner)
        .bool("look", bolt.look)
        .float_array("pos", &v3(bolt.position))
        .float_array("ori", &m9(&bolt.orientation))
        .float_array("vel", &v3(bolt.velocity))
        .float("denom", bolt.denom);
    j.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rock_line_reads_as_the_cpp_writes_it() {
        assert_eq!(
            rock_line(7, 9, -1, Vector::new(1.0, 0.0, -2.0)),
            r#"{"frame":7,"rec":"rock","zone":9,"slot":-1,"at":["3f800000","00000000","c0000000"]}"#
        );
    }

    #[test]
    fn an_ale_load_line_reads_as_the_cpp_writes_it() {
        assert_eq!(
            ale_load_line(7, b"fx\\shields\\gf_TLR_shield01.ale"),
            r#"{"frame":7,"rec":"aleload","file":"fx\\shields\\gf_tlr_shield01.ale"}"#
        );
    }

    #[test]
    fn a_bolt_line_reads_as_the_cpp_writes_it() {
        let line = bolt_line(
            7,
            &BoltRecord {
                barrel: 0,
                owner: 3,
                look: true,
                position: Vector::new(1.0, 0.0, -2.0),
                orientation: Matrix::IDENTITY,
                velocity: Vector::ZERO,
                denom: -1.0,
            },
        );
        assert_eq!(
            line,
            "{\"frame\":7,\"rec\":\"bolt\",\"barrel\":0,\"owner\":3,\"look\":true,\
             \"pos\":[\"3f800000\",\"00000000\",\"c0000000\"],\
             \"ori\":[\"3f800000\",\"00000000\",\"00000000\",\"00000000\",\"3f800000\",\
             \"00000000\",\"00000000\",\"00000000\",\"3f800000\"],\
             \"vel\":[\"00000000\",\"00000000\",\"00000000\"],\"denom\":\"bf800000\"}"
        );
    }
}
