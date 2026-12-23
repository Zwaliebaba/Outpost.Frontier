//! `HudTargetableObjects::Render`'s draw primitives
//! (`hud_targetable_objects.cpp`): the contacts' brackets
//! (`DrawContactBracket`), the waypoint diamond (`DrawWaypointMarker`), the
//! lead markers' crosses (`DrawLeadMarkers`), the edge arrows' point and
//! roll (`DrawWaypointArrow`, `DrawOffScreenContact`), the bars of the
//! reticle and of the off-screen target, the marker colours
//! (`HudTargetMarkerColor`, `HudReputationColor`) and the cursor test of
//! an edge arrow.
//!
//! The C++ draws while `Render` runs, inside the HUD camera's draw of the
//! space scene: lines into the HUD's 2D line batcher
//! (`Win3DImmedDrawLine`), montage tiles (`NnMontageDrawTileAt`), quads
//! and line loops through the Win3D immediate layer, and the range text
//! control with one string or another (`DrawReticleLabel`). The port's
//! `Render` runs in the client's frame update, where no draw host exists:
//! it records the same calls in order ([`DrawList`]) and the element's
//! window replays them on the interface pass's host ([`replay`]) before
//! its children (D1284).

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use neuron_client::ui::camera::Camera;
use neuron_client::ui::controls::text_control::{ControlText, TextControlWidget};
use neuron_client::ui::immediate::{Call, capability, primitive, render_state};
use neuron_client::ui::pulse::palette;
use neuron_client::ui::services::MontageTile;
use neuron_client::ui::tree::{DrawHost, NodeId, Property, Ui};
use neuron_core::math::{Matrix, Transform, Vector, look_matrix, mul_matrix};

use super::contacts::ContactRecord;

/// Every `Win3DImmedDrawLine` of the element is 2 pixels wide.
pub const LINE_WIDTH: f32 = 2.0;

/// `f32` of an `f64` (a store to a `float`, T11).
#[allow(clippy::cast_possible_truncation)]
pub(super) fn r(v: f64) -> f32 {
    v as f32
}

pub(super) fn e(v: f32) -> f64 {
    f64::from(v)
}

/// A float add (exact in the x87's 53 bits, one rounding at the store).
fn add(a: f32, b: f32) -> f32 {
    r(e(a) + e(b))
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// The strings the range text control is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelText {
    /// Its own string: the range (`DrawRangeLabel`).
    Range,
    /// `WaypointLabel` (ids 0x442).
    Waypoint,
    /// `BestPathLabel` (ids 0x443).
    BestPath,
    /// `TargetNameText`: the target's caption.
    TargetName,
    /// `TargetInfoText`: the caption of a target a player owns.
    TargetInfo,
    /// `RangeText`: the target's toughness.
    Toughness,
    /// `NameLabels`' entry of the player's ship of this id.
    PlayerName(u32),
}

/// One recorded draw call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawItem {
    /// A call of the Win3D immediate layer (the 2D lines included).
    Imm(Call),
    /// `EngineLightClearRegisteredList`.
    ClearLights,
    /// `NnMontageDrawTileAt(tile, at, rgba, size, mode, angle)`.
    Tile {
        tile: Option<MontageTile>,
        at: Vector,
        rgba: [u8; 4],
        size: f32,
        mode: i32,
        angle: f32,
    },
    /// The range text control placed at `point` and drawn with `text`
    /// (`DrawReticleLabel`, `DrawRangeLabel`'s draw).
    Label { text: LabelText, point: Vector },
}

/// A recorded tile: tile, point, RGBA, size, mirror mode, angle.
pub type TileCall = (Option<MontageTile>, Vector, [u8; 4], f32, i32, f32);

/// The calls of one `Render`, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    pub items: Vec<DrawItem>,
}

impl DrawList {
    pub fn imm(&mut self, call: Call) {
        self.items.push(DrawItem::Imm(call));
    }

    /// `Win3DImmedDrawLine(from, to, argb, rgb, 2.0)`.
    pub fn line(&mut self, from: Vector, to: Vector, (argb, rgb): (u32, u32)) {
        self.imm(Call::ImmedLine(from, to, argb, rgb, LINE_WIDTH));
    }

    /// `NnMontageDrawTileAt`.
    pub fn tile(
        &mut self,
        tile: Option<MontageTile>,
        at: Vector,
        rgba: [u8; 4],
        size: f32,
        mode: i32,
        angle: f32,
    ) {
        self.items.push(DrawItem::Tile {
            tile,
            at,
            rgba,
            size,
            mode,
            angle,
        });
    }

    pub fn label(&mut self, text: LabelText, point: Vector) {
        self.items.push(DrawItem::Label { text, point });
    }

    /// The recorded 2D lines (for tests and dumps).
    #[must_use]
    pub fn lines(&self) -> Vec<(Vector, Vector, u32, u32)> {
        self.items
            .iter()
            .filter_map(|i| match i {
                DrawItem::Imm(Call::ImmedLine(a, b, argb, rgb, _)) => Some((*a, *b, *argb, *rgb)),
                _ => None,
            })
            .collect()
    }

    /// The recorded tiles.
    #[must_use]
    pub fn tiles(&self) -> Vec<TileCall> {
        self.items
            .iter()
            .filter_map(|i| match *i {
                DrawItem::Tile {
                    tile,
                    at,
                    rgba,
                    size,
                    mode,
                    angle,
                } => Some((tile, at, rgba, size, mode, angle)),
                _ => None,
            })
            .collect()
    }
}

/// The strings the draw swaps into the range text control: the two
/// waypoint captions, the target's two captions, its toughness and the
/// players' names by their ships' ids.
#[derive(Default)]
pub struct Captions {
    pub waypoint: Option<Box<dyn ControlText>>,
    pub best_path: Option<Box<dyn ControlText>>,
    pub target_name: Option<Box<dyn ControlText>>,
    pub target_info: Option<Box<dyn ControlText>>,
    pub toughness: Option<Box<dyn ControlText>>,
    pub names: std::collections::BTreeMap<u32, Option<Box<dyn ControlText>>>,
}

impl std::fmt::Debug for Captions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Captions")
            .field("waypoint", &self.waypoint.is_some())
            .field("best_path", &self.best_path.is_some())
            .field("target_name", &self.target_name.is_some())
            .field("target_info", &self.target_info.is_some())
            .field("toughness", &self.toughness.is_some())
            .field("names", &self.names.keys())
            .finish()
    }
}

impl Captions {
    /// The string a label draws, `None` for the control's own.
    pub fn slot(&mut self, text: LabelText) -> Option<&mut Option<Box<dyn ControlText>>> {
        match text {
            LabelText::Range => None,
            LabelText::Waypoint => Some(&mut self.waypoint),
            LabelText::BestPath => Some(&mut self.best_path),
            LabelText::TargetName => Some(&mut self.target_name),
            LabelText::TargetInfo => Some(&mut self.target_info),
            LabelText::Toughness => Some(&mut self.toughness),
            LabelText::PlayerName(id) => Some(self.names.entry(id).or_default()),
        }
    }

    /// The strings' font pages given back, as the strings' destructors do.
    pub fn release(&mut self, ui: &mut Ui) {
        let Captions {
            waypoint,
            best_path,
            target_name,
            target_info,
            toughness,
            names,
        } = std::mem::take(self);
        for mut text in [waypoint, best_path, target_name, target_info, toughness]
            .into_iter()
            .chain(names.into_values())
            .flatten()
        {
            text.clear_contents(ui);
        }
    }

    /// The text of a label's string (`None` for the control's own or an
    /// empty string).
    #[must_use]
    pub fn text(&self, text: LabelText) -> Option<&[u16]> {
        let slot = match text {
            LabelText::Range => return None,
            LabelText::Waypoint => &self.waypoint,
            LabelText::BestPath => &self.best_path,
            LabelText::TargetName => &self.target_name,
            LabelText::TargetInfo => &self.target_info,
            LabelText::Toughness => &self.toughness,
            LabelText::PlayerName(id) => self.names.get(&id)?,
        };
        slot.as_ref().and_then(|s| s.text())
    }
}

/// A new, empty `Font::String`.
#[must_use]
pub fn new_label_text() -> Box<dyn ControlText> {
    Box::new(neuron_client::ui::controls::text_control::FontText::default())
}

/// The recorded calls made on `host`: the immediate calls on its layer,
/// the tiles through its montage, each label by drawing the range text
/// control `label` at its point with the label's string swapped in (the
/// control's own for the range). The control keeps the last label's place,
/// as the C++'s `DrawReticleLabel` and `DrawRangeLabel` leave it (property
/// 5, then the draw, with nothing put back); a frame without labels leaves
/// it where it was.
pub fn replay(
    ui: &mut Ui,
    host: &mut dyn DrawHost,
    items: &[DrawItem],
    label: Option<NodeId>,
    captions: &mut Captions,
) {
    for item in items {
        match *item {
            DrawItem::Imm(call) => {
                if let Some(imm) = host.immediate() {
                    call.replay(imm);
                }
            }
            DrawItem::ClearLights => host.clear_engine_lights(),
            DrawItem::Tile {
                tile,
                at,
                rgba,
                size,
                mode,
                angle,
            } => {
                host.draw_montage_tile_at(tile, at, rgba, size, mode, angle);
            }
            DrawItem::Label { text, point } => {
                let Some(label) = label else { continue };
                ui.property(label, Property::Position(point));
                match captions.slot(text) {
                    None => ui.draw_node(label, host),
                    Some(slot) => {
                        let Some(mut caption) = slot.take() else {
                            continue;
                        };
                        swap_text(ui, label, &mut caption);
                        ui.draw_node(label, host);
                        swap_text(ui, label, &mut caption);
                        *slot = Some(caption);
                    }
                }
            }
        }
    }
}

/// The text control's `Font::String` exchanged with `text`.
fn swap_text(ui: &mut Ui, label: NodeId, text: &mut Box<dyn ControlText>) {
    if let Some(t) = ui.widget_mut::<TextControlWidget>(label) {
        std::mem::swap(&mut t.text.text, text);
    }
}

/// A colour's RGBA bytes as the line's A:R:G:B and the edge's R:G:B.
#[must_use]
pub fn line_colours(rgba: [u8; 4]) -> (u32, u32) {
    let edge = (u32::from(rgba[0]) << 16) | (u32::from(rgba[1]) << 8) | u32::from(rgba[2]);
    ((u32::from(rgba[3]) << 24) | edge, edge)
}

/// `BracketCutPoint`: `corner + (toward - corner) * scale`, the
/// difference rounded to floats, x and y added unrounded, z scaled into a
/// float first.
fn cut(corner: Vector, toward: Vector, scale: f32) -> Vector {
    let dx = r(e(toward.x) - e(corner.x));
    let dy = r(e(toward.y) - e(corner.y));
    let dz = r(e(toward.z) - e(corner.z));
    let sz = r(e(dz) * e(scale));
    v(
        r(e(corner.x) + e(dx) * e(scale)),
        r(e(corner.y) + e(dy) * e(scale)),
        add(corner.z, sz),
    )
}

/// `BracketCutPointRounded`: every scaled component stored, then added.
fn cut_rounded(corner: Vector, toward: Vector, scale: f32) -> Vector {
    let dx = r(e(toward.x) - e(corner.x));
    let dy = r(e(toward.y) - e(corner.y));
    let dz = r(e(toward.z) - e(corner.z));
    let s = v(
        r(e(dx) * e(scale)),
        r(e(dy) * e(scale)),
        r(e(dz) * e(scale)),
    );
    v(add(corner.x, s.x), add(corner.y, s.y), add(corner.z, s.z))
}

/// `DrawContactBracket(record, colour, hostile, watch_listed)`: nothing for
/// a zero radius; else the four corners, cut diagonally for a hostile
/// (with the side bars between the cuts when watch-listed) or angled
/// otherwise, the arms 0.2 of the radius at 10 pixels falling by 0.15 over
/// the next 90; a player's ship gets its side marks (blue when
/// watch-listed), any other watch-listed object marks closing to a point.
pub fn draw_contact_bracket(
    list: &mut DrawList,
    record: &ContactRecord,
    rgba: [u8; 4],
    hostile: bool,
    watch_listed: bool,
) {
    let radius = record.screen_radius;
    if e(radius) == 0.0 {
        return;
    }
    let neg = -radius;
    let s = record.screen;
    let z0 = add(s.z, 0.0);
    let np = v(add(s.x, neg), add(s.y, radius), z0);
    let pp = v(add(s.x, radius), add(s.y, radius), z0);
    let pn = v(add(s.x, radius), add(s.y, neg), z0);
    let nn = v(add(s.x, neg), add(s.y, neg), z0);
    let falloff = (e(radius) - e(10.0_f32)) * e(0.15_f32) / (e(100.0_f32) - e(10.0_f32));
    let mut scale = r(e(0.2_f32) - falloff);
    let mut colours = line_colours(rgba);
    if hostile {
        let cut_a = cut_rounded(nn, pn, scale);
        let cut_b = cut(nn, np, scale);
        list.line(cut_a, cut_b, colours);
        let left_low = cut_b;
        let cut_c = cut(pp, np, scale);
        let cut_d = cut(pp, pn, scale);
        list.line(cut_c, cut_d, colours);
        let right_high = v(cut_d.x, add(cut_d.y, 1.0), cut_d.z);
        let cut_e = cut(pn, nn, scale);
        let cut_f = cut(pn, pp, scale);
        list.line(cut_e, cut_f, colours);
        let right_low = cut_f;
        let cut_g = cut(np, nn, scale);
        let cut_h = cut(np, pp, scale);
        let left_high = v(cut_g.x, add(cut_g.y, 1.0), cut_g.z);
        list.line(cut_g, cut_h, colours);
        if watch_listed {
            list.line(left_low, left_high, colours);
            list.line(right_low, right_high, colours);
        }
    } else {
        list.line(cut(nn, pn, scale), nn, colours);
        list.line(nn, cut(nn, np, scale), colours);
        list.line(cut(pp, np, scale), pp, colours);
        list.line(pp, cut(pp, pn, scale), colours);
        list.line(cut(pn, nn, scale), pn, colours);
        list.line(pn, cut(pn, pp, scale), colours);
        list.line(cut(np, nn, scale), np, colours);
        list.line(np, cut(np, pp, scale), colours);
    }
    if record.player_ship {
        if watch_listed {
            colours = ((u32::from(rgba[3]) << 24) | 0xff, 0xff);
        }
        let arm = e(scale) * e(radius);
        scale = r(arm);
        let width = r(arm + arm);
        let inset = r((arm + arm) * 0.25);
        let neg_arm = -scale;
        let left_bottom = v(add(s.x, neg), add(neg_arm, s.y), s.z);
        let left_top = v(add(s.x, neg), add(s.y, scale), s.z);
        list.line(left_bottom, left_top, colours);
        list.line(
            left_bottom,
            v(add(left_bottom.x, width), add(left_bottom.y, inset), s.z),
            colours,
        );
        let neg_inset = -inset;
        list.line(
            left_top,
            v(add(left_top.x, width), add(left_top.y, neg_inset), s.z),
            colours,
        );
        let right_top = v(add(s.x, radius), add(s.y, scale), s.z);
        let right_bottom = v(add(s.x, radius), add(neg_arm, s.y), s.z);
        list.line(right_bottom, right_top, colours);
        let width = -width;
        list.line(
            right_bottom,
            v(add(width, right_bottom.x), add(right_bottom.y, inset), s.z),
            colours,
        );
        list.line(
            right_top,
            v(add(width, right_top.x), add(right_top.y, neg_inset), s.z),
            colours,
        );
    } else if watch_listed {
        let arm = e(scale) * e(radius);
        scale = r(arm);
        let width = r(arm + arm);
        let neg_arm = -scale;
        let left_top = v(add(neg, s.x), add(s.y, scale), s.z);
        let left_bottom = v(add(neg, s.x), add(neg_arm, s.y), s.z);
        list.line(left_bottom, left_top, colours);
        list.line(
            left_bottom,
            v(add(left_bottom.x, width), add(left_bottom.y, scale), s.z),
            colours,
        );
        list.line(
            left_top,
            v(add(left_top.x, width), add(left_top.y, neg_arm), s.z),
            colours,
        );
        let right_top = v(add(s.x, radius), add(s.y, scale), s.z);
        let right_bottom = v(add(s.x, radius), add(neg_arm, s.y), s.z);
        list.line(right_bottom, right_top, colours);
        let neg_width = -width;
        list.line(
            right_bottom,
            v(
                add(neg_width, right_bottom.x),
                add(right_bottom.y, scale),
                s.z,
            ),
            colours,
        );
        list.line(
            right_top,
            v(add(neg_width, right_top.x), add(right_top.y, neg_arm), s.z),
            colours,
        );
    }
}

/// `DrawWaypointMarker(record, colour)`: the diamond through the midpoints
/// of the bracket's four edges.
pub fn draw_waypoint_marker(list: &mut DrawList, record: &ContactRecord, rgba: [u8; 4]) {
    let radius = record.screen_radius;
    let s = record.screen;
    let neg = -radius;
    let top = v(s.x, add(s.y, radius), s.z);
    let right = v(add(s.x, radius), s.y, s.z);
    let bottom = v(s.x, add(neg, s.y), s.z);
    let left = v(add(neg, s.x), s.y, s.z);
    let colours = line_colours(rgba);
    list.line(top, right, colours);
    list.line(right, bottom, colours);
    list.line(bottom, left, colours);
    list.line(left, top, colours);
}

/// `DrawContactMarkers`' flat, unlit, blended 2D state.
pub fn flat_state(list: &mut DrawList) {
    for cap in [
        capability::LIGHTING,
        capability::TEXTURE_2D,
        capability::CULL_FACE,
        capability::DEPTH_TEST,
        capability::FOG,
    ] {
        list.imm(Call::Disable(cap));
    }
    list.items.push(DrawItem::ClearLights);
    // `D3DRS_AMBIENT` white, `D3DRS_CULLMODE` none.
    list.imm(Call::SetRenderState(RS_AMBIENT, 0xffff_ffff));
    list.imm(Call::SetRenderState(render_state::CULLMODE, 1));
    list.imm(Call::Enable(capability::BLEND));
    list.imm(Call::SetBlendFunc(BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA));
}

/// `D3DRS_AMBIENT`.
const RS_AMBIENT: u32 = 139;
/// `kWin3DBlendSrcAlpha`, `kWin3DBlendInvSrcAlpha`.
pub const BLEND_SRC_ALPHA: u32 = 5;
pub const BLEND_INV_SRC_ALPHA: u32 = 6;

/// `DrawOffScreenContact`'s blend state, the light list cleared.
pub fn blend_state(list: &mut DrawList) {
    list.imm(Call::Enable(capability::BLEND));
    list.imm(Call::SetBlendFunc(BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA));
    list.items.push(DrawItem::ClearLights);
}

/// `DrawLeadMarkers`' cross sizes: 6 units of the 640-wide interface
/// (`0.0015625` of the surface width, Hor+'s equivalent width) on the
/// player's target, 2 on an object of the type bits 0x55f0000, none
/// otherwise.
#[must_use]
pub fn cross_size(surface_width: f64, player_target: bool, type_bits: u32) -> Option<f32> {
    let unit = surface_width * e(0.001_562_5_f32);
    let size = if player_target {
        r(unit * 6.0)
    } else if type_bits & 0x55f_0000 != 0 {
        r(unit + unit)
    } else {
        return None;
    };
    (size != 0.0).then_some(size)
}

/// `DrawLeadMarkers`' cross at a lead marker's screen point: two red
/// arms of `size` pixels each way.
pub fn draw_lead_cross(list: &mut DrawList, at: Vector, size: f32) {
    let colours = line_colours(palette::RED.to_le_bytes());
    let (x, y) = (at.x, at.y);
    list.line(
        v(r(e(x) - e(size)), y, 0.0),
        v(add(size, x), y, 0.0),
        colours,
    );
    list.line(
        v(x, r(e(y) - e(size)), 0.0),
        v(x, add(size, y), 0.0),
        colours,
    );
}

/// `HudTargetMarkerColor(object)`: cyan when `get_type` fails; violet for
/// a waypoint (0x200), white for 0x10000000, red for 0x5000000; else the
/// reputation colour when the player sits in the client's ship bucket,
/// cyan otherwise.
#[must_use]
pub fn target_marker_colour(type_bits: Option<u32>, reputation: Option<u32>) -> u32 {
    let Some(t) = type_bits else {
        return palette::IDLE;
    };
    if t & 0x200 != 0 {
        palette::ORANGE
    } else if t & 0x1000_0000 != 0 {
        0xffff_ffff
    } else if t & 0x500_0000 != 0 {
        palette::RED
    } else {
        reputation.unwrap_or(palette::IDLE)
    }
}

/// `HudVectorAngle(x, y)`.
#[must_use]
pub fn vector_angle(x: f32, y: f32) -> f32 {
    let ax = x.abs();
    let ay = y.abs();
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let half_pi = 1.570_796_370_506_286_6_f64;
    let pi = 3.141_592_741_012_573_2_f64;
    if ax > ay {
        let a = (e(y) / e(ax)).atan();
        if x > 0.0 {
            return r(a - half_pi);
        }
        return r(half_pi - a);
    }
    let a = (-(e(x) / e(ay))).atan();
    if !(y < 0.0) {
        return r(a);
    }
    if a > 0.0 { r(pi - a) } else { r(-pi - a) }
}

/// The edge arrows' depth.
const ARROW_DEPTH: f32 = -1.3;
/// `0.0174533f`, degrees to radians.
const DEG: f32 = 0.017_453_3;

/// The point where the direction `local` (in the listener camera's frame)
/// leaves the view, at depth -1.3 on the Win3D camera `cam`: through a
/// side at `side` of its edge when `|y| * aspect` is below `|x|`, y on the
/// line; else through the top or bottom at `top` of its edge, x on the
/// line (`DrawWaypointArrow`: 0.945 and 0.945; `DrawOffScreenContact`:
/// 0.89 and 0.855). Hor+ widens the side edge.
#[must_use]
pub fn edge_point(cam: &Camera, local: Vector, side: f32, top: f32) -> Vector {
    let abs_x = e(local.x).abs();
    let abs_y_aspect = e(local.y).abs() * e(cam.aspect);
    let depth = e(-ARROW_DEPTH);
    if abs_y_aspect < abs_x {
        let mut edge = (e(cam.half_fov_x_deg) * e(DEG)).tan() * depth * e(side);
        edge *= cam.hor_plus_scale();
        if !(local.x > 0.0) {
            edge = -edge;
        }
        v(r(edge), r(e(local.y) / e(local.x) * edge), ARROW_DEPTH)
    } else {
        let mut edge = (e(cam.fov_y_deg) * e(DEG)).tan() * depth * e(top);
        if !(local.y > 0.0) {
            edge = -edge;
        }
        let y = r(edge);
        v(r(e(y) / (e(local.y) / e(local.x))), y, ARROW_DEPTH)
    }
}

/// `RotateMatrix((0, 0, 180))`.
fn spin_180() -> Matrix {
    crate::space_camera_first::rotate_matrix_z(180.0)
}

/// The arrow's orientation: `LookMatrix((x, y, 0)) * RotateMatrix((0, 0,
/// 180))`.
#[must_use]
pub fn arrow_orientation(local: Vector) -> Matrix {
    mul_matrix(&look_matrix(v(local.x, local.y, 0.0)), &spin_180())
}

/// An edge arrow's roll: `HudVectorAngle` of its orientation's third
/// column (rows 0 and 1).
#[must_use]
pub fn arrow_roll(orientation: &Matrix) -> f32 {
    vector_angle(orientation.m[0][2], orientation.m[1][2])
}

/// `IsCursorOverEdgeArrow(point, scale)`: the point through the Win3D
/// camera (a failure is a miss) within `(-1 / -1.3) * scale / near * near
/// * x-scale` pixels of the cursor.
#[must_use]
pub fn cursor_over(cam: &Camera, point: Vector, scale: f32, (cx, cy): (i32, i32)) -> bool {
    let Some((sx, sy, sz)) = cam.project(point) else {
        return false;
    };
    let dx = r(e(sx) - f64::from(cx));
    let dy = e(sy) - f64::from(cy);
    let dz = e(sz) - e(sz);
    let distance = (dz * dz + dy * dy + e(dx) * e(dx)).sqrt();
    let pick =
        e(-1.0_f32) / e(-1.3_f32) * e(scale) / e(cam.z_near) * e(cam.z_near) * e(cam.x_scale);
    pick >= distance
}

/// `FHudMeshRect`: a mesh box's left, width, top and bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshRect {
    pub left: f32,
    pub width: f32,
    pub top: f32,
    pub bottom: f32,
}

/// The plane a bar's quad lies in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarPlane {
    /// The reticle's x / y plane at z = 0 (`EmitReticleBarQuad`).
    Xy,
    /// The off-screen arrow's x / z plane at y = 0 (`EmitBarQuad`).
    Xz,
}

/// A bar's four vertices: left/bottom, right/bottom, right/top, left/top,
/// the right edge at `fraction` of the width for a fill.
fn bar_quad(list: &mut DrawList, rect: MeshRect, fraction: Option<f32>, plane: BarPlane) {
    let right = match fraction {
        Some(f) => r(e(f) * e(rect.width) + e(rect.left)),
        None => r(e(rect.left) + e(rect.width)),
    };
    let put = |list: &mut DrawList, x: f32, a: f32| match plane {
        BarPlane::Xy => list.imm(Call::Vertex(x, a, 0.0)),
        BarPlane::Xz => list.imm(Call::Vertex(x, 0.0, a)),
    };
    put(list, rect.left, rect.bottom);
    put(list, right, rect.bottom);
    put(list, right, rect.top);
    put(list, rect.left, rect.top);
}

/// A palette colour's R, G, B at three quarters (truncated).
fn dimmed(argb: u32) -> [u8; 3] {
    let b = argb.to_le_bytes();
    let q = |c: u8| u8::try_from(i32::from(c) * 3 / 4).unwrap_or(0);
    [q(b[0]), q(b[1]), q(b[2])]
}

/// The health and shield readings of a bar's object.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bars {
    /// A `CSimple` that is not an indestructible solar and has no type
    /// bit 1 or 2.
    pub health_bar: bool,
    /// `get_relative_health`.
    pub health: f32,
    /// `HudSampleShieldHitPoints`' "any shield active".
    pub shield_active: bool,
    /// The shield's current over its maximum (0 without a positive one).
    pub shield_fraction: f32,
}

/// The reticle's or the off-screen target's bars under `modelview`:
/// quads with the black backs, then the fills (health red, shield blue)
/// above 0, then each bar's frame as a line loop at three quarters of
/// its colour. The reticle sets its colours with four bytes, the arrow
/// with three.
pub fn draw_bars(
    list: &mut DrawList,
    modelview: Transform,
    plane: BarPlane,
    health_rect: MeshRect,
    shield_rect: MeshRect,
    bars: &Bars,
) {
    let colour = |list: &mut DrawList, rgb: [u8; 3]| match plane {
        BarPlane::Xy => list.imm(Call::Color4ubv([rgb[0], rgb[1], rgb[2], 0xff])),
        BarPlane::Xz => list.imm(Call::Color3ub(rgb[0], rgb[1], rgb[2])),
    };
    let full = |argb: u32| {
        let b = argb.to_le_bytes();
        [b[0], b[1], b[2]]
    };
    list.imm(Call::BindModelview(modelview));
    list.imm(Call::Begin(primitive::QUADS));
    colour(list, [0, 0, 0]);
    if bars.health_bar {
        bar_quad(list, health_rect, None, plane);
    }
    if bars.shield_active {
        bar_quad(list, shield_rect, None, plane);
    }
    if bars.health_bar && bars.health > 0.0 {
        colour(list, full(palette::RED));
        bar_quad(list, health_rect, Some(bars.health), plane);
    }
    if bars.shield_active && bars.shield_fraction > 0.0 {
        colour(list, full(palette::BLUE));
        bar_quad(list, shield_rect, Some(bars.shield_fraction), plane);
    }
    list.imm(Call::End);
    if bars.health_bar {
        list.imm(Call::Begin(primitive::LINE_LOOP));
        colour(list, dimmed(palette::RED));
        bar_quad(list, health_rect, None, plane);
        list.imm(Call::End);
    }
    if bars.shield_active {
        list.imm(Call::Begin(primitive::LINE_LOOP));
        colour(list, dimmed(palette::BLUE));
        bar_quad(list, shield_rect, None, plane);
        list.imm(Call::End);
    }
}

#[cfg(test)]
mod tests;
