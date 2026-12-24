//! The space scene's lights (P5.4c): the system's light sources
//! (`[LightSource]`, `GameLightLoad` into the game lights' list), the XZ
//! light grid they are filed in each frame (`LightGridRebuild`,
//! `LightGridInsert`), and an object's lighting
//! (`StarSysApplyObjectLighting`: the ambient, then up to four nearby lights
//! found through the grid, `CollectNearbyLights`, and applied with
//! `EngineLightApplyList`), all in `space_scene_obj_draw.cpp` and
//! `engine_light.cpp`.

use neuron_client::engine::light::{
    EngineLight, ModelLighting, ambient_bytes, ambient_fractions, pack_ambient,
};
use neuron_core::graph::GraphLibrary;
use neuron_core::ini::IniReader;
use neuron_core::num::trunc_to_i32;

use crate::star_system::StarSystemFile;

/// `kGameOptLighting`, "LIGHTING".
pub const OPT_LIGHTING: u32 = 0x18;
/// `kGameOptAmbient`, "AMBIENT": added to each channel of the system's
/// ambient.
pub const OPT_AMBIENT: u32 = 0x3b;

/// The pipeline keys of the system's lights start here (the reference keys
/// a pipeline light by its address, D205).
const LIGHT_KEY_BASE: u64 = 0x5359_534c_0000_0000;

/// The jump tunnel's light's pipeline key.
const TUNNEL_LIGHT_KEY: u64 = 0x5455_4e4c_0000_0000;

/// The range of the tunnel's light (`FGateTunnel::EnterState1`).
const TUNNEL_LIGHT_RANGE: f32 = 500_000.0;

/// What lights the player's ship in the jump tunnel
/// (`FClientShipGameobj::Slot184`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TunnelLighting {
    /// `FJumpShipEffect::Ambient`, the jump effect's `jump_ambient`.
    pub ambient: Option<[u8; 3]>,
    /// `FGateTunnel::Light`: its direction and colour; `None` without a
    /// tunnel or a light.
    pub light: Option<([f32; 3], [u8; 3])>,
}

/// `FGateTunnel::EnterState1`'s light with the flicker's colour and
/// direction, switched on, at the ship (`FClientShipGameobj::Slot184` moves
/// it there): a game light like any other, so while the ship is in the
/// tunnel it is in the light grid too and lights the asteroid bands baked
/// then (PT125).
#[must_use]
pub fn tunnel_light(direction: [f32; 3], colour: [u8; 3], pos: [f32; 3]) -> EngineLight {
    let mut light = EngineLight::new(-1);
    light.set_type(neuron_client::engine::light::LIGHT_DIRECTIONAL, false);
    light.set_color_bytes(colour);
    light.d3d.range = TUNNEL_LIGHT_RANGE;
    light.set_direction(direction);
    light.enable();
    light.set_position(pos);
    light
}

/// The most lights an object is lit by (`CollectNearbyLights`' four slots).
const MAX_OBJECT_LIGHTS: usize = 4;

/// Each pool's size (`G_LightTreePool`, `G_LightPayloadPool`).
const POOL_SIZE: usize = 256;

/// `G_LightGridExtent` once a rebuild has run.
const REBUILT_EXTENT: i32 = 0x30d40;

/// One quadtree node (`FLightGridNode`).
#[derive(Clone, Copy, Debug, Default)]
struct GridNode {
    children: [Option<usize>; 4],
    /// The head of its payload chain.
    payload: Option<usize>,
    cell_x: i32,
    cell_z: i32,
    half_size: i32,
}

/// One filed light (`FLightGridPayload`).
#[derive(Clone, Copy, Debug)]
struct GridPayload {
    next: Option<usize>,
    light: usize,
    ix: i32,
    iz: i32,
    range: i32,
}

/// The XZ light grid: a root and two pools of 256 nodes and payloads.
#[derive(Clone, Debug, Default)]
pub struct LightGrid {
    /// Node 0 is the root.
    nodes: Vec<GridNode>,
    payloads: Vec<GridPayload>,
}

impl LightGrid {
    /// `LightGridResetPools(half)`: an empty root of that half size.
    fn reset(&mut self, half_size: i32) {
        self.nodes.clear();
        self.payloads.clear();
        self.nodes.push(GridNode {
            half_size,
            ..GridNode::default()
        });
    }

    fn alloc_node(&mut self, half_size: i32, cell_x: i32, cell_z: i32) -> Option<usize> {
        if self.nodes.len() > POOL_SIZE {
            return None;
        }
        self.nodes.push(GridNode {
            cell_x,
            cell_z,
            half_size,
            ..GridNode::default()
        });
        Some(self.nodes.len() - 1)
    }

    /// The child `slot` of `node`, made when missing (`None` when the pool is
    /// empty). Children 0..3 sit at (+x, -z), (-x, -z), (+x, +z), (-x, +z).
    fn child(&mut self, node: usize, slot: usize) -> Option<usize> {
        if let Some(c) = self.nodes[node].children[slot] {
            return Some(c);
        }
        let n = self.nodes[node];
        let half = n.half_size / 2;
        let (sx, sz) = [(1, -1), (-1, -1), (1, 1), (-1, 1)][slot];
        let c = self.alloc_node(half, n.cell_x + sx * half, n.cell_z + sz * half)?;
        self.nodes[node].children[slot] = Some(c);
        Some(c)
    }

    /// `LightGridInsert(node, record)`: down every quadrant the light's
    /// square reaches while it fits the node, filed where it stops.
    fn insert(&mut self, node: usize, light: usize, ix: i32, iz: i32, range: i32) {
        let mut cur = node;
        while range <= self.nodes[cur].half_size {
            let rel_x = ix - self.nodes[cur].cell_x;
            let rel_z = iz - self.nodes[cur].cell_z;
            if rel_x < range {
                if rel_z < range
                    && let Some(c) = self.child(cur, 1)
                {
                    self.insert(c, light, ix, iz, range);
                }
                if -rel_z < range
                    && let Some(c) = self.child(cur, 3)
                {
                    self.insert(c, light, ix, iz, range);
                }
            }
            if range <= -rel_x {
                return;
            }
            if rel_z < range
                && let Some(c) = self.child(cur, 0)
            {
                self.insert(c, light, ix, iz, range);
            }
            if range <= -rel_z {
                return;
            }
            let Some(c) = self.child(cur, 2) else { return };
            cur = c;
        }
        if self.payloads.len() >= POOL_SIZE {
            return;
        }
        self.payloads.push(GridPayload {
            next: self.nodes[cur].payload,
            light,
            ix,
            iz,
            range,
        });
        self.nodes[cur].payload = Some(self.payloads.len() - 1);
    }

    /// `LightTreeCollect`: the nodes with payloads under `node` whose
    /// quadrants the query square reaches, the node first.
    fn collect(&self, node: Option<usize>, ix: i32, iz: i32, ir: i32, out: &mut Vec<usize>) {
        let Some(node) = node else { return };
        let n = &self.nodes[node];
        if n.payload.is_some() {
            out.push(node);
        }
        self.collect_children(node, ix, iz, ir, out);
    }

    fn collect_children(&self, node: usize, ix: i32, iz: i32, ir: i32, out: &mut Vec<usize>) {
        let n = self.nodes[node];
        let rel_x = ix - n.cell_x;
        let rel_z = iz - n.cell_z;
        if rel_x < ir {
            if rel_z < ir {
                self.collect(n.children[1], ix, iz, ir, out);
            }
            if -rel_z < ir {
                self.collect(n.children[3], ix, iz, ir, out);
            }
        }
        if -rel_x < ir {
            if rel_z < ir {
                self.collect(n.children[0], ix, iz, ir, out);
            }
            if -rel_z < ir {
                self.collect(n.children[2], ix, iz, ir, out);
            }
        }
    }
}

/// The system's lights and their grid.
#[derive(Clone, Debug, Default)]
pub struct SceneLights {
    /// The game lights' list (`G_GameLightHead`), in enable order.
    pub lights: Vec<EngineLight>,
    /// The effects' enabled game lights this frame
    /// ([`crate::game_light::GameLights::enabled_lights`]), after the
    /// system's in the list: lights from the system's count on.
    pub game: Vec<EngineLight>,
    grid: LightGrid,
}

/// The nebula an object is in (`GameObject` +0x38 and +0x3c, which
/// `StarSysFindNebula` at its position leaves): its `[NebulaLight]` ambient,
/// the object's depth in it (the exterior factor) and its fog over the
/// object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectNebula {
    pub ambient: Option<[u8; 3]>,
    pub depth: f32,
    pub fog: Option<neuron_client::engine::light::ModelFog>,
}

/// What an object's lighting reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LightingOptions {
    /// "LIGHTING".
    pub lighting: bool,
    /// "AMBIENT"'s value.
    pub ambient: i32,
    /// `EffectPerfOneMinus` is not below 0.999: the effects' detail
    /// (`generic_effect_perf`) is full, so the effects' lights (an
    /// explosion's, a shot's, a ship's lamps) light the objects too.
    pub effects: bool,
}

impl LightingOptions {
    /// The objects' flag of `GameobjUpdateDrawLighting`: the effects'
    /// lights light an object that is no moon, planet, sun or jump hole.
    #[must_use]
    pub fn effects_light(&self, type_bits: u32) -> bool {
        self.effects && type_bits & 0x807 == 0
    }
}

impl SceneLights {
    /// `StarSysLoadIni`'s `[LightSource]` sections: each a game light read
    /// value by value (`GameLightLoad`, `EngineLightReadValue`) and
    /// enabled into the list.
    pub fn load(&mut self, file: &StarSystemFile, path: &[u8], graphs: &mut GraphLibrary) {
        let mut reader = IniReader::new();
        if !reader.open(path, file.contents.clone()) {
            return;
        }
        for &at in &file.light_sources {
            reader.seek(at);
            let mut light = EngineLight::new(-1);
            while reader.read_value() {
                let value = reader.value_string();
                let name = reader.name();
                light.read_value(&name, &value, graphs);
            }
            light.enable();
            self.lights.push(light);
        }
        self.grid.reset(0x4650);
    }

    /// `LightGridRebuild`: every enabled light filed by its truncated X, Z
    /// and range.
    pub fn rebuild_grid(&mut self) {
        self.grid.reset(REBUILT_EXTENT / 2);
        for (index, light) in self.lights.iter().chain(&self.game).enumerate() {
            if !light.enabled() {
                continue;
            }
            let ix = trunc_to_i32(f64::from(light.position[0]));
            let iz = trunc_to_i32(f64::from(light.position[2]));
            let range = trunc_to_i32(f64::from(light.d3d.range));
            self.grid.insert(0, index, ix, iz, range);
        }
    }

    /// `CollectNearbyLights(4, pos, radius, flag)`: the grid's lights around
    /// the point, each once, ordered by range (largest first), those whose
    /// square reach covers the point (a caller-flagged light only with
    /// `flag`), at most four, then those that affect the point.
    #[must_use]
    pub fn nearby(&self, pos: [f32; 3], radius: f32, flag: bool) -> Vec<usize> {
        self.nearby_max(pos, radius, flag, MAX_OBJECT_LIGHTS)
    }

    /// `CollectNearbyLights(max, pos, radius, flag)`: [`Self::nearby`] with
    /// `max` slots (`SpaceCollectNearbyLights`' 16 for the billboards).
    #[must_use]
    pub fn nearby_max(&self, pos: [f32; 3], radius: f32, flag: bool, max: usize) -> Vec<usize> {
        let Some(root) = self.grid.nodes.first() else {
            return Vec::new();
        };
        let ix = trunc_to_i32(f64::from(pos[0]));
        let iz = trunc_to_i32(f64::from(pos[2]));
        let ir = trunc_to_i32(f64::from(radius));
        let mut nodes = Vec::new();
        if root.payload.is_some() {
            nodes.push(0);
        }
        self.grid.collect_children(0, ix, iz, ir, &mut nodes);
        let mut sorted: Vec<GridPayload> = Vec::new();
        for node in nodes {
            let mut next = self.grid.nodes[node].payload;
            while let Some(p) = next {
                let pay = self.grid.payloads[p];
                next = pay.next;
                if sorted.iter().any(|s| s.light == pay.light) {
                    continue;
                }
                let (mut lo, mut hi) = (0, sorted.len());
                while lo < hi {
                    let mid = usize::midpoint(lo, hi);
                    if pay.range < sorted[mid].range {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                sorted.insert(hi, pay);
                sorted.truncate(POOL_SIZE);
            }
        }
        let mut kept = Vec::new();
        for pay in sorted {
            if kept.len() >= max {
                break;
            }
            let light = self.light(pay.light);
            if !flag && light.flags & 1 != 0 {
                continue;
            }
            let dx = f64::from(pos[0]) - f64::from(pay.ix);
            let dz = f64::from(pos[2]) - f64::from(pay.iz);
            let reach = f64::from(pay.range) + f64::from(radius);
            if reach * reach > dz * dz + dx * dx {
                kept.push(pay.light);
            }
        }
        kept.retain(|&i| self.light(i).affects_point(pos, radius));
        kept
    }

    /// `StarSysApplyObjectLighting(pos, radius, camera, nebula, t, flag)`
    /// without a nebula: with `LIGHTING` off a white ambient and no lights;
    /// otherwise the system's ambient plus the `AMBIENT` option, then the
    /// nearby lights applied (`EngineLightApplyList`: each made ready for the
    /// point, the lit ones linked, the ambient lights' shares added to the
    /// ambient). `now` is the client's elapsed time (the colour curves).
    pub fn object_lighting(
        &mut self,
        pos: [f32; 3],
        radius: f32,
        flag: bool,
        base_ambient: [u8; 3],
        options: LightingOptions,
        now: f32,
    ) -> ModelLighting {
        self.object_lighting_in(pos, radius, flag, base_ambient, options, now, None)
    }

    /// [`SceneLights::object_lighting`] for an object in a nebula
    /// (`StarSysApplyObjectLighting`'s nebula and depth): the ambient
    /// (the system's plus the option) lerped toward the nebula's
    /// `[NebulaLight]` ambient by the object's depth, per channel
    /// `(nebula - work) * depth + work + 0.5` truncated, the low byte kept;
    /// and the nebula's fog over the object.
    #[allow(clippy::too_many_arguments)]
    pub fn object_lighting_in(
        &mut self,
        pos: [f32; 3],
        radius: f32,
        flag: bool,
        base_ambient: [u8; 3],
        options: LightingOptions,
        now: f32,
        nebula: Option<&ObjectNebula>,
    ) -> ModelLighting {
        if !options.lighting {
            return ModelLighting {
                ambient: ambient_bytes([0xff; 3]),
                lights: Vec::new(),
                fog: None,
                unlit: false,
            };
        }
        let mut work = base_ambient
            .map(|c| u8::try_from((i32::from(c) + options.ambient).min(0xff)).unwrap_or(0));
        if let Some(ObjectNebula {
            ambient: Some(src),
            depth,
            ..
        }) = nebula
        {
            for (w, s) in work.iter_mut().zip(src) {
                let diff = i32::from(*s) - i32::from(*w);
                let v = f64::from(diff) * f64::from(*depth) + f64::from(*w) + 0.5;
                let [low, ..] = neuron_core::num::trunc_to_i32(v).to_le_bytes();
                *w = low;
            }
        }
        let mut ambient = ambient_fractions(ambient_bytes(work));
        let mut lights = Vec::new();
        for index in self.nearby(pos, radius, flag) {
            let near = self.light_mut(index).apply_nearby(pos, &mut ambient, now);
            if near.lit {
                lights.push((LIGHT_KEY_BASE + index as u64, near.data));
            }
        }
        ModelLighting {
            ambient: pack_ambient(ambient),
            lights,
            fog: nebula.and_then(|n| n.fog),
            unlit: false,
        }
    }

    /// `FClientShipGameobj::Slot184`'s jump arm: the player's ship at `pos`
    /// while its jump is in the tunnel. No light of the system reaches it:
    /// the registered list is cleared, `AMBIENT` is the jump effect's
    /// (`EngineLightSetAmbientRgbBytes`), and the tunnel's light, moved to
    /// the ship, is the only one applied (`EngineLightApplyList`, which
    /// draws unlit with the `LIGHTING` option off).
    ///
    /// Without a jump effect's ambient the reference leaves `AMBIENT` as
    /// the last draw set it; `base_ambient` stands for that here.
    #[must_use]
    pub fn tunnel_lighting(
        tunnel: &TunnelLighting,
        pos: [f32; 3],
        base_ambient: [u8; 3],
        options: LightingOptions,
        now: f32,
    ) -> ModelLighting {
        if !options.lighting {
            return ModelLighting {
                ambient: ambient_bytes([0xff; 3]),
                lights: Vec::new(),
                fog: None,
                unlit: false,
            };
        }
        let packed = ambient_bytes(tunnel.ambient.unwrap_or(base_ambient));
        let Some((direction, colour)) = tunnel.light else {
            return ModelLighting {
                ambient: packed,
                lights: Vec::new(),
                fog: None,
                unlit: false,
            };
        };
        // The tunnel's draw, which comes before the ship's, has switched it
        // on.
        let mut light = tunnel_light(direction, colour, pos);
        let mut ambient = ambient_fractions(packed);
        let near = light.apply_nearby(pos, &mut ambient, now);
        ModelLighting {
            ambient: pack_ambient(ambient),
            lights: near
                .lit
                .then_some((TUNNEL_LIGHT_KEY, near.data))
                .into_iter()
                .collect(),
            fog: None,
            unlit: false,
        }
    }

    /// `BillboardComputeLighting`'s lights (D1724): the directional ones of
    /// `SpaceCollectNearbyLights(16, pos, 100, 0)`, in its order, each as
    /// `EngineLightSample` gives it; a disabled light repeats the previous
    /// one's direction and colour (zero before the first), as the
    /// reference's uninitialised locals do.
    #[must_use]
    pub fn billboard_lights(
        &self,
        pos: [f32; 3],
        now: f32,
    ) -> Vec<crate::environment::billboard_draw::LightSample> {
        let mut out = Vec::new();
        let (mut dir, mut color) = ([0.0; 3], [0.0; 3]);
        for index in self.nearby_max(pos, 100.0, false, 16) {
            let light = self.light(index);
            if light.kind != neuron_client::engine::light::LIGHT_DIRECTIONAL {
                continue;
            }
            let mut ambient = [0.0; 3];
            if let Some((d, c)) = light.sample(pos, &mut ambient, now) {
                (dir, color) = (d, c);
            }
            out.push(crate::environment::billboard_draw::LightSample {
                direction: dir,
                ambient,
                color,
            });
        }
        out
    }

    /// `BandBakeLighting`'s lights (D1724): `None` when
    /// `SpaceCollectNearbyLights(16, pos, 100, 0)` finds none; otherwise
    /// `ambient` with the directional ones that `EngineLightSample` takes,
    /// at most four, each direction made unit length.
    #[must_use]
    pub fn band_lights(
        &self,
        pos: [f32; 3],
        ambient: [u8; 3],
        now: f32,
    ) -> Option<crate::environment::band::BandLights> {
        let near = self.nearby_max(pos, 100.0, false, 16);
        if near.is_empty() {
            return None;
        }
        let mut lights = Vec::new();
        for index in near {
            if lights.len() >= 4 {
                break;
            }
            let light = self.light(index);
            if light.kind != neuron_client::engine::light::LIGHT_DIRECTIONAL {
                continue;
            }
            let mut amb = [0.0; 3];
            let Some((mut dir, color)) = light.sample(pos, &mut amb, now) else {
                continue;
            };
            let len_sq = (f64::from(dir[0]) * f64::from(dir[0])
                + f64::from(dir[1]) * f64::from(dir[1])
                + f64::from(dir[2]) * f64::from(dir[2])) as f32;
            if len_sq > 0.0 {
                // `1.0f / sqrtf(LenSq)`: the root returned as a float.
                let root = f64::from(len_sq).sqrt() as f32;
                let inv = (1.0 / f64::from(root)) as f32;
                dir = dir.map(|c| (f64::from(c) * f64::from(inv)) as f32);
            }
            lights.push((dir, color));
        }
        Some(crate::environment::band::BandLights { ambient, lights })
    }

    /// A light of the list by its index: the system's, then the game
    /// lights.
    fn light(&self, index: usize) -> &EngineLight {
        match index.checked_sub(self.lights.len()) {
            Some(game) => &self.game[game],
            None => &self.lights[index],
        }
    }

    fn light_mut(&mut self, index: usize) -> &mut EngineLight {
        match index.checked_sub(self.lights.len()) {
            Some(game) => &mut self.game[game],
            None => &mut self.lights[index],
        }
    }

    /// `GameLightLeaveSystem` / `LightGridReset`: the lights gone.
    pub fn clear(&mut self) {
        self.lights.clear();
        self.game.clear();
        self.grid = LightGrid::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYSTEM: &[u8] = b"[LightSource]\nnickname = System_LIGHT\npos = 642, 0, 198\n\
color = 255, 255, 255\nrange = 120000\ntype = DIRECTIONAL\natten_curve = DYNAMIC_DIRECTION\n\
[LightSource]\nnickname = Light_Station\npos = -33520, 0, -30946\ncolor = 184, 194, 218\n\
range = 8000\ntype = POINT\nattenuation = 1, 0, 2.49999999e-07\n";

    fn lights() -> SceneLights {
        let mut graphs = GraphLibrary::default();
        graphs.load(
            b"igraph.ini",
            b"[IGraph]\nnickname = DYNAMIC_DIRECTION\ntype = FLOAT\npoint = 0, 1\npoint = 5, 0\n"
                .to_vec(),
        );
        let file = StarSystemFile::read(b"sys.ini", SYSTEM.to_vec()).expect("system file");
        let mut lights = SceneLights::default();
        lights.load(&file, b"sys.ini", &mut graphs);
        assert!(graphs.reports.is_empty(), "{:?}", graphs.reports);
        lights.rebuild_grid();
        lights
    }

    const ON: LightingOptions = LightingOptions {
        lighting: true,
        ambient: 0,
        effects: false,
    };

    #[test]
    fn the_game_lights_follow_the_systems_in_the_grid() {
        let mut lights = lights();
        let mut effects = crate::game_light::GameLights::default();
        effects.create_point([5010.0, 0.0, 5000.0], [255, 128, 0], 60.0);
        lights.game = effects.enabled_lights();
        lights.rebuild_grid();
        // The effect's light is the third of the list, after the sun's.
        assert_eq!(lights.nearby([5000.0, 0.0, 5000.0], 100.0, true), [0, 2]);
        let lit = lights.object_lighting([5000.0, 0.0, 5000.0], 100.0, true, [30, 50, 80], ON, 0.0);
        assert_eq!(lit.lights.len(), 2);
        assert_eq!(lit.lights[1].0, LIGHT_KEY_BASE + 2);
        // Gone from the list, gone from the grid.
        lights.game.clear();
        lights.rebuild_grid();
        assert_eq!(lights.nearby([5000.0, 0.0, 5000.0], 100.0, true), [0]);
    }

    /// `FClientShipGameobj::Slot184` in the tunnel: the jump effect's
    /// ambient without the option's, and the tunnel's directional light
    /// alone, white-blue as its flicker left it.
    #[test]
    fn the_tunnel_lights_the_ship_with_its_own_light() {
        let tunnel = TunnelLighting {
            ambient: Some([10, 20, 30]),
            light: Some(([0.0, -0.6, 0.8], [102, 102, 128])),
        };
        let bright = LightingOptions {
            lighting: true,
            ambient: 200,
            effects: false,
        };
        let at = [7.0, 8.0, 9.0];
        let lit = SceneLights::tunnel_lighting(&tunnel, at, [30, 50, 80], bright, 0.0);
        assert_eq!(lit.ambient, ambient_bytes([10, 20, 30]));
        assert_eq!(lit.fog, None);
        let [(TUNNEL_LIGHT_KEY, light)] = lit.lights[..] else {
            panic!("the tunnel's light alone: {:?}", lit.lights);
        };
        let mut expected = EngineLight::new(-1);
        expected.set_type(neuron_client::engine::light::LIGHT_DIRECTIONAL, false);
        expected.set_color_bytes([102, 102, 128]);
        expected.d3d.range = 500_000.0;
        expected.set_direction([0.0, -0.6, 0.8]);
        assert_eq!(light, expected.light_data());

        // No light: the ambient alone. No ambient: what was there.
        let dark = TunnelLighting {
            light: None,
            ..tunnel
        };
        let lit = SceneLights::tunnel_lighting(&dark, at, [30, 50, 80], bright, 0.0);
        assert_eq!(
            (lit.ambient, lit.lights.len()),
            (ambient_bytes([10, 20, 30]), 0)
        );
        let none = TunnelLighting::default();
        let lit = SceneLights::tunnel_lighting(&none, at, [30, 50, 80], bright, 0.0);
        assert_eq!(lit.ambient, ambient_bytes([30, 50, 80]));

        // `LIGHTING` off: unlit.
        let off = LightingOptions {
            lighting: false,
            ambient: 0,
            effects: false,
        };
        let lit = SceneLights::tunnel_lighting(&tunnel, at, [30, 50, 80], off, 0.0);
        assert_eq!(
            (lit.ambient, lit.lights.len()),
            (ambient_bytes([0xff; 3]), 0)
        );
    }

    #[test]
    fn the_system_lights_light_what_they_reach() {
        let mut lights = lights();
        assert_eq!(lights.lights.len(), 2);
        // Near the station both lights reach: the sun's (larger range) first.
        assert_eq!(
            lights.nearby([-33000.0, 0.0, -30000.0], 100.0, true),
            [0, 1]
        );
        // Far from the station only the sun's.
        assert_eq!(lights.nearby([5000.0, 0.0, 5000.0], 100.0, true), [0]);
        let lit = lights.object_lighting([5000.0, 0.0, 5000.0], 100.0, true, [30, 50, 80], ON, 0.0);
        assert_eq!(lit.ambient, 0xff1e_3250);
        assert_eq!(lit.lights.len(), 1);
        assert_eq!(lit.lights[0].0, LIGHT_KEY_BASE);
    }

    /// `StarSysApplyObjectLighting` in a nebula: the ambient lerped toward
    /// the nebula's by the object's depth (each channel's
    /// `(nebula - work) * depth + work + 0.5`, truncated), then lit as
    /// outside, and the nebula's fog carried to the model.
    #[test]
    fn a_nebula_lerps_the_ambient_and_fogs_the_object() {
        let fog = neuron_client::engine::light::ModelFog {
            color: 0xff10_2030,
            start: 5.0,
            end: 50.0,
        };
        let nebula = ObjectNebula {
            ambient: Some([130, 50, 0]),
            depth: 0.5,
            fog: Some(fog),
        };
        let at = [5000.0, 0.0, 5000.0];
        let lit =
            lights().object_lighting_in(at, 100.0, true, [30, 50, 80], ON, 0.0, Some(&nebula));
        // 30 -> 80.5, 50 -> 50.5, 80 -> 40.5: as outside with 80, 50, 40.
        let plain = lights().object_lighting(at, 100.0, true, [80, 50, 40], ON, 0.0);
        assert_eq!(lit.ambient, plain.ambient);
        assert_eq!(lit.lights, plain.lights);
        assert_eq!(lit.fog, Some(fog));
        assert_eq!(plain.fog, None);
        // Without the nebula's ambient the ambient stays; the fog applies.
        let bare = ObjectNebula {
            ambient: None,
            ..nebula
        };
        let lit = lights().object_lighting_in(at, 100.0, true, [80, 50, 40], ON, 0.0, Some(&bare));
        assert_eq!(lit.ambient, plain.ambient);
        assert_eq!(lit.fog, Some(fog));
    }

    #[test]
    fn lighting_off_draws_white() {
        let mut lights = lights();
        let off = LightingOptions {
            lighting: false,
            ambient: 0,
            effects: false,
        };
        let lit = lights.object_lighting([0.0; 3], 10.0, true, [30, 50, 80], off, 0.0);
        assert_eq!(lit.ambient, 0xffff_ffff);
        assert!(lit.lights.is_empty());
    }

    #[test]
    fn the_ambient_option_brightens_and_clamps() {
        let mut lights = lights();
        let opt = LightingOptions {
            lighting: true,
            ambient: 200,
            effects: false,
        };
        let lit = lights.object_lighting([5000.0, 0.0, 5000.0], 1.0, true, [30, 50, 80], opt, 0.0);
        assert_eq!(lit.ambient, 0xffe6_faff);
    }
}
