//! The navigation map's system view (PT22's second part, D1170): the map
//! meshes (`LoadMapResources`), the system's items (`AddItem`,
//! `BuildSystemItems`), the player's and the waypoints' markers
//! (`AddPlayerMarker`, `PlayerMapPosition`, `CachedBasePosition`,
//! `RefreshWaypointItems`' marker part), their places in the frame
//! (`PlaceItems`), the map's camera (`Update`'s `ScreenRect`) and the
//! map block of `Draw` (the map mesh and the markers).
//!
//! Not here (D1170): the universe view, the transitions, the drag and the
//! zoom, the hover tips, the trade lanes, zones, terrain and route bands,
//! the labels (PT22's third part), the legend and the group markers.

use neuron_client::ui::camera::Camera;
use neuron_client::ui::control::ControlMesh;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, MeshPass, Ui, WindowFov, WindowView};
use neuron_core::math::{Matrix, Transform, Vector, scale};

use super::NavMapInput;

/// `kNavMapSpaceObjectsDir`: where `AddItem` finds an item's mesh.
const SPACE_OBJECTS_DIR: &[u8] = b"Interface\\NeuroNet\\NavMap\\NewNavMap\\SpaceObjects\\";
/// `kNavMapSpaceObjectsMat`: the items' material file.
const SPACE_OBJECTS_MAT: &[u8] =
    b"Interface\\NeuroNet\\NavMap\\NewNavMap\\SpaceObjects\\spaceobjects.mat";
/// The zoomed map (`LoadMapResources`' first two meshes).
const ZOOMED_MAP: &[u8] = b"Interface\\NeuroNet\\NavMap\\NewNavMap\\zoomedmap_liberty.3db";
/// The universe view's map.
const PRETTY_MAP: &[u8] = b"Interface\\NeuroNet\\NavMap\\NewNavMap\\NAV_prettymap.3db";
const LEGEND: &[u8] = b"Interface\\NeuroNet\\NavMap\\NewNavMap\\NAV_legend.3db";

/// `kNavMapSystemExtent`: the system view's extents.
const SYSTEM_EXTENT: f32 = 112_000.0;
/// `kNavMapRadToDeg` (not the nearest float to 180 / pi).
const RAD_TO_DEG: f32 = 57.295_776;
/// `kNavMapDegToRad`.
const DEG_TO_RAD: f32 = 0.017_453_292;
const FULL_TURN: f32 = 360.0;
/// `kNavMapSunAlpha`: a sun's alpha.
const SUN_ALPHA: f32 = 0.99;
/// `kNavMapWaypointScale`: the digit meshes' scale.
const WAYPOINT_SCALE: f32 = 0.6;
/// `kNavMapEdge`: where the player's marker is pinned.
const EDGE: f32 = 112_000.0;
/// `kNavMapSystemMeshScale`: the extra size of a sun's mesh.
const SYSTEM_MESH_SCALE: f32 = 1.2;
/// `kNavMapMeshScale`.
const MESH_SCALE: f32 = 60.0;
/// `kNavMapItemDepth`: the items' plane.
const ITEM_DEPTH: f32 = -0.549_999_95;
/// `kNavMapMinDrawSize`: the system view's smallest drawn item.
const MIN_DRAW_SIZE: f32 = 550.0;
/// `kNavMapZoomDrawDist2`: the zoomed view's drawn distance, squared.
const ZOOM_DRAW_DIST2: f32 = 0.3;
/// `kNavMapDigitHalfGap`: a two-digit number's half spacing.
const DIGIT_HALF_GAP: f32 = 0.008;
/// `kNavMapPlainMarkerScale`: a marker without a number.
const PLAIN_MARKER_SCALE: f32 = 0.4;
/// `kNavMapFlatDepth`: the info-card modes' map.
const FLAT_DEPTH: f32 = -0.71;
/// `kNavMapInv255`.
const INV_255: f32 = 0.003_921_569;
/// `G_NavMapGlobal_67203c`: the frame's offset on the screen.
const FRAME_OFFSET: [f32; 2] = [0.005, 0.048];
/// The item meshes' draw flags (`DrawHolder(.., 0x308)`).
const ITEM_FLAGS: u32 = 0x308;
/// The map meshes' draw flags.
const MAP_FLAGS: u32 = 0x300;
/// The waypoint and best-path marker slots (`0x63`).
const MARKER_SLOTS: usize = 0x63;
/// `GetGameOption(0x1b)`: the map markers.
const OPT_MAP_MARKERS: u32 = 0x1b;

/// One map item (`FNavMapItem`).
pub(super) struct Item {
    /// `Kind`: 0 an object or star, 2 the player, 3 a player waypoint, 4 a
    /// best-path stop.
    pub kind: i32,
    /// `Type`: the solar's object type.
    pub item_type: u32,
    /// `Mesh`, `None` once a reload found no file.
    pub mesh: Option<Box<dyn ControlMesh>>,
    pub position: [f32; 3],
    /// `Size`.
    pub size: f32,
    /// `Heading`, in degrees.
    pub heading: f32,
    /// `bShown`.
    pub shown: bool,
    /// `StridName`: the label's name.
    pub strid_name: i32,
    /// `Label`, `LabelWidth`, `bLabelStarred`, `bLabelCrowded`.
    pub label: Option<neuron_client::ui::controls::text_control::FontText>,
    pub label_width: f32,
    pub label_starred: bool,
    pub label_crowded: bool,
    /// `Variant`: a marker's number (0 none, -1 a stop that is not a
    /// numbered one).
    pub variant: i32,
    /// `Ordinal`.
    pub ordinal: i32,
    /// `System`: the `goto` system's id, 0 for none.
    pub system: u32,
    /// `Id`, `Visit`.
    pub id: u32,
    pub visit: u8,
    /// `IdsInfo`: the infocard.
    pub ids_info: i32,
    /// `RestSize`, `PulsePhase`, `PulseRate`: a star's pulse.
    pub rest_size: f32,
    pub pulse_phase: f32,
    pub pulse_rate: f32,
}

/// A palette word's bytes R, G, B, A.
fn palette_bytes(word: u32) -> [u8; 4] {
    word.to_le_bytes()
}

/// `NavMapByteToUnit`.
fn byte_to_unit(value: u8) -> f32 {
    (f64::from(value) * f64::from(INV_255)) as f32
}

/// `NavMapAlphaByte`: `ftol(alpha * 255)`'s low byte, back to a float.
fn alpha_byte(alpha: f32) -> f32 {
    let whole = neuron_core::num::trunc_to_i32(f64::from(alpha) * 255.0);
    byte_to_unit(whole.to_le_bytes()[0])
}

/// `kNavMapZoomSeconds`: the zoom's length.
pub const ZOOM_SECONDS: f32 = 1.5;
/// `kNavMapZoomedDistance`: the zoomed distance per unit of `MapExtentX`.
const ZOOMED_DISTANCE: f64 = 0.116_279_069_767_441_86;
/// `kNavMapZoomedMeshScale` (5/43 as a float) and `kNavMapFlatMeshScale`.
const ZOOMED_MESH_SCALE: f32 = 0.116_279_066;
const FLAT_MESH_SCALE: f32 = 1.5;

/// `ClientMeshHolderSetColor` (and `NavMapTintFromPalette`): the bytes
/// over 255 into the holder's floats 0, 1, 2 and 4.
fn set_colour(mesh: &dyn ControlMesh, rgba: [u8; 4]) {
    if let Some(floats) = mesh.user_floats() {
        let mut f = floats.get();
        f[0] = byte_to_unit(rgba[0]);
        f[1] = byte_to_unit(rgba[1]);
        f[2] = byte_to_unit(rgba[2]);
        f[4] = byte_to_unit(rgba[3]);
        floats.set(f);
    }
}

/// `NavMapScaleMeshRotation`: the rotation times `factor`.
pub(super) fn scale_rotation(mesh: &mut dyn ControlMesh, factor: f32) {
    let t = mesh.transform();
    mesh.set_transform(Transform::new(scale(&t.rotation, factor), t.translation));
}

/// The mesh at `at`, its rotation's [0] times 1.175 and [4] times 1.5.
fn place_stretched(mesh: &mut dyn ControlMesh, at: Vector) {
    mesh.set_position(at);
    let mut t = mesh.transform();
    t.rotation.m[0][0] = (f64::from(t.rotation.m[0][0]) * 1.175) as f32;
    t.rotation.m[1][1] = (f64::from(t.rotation.m[1][1]) * 1.5) as f32;
    mesh.set_transform(t);
}

/// `ClientMeshLoadFromPath(path, material, 1)` through the interface's
/// loader.
fn load(ui: &mut Ui, path: &[u8], material: &[u8]) -> Option<Box<dyn ControlMesh>> {
    ui.mesh_loader.as_mut()?.load(path, material)
}

/// An item's mesh path: `"...\SpaceObjects\" name ".3db"`.
fn space_object_path(name: &[u8]) -> Vec<u8> {
    [SPACE_OBJECTS_DIR, name, b".3db"].concat()
}

/// `BuildMapZones` (`nn_navmap_build.cpp:256`): three passes over the
/// system's zones (0x8000 without 0x30000; none of 0x38000 but some of
/// 0x7fc0; some of 0x30000), the second pass sorted by `properties &
/// 0x7fc0` ascending (a bubble sort, which a stable sort repeats).
pub fn build_map_zones(zones: &super::NavMapZones) -> Vec<usize> {
    let props = |i: usize| zones.zones[i].property_flags;
    let all = 0..zones.zones.len();
    let mut out: Vec<usize> = all
        .clone()
        .filter(|&i| props(i) & 0x8000 != 0 && props(i) & 0x30000 == 0)
        .collect();
    let mut second: Vec<usize> = all
        .clone()
        .filter(|&i| props(i) & 0x38000 == 0 && props(i) & 0x7fc0 != 0)
        .collect();
    second.sort_by_key(|&i| props(i) & 0x7fc0);
    out.extend(second);
    out.extend(all.filter(|&i| props(i) & 0x30000 != 0));
    out
}

/// What `PlayerMapPosition`'s system view reads of the client.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerPlace {
    /// `GetPlayerLastPositionbaseline`, `GetPlayerLastOrientationbaseline`:
    /// the player's ship as space last left it.
    pub last_position: Vector,
    pub last_orientation: Matrix,
    /// Docked (`IsPlayerDockedbaseline`): `CachedBasePosition` of the
    /// player's base in the player's system (the system object docking
    /// with it, else a mission-created solar's, else zero); `None` in space
    /// or when the base is not in the universe.
    pub base_position: Option<Vector>,
}

/// The map's state (`NeuroNetNavMap`'s map fields).
pub(super) struct MapState {
    /// `bResourcesLoaded`.
    resources_loaded: bool,
    /// `ZoomedMapMesh`, `ZoomedMapMesh2`, `PrettyMapMesh`.
    zoomed: Option<Box<dyn ControlMesh>>,
    zoomed2: Option<Box<dyn ControlMesh>>,
    pretty: Option<Box<dyn ControlMesh>>,
    /// `LegendMesh`, loaded on its first draw.
    legend: Option<Box<dyn ControlMesh>>,
    legend_loaded: bool,
    /// `DigitMeshes`: the waypoint numbers 0 to 9.
    digits: Vec<Option<Box<dyn ControlMesh>>>,
    /// `Items`, in their list's order.
    pub items: Vec<Item>,
    /// `PlayerItem`.
    pub player_item: Option<usize>,
    /// `WaypointItems`, `BestPathItems`.
    pub waypoint_items: Vec<Option<usize>>,
    pub best_path_items: Vec<Option<usize>>,
    /// `MapExtentX`, `MapExtentZ`, `SystemScale`, `ZoomScale`.
    pub map_extent_x: f32,
    pub map_extent_z: f32,
    pub system_scale: f32,
    pub zoom_scale: f32,
    /// `PanOffset`.
    pub pan_offset: [f32; 3],
    /// `MeshPosition`.
    mesh_position: [f32; 3],
    /// `Field_0x828`: where the zoomed view's mesh sits before the pan.
    zoomed_position: [f32; 3],
    /// `TransitionView`, `TransitionTime`, `TransitionDuration`,
    /// `TransitionStart`, `TransitionDelta`, `TransitionEase` and
    /// `ZoomDistance`: the zoom's run.
    pub transition_view: i32,
    pub transition_time: f32,
    pub transition_duration: f32,
    pub transition_start: [f32; 3],
    pub transition_delta: [f32; 3],
    pub transition_ease: f32,
    pub zoom_distance: f32,
    /// `MapOrigin`, `MapSize` and the corners `Update` derives.
    map_origin: [f32; 3],
    map_size: [f32; 3],
    map_corner0: [f32; 3],
    map_corner2: [f32; 3],
    /// `ScreenRectMin`, `ScreenRectSize`.
    pub screen_rect_min: [f32; 3],
    pub screen_rect_size: [f32; 3],
    /// The map's own camera (`Camera`, set by `Update`): `None` until the
    /// first update.
    pub view: Option<WindowView>,
    /// `SolarTypeMask`.
    solar_type_mask: u32,
    /// `ShipMarkerSize`, `WaypointMarkerSize`.
    ship_marker_size: f32,
    waypoint_marker_size: f32,
    /// `bItemClamped`.
    item_clamped: bool,
    /// `BlinkTimer`, `bBlink`.
    blink_timer: f32,
    pub blink: bool,
    /// `LaneSegments`: the trade lanes' links, scaled.
    lane_segments: Vec<([f32; 3], [f32; 3])>,
    /// `TradeLaneFrame`, `TradeLaneFrameTimer`.
    lane_frame: i32,
    lane_frame_timer: f32,
    /// The shapes of `NavMapTextures.ini`, once loaded.
    shapes: Option<neuron_client::ui::shape::ShapeDb>,
    /// `LabelRects`: the spots the labels took this frame.
    label_rects: Vec<labels::LabelRect>,
    /// `Field_0x3c8`'s z: the window's depth, the labels'.
    pub label_depth: f32,
    /// What the zones' shading reads this frame (set by the window), and
    /// its cache.
    pub zone_shade: Option<shading::ShadeInput>,
    /// What the route lines read this frame (set by the window).
    pub route_input: routes::RouteInput,
    shade: shading::ShadeCache,
    /// The terrain patches' cache (`TerrainVertices` and the rest).
    terrain: terrain::TerrainCache,
    /// `bPathChanged`: a best-path marker was made or moved since the
    /// window last looked (`RefreshMissionZones` follows).
    pub path_changed: bool,
    /// `GroupMarkerMesh`, loaded at its first draw.
    group_marker: Option<Box<dyn ControlMesh>>,
    /// The members of the player's group in the open system.
    pub group: Vec<super::GroupMember>,
    /// `MapZones`: the open system's zones the map draws (indices into
    /// [`NavMapInput::zones`]), in `BuildMapZones`' order.
    pub map_zones: Vec<usize>,
    /// `JumpLinks`: the universe view's links between stars.
    pub jump_links: Vec<universe::JumpLink>,
    /// `PulseTimer`, `PulseIndex`: the star that pulses next.
    pulse_timer: f32,
    pulse_index: i32,
    /// The map's `rand()` (the reference's is the client's).
    rng: neuron_core::rng::CrtRand,
}

impl Default for MapState {
    /// The constructor's values (`nn_navmap.cpp:159-260`).
    fn default() -> Self {
        Self {
            resources_loaded: false,
            zoomed: None,
            zoomed2: None,
            pretty: None,
            legend: None,
            legend_loaded: false,
            digits: Vec::new(),
            items: Vec::new(),
            player_item: None,
            waypoint_items: vec![None; MARKER_SLOTS],
            best_path_items: vec![None; MARKER_SLOTS],
            map_extent_x: SYSTEM_EXTENT,
            map_extent_z: SYSTEM_EXTENT,
            system_scale: 1.0,
            zoom_scale: 1.0,
            pan_offset: [0.0; 3],
            mesh_position: [0.0, 0.0, -0.71],
            zoomed_position: [0.0, 0.0, -0.55],
            transition_view: 0,
            transition_time: 0.0,
            transition_duration: 0.0,
            transition_start: [0.0; 3],
            transition_delta: [0.0; 3],
            transition_ease: 0.0,
            zoom_distance: 0.0,
            map_origin: [-0.234, -0.234, 0.0],
            map_size: [0.468, 0.468, 0.0],
            map_corner0: [0.0; 3],
            map_corner2: [0.0; 3],
            screen_rect_min: [0.0; 3],
            screen_rect_size: [1.0, 1.0, 0.0],
            view: None,
            solar_type_mask: 0x2020_bdff,
            ship_marker_size: 5000.0,
            waypoint_marker_size: 4500.0,
            item_clamped: false,
            blink_timer: 0.0,
            blink: false,
            lane_segments: Vec::new(),
            lane_frame: 0,
            lane_frame_timer: 0.0,
            shapes: None,
            label_rects: Vec::new(),
            label_depth: 0.0,
            zone_shade: None,
            route_input: routes::RouteInput::default(),
            path_changed: false,
            group_marker: None,
            group: Vec::new(),
            shade: shading::ShadeCache::default(),
            terrain: terrain::TerrainCache::default(),
            map_zones: Vec::new(),
            jump_links: Vec::new(),
            pulse_timer: 0.0,
            pulse_index: 0,
            rng: neuron_core::rng::CrtRand::default(),
        }
    }
}

impl std::fmt::Debug for MapState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapState")
            .field("items", &self.items.len())
            .field("player_item", &self.player_item)
            .field("system_scale", &self.system_scale)
            .field("view", &self.view)
            .finish_non_exhaustive()
    }
}

/// The double sum the reference stores as a float.
fn add(a: f32, b: f32) -> f32 {
    (f64::from(a) + f64::from(b)) as f32
}

impl MapState {
    /// The map's `rand()` draws from the client thread's CRT state.
    pub(super) fn link_rand(&mut self, shared: &neuron_core::rng::SharedCrtState) {
        self.rng.link(shared);
    }

    /// `ZoomToClick`'s run (`nn_navmap_view.cpp:237`, without the object
    /// tools and the sound, which are the window's): the pan that puts the
    /// click (`ClickU`, `ClickV`, fractions of the map) at the centre less
    /// the current pan, a 1.5 s run to view 2 from the current pan, the
    /// distance from `MapExtentX / ZoomScale` to `MapExtentX` times 5/43.
    pub fn zoom_to_click(&mut self, click_u: f32, click_v: f32) {
        let half_x = f64::from(self.map_size[0]) * 0.5;
        let half_y = f64::from(self.map_size[1]) * 0.5;
        let mut delta = [0.0f32; 3];
        delta[0] = (half_x - f64::from(click_u) * f64::from(self.map_size[0])) as f32;
        delta[1] = (half_y - (1.0 - f64::from(click_v)) * f64::from(self.map_size[1])) as f32;
        for (d, p) in delta.iter_mut().zip(self.pan_offset) {
            *d = (f64::from(*d) - f64::from(p)) as f32;
        }
        self.transition_time = 0.0;
        self.transition_start = self.pan_offset;
        self.transition_view = 2;
        self.transition_duration = ZOOM_SECONDS;
        let distance = f64::from(self.map_extent_x) / f64::from(self.zoom_scale);
        delta[2] = (f64::from(self.map_extent_x) * ZOOMED_DISTANCE - distance) as f32;
        self.transition_delta = delta;
        self.zoom_distance = distance as f32;
    }

    /// The zoom's step at the ease (`Update`'s zoom branch,
    /// `nn_navmap_update.cpp:1832-1864`): the pan the eased delta from the
    /// start, the zoom `MapExtentX` over the eased distance, and the two
    /// meshes of the views it runs between placed and faded.
    pub fn zoom_step(&mut self, ease: f32, view_mode: i32) {
        let mut pan = self
            .transition_delta
            .map(|d| (f64::from(ease) * f64::from(d)) as f32);
        let distance = f64::from(self.zoom_distance) + f64::from(pan[2]);
        pan[2] = 0.0;
        self.zoom_scale = (f64::from(self.map_extent_x) / distance) as f32;
        for (p, s) in pan.iter_mut().zip(self.transition_start) {
            *p = (f64::from(*p) + f64::from(s)) as f32;
        }
        self.pan_offset = pan;
        if self.transition_view != 0 {
            if view_mode == 2 {
                self.set_map_mesh_transform(view_mode, (1.0 - f64::from(ease)) as f32);
                self.set_map_mesh_transform(self.transition_view, ease);
            } else if view_mode == 1 {
                self.set_map_mesh_transform(self.transition_view, ease);
                self.set_map_mesh_transform(view_mode, 1.0);
            }
        }
    }

    /// The end of a zoom: both zoomed map meshes opaque white.
    pub fn zoom_meshes_opaque(&mut self) {
        for mesh in [self.zoomed.as_deref(), self.zoomed2.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Some(floats) = mesh.user_floats() {
                let mut f = floats.get();
                f[0] = 1.0;
                f[1] = 1.0;
                f[2] = 1.0;
                f[4] = 1.0;
                floats.set(f);
            }
        }
    }

    /// `SetMapMeshTransform(view, alpha)`: view 2's zoomed mesh at
    /// `Field_0x828` plus the pan times the zoom, scaled by the zoom times
    /// 5/43; any other view's flat mesh at `MeshPosition` plus the scaled
    /// pan, scaled by the zoom times 1.5; white, the alpha through a byte.
    pub fn set_map_mesh_transform(&mut self, view: i32, alpha: f32) {
        let zoom = f64::from(self.zoom_scale);
        let pan_x = f64::from(self.pan_offset[0]) * zoom;
        let pan_y = f64::from(self.pan_offset[1]) * zoom;
        let (mesh, base, scale) = if view == 2 {
            (
                self.zoomed2.as_deref_mut(),
                self.zoomed_position,
                (zoom * f64::from(ZOOMED_MESH_SCALE)) as f32,
            )
        } else {
            (
                self.zoomed.as_deref_mut(),
                self.mesh_position,
                (zoom * f64::from(FLAT_MESH_SCALE)) as f32,
            )
        };
        let Some(mesh) = mesh else {
            return;
        };
        let mut t = mesh.transform();
        t.rotation.m[0][0] = scale;
        t.rotation.m[1][1] = scale;
        t.translation = Vector::new(
            (f64::from(base[0]) + pan_x) as f32,
            (f64::from(base[1]) + pan_y) as f32,
            base[2],
        );
        mesh.set_transform(t);
        if let Some(floats) = mesh.user_floats() {
            let mut f = floats.get();
            f[0] = 1.0;
            f[1] = 1.0;
            f[2] = 1.0;
            f[4] = alpha_byte(alpha);
            floats.set(f);
        }
    }

    /// `LoadMapResources`: the zoomed map twice and the universe's map,
    /// placed at `MeshPosition`, the first with its rotation times 1.5,
    /// the universe's with [0] times 1.175 and [4] times 1.5. The shapes
    /// of `NavMapTextures.ini` (the terrain, the route band and the trade
    /// lanes) are the follow-ups'.
    pub fn load_resources(&mut self, ui: &mut Ui) {
        if self.resources_loaded {
            return;
        }
        self.resources_loaded = true;
        let at = Vector::new(
            self.mesh_position[0],
            self.mesh_position[1],
            self.mesh_position[2],
        );
        self.zoomed = load(ui, ZOOMED_MAP, b"");
        self.zoomed2 = load(ui, ZOOMED_MAP, b"");
        self.pretty = load(ui, PRETTY_MAP, b"");
        if let Some(mesh) = self.zoomed.as_deref_mut() {
            mesh.set_position(at);
            let t = mesh.transform();
            let rotation = Matrix::from_rows(
                t.rotation
                    .m
                    .map(|row| row.map(|v| (f64::from(v) * f64::from(1.5f32)) as f32)),
            );
            mesh.set_transform(Transform::new(rotation, t.translation));
        }
        if let Some(mesh) = self.zoomed2.as_deref_mut() {
            mesh.set_position(at);
        }
        if let Some(mesh) = self.pretty.as_deref_mut() {
            place_stretched(mesh, at);
        }
    }

    /// `AddItem`: the item with its mesh `"...\SpaceObjects\" name
    /// ".3db"`, none when the file gives none.
    #[allow(clippy::too_many_arguments)]
    fn add_item(
        &mut self,
        ui: &mut Ui,
        kind: i32,
        item_type: u32,
        position: [f32; 3],
        size: f32,
        mesh_name: &[u8],
        strid_name: i32,
        heading: f32,
        id: u32,
        visit: u8,
    ) -> Option<usize> {
        let mesh = load(ui, &space_object_path(mesh_name), SPACE_OBJECTS_MAT)?;
        self.items.push(Item {
            kind,
            item_type,
            mesh: Some(mesh),
            position,
            size,
            heading,
            shown: true,
            strid_name,
            label: None,
            label_width: 0.0,
            label_starred: false,
            label_crowded: false,
            variant: 0,
            ordinal: 0,
            system: 0,
            id,
            visit,
            ids_info: 0,
            rest_size: size,
            pulse_phase: 0.0,
            pulse_rate: 0.0,
        });
        Some(self.items.len() - 1)
    }

    /// `BuildSystemItems`' items: the extents, the system's `NavMapScale`
    /// and an item for each object with a solar archetype whose type the
    /// mask lets through (a trade-lane ring between two others is typed 0),
    /// at its scaled position, with its radius, its companion's shape, its
    /// names, its heading (moons and planets face the system's centre), its
    /// id and its visit byte; a sun's alpha is 0.99. None for no system or
    /// a hidden one (`hidden`: the open system is one of the four the map
    /// never names). The rings' lanes and the zones are the follow-ups'.
    pub fn build_system_items(&mut self, ui: &mut Ui, input: &NavMapInput, hidden: bool) {
        self.map_extent_x = SYSTEM_EXTENT;
        self.map_extent_z = SYSTEM_EXTENT;
        let Some(system) = input.system.clone() else {
            return;
        };
        self.system_scale = system.nav_map_scale;
        if hidden {
            return;
        }
        for object in &system.objects {
            let mut item_type = object.object_type;
            if item_type & 0x80 != 0 && !object.prev_ring.is_empty() && !object.next_ring.is_empty()
            {
                item_type = 0;
            }
            if self.solar_type_mask & item_type == 0 || item_type == 0x2000_0000 {
                continue;
            }
            let mut heading = 0.0f32;
            if item_type & 3 != 0 {
                let a = -f64::from(object.pos.x);
                let b = -f64::from(object.pos.z);
                let length = (b * b + a * a).sqrt();
                if length > 0.0 {
                    let inv = 1.0 / length;
                    let cos = (inv * a) as f32;
                    let sin = (inv * b) as f32;
                    heading = (f64::from(cos).acos() * f64::from(RAD_TO_DEG)) as f32;
                    if sin > 0.0 {
                        heading = (f64::from(FULL_TURN) - f64::from(heading)) as f32;
                    }
                }
            }
            let s = f64::from(self.system_scale);
            let position = [
                (f64::from(object.pos.x) * s) as f32,
                (f64::from(object.pos.y) * s) as f32,
                (s * f64::from(object.pos.z)) as f32,
            ];
            let Some(index) = self.add_item(
                ui,
                0,
                item_type,
                position,
                object.solar_radius,
                &object.shape_name,
                object.ids_name,
                heading,
                object.id,
                object.visit,
            ) else {
                continue;
            };
            let item = &mut self.items[index];
            item.ids_info = object.ids_info;
            if item_type & 4 != 0
                && let Some(floats) = item.mesh.as_deref().and_then(|m| m.user_floats())
            {
                let mut f = floats.get();
                f[4] = SUN_ALPHA;
                floats.set(f);
            }
            if object.goto != 0 {
                item.system = object.goto;
            }
        }
        // `BuildLaneSegments`, `BuildMapZones`, then `HasVisitedContent`:
        // no lanes until an object that is neither a ring nor a sun, or a
        // map zone, is visited (the visit map's flags or its own byte,
        // bit 0).
        self.lane_segments = lanes::lane_segments(&system, self.system_scale);
        let zones = input.zones.as_deref().filter(|z| z.system == system.system);
        self.map_zones = zones.map(build_map_zones).unwrap_or_default();
        let visited = system
            .objects
            .iter()
            .zip(input.object_visits.iter().chain(std::iter::repeat(&0)))
            .any(|(o, &v)| o.object_type & 0x84 == 0 && (v | o.visit) & 1 != 0)
            || zones.is_some_and(|z| {
                self.map_zones.iter().any(|&i| {
                    (input.zone_visits.get(i).copied().unwrap_or(0) | z.zones[i].visit) & 1 != 0
                })
            });
        if !visited {
            self.lane_segments.clear();
        }
    }

    /// `PlayerMapPosition`'s system view: the player's last position with
    /// no heading docked (at the base's position), else the heading of the
    /// last orientation's third column in degrees wrapped into [0, 360);
    /// scaled by the system's `NavMapScale`.
    pub fn player_map_position(&self, place: &PlayerPlace) -> ([f32; 3], f32) {
        let mut pos = place.last_position;
        let mut heading = 0.0f32;
        if let Some(base) = place.base_position {
            pos = base;
        } else {
            let m = &place.last_orientation.m;
            let a = f64::from(m[0][2]);
            let b = f64::from(m[2][2]);
            let inv_length = 1.0 / (b * b + a * a).sqrt();
            let x = (a * inv_length) as f32;
            let y = (b * inv_length) as f32;
            let mut h = -f64::from(crate::hud::steer::vector_angle(x, y)) * f64::from(RAD_TO_DEG);
            heading = h as f32;
            if h < 0.0 {
                while h < 0.0 {
                    h += f64::from(FULL_TURN);
                }
                heading = h as f32;
            }
            let mut wrapped = f64::from(heading);
            if wrapped >= f64::from(FULL_TURN) {
                while wrapped >= f64::from(FULL_TURN) {
                    wrapped -= f64::from(FULL_TURN);
                }
                heading = wrapped as f32;
            }
        }
        let s = f64::from(self.system_scale);
        (
            [
                (s * f64::from(pos.x)) as f32,
                (s * f64::from(pos.y)) as f32,
                (s * f64::from(pos.z)) as f32,
            ],
            heading,
        )
    }

    /// `AddPlayerMarker`: the player's marker at `PlayerMapPosition`
    /// (its pulse phase -1; hidden when another system is open), then the
    /// ten digit meshes, tinted with the pulse amber and scaled to 0.6.
    pub fn add_player_marker(
        &mut self,
        ui: &mut Ui,
        input: &NavMapInput,
        place: &PlayerPlace,
        view_mode: i32,
        current_system: u32,
    ) {
        let (pos, mut heading) = self.player_map_position(place);
        if view_mode == 0 {
            // Among the stars `PlayerMapPosition` gives no heading.
            heading = 0.0;
        }
        self.player_item = self.add_item(
            ui,
            2,
            0,
            pos,
            self.ship_marker_size,
            b"NNM_SM_INFO_POSITION",
            0x219a,
            heading,
            0,
            0,
        );
        if let Some(index) = self.player_item {
            self.items[index].pulse_phase = -1.0;
            if view_mode != 0 && current_system != input.player_system {
                self.items[index].shown = false;
            }
        }
        self.digits = (0..10)
            .map(|index| {
                let path = format!("Interface\\NeuroNet\\NavMap\\NewNavMap\\waypoint{index}.3db");
                let mut mesh = load(ui, path.as_bytes(), b"")?;
                set_colour(&*mesh, palette_bytes(palette::AMBER));
                scale_rotation(&mut *mesh, WAYPOINT_SCALE);
                Some(mesh)
            })
            .collect();
    }

    /// A waypoint marker (`AddItem(3 or 4, .., "NAV_waypointdiamond",
    /// 0x219b, ..)`) in the orange of the palette.
    fn add_marker(&mut self, ui: &mut Ui, kind: i32) -> Option<usize> {
        let size =
            (f64::from(self.waypoint_marker_size) + f64::from(self.waypoint_marker_size)) as f32;
        let index = self.add_item(
            ui,
            kind,
            0,
            [0.0; 3],
            size,
            b"NAV_waypointdiamond",
            0x219b,
            0.0,
            0,
            0,
        )?;
        if let Some(mesh) = self.items[index].mesh.as_deref() {
            set_colour(mesh, palette_bytes(palette::ORANGE));
        }
        Some(index)
    }

    /// `RefreshWaypointItems`' markers: one per player waypoint (made on
    /// first use, numbered with its id when first or last) and one per
    /// best-path record (numbered stops of kind 0xa, none for kind 9, -1
    /// else), shown at their scaled positions in the open system and
    /// hidden elsewhere; whether a marker moved. `RefreshMissionZones` on a
    /// changed path is the zones' follow-up.
    pub fn refresh_waypoint_items(
        &mut self,
        ui: &mut Ui,
        input: &NavMapInput,
        current_system: u32,
    ) -> bool {
        let mut moved = false;
        let count = input.waypoints.len().min(MARKER_SLOTS);
        for index in 0..count {
            if self.waypoint_items[index].is_none() {
                if let Some(item) = self.add_marker(ui, 3) {
                    let number = i32::try_from(index + 1).unwrap_or(i32::MAX);
                    let i = &mut self.items[item];
                    i.variant = number;
                    i.ordinal = number;
                    i.shown = true;
                    self.waypoint_items[index] = Some(item);
                } else {
                    continue;
                }
            }
            let Some(item) = self.waypoint_items[index] else {
                continue;
            };
            let record = &input.waypoints[index];
            if record.system != current_system {
                self.items[item].shown = false;
                continue;
            }
            let number = if index > 0 && index + 1 < count {
                0
            } else {
                record.auto_id
            };
            let s = f64::from(self.system_scale);
            let pos = [
                (s * f64::from(record.position.x)) as f32,
                (s * f64::from(record.position.y)) as f32,
                (s * f64::from(record.position.z)) as f32,
            ];
            let i = &mut self.items[item];
            i.shown = true;
            i.ordinal = record.auto_id;
            if i.position != pos || i.variant != number {
                i.position = pos;
                i.variant = number;
                moved = true;
            }
        }
        for slot in &self.waypoint_items[count..] {
            if let Some(item) = *slot {
                self.items[item].shown = false;
            }
        }
        let records = input.route.as_ref().map_or(&[][..], |r| &r.waypoints[..]);
        let path_count = records.len().min(MARKER_SLOTS);
        let mut next_number = 1;
        for index in 0..path_count {
            if self.best_path_items[index].is_none() {
                let Some(item) = self.add_marker(ui, 4) else {
                    continue;
                };
                self.items[item].shown = false;
                self.best_path_items[index] = Some(item);
                self.path_changed = true;
            }
            let Some(item) = self.best_path_items[index] else {
                continue;
            };
            let i = &mut self.items[item];
            i.variant = match records[index].state & 0xf {
                0xa => {
                    next_number += 1;
                    next_number - 1
                }
                9 => 0,
                _ => -1,
            };
            let resolved = input.route_positions.get(index).copied().flatten();
            let Some((pos, system)) = resolved.filter(|&(_, s)| s == current_system) else {
                i.shown = false;
                continue;
            };
            i.shown = true;
            let s = f64::from(self.system_scale);
            let scaled = [
                (f64::from(pos.x) * s) as f32,
                (f64::from(pos.y) * s) as f32,
                (f64::from(pos.z) * s) as f32,
            ];
            let _ = system;
            if i.position != scaled {
                i.position = scaled;
                moved = true;
                self.path_changed = true;
            }
        }
        for slot in &self.best_path_items[path_count..] {
            if let Some(item) = *slot {
                self.items[item].shown = false;
            }
        }
        moved
    }

    /// `PlaceItems`: each item the mask lets through placed in the zoomed
    /// frame on the map's plane, the player's marker pinned to the map's
    /// edge (and its mesh the off-screen arrow while pinned), the rest kept
    /// within the extents; its size (the markers' shrinking with the zoom,
    /// the rest by `SystemScale`, a sun's by 1.2 more), its heading about z,
    /// and the visit map's flags joined to an object's visit byte, whose bit
    /// 0 shows it. During a zoom (`zooming`: a transition that is not a
    /// view switch) the markers' size runs from the start distance's to
    /// the end one's by the ease.
    pub fn place_items(&mut self, ui: &mut Ui, visits: &dyn Fn(u32) -> u8, zooming: bool) {
        let zoom = f64::from(self.zoom_scale);
        let size = self.map_size;
        let zoom_less_1 = (zoom - 1.0) as f32;
        let neg_half_x = (-(f64::from(size[0]) * 0.5)) as f32;
        let neg_half_y = (-(f64::from(size[1]) * 0.5)) as f32;
        let half_z = (f64::from(size[2]) * 0.5) as f32;
        let neg_half_z = -half_z;
        let grow_x = (f64::from(size[0]) * 0.5 * f64::from(zoom_less_1)) as f32;
        let grow_y = f64::from(size[1]) * 0.5 * f64::from(zoom_less_1);
        let grow_z = f64::from(half_z) * f64::from(zoom_less_1);
        let corner_x0 = (f64::from(neg_half_x) - f64::from(grow_x)) as f32;
        let corner_y0 = (f64::from(neg_half_y) - grow_y) as f32;
        let pan_y = (f64::from(self.pan_offset[1]) * zoom) as f32;
        let origin_x = (f64::from(self.pan_offset[0]) * zoom + f64::from(corner_x0)) as f32;
        let origin_y = (f64::from(pan_y) + f64::from(corner_y0)) as f32;
        let _ = (neg_half_z, grow_z);
        let frame_x = (f64::from(size[0]) * zoom) as f32;
        let frame_y = (f64::from(size[1]) * zoom) as f32;
        let (ext_x, ext_z) = (self.map_extent_x, self.map_extent_z);
        for index in 0..self.items.len() {
            let (kind, item_type) = (self.items[index].kind, self.items[index].item_type);
            if (kind == 0 || kind == 1) && self.solar_type_mask & item_type == 0 {
                continue;
            }
            if kind == 2 {
                let was = self.item_clamped;
                self.item_clamped = false;
                let item = &mut self.items[index];
                if item.position[0] > EDGE {
                    item.position[0] = EDGE;
                    self.item_clamped = true;
                    item.heading = 0.0;
                }
                if item.position[0] < -EDGE {
                    item.position[0] = -EDGE;
                    self.item_clamped = true;
                    item.heading = 180.0;
                }
                if item.position[2] > EDGE {
                    item.position[2] = EDGE;
                    self.item_clamped = true;
                    item.heading = 270.0;
                }
                if item.position[2] < -EDGE {
                    item.position[2] = -EDGE;
                    self.item_clamped = true;
                    item.heading = 90.0;
                }
                if was != self.item_clamped {
                    // `NavMapReloadItemMesh`: the holder released, the new
                    // mesh loaded when its file exists.
                    let name: &[u8] = if self.item_clamped {
                        b"NAV_offscreenarrow"
                    } else {
                        b"NNM_SM_INFO_POSITION"
                    };
                    self.items[index].mesh = load(ui, &space_object_path(name), SPACE_OBJECTS_MAT);
                }
            } else {
                let item = &mut self.items[index];
                if item.position[0] > ext_x {
                    item.position[0] = ext_x;
                }
                if -ext_x > item.position[0] {
                    item.position[0] = -ext_x;
                }
                if item.position[2] > ext_z {
                    item.position[2] = ext_z;
                }
                if -ext_z > item.position[2] {
                    item.position[2] = -ext_z;
                }
            }
            let item = &mut self.items[index];
            let twice_ext_z = (f64::from(ext_z) + f64::from(ext_z)) as f32;
            let u = (f64::from(item.position[0]) + f64::from(ext_x))
                / (f64::from(ext_x) + f64::from(ext_x));
            let v = (f64::from(ext_z) + f64::from(item.position[2])) / f64::from(twice_ext_z);
            let place_x = (f64::from(origin_x) + u * f64::from(frame_x)) as f32;
            let place_y = (f64::from(origin_y) + (1.0 - v) * f64::from(frame_y)) as f32;
            let mut size = f64::from(item.size);
            if matches!(kind, 2..=4) {
                if zooming {
                    // During a zoom, from the start distance's size to the
                    // end one's.
                    let ext = f64::from(self.map_extent_x);
                    let half_from = (ext / f64::from(self.zoom_distance) * 0.5).max(1.0);
                    let size_from = size / half_from;
                    let half_to = (ext
                        / (f64::from(self.transition_delta[2]) + f64::from(self.zoom_distance))
                        * 0.5)
                        .max(1.0);
                    size =
                        (size / half_to - size_from) * f64::from(self.transition_ease) + size_from;
                } else {
                    let half = (zoom * 0.5).max(1.0);
                    size /= half;
                }
            } else {
                size *= f64::from(self.system_scale);
            }
            size = size / f64::from(twice_ext_z) * f64::from(frame_x);
            if item.item_type & 4 != 0 {
                size *= f64::from(SYSTEM_MESH_SCALE);
            }
            let mesh_scale = (size * f64::from(MESH_SCALE)) as f32;
            let radians = f64::from(item.heading) * f64::from(DEG_TO_RAD);
            let radians_f = radians as f32;
            let cos = radians.cos();
            let sin = f64::from(radians_f).sin();
            if let Some(mesh) = item.mesh.as_deref_mut() {
                let mut rotation = mesh.transform().rotation;
                rotation.m[0][2] = 0.0;
                rotation.m[1][2] = 0.0;
                rotation.m[2][0] = 0.0;
                rotation.m[2][1] = 0.0;
                rotation.m[2][2] = 1.0;
                rotation.m[0][0] = cos as f32;
                rotation.m[0][1] = (-sin) as f32;
                rotation.m[1][0] = sin as f32;
                rotation.m[1][1] = cos as f32;
                mesh.set_transform(Transform::new(
                    scale(&rotation, mesh_scale),
                    Vector::new(place_x, place_y, ITEM_DEPTH),
                ));
            }
            if item.id != 0 {
                item.visit |= visits(item.id);
                item.shown = item.visit & 1 != 0;
            }
        }
    }

    /// `Update`'s corners and `ScreenRect`: the frame's corners
    /// (`MapCorner0`, `MapCorner2`) with `G_NavMapGlobal_67203c`'s offset
    /// at z -1.25 through the Win3D camera, floored; the map's camera takes
    /// that camera's planes and half field of view and the rectangle as
    /// its viewport.
    pub fn update_camera(&mut self, camera: &Camera) {
        self.map_corner0 = self.map_origin;
        self.map_corner2 = [
            add(self.map_origin[0], self.map_size[0]),
            add(self.map_origin[1], self.map_size[1]),
            add(self.map_origin[2], self.map_size[2]),
        ];
        let near = Vector::new(
            add(FRAME_OFFSET[0], self.map_corner0[0]),
            add(FRAME_OFFSET[1], self.map_corner2[1]),
            -1.25,
        );
        let far = Vector::new(
            add(FRAME_OFFSET[0], self.map_corner2[0]),
            add(FRAME_OFFSET[1], self.map_corner0[1]),
            -1.25,
        );
        // `FSpaceCamera::Project` writes nothing behind the near plane.
        if let Some((x, y, z)) = camera.project(near) {
            self.screen_rect_min = [f64::from(x).floor() as f32, f64::from(y).floor() as f32, z];
        }
        let mut far_point = [0.0f32; 3];
        if let Some((x, y, z)) = camera.project(far) {
            far_point = [f64::from(x).floor() as f32, f64::from(y).floor() as f32, z];
        }
        let min = self.screen_rect_min;
        self.screen_rect_size = [
            (f64::from(far_point[0]) - f64::from(min[0])) as f32,
            (f64::from(far_point[1]) - f64::from(min[1])) as f32,
            (f64::from(far_point[2]) - f64::from(min[2])) as f32,
        ];
        let size = self.screen_rect_size;
        let ftol = |v: f64| neuron_core::num::trunc_to_i32(v);
        let rect = [
            ftol(f64::from(min[0])),
            ftol(f64::from(min[1])),
            ftol(f64::from(size[0]) + f64::from(min[0])),
            ftol(f64::from(size[1]) + f64::from(min[1])),
        ];
        self.view = Some(WindowView {
            rect,
            z_near: camera.z_near,
            z_far: camera.z_far,
            fov: WindowFov::HalfX(camera.half_fov_x_deg),
            eye: None,
        });
    }

    /// `Update`'s blink: the flag toggles once per whole second.
    pub fn advance_blink(&mut self, frame_time: f64) {
        let mut blink = frame_time + f64::from(self.blink_timer);
        self.blink_timer = blink as f32;
        if blink > 1.0 {
            let mut flag = self.blink;
            while blink > 1.0 {
                blink -= 1.0;
                flag = !flag;
            }
            self.blink_timer = blink as f32;
            self.blink = flag;
        }
    }

    /// `Draw`'s map block under the map's camera: in the filter modes other
    /// than 4, 6 and 7 the zoomed map of the view, then (with the map
    /// markers' option) each shown item, the system view leaving out the
    /// small ones and the zoomed view the far ones, the blink hiding the
    /// player's marker and the targeted object, the waypoint markers with
    /// their numbers from the digit meshes (a marker without one at 0.4 of
    /// its size); in modes 4, 6 and 7 the zoomed map flat at -0.71. In a
    /// system the zones' shading, the terrain patches and the trade lanes
    /// come between the map and the markers, and the route lines after
    /// them in both views; the group's markers come last. Mode 4 draws the
    /// legend over the flat map.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn DrawHost,
        filter_mode: i32,
        view_mode: i32,
        transition: bool,
        drawn_once: bool,
        target_id: u32,
    ) {
        let Some(view) = self.view else {
            return;
        };
        host.window_view(Some(view));
        if !matches!(filter_mode, 4 | 6 | 7) {
            // The flat map on the universe view, the zoomed ones in a
            // system and while a zoom heads for them.
            let tv = self.transition_view;
            let meshes = [
                (view_mode == 0).then_some(self.pretty.as_deref()),
                (view_mode == 1 || (tv == 1 && view_mode != 0)).then_some(self.zoomed.as_deref()),
                (view_mode == 2 || tv == 2).then_some(self.zoomed2.as_deref()),
            ];
            for mesh in meshes.into_iter().flatten().flatten() {
                host.submit_mesh(mesh, MeshPass::Render { flags: MAP_FLAGS });
            }
            if view_mode == 0 {
                self.draw_jump_links(host);
            } else {
                self.draw_zone_shading(host, view_mode, transition);
                self.draw_terrain_patches(ui, host, view_mode, transition);
                self.draw_lanes(ui, host);
            }
            self.draw_route_lines(ui, host, view_mode, drawn_once);
            if host.game_option(OPT_MAP_MARKERS) != 0 {
                self.draw_items(host, view_mode, transition, drawn_once, target_id);
            }
            if view_mode != 0 {
                self.draw_group(host, transition);
            }
        } else if let Some(mesh) = self.zoomed.as_deref_mut() {
            let saved = mesh.transform();
            mesh.set_transform(Transform::new(
                Matrix::IDENTITY,
                Vector::new(0.0, 0.0, FLAT_DEPTH),
            ));
            host.submit_mesh(&*mesh, MeshPass::Render { flags: MAP_FLAGS });
            mesh.set_transform(saved);
            if filter_mode == 4 {
                self.draw_legend(ui, host);
            }
        }
        host.window_view(None);
    }

    /// The legend (mode 4), loaded on its first use and placed at
    /// `MeshPosition` with its rotation's [0] times 1.175 and [4] times 1.5
    /// (`nn_navmap_draw.cpp:893-912`).
    fn draw_legend(&mut self, ui: &mut Ui, host: &mut dyn DrawHost) {
        if !self.legend_loaded {
            self.legend_loaded = true;
            self.legend = load(ui, LEGEND, b"");
            let at = Vector::new(
                self.mesh_position[0],
                self.mesh_position[1],
                self.mesh_position[2],
            );
            if let Some(mesh) = self.legend.as_deref_mut() {
                place_stretched(mesh, at);
            }
        }
        if let Some(mesh) = self.legend.as_deref() {
            host.submit_mesh(mesh, MeshPass::Render { flags: MAP_FLAGS });
        }
    }

    fn draw_items(
        &mut self,
        host: &mut dyn DrawHost,
        view_mode: i32,
        transition: bool,
        drawn_once: bool,
        target_id: u32,
    ) {
        let pass = MeshPass::Render { flags: ITEM_FLAGS };
        for index in 0..self.items.len() {
            let item = &self.items[index];
            if !item.shown {
                continue;
            }
            let Some(mesh) = item.mesh.as_deref() else {
                continue;
            };
            if !transition {
                if view_mode == 1 {
                    if f64::from(item.size) * f64::from(self.system_scale)
                        < f64::from(MIN_DRAW_SIZE)
                    {
                        continue;
                    }
                } else if view_mode == 2 {
                    let pos = mesh.position();
                    let dx = f64::from(pos.x) - f64::from(self.pan_offset[0]);
                    let dy = f64::from(pos.y) - f64::from(self.pan_offset[1]);
                    if dy * dy + dx * dx > f64::from(ZOOM_DRAW_DIST2) {
                        continue;
                    }
                }
            }
            if drawn_once {
                if item.kind == 2 && self.blink {
                    continue;
                }
                if item.kind == 0 && self.blink && item.id == target_id {
                    continue;
                }
            }
            let number = item.variant;
            if drawn_once && item.kind == 4 && number == -1 {
                continue;
            }
            if !drawn_once || (item.kind != 3 && item.kind != 4) {
                host.submit_mesh(mesh, pass);
                continue;
            }
            if number == 0 {
                let Some(mesh) = self.items[index].mesh.as_deref_mut() else {
                    continue;
                };
                let saved = mesh.transform();
                mesh.set_transform(Transform::new(
                    scale(&saved.rotation, PLAIN_MARKER_SCALE),
                    saved.translation,
                ));
                host.submit_mesh(&*mesh, pass);
                mesh.set_transform(saved);
                continue;
            }
            host.submit_mesh(mesh, pass);
            let pos = mesh.position();
            if number < 10 {
                self.draw_digit(host, number, pos);
                continue;
            }
            let (tens, ones) = (number / 10, number % 10);
            let left = Vector::new(
                (f64::from(pos.x) - f64::from(DIGIT_HALF_GAP)) as f32,
                pos.y,
                pos.z,
            );
            self.draw_digit(host, tens, left);
            let right = Vector::new(
                (f64::from(pos.x) + f64::from(DIGIT_HALF_GAP)) as f32,
                pos.y,
                pos.z,
            );
            self.draw_digit(host, ones, right);
        }
    }

    /// A digit mesh at `pos` (`SetInstancePosition`, `UpdateInstance`,
    /// `DrawHolder(.., 0x308)`).
    fn draw_digit(&mut self, host: &mut dyn DrawHost, digit: i32, pos: Vector) {
        let Some(Some(mesh)) = usize::try_from(digit)
            .ok()
            .and_then(|d| self.digits.get_mut(d))
        else {
            return;
        };
        mesh.set_position(pos);
        host.submit_mesh(&**mesh, MeshPass::Render { flags: ITEM_FLAGS });
    }
}

mod cursor;
mod group;
mod labels;
mod lanes;
pub mod routes;
pub mod shading;
mod terrain;
mod universe;

#[cfg(test)]
pub(super) mod tests;
