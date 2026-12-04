//! The hold bar (`cargo_bar_control.cpp`, the factory class
//! "CargoBarControl"): a quad strip filled to used / capacity with an
//! optional highlighted head and tail segment, a border and a
//! "used/capacity" tool tip. The NeuroNet inventory, dealer and repair
//! windows use it, the repair window as its rows' health bars.
//!
//! The whole control: the construction (`CargoBarControl::CargoBarControl`,
//! `Init` and `Create`'s INI keys), the attachment (`SetPosition`,
//! `SetOrientation`, `GetAttachPosition`, `GetAttachOrientation`), the hit
//! test and priority, `SetProperty`, `Draw` (the strip, the segments and
//! the border), `Update`'s tool-tip feed while hovered and the hover's
//! notices to the parent (`MouseEnter`, `MouseLeave`).

use neuron_client::ui::control::{WinControl, base, ray_hits_box, tell_parent};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::immediate::{Immediate, capability as cap, primitive as prim};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::pulse::HUD_CHROME_RGBA;
use neuron_client::ui::services::{HoverKey, ToolTipHover};
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::{Matrix, Transform, Vector};

/// The texts' buffers (`wchar_t[0x100]`).
const TEXT_CHARS: usize = 0x100;

/// `DrawBarQuad`: one filled quad in the current colour from `(x0, y0)`
/// over `width` and `height`, z 0.
fn bar_quad(imm: &mut dyn Immediate, x0: f32, y0: f32, width: f32, height: f32) {
    let x1 = (f64::from(x0) + f64::from(width)) as f32;
    let y1 = (f64::from(y0) + f64::from(height)) as f32;
    imm.begin(prim::QUADS);
    imm.vertex(x0, y0, 0.0);
    imm.vertex(x1, y0, 0.0);
    imm.vertex(x1, y1, 0.0);
    imm.vertex(x0, y1, 0.0);
    imm.end();
}

/// The factory class.
pub const CLASS: &str = "CargoBarControl";

/// The control (`CargoBarControl`'s `WinControl` face and its fields).
pub struct CargoBar {
    pub control: WinControl,
    /// `+0x32c`: the tool tip's caption prefix (`"%s %d/%d"`).
    pub tooltip2_ids: i32,
    /// `+0x330`, `+0x334`.
    pub capacity: f32,
    pub used: f32,
    /// `+0x338`, `+0x33c`.
    pub tail_segment: f32,
    pub head_segment: f32,
    /// `+0x340` "color", the bytes R, G, B, A.
    pub color: [u8; 4],
    /// `+0x344` "color_highlight".
    pub highlight_color: [u8; 4],
    /// `+0x348`.
    pub horizontal: bool,
    /// `+0x349`: set by `MouseEnter`, cleared by `MouseLeave`.
    pub hovered: bool,
    /// `+0x34a`.
    pub tooltip: bool,
    /// `+0x34b`: properties 0x2c and 0x2d.
    pub lit: bool,
    /// `+0x34c`.
    pub border: bool,
    /// `+0x34d`.
    pub show: bool,
}

impl Default for CargoBar {
    /// `CargoBarControl::CargoBarControl`: everything zero but the border
    /// and the show flag, and the segment colour yellow.
    fn default() -> Self {
        Self {
            control: WinControl::default(),
            tooltip2_ids: 0,
            capacity: 0.0,
            used: 0.0,
            tail_segment: 0.0,
            head_segment: 0.0,
            color: [0; 4],
            highlight_color: [0xff, 0xff, 0, 0xff],
            horizontal: false,
            hovered: false,
            tooltip: false,
            lit: false,
            border: true,
            show: true,
        }
    }
}

/// The arguments of `CargoBarControl::Init` after the mesh path.
#[derive(Clone, Copy, Debug, Default)]
pub struct CargoBarInit<'a> {
    pub offset: Vector,
    pub hardpoint: Option<&'a [u8]>,
    pub half_extents: Vector,
    pub horizontal: bool,
    pub tooltip2_ids: i32,
    /// The colours as the reference's dwords (little-endian R, G, B, A).
    pub color: u32,
    pub highlight_color: u32,
}

impl CargoBar {
    /// `Draw`'s strip along one axis: `length` the bar's extent along it
    /// (doubled half extent) and `half` that half extent. Answers each
    /// quad as (start, length) along the axis, in order: the head segment
    /// (from the start), the tail segment (ending at the used length) and
    /// the fill between them, with the colour of each (the segments' in
    /// the highlight colour, opaque).
    fn strip(&self, length: f32, half: f32) -> Vec<(f32, f32, [u8; 4])> {
        let f = f64::from;
        let segment = [
            self.highlight_color[0],
            self.highlight_color[1],
            self.highlight_color[2],
            0xff,
        ];
        let mut quads = Vec::new();
        let mut head = 0.0_f32;
        if self.head_segment != 0.0 {
            head = (f(self.head_segment) / f(self.capacity) * f(length)) as f32;
            quads.push((-half, head, segment));
        }
        let inverse = 1.0 / f(self.capacity);
        let used = (inverse * f(self.used) * f(length)) as f32;
        let mut tail = 0.0_f32;
        if self.tail_segment != 0.0 {
            tail = (inverse * f(self.tail_segment) * f(length)) as f32;
            let start = (f(used) - f(half) - f(tail)) as f32;
            quads.push((start, tail, segment));
        }
        let fill = (f(used) - f(head) - f(tail)) as f32;
        quads.push(((f(head) - f(half)) as f32, fill, self.color));
        quads
    }

    /// `Draw`'s own part after `WinControl::Draw`: at the orientation and
    /// the position plus the offset, without texture or depth test, the
    /// strip (nothing with no capacity, or with no extent along the bar)
    /// and, with the border, a line loop in the HUD chrome colour.
    fn draw_bar(&self, ui: &Ui, id: NodeId, imm: &mut dyn Immediate) {
        let Some(n) = ui.node(id) else { return };
        let p = n.position;
        let o = self.control.offset;
        let at = Vector::new(p.x + o.x, p.y + o.y, p.z + o.z);
        imm.bind_modelview(&Transform::new(n.orientation, at));
        imm.disable(cap::TEXTURE_2D);
        imm.disable(cap::DEPTH_TEST);
        let h = self.control.half_extents;
        if self.capacity != 0.0 {
            let width = h.x + h.x;
            let height = h.y + h.y;
            if self.horizontal {
                if width != 0.0 {
                    for (start, length, color) in self.strip(width, h.x) {
                        imm.color4ubv(color);
                        bar_quad(imm, start, -h.y, length, height);
                    }
                }
            } else if height != 0.0 {
                for (start, length, color) in self.strip(height, h.y) {
                    imm.color4ubv(color);
                    bar_quad(imm, -h.x, start, width, length);
                }
            }
        }
        if self.border {
            imm.color4ubv(HUD_CHROME_RGBA);
            imm.begin(prim::LINE_LOOP);
            imm.vertex(-h.x, -h.y, 0.0);
            imm.vertex(h.x, -h.y, 0.0);
            imm.vertex(h.x, h.y, 0.0);
            imm.vertex(-h.x, h.y, 0.0);
            imm.end();
        }
    }

    /// `Update`'s tool tip while the bar has one and is hovered: with
    /// `tooltip2` the caption `"<text> used/capacity"`, else with a tool
    /// tip id that id (also the key), else `"used/capacity"`; a caption is
    /// keyed by the bar.
    fn tool_tip(&self, ui: &Ui, id: NodeId) -> Option<ToolTipHover> {
        if !self.tooltip || !self.hovered {
            return None;
        }
        let counts = || {
            let (used, capacity) = (
                neuron_core::num::trunc_to_i32(f64::from(self.used)),
                neuron_core::num::trunc_to_i32(f64::from(self.capacity)),
            );
            format!("{used}/{capacity}")
        };
        let caption = |text: Vec<u16>| {
            let mut text = text;
            text.truncate(TEXT_CHARS - 1);
            ToolTipHover {
                key: HoverKey::Object(id),
                ids_alt: 0,
                caption: Some(text),
                ..ToolTipHover::default()
            }
        };
        if self.tooltip2_ids != 0 {
            let mut text = super::arrival_text::ids_text(
                ui.catalogs.as_deref(),
                self.tooltip2_ids.cast_unsigned(),
                0xff,
            );
            text.push(u16::from(b' '));
            text.extend(counts().encode_utf16());
            Some(caption(text))
        } else if self.control.tooltip_ids != 0 {
            Some(ToolTipHover {
                key: HoverKey::Ids(self.control.tooltip_ids),
                ids_alt: self.control.tooltip_ids,
                ..ToolTipHover::default()
            })
        } else {
            Some(caption(counts().encode_utf16().collect()))
        }
    }

    /// The attachment to the parent's hardpoint: identity and zero, then
    /// the parent control's transform of the hardpoint (`GetHardpointTransform`).
    fn attach(&mut self, ui: &Ui, parent: Option<NodeId>, hardpoint: &[u8]) {
        self.control.attach_orientation = Matrix::IDENTITY;
        self.control.attach_position = Vector::ZERO;
        if let Some(p) = parent.and_then(|p| ui.win_control(p)) {
            let (found, transform) = p.hardpoint_transform(hardpoint);
            if found {
                self.control.attach_orientation = transform.rotation;
                self.control.attach_position = transform.translation;
            }
        }
    }

    /// `CargoBarControl::Init`.
    pub fn init(&mut self, ui: &mut Ui, id: NodeId, mesh: &[u8], init: &CargoBarInit<'_>) {
        let _ = base::set_mesh(ui, id, &mut self.control, mesh, b"");
        self.control.offset = init.offset;
        if let Some(hardpoint) = init.hardpoint {
            let parent = ui.parent(id);
            self.attach(ui, parent, hardpoint);
        }
        self.control.half_extents = init.half_extents;
        self.horizontal = init.horizontal;
        self.tooltip2_ids = init.tooltip2_ids;
        self.tooltip = init.tooltip2_ids != 0;
        self.color = init.color.to_le_bytes();
        self.highlight_color = init.highlight_color.to_le_bytes();
    }

    /// `GetAttachPosition`: the attach position while the parent is a
    /// `WinControl`, else zero (the bar does not test whether it found the
    /// hardpoint, as `WinControl`'s does).
    fn attach_position(&self, ui: &Ui, id: NodeId) -> Vector {
        match ui.parent(id) {
            Some(p) if ui.is_win_control(p) => self.control.attach_position,
            _ => Vector::ZERO,
        }
    }

    /// `GetAttachOrientation`.
    fn attach_orientation(&self, ui: &Ui, id: NodeId) -> Matrix {
        match ui.parent(id) {
            Some(p) if ui.is_win_control(p) => self.control.attach_orientation,
            _ => Matrix::IDENTITY,
        }
    }

    /// `Create`'s INI keys (`mesh`, `offset`, `hardpoint`, `mouse_size`,
    /// `horizontal`, `tooltip`, `tooltip2`, `color`, `color_highlight`).
    fn read_ini(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        ini: &mut neuron_core::ini::IniReader,
    ) {
        let rgba = |ini: &mut neuron_core::ini::IniReader| {
            let v2 = ini.value_float(2);
            let v1 = ini.value_float(1);
            let v0 = ini.value_float(0);
            let v3 = ini.value_float(3);
            // ftol to an int, then its low byte.
            [v0, v1, v2, v3].map(|v| v as i32 as u8)
        };
        let vector = |ini: &mut neuron_core::ini::IniReader| {
            let y = ini.value_float(1) as f32;
            let x = ini.value_float(0) as f32;
            let z = ini.value_float(2) as f32;
            Vector::new(x, y, z)
        };
        while ini.read_value() {
            if ini.is_value(b"mesh") {
                let path = ini.value_string();
                let _ = base::set_mesh(ui, id, &mut self.control, &path, b"");
            }
            if ini.is_value(b"offset") {
                self.control.offset = vector(ini);
            } else if ini.is_value(b"hardpoint") {
                let name = ini.value_string();
                self.attach(ui, parent, &name);
            } else if ini.is_value(b"mouse_size") {
                self.control.half_extents = vector(ini);
            } else if ini.is_value(b"horizontal") {
                self.horizontal = ini.value_float(0) != 0.0;
            } else if ini.is_value(b"tooltip") {
                self.tooltip = ini.value_float(0) != 0.0;
            } else if ini.is_value(b"tooltip2") {
                self.tooltip2_ids = ini.value_float(0) as i32;
                self.tooltip = true;
            } else if ini.is_value(b"color") {
                self.color = rgba(ini);
            } else if ini.is_value(b"color_highlight") {
                self.highlight_color = rgba(ini);
            }
        }
    }
}

impl Widget for CargoBar {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&WinControl> {
        Some(&self.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut WinControl> {
        Some(&mut self.control)
    }
    /// `CargoBarControl::HitTest`: the half extents at the orientation and
    /// the position plus the offset; no instance, no hit offset and no word
    /// to the parent.
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        let Some(n) = ui.node(id) else { return false };
        let p = n.position;
        let o = self.control.offset;
        let at = Vector::new(p.x + o.x, p.y + o.y, p.z + o.z);
        ray_hits_box(
            self.control.half_extents,
            &Transform::new(n.orientation, at),
            ray,
        )
    }
    /// `CargoBarControl::SetPosition`: `WinControl`'s with the attach
    /// position added.
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        let a = self.attach_position(ui, id);
        let placed = Vector::new(a.x + position.x, a.y + position.y, a.z + position.z);
        base::set_position(ui, id, &mut self.control, placed);
    }
    /// `CargoBarControl::SetOrientation`: the orientation times the attach
    /// orientation.
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        let attach = self.attach_orientation(ui, id);
        base::set_orientation(
            ui,
            id,
            &mut self.control,
            neuron_core::math::mul_matrix(&orientation, &attach),
        );
    }
    /// `CargoBarControl::Create`: `Win3D::Create`, then the INI keys of a
    /// `[BaseFrame]` child.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        payload: &mut Payload<'_>,
    ) -> bool {
        let ok = ui.base_create(id, parent);
        if ok && let Payload::Ini(ini) = payload {
            self.read_ini(ui, id, parent, ini);
        }
        ok
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `CargoBarControl::Update`: the tool tip fed while hovered
    /// (`NnToolTipFeedHover`), then `Win3D::Update`.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if let Some(hover) = self.tool_tip(ui, id) {
            ui.feed_tooltip_hover(&hover);
        }
        ui.base_update(id);
    }
    /// `CargoBarControl::Draw`: nothing while hidden by property 2; else
    /// `WinControl::Draw` (the mesh and the children), then the strip and
    /// the border (slot 39 is `WinControl`'s empty one).
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if !self.show {
            return;
        }
        base::draw(ui, id, &self.control, host);
        if let Some(imm) = host.immediate() {
            self.draw_bar(ui, id, imm);
        }
    }
    /// `MouseEnter`: hovered, and the parent control hears 0x2c.
    fn mouse_enter(&mut self, ui: &mut Ui, id: NodeId, _ray: Vector) {
        self.hovered = true;
        let _ = tell_parent(ui, id, 0x2c, 0);
    }
    /// `MouseLeave`: not hovered, and the parent control hears 0x2d.
    fn mouse_leave(&mut self, ui: &mut Ui, id: NodeId, _ray: Vector) {
        self.hovered = false;
        let _ = tell_parent(ui, id, 0x2d, 0);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// Slot 27: 0x64.
    fn hit_priority(&self, _node_priority: i32) -> i32 {
        0x64
    }
    /// `CargoBarControl::SetProperty`: every message answers 0 and none
    /// reaches `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::Hidden(hide) => {
                if let Some(n) = ui.node_mut(id) {
                    if hide {
                        n.flags &= 0xfc;
                    } else {
                        n.flags |= 3;
                    }
                }
            }
            Property::Inactive(inactive) => self.show = !inactive,
            Property::ToolTip(ids) => {
                self.control.tooltip_ids = ids;
                self.tooltip = ids != 0;
            }
            Property::Other(0x19, a, _) => self.border = a & 0xffff_0000 == 0,
            Property::Other(0x2c, ..) => self.lit = true,
            Property::Other(0x2d, ..) => self.lit = false,
            Property::Other(0x3f, a, _) => self.color = (a as u32).to_le_bytes(),
            // FILD of a qword with a zero high dword: unsigned.
            Property::Other(0x40, a, b) => {
                self.capacity = a as u32 as f32;
                self.used = b as u32 as f32;
            }
            Property::Other(0x41, a, b) => {
                self.tail_segment = a as u32 as f32;
                self.head_segment = b as u32 as f32;
            }
            _ => {}
        }
        0
    }
}

/// `WINFACTORY<CargoBarControl>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS, || Box::new(CargoBar::default()));
}

/// `WinControl::CreateCargoBarControl`: the factory's bar, then `Init`.
pub fn create(
    ui: &mut Ui,
    parent: NodeId,
    name: &[u8],
    mesh: &[u8],
    init: &CargoBarInit<'_>,
) -> Option<NodeId> {
    let id = ui.create_by_class(
        Some(name),
        CLASS.as_bytes(),
        Some(parent),
        &mut Payload::None,
    )?;
    ui.with_widget(id, (), |w, ui| {
        if let Some(bar) = w.as_any_mut().downcast_mut::<CargoBar>() {
            bar.init(ui, id, mesh, init);
        }
    });
    Some(id)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use neuron_client::ui::immediate::{Call, ImmediateLog};
    use neuron_client::ui::quad_batch::QuadBatcher;
    use neuron_client::ui::widescreen::Surface;

    /// A draw host that records the immediate calls.
    struct Host {
        quads: QuadBatcher,
        log: ImmediateLog,
    }

    impl DrawHost for Host {
        fn quads(&mut self) -> &mut QuadBatcher {
            &mut self.quads
        }
        fn immediate(&mut self) -> Option<&mut dyn Immediate> {
            Some(&mut self.log)
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    /// The notices a parent heard: the message and its sender.
    type Heard = Rc<RefCell<Vec<(i32, NodeId)>>>;

    /// A parent control recording the children's notices.
    struct Parent {
        control: WinControl,
        heard: Heard,
    }

    impl Widget for Parent {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn win_control(&self) -> Option<&WinControl> {
            Some(&self.control)
        }
        fn win_control_mut(&mut self) -> Option<&mut WinControl> {
            Some(&mut self.control)
        }
        fn property(&mut self, _ui: &mut Ui, _id: NodeId, property: Property<'_>) -> isize {
            if let Property::FromChild { msg, from, .. } = property {
                self.heard.borrow_mut().push((msg, from));
            }
            0
        }
    }

    fn bar_under_parent() -> (Ui, NodeId, Heard) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        register(&mut ui.factory);
        let heard = Rc::default();
        let parent = ui
            .create(
                Box::new(Parent {
                    control: WinControl::default(),
                    heard: Rc::clone(&heard),
                }),
                None,
                None,
                &mut Payload::None,
            )
            .expect("the parent");
        let init = CargoBarInit {
            half_extents: Vector::new(2.0, 1.0, 0.0),
            horizontal: true,
            color: 0x8040_2010,
            highlight_color: 0x0000_ffff,
            ..CargoBarInit::default()
        };
        let bar = create(&mut ui, parent, b"bar", b"", &init).expect("the bar");
        (ui, bar, heard)
    }

    fn draw(ui: &mut Ui, bar: NodeId) -> Vec<Call> {
        let mut host = Host {
            quads: QuadBatcher::new(),
            log: ImmediateLog::default(),
        };
        ui.with_widget(bar, (), |w, ui| w.draw(ui, bar, &mut host));
        host.log.calls
    }

    fn quad(x0: f32, y0: f32, x1: f32, y1: f32) -> [Call; 6] {
        [
            Call::Begin(prim::QUADS),
            Call::Vertex(x0, y0, 0.0),
            Call::Vertex(x1, y0, 0.0),
            Call::Vertex(x1, y1, 0.0),
            Call::Vertex(x0, y1, 0.0),
            Call::End,
        ]
    }

    fn border(h: Vector) -> Vec<Call> {
        vec![
            Call::Color4ubv(HUD_CHROME_RGBA),
            Call::Begin(prim::LINE_LOOP),
            Call::Vertex(-h.x, -h.y, 0.0),
            Call::Vertex(h.x, -h.y, 0.0),
            Call::Vertex(h.x, h.y, 0.0),
            Call::Vertex(-h.x, h.y, 0.0),
            Call::End,
        ]
    }

    /// `Draw`: the head segment from the left edge, the tail segment
    /// ending at the used length, the fill between them, then the border.
    #[test]
    fn a_horizontal_bar_draws_its_segments_fill_and_border() {
        let (mut ui, bar, _) = bar_under_parent();
        ui.property(bar, Property::Other(0x40, 10, 6));
        ui.property(bar, Property::Other(0x41, 1, 2));
        let calls = draw(&mut ui, bar);
        let segment = Call::Color4ubv([0xff, 0xff, 0, 0xff]);
        let mut expected = vec![
            Call::BindModelview(Transform::new(Matrix::IDENTITY, Vector::ZERO)),
            Call::Disable(cap::TEXTURE_2D),
            Call::Disable(cap::DEPTH_TEST),
            segment,
        ];
        // Width 4: head 2 / 10 of it, used 6 / 10, tail 1 / 10.
        expected.extend(quad(-2.0, -1.0, -1.2, 1.0));
        expected.push(segment);
        // The tail starts at used - half - tail, evaluated from the
        // stored floats (2.4f, 0.4f) in double, as the reference does.
        let (used, tail) = (f64::from(2.4_f32), f64::from(0.4_f32));
        let start = (used - 2.0 - tail) as f32;
        let end = (f64::from(start) + tail) as f32;
        expected.extend(quad(start, -1.0, end, 1.0));
        expected.push(Call::Color4ubv([0x10, 0x20, 0x40, 0x80]));
        expected.extend(quad(-1.2, -1.0, 0.0, 1.0));
        expected.extend(border(Vector::new(2.0, 1.0, 0.0)));
        assert_eq!(calls, expected);
    }

    /// With no capacity only the border; without the border (0x19 with a
    /// high word) nothing; hidden by property 2, not even the state.
    #[test]
    fn an_empty_bar_draws_its_border_only_and_a_hidden_one_nothing() {
        let (mut ui, bar, _) = bar_under_parent();
        let calls = draw(&mut ui, bar);
        assert_eq!(calls[3..], border(Vector::new(2.0, 1.0, 0.0))[..]);
        ui.property(bar, Property::Other(0x19, 0x1_0000, 0));
        assert_eq!(draw(&mut ui, bar).len(), 3);
        ui.property(bar, Property::Inactive(true));
        assert!(draw(&mut ui, bar).is_empty());
    }

    /// A vertical bar fills bottom-up across its full width.
    #[test]
    fn a_vertical_bar_fills_bottom_up() {
        let (mut ui, bar, _) = bar_under_parent();
        ui.with_widget(bar, (), |w, _| {
            let b = w.as_any_mut().downcast_mut::<CargoBar>().unwrap();
            b.horizontal = false;
            b.border = false;
        });
        ui.property(bar, Property::Other(0x40, 4, 1));
        let calls = draw(&mut ui, bar);
        // Height 2, used a quarter of it.
        let mut expected = vec![Call::Color4ubv([0x10, 0x20, 0x40, 0x80])];
        expected.extend(quad(-2.0, -1.0, 2.0, -0.5));
        assert_eq!(calls[3..], expected[..]);
    }

    /// `MouseEnter` and `MouseLeave` tell the parent (0x2c, 0x2d); while
    /// hovered with a tool tip, `Update` feeds `"used/capacity"` keyed by
    /// the bar, or the tool tip id keyed by itself.
    #[test]
    fn the_hover_tells_the_parent_and_feeds_the_tool_tip() {
        let (mut ui, bar, heard) = bar_under_parent();
        ui.property(bar, Property::Other(0x40, 10, 6));
        let tip = |ui: &mut Ui| {
            ui.with_widget(bar, None, |w, ui| {
                w.as_any()
                    .downcast_ref::<CargoBar>()
                    .unwrap()
                    .tool_tip(ui, bar)
            })
        };
        assert_eq!(tip(&mut ui), None);
        ui.with_widget(bar, (), |w, ui| w.mouse_enter(ui, bar, Vector::ZERO));
        assert_eq!(*heard.borrow(), [(0x2c, bar)]);
        // No tool tip: nothing fed.
        assert_eq!(tip(&mut ui), None);
        ui.with_widget(bar, (), |w, _| {
            w.as_any_mut().downcast_mut::<CargoBar>().unwrap().tooltip = true;
        });
        let hover = tip(&mut ui).expect("a caption");
        assert_eq!(hover.key, HoverKey::Object(bar));
        assert_eq!(hover.caption, Some("6/10".encode_utf16().collect()));
        ui.property(bar, Property::ToolTip(0x123));
        let hover = tip(&mut ui).expect("the id");
        assert_eq!((hover.key, hover.ids_alt), (HoverKey::Ids(0x123), 0x123));
        assert_eq!(hover.caption, None);
        ui.with_widget(bar, (), |w, ui| w.mouse_leave(ui, bar, Vector::ZERO));
        assert_eq!(*heard.borrow(), [(0x2c, bar), (0x2d, bar)]);
        assert_eq!(tip(&mut ui), None);
    }
}
