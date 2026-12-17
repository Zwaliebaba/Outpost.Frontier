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
    /// TEMP (PT47 white-out): the diffuse alpha's least, greatest and mean,
    /// then the per-channel least and greatest colour (ARGB words); `None`
    /// without a diffuse colour.
    pub diffuse: Option<[u32; 5]>,
    /// TEMP: stage 0's colour op and two arguments, then its alpha op and
    /// two arguments.
    pub stage0: [u32; 6],
    /// TEMP: the two stages' textures, as their handles print.
    pub textures: String,
    /// TEMP: the first texture coordinate set's least and greatest u and
    /// v; `None` without one.
    pub uv: Option<[f32; 4]>,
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
        diffuse: None,
        stage0: {
            let s = &c.stages[0];
            [
                s.color_op.to_raw(),
                s.color_args[0].to_raw(),
                s.color_args[1].to_raw(),
                s.alpha_op.to_raw(),
                s.alpha_args[0].to_raw(),
                s.alpha_args[1].to_raw(),
            ]
        },
        textures: format!("{:?}", packet.textures),
        uv: None,
    };
    let stride = packet.stride as usize;
    let uv_at = packet
        .fvf
        .layout()
        .into_iter()
        .find(
            |(e, _)| matches!(e, super::fvf::Element::TexCoord { set: 0, floats } if *floats >= 2),
        )
        .map(|(_, at)| at as usize);
    if let Some(at) = uv_at.filter(|&at| stride >= at + 8) {
        let f = |v: &[u8], o: usize| f32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]]);
        let mut r = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for v in verts
            .chunks_exact(stride)
            .take(packet.vertex_count as usize)
        {
            let (u, w) = (f(v, at), f(v, at + 4));
            r = [r[0].min(u), r[1].min(w), r[2].max(u), r[3].max(w)];
        }
        if r[0] <= r[2] {
            out.uv = Some(r);
        }
    }
    let diffuse_at = packet
        .fvf
        .layout()
        .into_iter()
        .find(|(e, _)| matches!(e, super::fvf::Element::Diffuse))
        .map(|(_, at)| at as usize);
    if let Some(at) = diffuse_at.filter(|&at| stride >= at + 4) {
        let mut lo = [255u32; 4];
        let mut hi = [0u32; 4];
        let mut sum = 0u64;
        let mut n = 0u64;
        for v in verts
            .chunks_exact(stride)
            .take(packet.vertex_count as usize)
        {
            let w = u32::from_le_bytes([v[at], v[at + 1], v[at + 2], v[at + 3]]);
            for (k, shift) in [24u32, 16, 8, 0].into_iter().enumerate() {
                let ch = (w >> shift) & 0xff;
                lo[k] = lo[k].min(ch);
                hi[k] = hi[k].max(ch);
            }
            sum += u64::from(w >> 24);
            n += 1;
        }
        if let Some(mean) = sum.checked_div(n) {
            let pack = |c: [u32; 4]| (c[0] << 24) | (c[1] << 16) | (c[2] << 8) | c[3];
            out.diffuse = Some([lo[0], hi[0], mean as u32, pack(lo), pack(hi)]);
        }
    }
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
