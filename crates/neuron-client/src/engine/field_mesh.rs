//! An asteroid field's merged cube mesh (`CliAsteroidMergeCubeMesh`,
//! `cli_asteroid.cpp`; D1724, P6.8) and its cube draw
//! (`CliAsteroidDrawNearField`'s `AsteroidUploadMesh`,
//! `AsteroidBindCubeTransform` and `AsteroidDrawCube`).
//!
//! The mesh is every `[Cube]` rock's mesh at the field's level of detail,
//! its vertices in the field format (`FVF 0x252`: position, normal,
//! diffuse and two texture coordinates, 44 bytes) turned by the rock's
//! orientation and moved by its offset in the cube, merged in the rocks'
//! order with each rock's indices rebased by the vertices before it. The
//! first rock with a material gives the mesh its material (face group 0)
//! and every rock its primitive type, as the reference keeps the last.
//!
//! The draw uploads the mesh once, binds the material, applies the cull
//! table (`COLORVERTEX` 0) and the opaque or blend table, then for each
//! cube sets the view times the cube's frame as the modelview, switches
//! between the tables by the cube's alpha (opaque with `ALPHAREF` 0x7f,
//! blended with 5, once until an opaque cube), sets the material block
//! and draws the indexed mesh.

use super::light::ModelLighting;
use crate::render::material::MaterialId;
use crate::render::material::batcher::{VertexSource, VertexStream};
use neuron_core::math::{Matrix, Vector, transform_matrix};

/// The field vertex format (`0x252`).
pub const FIELD_FVF: u32 = 0x252;
/// Its stride.
pub const FIELD_STRIDE: usize = 0x2C;

/// `kRsAsteroidCull`: `COLORVERTEX` 0.
pub(super) const RS_CULL: &[(u32, u32)] = &[(0x8d, 0)];
/// `kRsAsteroidBlend`: `LIGHTING` 1, `SPECULARENABLE` 0,
/// `ALPHABLENDENABLE` 1, `SRCBLEND` `SRCALPHA`, `DESTBLEND` `INVSRCALPHA`.
const RS_BLEND: &[(u32, u32)] = &[(0x89, 1), (0x1d, 0), (0x1b, 1), (0x13, 5), (0x14, 6)];
/// `kRsAsteroidOpaque`: `LIGHTING` 1, `SPECULARENABLE` 0,
/// `ALPHABLENDENABLE` 0.
const RS_OPAQUE: &[(u32, u32)] = &[(0x89, 1), (0x1d, 0), (0x1b, 0)];

/// One rock of a field's cube (`AsteroidCubeArchEntry`) as the mesh merge
/// reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldMeshRock {
    /// The archetype's model file (`DA_archetype`).
    pub path: Vec<u8>,
    /// Its `material_library` files.
    pub materials: Vec<Vec<u8>>,
    /// Its orientation in the cube.
    pub orient: Matrix,
    /// Its offset in the cube.
    pub offset: Vector,
}

/// A field's merged cube mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldMesh {
    /// The merged vertices in [`FIELD_FVF`].
    pub vertices: Vec<u8>,
    /// How many.
    pub vertex_count: u32,
    /// The merged indices.
    pub indices: Vec<u16>,
    /// Face group 0's material of the first rock that has one.
    pub material: Option<MaterialId>,
    /// The last rock's primitive type.
    pub primitive: u32,
    /// The rocks' models, kept for their archetypes and materials.
    pub(super) models: Vec<super::ModelId>,
}

impl FieldMesh {
    /// The vertex source over the merged vertices
    /// (`CliAsteroidFillMeshDesc`).
    #[must_use]
    pub fn source(&self) -> VertexSource {
        let stream = |offset: usize, size: u32| VertexStream {
            data: Some(self.vertices.get(offset..).unwrap_or_default().to_vec()),
            byte_size: size,
            stride: FIELD_STRIDE as u32,
            index: None,
            count: self.vertex_count,
        };
        VertexSource {
            flags: 2,
            position: stream(0, 0xC),
            normal: stream(0xC, 0xC),
            diffuse: stream(0x18, 4),
            tex: [stream(0x1C, 8), stream(0x24, 8)],
            fvf: FIELD_FVF,
            count: self.vertex_count,
        }
    }
}

/// A field mesh's handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FieldMeshId(pub usize);

/// One field's cubes for the frame: its mesh, its material tints, the
/// cubes' world frames and alphas, and the lights of its ambient pass.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldCubes {
    /// The field's mesh.
    pub mesh: FieldMeshId,
    /// The material's diffuse (`tint_field` or `diffuse_color`).
    pub diffuse: [f32; 3],
    /// The material's ambient: the field's ambient with `LIGHTING` on and
    /// no fade, else the diffuse.
    pub ambient: [f32; 3],
    /// `max_alpha` below 1: the blend table from the start, depth writes
    /// off and a white ambient without lights.
    pub fading: bool,
    /// Each cube's world frame (12 words) and alpha, in the walk's order.
    pub cubes: Vec<([f32; 12], f32)>,
    /// The lights, ambient and fog of the field's ambient pass
    /// (`CliAsteroidAmbientPass`); `None` keeps the device's.
    pub lighting: Option<ModelLighting>,
    /// A dynamic asteroid manager's rocks (`CliDynamicAsteroidDraw`)
    /// rather than the field's cubes: no cull table, the opaque table
    /// with `ALPHAREF` 5 first, depth writes left alone, never fading.
    pub dynamic: bool,
}

/// One asteroid field's draws for the frame, in the order
/// `CliAsteroidTickFields` makes them: its billboards, its cubes, its
/// dynamic asteroid managers' rocks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AsteroidFieldDraw {
    /// The billboards (`BillboardDraw`).
    pub billboards: super::BillboardFans,
    /// The fog its ambient pass sets before them; `None` for none.
    pub fog: Option<super::light::ModelFog>,
    /// The cubes (`CliAsteroidDrawNearField`), then each manager's rocks
    /// (`CliDynamicAsteroidDraw`).
    pub meshes: Vec<FieldCubes>,
}

/// Turns and moves one rock's vertices in place (`TransformMatrix` of the
/// position and the normal, then the offset added to the position).
pub(super) fn place_rock(vertices: &mut [u8], orient: &Matrix, offset: Vector) {
    let read = |b: &[u8], at: usize| f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    for v in vertices.as_chunks_mut::<FIELD_STRIDE>().0 {
        let pos = transform_matrix(orient, Vector::new(read(v, 0), read(v, 4), read(v, 8)));
        let nrm = transform_matrix(orient, Vector::new(read(v, 12), read(v, 16), read(v, 20)));
        let words = [
            offset.x + pos.x,
            pos.y + offset.y,
            pos.z + offset.z,
            nrm.x,
            nrm.y,
            nrm.z,
        ];
        for (i, w) in words.iter().enumerate() {
            v[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
    }
}

/// The merge of the rocks' chunks: the vertices in order, each chunk's
/// indices rebased by the vertices before it (16-bit add).
pub(super) fn merge(chunks: Vec<(Vec<u8>, u32, Vec<u16>)>) -> (Vec<u8>, u32, Vec<u16>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut base: u32 = 0;
    for (v, count, idx) in chunks {
        vertices.extend_from_slice(&v);
        #[allow(clippy::cast_possible_truncation)]
        let b = base as u16;
        indices.extend(idx.iter().map(|i| i.wrapping_add(b)));
        base = base.wrapping_add(count);
    }
    (vertices, base, indices)
}

/// A render-state table and the alpha reference it goes with.
pub(super) type StateTable = (&'static [(u32, u32)], u32);

/// The table and alpha reference a cube's alpha picks, or `None` to keep
/// the blend table already set (`AsteroidDrawCube`'s switch).
pub(super) fn cube_states(alpha: f32, blending: &mut bool) -> Option<StateTable> {
    if alpha < 1.0 {
        if *blending {
            None
        } else {
            *blending = true;
            Some((RS_BLEND, 5))
        }
    } else {
        *blending = false;
        Some((RS_OPAQUE, 0x7f))
    }
}

/// The table the upload applies after [`RS_CULL`]: the blend table with
/// `ALPHAREF` 5 for a fading field, else the opaque one with 0x7f.
pub(super) fn upload_states(fading: bool) -> StateTable {
    if fading {
        (RS_BLEND, 5)
    } else {
        (RS_OPAQUE, 0x7f)
    }
}

/// `CliDynamicAsteroidDraw`'s first tables: the opaque table, then
/// `ALPHAREF` 5.
pub(super) const DYNAMIC_STATES: StateTable = (RS_OPAQUE, 5);

/// The material block (`D3DMATERIAL8`, 17 words): diffuse and ambient with
/// the cube's alpha in the diffuse (the ambient's alpha 0, or the diffuse's
/// for a fading field or without lighting, as the reference copies it
/// before the alpha is set: 0).
#[must_use]
pub fn material_block(diffuse: [f32; 3], ambient: [f32; 3], alpha: f32) -> [u32; 17] {
    let mut block = [0u32; 17];
    block[0] = diffuse[0].to_bits();
    block[1] = diffuse[1].to_bits();
    block[2] = diffuse[2].to_bits();
    block[3] = alpha.to_bits();
    block[4] = ambient[0].to_bits();
    block[5] = ambient[1].to_bits();
    block[6] = ambient[2].to_bits();
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(pos: [f32; 3], nrm: [f32; 3]) -> Vec<u8> {
        let mut v = vec![0u8; FIELD_STRIDE];
        for (i, w) in pos.iter().chain(&nrm).enumerate() {
            v[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        v
    }

    #[test]
    fn a_rock_is_turned_then_moved() {
        // A quarter turn about y: x goes to -z.
        let orient = Matrix::from_rows([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]);
        let mut v = vertex([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        place_rock(&mut v, &orient, Vector::new(10.0, 20.0, 30.0));
        let read = |at: usize| f32::from_le_bytes([v[at], v[at + 1], v[at + 2], v[at + 3]]);
        assert_eq!([read(0), read(4), read(8)], [10.0, 20.0, 29.0]);
        assert_eq!([read(12), read(16), read(20)], [0.0, 0.0, -1.0]);
    }

    #[test]
    fn each_chunks_indices_are_rebased() {
        let a = (vec![0u8; FIELD_STRIDE * 3], 3, vec![0, 1, 2]);
        let b = (vec![0u8; FIELD_STRIDE * 2], 2, vec![1, 0, 1]);
        let (v, count, idx) = merge(vec![a, b]);
        assert_eq!((v.len(), count), (FIELD_STRIDE * 5, 5));
        assert_eq!(idx, [0, 1, 2, 4, 3, 4]);
    }

    #[test]
    fn the_blend_table_is_set_once_until_an_opaque_cube() {
        let mut blending = true;
        assert!(cube_states(0.5, &mut blending).is_none(), "kept");
        assert_eq!(cube_states(1.0, &mut blending).map(|s| s.1), Some(0x7f));
        assert_eq!(cube_states(0.9, &mut blending).map(|s| s.1), Some(5));
        assert!(cube_states(0.2, &mut blending).is_none());
    }
}
