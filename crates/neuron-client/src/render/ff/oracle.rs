//! The oracle's summary of each draw the device hands its backend (PT47,
//! the client oracle's `ffdraw` records): what a draw covers and how it
//! blends, in the values a renderer trace of the C++ (`RenderTrace.dll`)
//! gives for the same draw, so the two frames' draw lists can be compared
//! draw by draw. Only the oracle mode asks for it
//! ([`super::device::Device::oracle_draws`]); otherwise nothing here runs.

use super::device::DrawPacket;
use super::fvf::Position;
use super::geometry::Primitive;
use super::state::RawValue;
use super::transforms::Matrix16;

/// One draw as the summary reads it. The enumerations are their Direct3D 8
/// numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawSummary {
    /// The draw's index in the frame (from 0).
    pub index: u32,
    /// `D3DPRIMITIVETYPE` after a fan's conversion to a list.
    pub primitive: u32,
    pub primitive_count: u32,
    pub vertex_count: u32,
    pub fvf: u32,
    /// `SRCBLEND`, `DESTBLEND`, `BLENDOP`; `None` while alpha blending is
    /// off.
    pub blend: Option<[u32; 3]>,
    /// `ZFUNC` and `ZWRITEENABLE`; `None` while `ZENABLE` is off.
    pub depth: Option<(u32, bool)>,
    /// `CULLMODE`.
    pub cull: u32,
    /// `TEXTUREFACTOR`.
    pub texture_factor: u32,
    /// The vertices are `XYZRHW` (already in screen space).
    pub pretransformed: bool,
    /// The positions' least and greatest view-space z (for pretransformed
    /// vertices, their screen z); zero without a position.
    pub view_z: [f32; 2],
    /// The vertices outside the near plane (clip z < 0 or w <= 0); zero for
    /// pretransformed ones.
    pub behind: u32,
    /// The least and greatest x and y of the other vertices: in normalised
    /// device coordinates, or in screen pixels for pretransformed ones;
    /// `None` when there is none.
    pub extent: Option<[f32; 4]>,
}

/// `p * m` for a row vector, as Direct3D multiplies.
fn mul(p: [f64; 4], m: &Matrix16) -> [f64; 4] {
    let mut out = [0.0; 4];
    for (col, o) in out.iter_mut().enumerate() {
        *o = (0..4).map(|row| p[row] * f64::from(m[row * 4 + col])).sum();
    }
    out
}

/// The summary of `packet`, whose vertices (`vertex_count` of them, the
/// packet's stride apart) are `verts`.
#[must_use]
pub fn summarize(index: u32, packet: &DrawPacket, verts: &[u8]) -> DrawSummary {
    let key = &packet.key;
    let c = &packet.constants;
    let mut out = DrawSummary {
        index,
        primitive: match packet.primitive {
            Primitive::PointList => 1,
            Primitive::LineList => 2,
            Primitive::LineStrip => 3,
            Primitive::TriangleList => 4,
            Primitive::TriangleStrip => 5,
            Primitive::TriangleFan => 6,
        },
        primitive_count: packet.primitive_count,
        vertex_count: packet.vertex_count,
        fvf: packet.fvf.0,
        blend: key
            .blend
            .map(|(src, dest, op)| [src.to_raw(), dest.to_raw(), op.to_raw()]),
        depth: key.depth.map(|(func, write)| (func.to_raw(), write)),
        cull: key.cull.to_raw(),
        texture_factor: c.texture_factor.to_raw(),
        pretransformed: c.pretransformed,
        view_z: [0.0; 2],
        behind: 0,
        extent: None,
    };
    let stride = packet.stride as usize;
    if stride < 12 || matches!(packet.fvf.position(), Position::None) {
        return out;
    }
    let word = |v: &[u8], k: usize| {
        f32::from_le_bytes([v[4 * k], v[4 * k + 1], v[4 * k + 2], v[4 * k + 3]])
    };
    let mut z = [f32::INFINITY, f32::NEG_INFINITY];
    let mut extent = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    let mut any = false;
    for v in verts
        .chunks_exact(stride)
        .take(packet.vertex_count as usize)
    {
        let p = [word(v, 0), word(v, 1), word(v, 2)];
        let (vz, xy) = if c.pretransformed {
            (p[2], Some((p[0], p[1])))
        } else {
            let world = mul(
                [f64::from(p[0]), f64::from(p[1]), f64::from(p[2]), 1.0],
                &c.world,
            );
            let view = mul(world, &c.view);
            let clip = mul(view, &c.projection);
            let inside = clip[3] > 0.0 && clip[2] >= 0.0;
            if !inside {
                out.behind += 1;
            }
            (
                view[2] as f32,
                inside.then(|| ((clip[0] / clip[3]) as f32, (clip[1] / clip[3]) as f32)),
            )
        };
        z = [z[0].min(vz), z[1].max(vz)];
        if let Some((x, y)) = xy {
            extent = [
                extent[0].min(x),
                extent[1].min(y),
                extent[2].max(x),
                extent[3].max(y),
            ];
            any = true;
        }
    }
    if z[0] <= z[1] {
        out.view_z = z;
    }
    if any {
        out.extent = Some(extent);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: Matrix16 = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    #[test]
    fn a_row_vector_takes_the_translation_row() {
        let mut m = IDENTITY;
        m[12] = 5.0;
        m[13] = -2.0;
        assert_eq!(mul([1.0, 1.0, 1.0, 1.0], &m), [6.0, -1.0, 1.0, 1.0]);
    }
}
