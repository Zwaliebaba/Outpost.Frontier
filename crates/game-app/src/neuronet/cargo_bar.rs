//! The hold bar (`cargo_bar_control.cpp`, the factory class
//! "CargoBarControl"): a quad strip filled to used / capacity with an
//! optional highlighted head and tail segment, a border and a
//! "used/capacity" tool tip. The NeuroNet inventory, dealer and repair
//! windows use it, the repair window as its rows' health bars.
//!
//! The port so far: the construction (`CargoBarControl::CargoBarControl`,
//! `Init` and `Create`'s INI keys), the attachment (`SetPosition`,
//! `SetOrientation`, `GetAttachPosition`, `GetAttachOrientation`), the hit
//! test and priority and `SetProperty`. `Draw` (the strip, the segments and
//! the border) and `Update`'s tool-tip feed while hovered come with the
//! NeuroNet windows' draw (D1141).

use neuron_client::ui::control::{WinControl, base, ray_hits_box};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::{Matrix, Transform, Vector};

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
    /// Nothing is drawn yet (D1141).
    fn draw(&mut self, _ui: &mut Ui, _id: NodeId, _host: &mut dyn DrawHost) {}
    fn mouse_enter(&mut self, _ui: &mut Ui, _id: NodeId, _ray: Vector) {
        self.hovered = true;
    }
    fn mouse_leave(&mut self, _ui: &mut Ui, _id: NodeId, _ray: Vector) {
        self.hovered = false;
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
