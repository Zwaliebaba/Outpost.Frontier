//! `HUD_Receiver` (`hud_comm.cpp`, the `[Receiver]` section of `hud.ini`):
//! the comm receiver. It owns two comm channels: channel A, with the
//! talking-head window and its caption, fed from the player's inbox, and
//! channel B, which only speaks. Unlike the other HUD windows it is a plain
//! `Win3D` (no `WinControl`, no name, no class name) with one child, the
//! low-detail comm button.
//!
//! The port so far: the constructor (its section, the comm window's keys,
//! the speaker's pose and the fixed window spot), the button, `Init` and
//! the button's half of `Update`; the two slots and their channels'
//! voices ([`super::comm`]), which the client steps after the interface's
//! update; the window's layout and draw, the static, and channel A's
//! talking head (`DrawPortrait`: the portrait camera, the backdrop, the key
//! light and the speaker's body). The body's animation scripts are
//! divergence D1115's.

use game_sim::data::zone::euler_matrix;
use neuron_client::ui::children::{
    ButtonInit, TextInit, create_button_control, create_text_control,
};
use neuron_client::ui::control::ControlMesh;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::tree::{
    ACTIVE, DrawHost, MeshPass, NodeId, Property, UNREGISTERED, Ui, VISIBLE, Widget,
};
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Transform, Vector};

use super::HudItem;

/// The factory's section.
pub const SECTION: &[u8] = b"Receiver";
/// `HUDItem::Name`.
pub const NAME: &[u8] = b"RadioReceiver";
/// The low-detail comm button's name and mesh.
pub const BUTTON_NAME: &[u8] = b"LowEndCommButton";
pub const BUTTON_MESH: &[u8] = b"interface\\HUD\\HUD_genericcomm.3db";
/// `kHudCommCpp`, the warnings' file name.
const HUD_COMM_CPP: &str = r"Client\Space\HUD_Comm.cpp";

/// `FCommWindow`: channel A's talking-head window, as its keys set it.
#[derive(Clone, Debug, PartialEq)]
pub struct CommWindow {
    /// `+0x00`.
    pub open: bool,
    /// `+0x04`: the screen rect of corners 0 and 3.
    pub rect: [i32; 4],
    /// `+0x24` "win_pos" (0.3, 0.3, -1).
    pub win_pos: Vector,
    /// `+0x30` "btn_pos" (0, 0, -2).
    pub btn_pos: Vector,
    /// `+0x3c`, `+0x40` "win_size" (0.2, 0.2).
    pub win_size: (f32, f32),
    /// `+0x44`: 1 open, 0 closed.
    pub open_fraction: f32,
    /// `+0x48` "fly_time" (0.5); read by nothing.
    pub fly_time: f32,
    /// `+0x4c`, `+0x4d`.
    pub open_request: bool,
    pub close_request: bool,
    /// `+0x4e` "static" (1).
    pub static_noise: bool,
    /// `+0x50` "corner": the corner mesh's path (the mesh and its palette
    /// colour come with the comm's draw).
    pub corner: Option<Vec<u8>>,
    /// `+0x54`: the four corners' transforms (`Layout`).
    pub corners: [Transform; 4],
}

impl Default for CommWindow {
    fn default() -> Self {
        Self {
            open: false,
            rect: [0, 0, 1, 1],
            win_pos: Vector::new(0.3, 0.3, -1.0),
            btn_pos: Vector::new(0.0, 0.0, -2.0),
            win_size: (0.2, 0.2),
            open_fraction: 0.0,
            fly_time: 0.5,
            open_request: false,
            close_request: false,
            static_noise: true,
            corner: None,
            corners: [Transform::IDENTITY; 4],
        }
    }
}

/// `get_value_float(index)` as the float the reference stores.
fn float(reader: &mut IniReader, index: u32) -> f32 {
    reader.value_float(index) as f32
}

/// `kCornerOpenRate`: the corners reach the window's spot at 0.4 open.
const CORNER_OPEN_RATE: f64 = 2.5;

/// A float expression stored as the reference stores it (T11).
#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

impl CommWindow {
    /// `FCommWindow::Layout(camera)`: the corners grow from the button's
    /// spot to the window's (twice as fast as the window opens) and spread
    /// to the window's size times the open fraction; corner 0 is upright at
    /// the upper left, 1 turned about y at the upper right, 2 about x at the
    /// lower left, 3 about both at the lower right. The screen rect is
    /// corners 0 and 3 projected (`ICamera::ProjectVec`), truncated.
    pub fn layout(&mut self, project: &mut dyn FnMut(Vector) -> [f32; 3]) {
        let grow = r(f64::from(self.open_fraction) * CORNER_OPEN_RATE).clamp(0.0, 1.0);
        let size = self.open_fraction.clamp(0.0, 1.0);
        let delta = Vector::new(
            r(f64::from(self.win_pos.x) - f64::from(self.btn_pos.x)),
            r(f64::from(self.win_pos.y) - f64::from(self.btn_pos.y)),
            r(f64::from(self.win_pos.z) - f64::from(self.btn_pos.z)),
        );
        let scaled = Vector::new(
            r(f64::from(delta.x) * f64::from(grow)),
            r(f64::from(delta.y) * f64::from(grow)),
            r(f64::from(delta.z) * f64::from(grow)),
        );
        let centre = Vector::new(
            r(f64::from(self.btn_pos.x) + f64::from(scaled.x)),
            r(f64::from(self.btn_pos.y) + f64::from(scaled.y)),
            r(f64::from(self.btn_pos.z) + f64::from(scaled.z)),
        );
        let half_w = r(f64::from(size) * f64::from(self.win_size.0) * 0.5);
        let half_h = r(f64::from(size) * f64::from(self.win_size.1) * 0.5);
        let add = |a: f32, b: f32| r(f64::from(a) + f64::from(b));
        let turn = |x: f32, y: f32| euler_matrix(Vector::new(x, y, 0.0));
        self.corners = [
            Transform::new(
                Matrix::IDENTITY,
                Vector::new(
                    add(centre.x, -half_w),
                    add(centre.y, half_h),
                    add(centre.z, 0.0),
                ),
            ),
            Transform::new(
                turn(0.0, 180.0),
                Vector::new(add(centre.x, half_w), add(centre.y, half_h), centre.z),
            ),
            Transform::new(
                turn(180.0, 0.0),
                Vector::new(add(-half_w, centre.x), add(-half_h, centre.y), centre.z),
            ),
            Transform::new(
                turn(180.0, 180.0),
                Vector::new(add(centre.x, half_w), add(-half_h, centre.y), centre.z),
            ),
        ];
        let upper = project(self.corners[0].translation);
        let lower = project(self.corners[3].translation);
        let t = |v: f32| neuron_core::num::trunc_to_i32(f64::from(v));
        self.rect = [t(upper[0]), t(upper[1]), t(lower[0]), t(lower[1])];
    }

    /// `FCommWindow::ReadIni`: whether the key is one of the window's.
    pub fn read_ini(&mut self, reader: &mut IniReader) -> bool {
        if reader.is_value(b"corner") {
            self.corner = Some(reader.value_string());
            return true;
        }
        if reader.is_value(b"btn_pos") || reader.is_value(b"win_pos") {
            // The reference reads value 1 first, then 0, then 2.
            let y = float(reader, 1);
            let x = float(reader, 0);
            let z = float(reader, 2);
            let v = Vector::new(x, y, z);
            if reader.is_value(b"btn_pos") {
                self.btn_pos = v;
            } else {
                self.win_pos = v;
            }
            return true;
        }
        if reader.is_value(b"win_size") {
            let x = float(reader, 0);
            let y = float(reader, 1);
            self.win_size = (x, y);
            return true;
        }
        if reader.is_value(b"fly_time") {
            self.fly_time = float(reader, 0);
            return true;
        }
        if reader.is_value(b"static") {
            // `FCOMP 0.0`: 0 only when equal to zero.
            self.static_noise = float(reader, 0) != 0.0;
            return true;
        }
        false
    }
}

/// The portrait camera's settings (`FGameCamera`, `+0x4b8`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortraitCamera {
    /// "video_fovx" (`SpaceCameraSetHalfFovX`; 35 from `GameCameraConstruct`).
    pub half_fov_x: f32,
    pub z_near: f32,
    pub z_far: f32,
}

/// The receiver (`HUD_Receiver`'s `Win3D` face) and what its section set.
#[derive(Debug)]
pub struct HudReceiver {
    /// Channel A's window.
    pub window: CommWindow,
    /// The two slots and their channels (`SlotA`, `SlotB`, `ChannelA`,
    /// `ChannelB`), which the client steps each frame
    /// ([`super::comm::CommSlots::update`]).
    pub slots: super::comm::CommSlots,
    /// `+0x47c` "speaker_rotate" (`EulerMatrix`; zero until the file sets
    /// it). Channel A takes a copy.
    pub speaker_rotate: Matrix,
    /// `+0x4a0` "male_speaker_offset", `+0x4ac` "female_speaker_offset".
    pub male_offset: Vector,
    pub female_offset: Vector,
    pub camera: PortraitCamera,
    /// `+0x474` "backdrop": the texture's name (`TextureRefLoad`).
    pub backdrop: Option<Vec<u8>>,
    /// `+0x5b4`.
    pub low_end_comm_button: Option<NodeId>,
    /// The window's corner mesh (`FCommWindow::Corner`, loaded from the
    /// "corner" key) in its palette colour.
    pub corner_mesh: Option<CornerMesh>,
    /// `G_HudStaticBlend` (`[HUD]` `static_blend`, 2 until the file sets it),
    /// which the client hands the receiver at the HUD's load.
    pub static_blend: i32,
    /// The C runtime's `rand` for the static's offset (the caller's
    /// generator, D513).
    pub rand: neuron_core::rng::CrtRand,
    /// Channel A's caption control (`CommText`), a child of the receiver.
    pub caption: Option<NodeId>,
}

/// A loaded corner mesh.
pub struct CornerMesh(pub Box<dyn ControlMesh>);

impl std::fmt::Debug for CornerMesh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CornerMesh")
    }
}

/// `G_NnPaletteArgb_679bb0` (0xFFE0C387) as the bytes R, G, B, A
/// (`ClientMeshHolderSetColor`'s colour of the corners).
const CORNER_COLOUR: [u8; 4] = [0x87, 0xc3, 0xe0, 0xff];
/// `ClientMeshHolderRender`'s flags for the corners.
const CORNER_FLAGS: u32 = 0x100;
/// `kFrameInset`, `kFrameSize`: the frame's square around the window spot.
const FRAME_INSET: f32 = 0.105;
const FRAME_SIZE: f32 = 0.207;
/// `kStaticUvStep` (1/256).
const STATIC_UV_STEP: f64 = 0.003_906_25;
/// `G_HudChromeColorRgba` read as R, G, B, A.
pub(crate) const HUD_CHROME: [u8; 4] = [0x87, 0xc3, 0xe0, 0xc0];
/// `kPortraitHalf`, `kPortraitZ`: the backdrop square.
const PORTRAIT_HALF: f32 = 3.0;
const PORTRAIT_Z: f32 = -30.0;
/// The game option that keeps the portrait's ambient dim (0x18).
const OPT_COMM_LIGHTING: u32 = 0x18;
/// The portrait light's key in the pipeline's light table.
const PORTRAIT_LIGHT_KEY: u64 = 0x434f_4d4d;

/// The portrait key light (`HUD_Receiver`'s constructor): a point light
/// at (0.23, 0.31, -0.92), grey 0x80, radius 1e9.
fn portrait_light() -> (u64, neuron_client::render::ff::lights::LightData) {
    let mut light = neuron_client::engine::light::EngineLight::new(-1);
    light.set_type(1, false);
    light.set_position([0.23, 0.31, -0.92]);
    light.set_color_bytes([0x80; 3]);
    light.set_radius(1.0e9);
    (PORTRAIT_LIGHT_KEY, light.light_data())
}

/// `D3DRS_AMBIENT`, `D3DRS_CULLMODE`.
const RS_AMBIENT: u32 = 139;
const RS_CULLMODE: u32 = 22;

impl Default for HudReceiver {
    fn default() -> Self {
        Self {
            window: CommWindow::default(),
            slots: super::comm::CommSlots::default(),
            speaker_rotate: Matrix::from_rows([[0.0; 3]; 3]),
            male_offset: Vector::ZERO,
            female_offset: Vector::ZERO,
            camera: PortraitCamera {
                half_fov_x: 35.0,
                z_near: 1.4,
                z_far: 50.0,
            },
            backdrop: None,
            low_end_comm_button: None,
            corner_mesh: None,
            static_blend: 2,
            rand: neuron_core::rng::CrtRand::default(),
            caption: None,
        }
    }
}

/// The three floats of a vector key.
fn vector(reader: &mut IniReader) -> Vector {
    let x = float(reader, 0);
    let y = float(reader, 1);
    let z = float(reader, 2);
    Vector::new(x, y, z)
}

impl HudReceiver {
    /// The constructor's section loop: the window's keys first, then the
    /// speaker's pose, the camera's angle and the backdrop. The other keys
    /// of the shipped section (`object`, `action`, `shut`, `open`, `delay`,
    /// `tool_tip_id`) are read by nothing. Then channel A's window takes its
    /// fixed spot (-1.068, 0.65, -2.392).
    pub fn read(reader: &mut IniReader, warn: &mut dyn FnMut(String)) -> Self {
        let mut this = Self::default();
        while reader.read_value() {
            if this.window.read_ini(reader) {
                continue;
            }
            if reader.is_value(b"speaker_offset") {
                warn(format!(
                    "{HUD_COMM_CPP}(2023) : *** WARNING: speaker_offset is obsolete in hud ini \
                     file {}, use male_speaker_offset or female_speaker_offset instead\n",
                    String::from_utf8_lossy(reader.file_name())
                ));
            } else if reader.is_value(b"male_speaker_offset") {
                this.male_offset = vector(reader);
            } else if reader.is_value(b"female_speaker_offset") {
                this.female_offset = vector(reader);
            } else if reader.is_value(b"speaker_rotate") {
                this.speaker_rotate = euler_matrix(vector(reader));
            } else if reader.is_value(b"video_fovx") {
                this.camera.half_fov_x = float(reader, 0);
            } else if reader.is_value(b"backdrop") {
                this.backdrop = Some(reader.value_string());
            }
        }
        this.window.win_pos = Vector::new(-1.068, 0.65, -2.392);
        // Channel A takes the receiver's pose.
        this.slots.a.channel.pose = super::comm::PortraitPose {
            rotate: this.speaker_rotate,
            male: this.male_offset,
            female: this.female_offset,
        };
        this
    }
}

impl HudReceiver {
    /// `FCommChannel::DrawFrame`: a chrome-coloured square (lines) around
    /// the window spot, additive, without texture, culling or depth, the
    /// engine lights cleared, the ambient white.
    fn draw_frame(&self, host: &mut dyn DrawHost) {
        use neuron_client::ui::immediate::{capability as cap, primitive as prim};
        host.clear_engine_lights();
        let Some(imm) = host.immediate() else {
            return;
        };
        for c in [cap::TEXTURE_2D, cap::CULL_FACE, cap::DEPTH_TEST, cap::FOG] {
            imm.disable(c);
        }
        imm.set_render_state(RS_AMBIENT, 0xffff_ffff);
        imm.set_render_state(RS_CULLMODE, 1);
        let (x, y, z) = (
            self.window.win_pos.x,
            self.window.win_pos.y,
            self.window.win_pos.z,
        );
        imm.bind_modelview(&Transform::IDENTITY);
        for c in [cap::DEPTH_TEST, cap::CULL_FACE, cap::TEXTURE_2D] {
            imm.disable(c);
        }
        imm.enable(cap::BLEND);
        imm.set_blend_func(2, 1);
        imm.begin(prim::LINES);
        imm.color4ubv(HUD_CHROME);
        let left = r(f64::from(x) - f64::from(FRAME_INSET));
        let top = r(f64::from(y) + f64::from(FRAME_INSET));
        let right = r(f64::from(left) + f64::from(FRAME_SIZE));
        let bottom = r(f64::from(top) - f64::from(FRAME_SIZE));
        for (a, b) in [
            ((left, top), (right, top)),
            ((right, top), (right, bottom)),
            ((right, bottom), (left, bottom)),
            ((left, bottom), (left, top)),
        ] {
            imm.vertex(a.0, a.1, z);
            imm.vertex(b.0, b.1, z);
        }
        imm.end();
    }

    /// `FCommChannel::DrawPortrait(camera, light, backdrop)`: the portrait
    /// camera (the window's rectangle, "video_fovx", planes 1.4 and 50) as
    /// the layer's camera and viewport; the backdrop square at depth -30 in
    /// (0x80, 0x80, 0xc8); the ambient 0x14 and the portrait light through
    /// the camera, the ambient white again without the lighting option
    /// (0x18); culling and the depth test on (`LESSEQUAL`, written); the
    /// body's level 0 drawn, the engine lights cleared.
    fn draw_portrait(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn DrawHost,
        body: neuron_client::engine::DeformableId,
    ) {
        use neuron_client::ui::immediate::{capability as cap, primitive as prim};
        let mut camera = neuron_client::ui::camera::Camera::new(ui.camera.surface);
        camera.set_viewport(self.window.rect);
        camera.set_near_far(self.camera.z_near, self.camera.z_far);
        camera.set_half_fov_x(self.camera.half_fov_x);
        let view = camera.view_transform();
        let backdrop = self.backdrop.clone();
        let texture = backdrop
            .and_then(|name| {
                host.shape_textures()
                    .and_then(|t| t.find(&name).map(|record| t.frame_handle(record, 0)))
            })
            .unwrap_or(0);
        if let Some(imm) = host.immediate() {
            imm.disable(cap::DEPTH_TEST);
            imm.disable(cap::BLEND);
            imm.set_perspective(camera.fov_y_deg, camera.aspect, camera.z_near, camera.z_far);
            imm.bind_modelview_in(&view, &Transform::IDENTITY);
            imm.set_viewport(Some(camera.viewport));
            imm.disable(cap::BLEND);
            imm.bind_texture(texture);
            imm.color3ub(0x80, 0x80, 0xc8);
            imm.begin(prim::QUADS);
            for (u, v, x, y) in [
                (0.0, 0.0, -PORTRAIT_HALF, PORTRAIT_HALF),
                (1.0, 0.0, PORTRAIT_HALF, PORTRAIT_HALF),
                (1.0, 1.0, PORTRAIT_HALF, -PORTRAIT_HALF),
                (0.0, 1.0, -PORTRAIT_HALF, -PORTRAIT_HALF),
            ] {
                imm.tex_coord(u, v);
                imm.vertex(x, y, PORTRAIT_Z);
            }
            imm.end();
        }
        host.apply_lights_in(&view, [0x14; 3], &[portrait_light()]);
        let lit = ui.services.game_option(OPT_COMM_LIGHTING) != 0;
        if let Some(imm) = host.immediate() {
            if !lit {
                imm.set_render_state(RS_AMBIENT, 0xffff_ffff);
            }
            imm.enable(cap::CULL_FACE);
            imm.enable(cap::DEPTH_TEST);
            imm.set_depth_func(4);
            imm.set_depth_write(true);
        }
        host.draw_deformable(body, &camera);
        host.clear_engine_lights();
    }

    /// `FCommWindow::DrawCorners`: the engine lights cleared, then the
    /// corner mesh at each corner's transform in its palette colour.
    fn draw_corners(&mut self, host: &mut dyn DrawHost) {
        host.clear_engine_lights();
        let Some(CornerMesh(mesh)) = self.corner_mesh.as_mut() else {
            return;
        };
        for corner in self.window.corners {
            mesh.set_transform(corner);
            host.submit_mesh(
                &**mesh,
                MeshPass::Holder {
                    tint: CORNER_COLOUR,
                    flags: CORNER_FLAGS,
                },
            );
        }
    }

    /// `CommDrawStatic(rect)`: the "static" texture over the window's
    /// screen rect in the 2D projection, blended by `static_blend` (1 to 7;
    /// any other draws nothing), offset by one `rand()` each draw.
    fn draw_static(&mut self, host: &mut dyn DrawHost) {
        use neuron_client::ui::immediate::{capability as cap, primitive as prim};
        let texture = host
            .shape_textures()
            .and_then(|t| t.find(b"static").map(|record| t.frame_handle(record, 0)))
            .unwrap_or(0);
        let Some(imm) = host.immediate() else {
            return;
        };
        imm.set_ortho_2d();
        imm.bind_texture(texture);
        imm.disable(cap::DEPTH_TEST);
        imm.disable(cap::CULL_FACE);
        imm.enable(cap::BLEND);
        imm.color3ub(0xff, 0xff, 0xff);
        match self.static_blend {
            1 => imm.set_blend_func(5, 6),
            2 => imm.set_blend_func(5, 2),
            3 => imm.set_blend_func(3, 6),
            4 => imm.set_blend_func(3, 2),
            5 => imm.set_blend_func(2, 6),
            6 => {
                imm.color3ub(0x80, 0x80, 0x80);
                imm.set_blend_func(2, 2);
            }
            7 => {
                imm.disable(cap::BLEND);
                imm.set_blend_func(3, 4);
            }
            _ => return,
        }
        let random = self.rand.rand();
        let u = r(f64::from(random & 0xff) * STATIC_UV_STEP);
        let v = r(f64::from((random >> 4) & 0xfc) * STATIC_UV_STEP);
        let [left, top, right, bottom] = self.window.rect.map(|c| c as f32);
        let u1 = r(f64::from(u) + 1.0);
        let v1 = r(f64::from(v) + 1.0);
        imm.begin(prim::QUADS);
        imm.tex_coord(u, v);
        imm.vertex(left, top, 0.0);
        imm.tex_coord(u1, v);
        imm.vertex(right, top, 0.0);
        imm.tex_coord(u1, v1);
        imm.vertex(right, bottom, 0.0);
        imm.tex_coord(u, v1);
        imm.vertex(left, bottom, 0.0);
        imm.end();
    }
}

impl Widget for HudReceiver {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    /// `HUD_Receiver::Update`, the button's half: shown while channel A's
    /// window is open and the portrait is off (`USE_DYNAMIC_COMM_HEAD` not
    /// above 0, or `bNoPortrait`), hidden otherwise; then, unless the local
    /// server's tick is skipped, the child walk. The slots and the window's
    /// tick follow with the client's comm step.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        let head = ui.services.perf_option(b"USE_DYNAMIC_COMM_HEAD") > 0.0;
        let low_end = self.window.open && (!head || self.slots.a.channel.no_portrait);
        if let Some(button) = self.low_end_comm_button
            && let Some(n) = ui.node_mut(button)
        {
            if low_end {
                n.flags |= ACTIVE | VISIBLE;
            } else {
                n.flags &= !(ACTIVE | VISIBLE);
            }
        }
        if ui.services.skip_local_server_tick() {
            return;
        }
        ui.base_update(id);
    }
    /// Slot 12 is `Update`.
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        self.update(ui, id);
    }
    /// `HUD_Receiver::Draw`: nothing of the window under the letterbox,
    /// the NeuroNet navigation map or the trade window; with channel A's
    /// window open, its frame, and with the portrait detail on, channel A's
    /// talking head ([`Self::draw_portrait`]) with the interface's viewport
    /// put back, the corners and (with "static") the static; the viewport
    /// and the interface camera put back. Then the children.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        let blocked = ui.services.letterbox_visible()
            || ui.find_by_name(b"NeuroNetNavMap").is_some()
            || ui.find_by_name(b"NN_Trade").is_some();
        if blocked {
            return;
        }
        if self.window.open {
            self.draw_frame(host);
            if ui.services.perf_option(b"USE_DYNAMIC_COMM_HEAD") > 0.0 {
                let interface = ui.camera.viewport;
                if let Some(body) = self.slots.a.channel.body {
                    self.draw_portrait(ui, host, body);
                    if let Some(imm) = host.immediate() {
                        imm.set_viewport(Some(interface));
                    }
                }
                if let Some(imm) = host.immediate() {
                    imm.set_viewport(Some(interface));
                }
                self.draw_corners(host);
                if self.window.static_noise {
                    self.draw_static(host);
                }
            }
            if let Some(imm) = host.immediate() {
                imm.set_viewport(Some(ui.camera.viewport));
                imm.apply_interface_camera();
            }
        }
        ui.draw_children(id, host);
    }
}

/// The receiver's window: a nameless root (`Win3DFindByName` cannot find
/// it), found by its widget.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.registered()
        .find(|&id| ui.widget::<HudReceiver>(id).is_some())
}

/// The caption's text control: "Normal" at (-0.51, 0.229, -1), 0.129 x
/// 0.06, no ids, centred, anchored at its corner (`Arg6` 1.0 is not read).
const CAPTION_INIT: TextInit<'static> = TextInit {
    style: Some(b"Normal"),
    position: Vector::new(-0.51, 0.229, -1.0),
    hardpoint: None,
    width: 0.129,
    height: 0.06,
    ids: 0,
    justification: 1,
    tooltip: 0,
    corner_anchor: true,
};

/// `FCommChannel::WindowTick`'s layout of channel A's window, over the
/// interface's camera (`Win3DGetCamera`) as the reference has it in the
/// receiver's update: at the left edge of a wide surface.
pub fn layout_window(ui: &mut Ui, node: NodeId, open: bool, fraction: f32) {
    let camera = ui.with_shift(ui.shift_pixels_for(node), |ui| ui.camera);
    let Some(r) = ui.widget_mut::<HudReceiver>(node) else {
        return;
    };
    r.window.open = open;
    r.window.open_fraction = fraction;
    r.window
        .layout(&mut |v| camera.project(v).map_or([0.0; 3], |(x, y, z)| [x, y, z]));
}

/// Channel A's caption changes (`FCommChannel`'s `CommText`) applied under
/// the receiver `node`, in order.
pub fn apply_caption(ui: &mut Ui, node: NodeId, ops: Vec<super::comm::CaptionOp>) {
    use super::comm::CaptionOp;
    for op in ops {
        let caption = ui.widget::<HudReceiver>(node).and_then(|r| r.caption);
        match op {
            CaptionOp::Delete => {
                if let Some(c) = caption {
                    ui.delete_tree(c);
                }
                if let Some(r) = ui.widget_mut::<HudReceiver>(node) {
                    r.caption = None;
                }
            }
            CaptionOp::Hide => {
                if let Some(n) = caption.and_then(|c| ui.node_mut(c)) {
                    n.flags &= !(ACTIVE | VISIBLE);
                }
            }
            CaptionOp::Create(text) => {
                let Some(c) = create_text_control(ui, node, b"CommText", &CAPTION_INIT) else {
                    continue;
                };
                if let Some(n) = ui.node_mut(c) {
                    n.flags |= ACTIVE | VISIBLE;
                }
                if let Some(t) = ui.widget_mut::<TextControlWidget>(c) {
                    t.text.text.set_multi_line(true);
                }
                ui.property(c, Property::Colour(HUD_CHROME, true));
                if let Some(text) = text {
                    ui.with_widget(c, (), |w, ui| {
                        if let Some(t) = w.as_any_mut().downcast_mut::<TextControlWidget>() {
                            t.text.set_text(ui, c, Some(&text));
                        }
                    });
                }
                if let Some(r) = ui.widget_mut::<HudReceiver>(node) {
                    r.caption = Some(c);
                }
            }
        }
    }
}

/// The element (`HUD_Receiver`'s `HUDItem` face).
#[derive(Debug)]
pub struct HudReceiverItem {
    pub window: NodeId,
}

impl HudItem for HudReceiverItem {
    fn name(&self) -> &[u8] {
        NAME
    }
    fn type_name(&self) -> &'static str {
        "class HUD_Receiver"
    }
    /// `HUD_Receiver::Init` zeroes both comm inboxes, which are
    /// [`super::comm`]'s and emptied there, and answers true.
    fn init(&mut self, _ui: &mut Ui) -> bool {
        true
    }
    fn window(&self) -> Option<NodeId> {
        Some(self.window)
    }
}

/// `HUDFACTORY<HUD_Receiver>::Create`: the constructor. The object is put
/// in no tree and registered, active and visible (`Flags & 0xfb | 3`),
/// without `Create`; it reads its section, then makes the low-detail comm
/// button (`ButtonControl::Init` at (-0.1617, 0.0986, -0.362), inactive and
/// hidden). The section's warnings are dropped (the loader's hook takes
/// only its own).
pub fn create(reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let mut warnings = Vec::new();
    create_with(reader, ui, &mut |w| warnings.push(w))
}

/// [`create`] with the section's warnings to `warn`.
pub fn create_with(
    reader: &mut IniReader,
    ui: &mut Ui,
    warn: &mut dyn FnMut(String),
) -> Option<Box<dyn HudItem>> {
    let id = ui.alloc(Some(Box::new(HudReceiver::default())));
    ui.reparent(id, None);
    ui.register(id);
    if let Some(n) = ui.node_mut(id) {
        n.flags = (n.flags & !UNREGISTERED) | ACTIVE | VISIBLE;
        // A wide surface's left edge (`CornerShare`, `hud_widescreen.cpp`).
        n.anchor = neuron_client::ui::widescreen::Anchor::Edge(-1.0);
    }
    let mut read = HudReceiver::read(reader, warn);
    let button = create_button_control(
        ui,
        id,
        BUTTON_NAME,
        Some(BUTTON_MESH),
        &ButtonInit {
            position: Vector::new(-0.1617, 0.0986, -0.362),
            half_extents: Vector::ZERO,
            ..ButtonInit::default()
        },
    );
    if let Some(button) = button
        && let Some(n) = ui.node_mut(button)
    {
        n.flags &= !(ACTIVE | VISIBLE);
    }
    read.low_end_comm_button = button;
    // `FCommWindow::ReadIni`'s "corner": `ClientMeshLoadFromPath(path, 0)`.
    if let Some(path) = read.window.corner.clone() {
        read.corner_mesh = ui
            .mesh_loader
            .as_mut()
            .and_then(|l| l.load(&path, b""))
            .map(CornerMesh);
    }
    if let Some(w) = ui.widget_mut::<HudReceiver>(id) {
        *w = read;
    }
    Some(Box::new(HudReceiverItem { window: id }))
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::widescreen::Surface;

    use super::*;

    const SECTION_TEXT: &str = "[Receiver]\nobject = interface\\HUD\\hud_CommsIcon.3db\n\
        shut = -0.497999996, 0.365999013, -1\ndelay = 0.150000006\nvideo_fovx = 5\n\
        speaker_rotate = -180, 0, 0\nmale_speaker_offset = 0, -1.25, -2.1500001\n\
        female_speaker_offset = 0, -1.14999998, -2.1500001\nbackdrop = backdrop\nstatic = 0\n\
        win_pos = -0.400000006, 0.25, -1\nwin_size = 0.200000003, 0.3\nbtn_pos = 1, 2, -1\n\
        fly_time = 1\ncorner = a.3db\nspeaker_offset = 1, 2, 3\ntool_tip_id = 1021\n";

    fn reader(text: &str) -> IniReader {
        let mut reader = IniReader::new();
        assert!(reader.open(b"hud.ini", text.as_bytes().to_vec()));
        assert!(reader.read_header());
        reader
    }

    /// A draw host that records the immediate calls.
    struct Host {
        quads: neuron_client::ui::quad_batch::QuadBatcher,
        log: neuron_client::ui::immediate::ImmediateLog,
    }

    impl DrawHost for Host {
        fn quads(&mut self) -> &mut neuron_client::ui::quad_batch::QuadBatcher {
            &mut self.quads
        }
        fn immediate(&mut self) -> Option<&mut dyn neuron_client::ui::immediate::Immediate> {
            Some(&mut self.log)
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    /// `HUD_Receiver::Draw`: nothing with the window shut; open, the
    /// frame's square (four lines, additive) around the window spot, then,
    /// with the portrait detail on (the given services answer 1), the
    /// static over the screen rect in `static_blend` 2's blend.
    #[test]
    fn the_open_window_draws_its_frame_and_static() {
        use neuron_client::ui::immediate::{Call, primitive};
        let mut ui = Ui::new(Surface::new(1024, 768));
        let item = create(&mut reader("[Receiver]\n"), &mut ui).expect("an element");
        let id = item.window().unwrap();
        let mut host = Host {
            quads: neuron_client::ui::quad_batch::QuadBatcher::new(),
            log: neuron_client::ui::immediate::ImmediateLog::default(),
        };
        ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut host));
        assert!(host.log.calls.is_empty(), "shut");
        {
            let r = ui.widget_mut::<HudReceiver>(id).unwrap();
            r.window.open = true;
            r.window.rect = [10, 20, 110, 120];
        }
        ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut host));
        let calls = &host.log.calls;
        let lines = calls
            .iter()
            .position(|c| *c == Call::Begin(primitive::LINES))
            .unwrap();
        assert!(calls[..lines].contains(&Call::SetBlendFunc(2, 1)));
        let verts: Vec<_> = calls[lines..]
            .iter()
            .take_while(|c| **c != Call::End)
            .filter(|c| matches!(c, Call::Vertex(..)))
            .collect();
        assert_eq!(verts.len(), 8, "four lines");
        let quads = calls
            .iter()
            .position(|c| *c == Call::Begin(primitive::QUADS))
            .unwrap();
        assert!(calls[lines..quads].contains(&Call::SetBlendFunc(5, 2)));
        let corners: Vec<_> = calls[quads..]
            .iter()
            .filter_map(|c| match c {
                Call::Vertex(x, y, _) => Some((*x, *y)),
                _ => None,
            })
            .collect();
        assert_eq!(
            corners,
            [(10.0, 20.0), (110.0, 20.0), (110.0, 120.0), (10.0, 120.0)]
        );
    }

    /// `FCommWindow::Layout`: open, the corners frame the window's spot;
    /// at 0.2 open they are halfway from the button (the corners move at
    /// 2.5 times the fraction) and a fifth of the size; the rect is
    /// corners 0 and 3 projected and truncated.
    #[test]
    fn the_layout_grows_the_corners_from_the_button() {
        let mut w = CommWindow::default();
        let mut project = |v: Vector| [v.x * 1000.0, v.y * 1000.0, v.z];
        w.open_fraction = 1.0;
        w.layout(&mut project);
        let near = |a: Vector, b: Vector| {
            (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6 && (a.z - b.z).abs() < 1e-6
        };
        let t: Vec<Vector> = w.corners.iter().map(|c| c.translation).collect();
        assert!(near(t[0], Vector::new(0.2, 0.4, -1.0)), "{:?}", t[0]);
        assert!(near(t[1], Vector::new(0.4, 0.4, -1.0)), "{:?}", t[1]);
        assert!(near(t[2], Vector::new(0.2, 0.2, -1.0)), "{:?}", t[2]);
        assert!(near(t[3], Vector::new(0.4, 0.2, -1.0)), "{:?}", t[3]);
        assert_eq!(w.corners[0].rotation, Matrix::IDENTITY);
        // 0.20000002 * 1000 truncates to 200; 0.4 to 400 (or 399 below it).
        assert_eq!(w.rect[0], 200);
        assert!((399..=400).contains(&w.rect[1]) && (399..=400).contains(&w.rect[2]));
        w.open_fraction = 0.2;
        w.layout(&mut project);
        let c = w.corners[0].translation;
        assert!((c.x - (0.15 - 0.02)).abs() < 1e-6 && (c.z + 1.5).abs() < 1e-6);
        w.open_fraction = 0.0;
        w.layout(&mut project);
        assert_eq!(
            w.corners[3].translation,
            Vector::new(0.0, 0.0, -2.0),
            "at the button"
        );
    }

    #[test]
    fn the_section_sets_the_window_the_speaker_and_the_camera() {
        let mut warnings = Vec::new();
        let r = HudReceiver::read(&mut reader(SECTION_TEXT), &mut |w| warnings.push(w));
        assert_eq!(r.camera.half_fov_x, 5.0);
        assert_eq!((r.camera.z_near, r.camera.z_far), (1.4, 50.0));
        assert_eq!(
            r.speaker_rotate,
            euler_matrix(Vector::new(-180.0, 0.0, 0.0))
        );
        assert_eq!(
            r.male_offset,
            Vector::new(0.0, -1.25, -2.150_000_1_f64 as f32)
        );
        assert_eq!(
            r.female_offset,
            Vector::new(0.0, -1.15, -2.150_000_1_f64 as f32)
        );
        assert_eq!(r.backdrop.as_deref(), Some(&b"backdrop"[..]));
        assert!(!r.window.static_noise);
        assert_eq!(r.window.win_size, (0.2, 0.3));
        assert_eq!(r.window.btn_pos, Vector::new(1.0, 2.0, -1.0));
        assert_eq!(r.window.fly_time, 1.0);
        assert_eq!(r.window.corner.as_deref(), Some(&b"a.3db"[..]));
        // The file's `win_pos` gives way to the fixed spot.
        assert_eq!(r.window.win_pos, Vector::new(-1.068, 0.65, -2.392));
        assert_eq!(
            warnings,
            [
                "Client\\Space\\HUD_Comm.cpp(2023) : *** WARNING: speaker_offset is obsolete in \
                 hud ini file hud.ini, use male_speaker_offset or female_speaker_offset instead\n"
            ]
        );
    }

    #[test]
    fn an_empty_section_keeps_the_defaults_but_the_window_spot() {
        let r = HudReceiver::read(&mut reader("[Receiver]\n"), &mut |_| {});
        assert_eq!(r.speaker_rotate, Matrix::from_rows([[0.0; 3]; 3]));
        assert_eq!(r.camera.half_fov_x, 35.0);
        assert_eq!(
            CommWindow {
                win_pos: Vector::new(0.3, 0.3, -1.0),
                ..r.window
            },
            CommWindow::default()
        );
    }

    /// PT221: on a wide surface the window's frame and its portrait's
    /// rectangle go to the left edge with the text beside them.
    #[test]
    fn the_window_is_laid_out_at_the_left_edge_of_a_wide_surface() {
        let laid = |width: i32| {
            let mut ui = Ui::new(Surface::new(width, 1080));
            let item = create(&mut reader("[Receiver]\n"), &mut ui).expect("the receiver");
            let node = item.window().unwrap();
            layout_window(&mut ui, node, true, 1.0);
            ui.widget::<HudReceiver>(node).unwrap().window.rect
        };
        let narrow = laid(1440);
        assert!(narrow[2] > narrow[0] && narrow[3] > narrow[1], "{narrow:?}");
        assert_eq!(laid(1920), narrow);
        assert_eq!(laid(2560), narrow);
    }

    #[test]
    fn the_receiver_is_a_nameless_root_with_a_hidden_comm_button() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut item = create(&mut reader("[Receiver]\n"), &mut ui).expect("an element");
        assert_eq!(item.name(), NAME);
        assert!(item.init(&mut ui));
        let id = item.window().unwrap();
        let node = ui.node(id).unwrap();
        assert_eq!(
            (node.name(), node.class_name, node.flags),
            (&b""[..], None, 0x0b)
        );
        assert!(ui.win_control(id).is_none());
        // Nameless, so the client finds it by its widget.
        assert_eq!(ui.find_by_name(NAME), None);
        assert_eq!(find(&ui), Some(id));
        let button = ui.widget::<HudReceiver>(id).unwrap().low_end_comm_button;
        let button = button.expect("the button");
        assert_eq!(ui.children(id), [button]);
        let b = ui.node(button).unwrap();
        assert_eq!(
            (b.name(), b.class_name, b.flags),
            (BUTTON_NAME, Some("ButtonControl"), 0x08)
        );
        let c = ui.win_control(button).unwrap();
        assert_eq!(c.offset, Vector::new(-0.1617, 0.0986, -0.362));
        assert_eq!(c.mesh_path, BUTTON_MESH);
        ui.update_all(0.0);
        assert_eq!(ui.node(button).unwrap().flags, 0x08);
        assert_eq!(ui.node(id).unwrap().flags, 0x0b);
    }
}
