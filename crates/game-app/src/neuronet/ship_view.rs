//! The 3D ship view (`ship_view_control.cpp`, the factory class
//! "ShipViewControl"): a control that shows a ship archetype and its
//! equipment in a box of the window, lit by three lights, turned by the
//! mouse.
//!
//! The port so far: the construction, `Create` (with its INI keys), `Init`
//! (`WinControl::CreateShipViewControl`), `SetPosition` (`Win3D`'s own),
//! `Update` (no child walk), `SetProperty`'s two own messages and the
//! selection (`SelectHpClass`, `SelectEquipDesc`, `SelectGood`). The
//! ship's mesh, its equipment, the lights, the draw and the drag (D1143)
//! come with the NeuroNet windows that show a ship.

use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::{Matrix, Vector};

/// The factory class.
pub const CLASS: &[u8] = b"ShipViewControl";
const CLASS_NAME: &str = "ShipViewControl";

/// `G_HudChromeColorRgba`, the default rectangle and wire colours.
const HUD_CHROME_RGBA: [u8; 4] = [0x87, 0xc3, 0xe0, 0xc0];

/// `ShipViewControl`'s `WinControl` face and the view's settings.
pub struct ShipViewControl {
    pub control: WinControl,
    /// `+0x46c` `rot_speed`.
    pub rot_speed: [f32; 3],
    /// `+0x45c` `offset`: the view's offset.
    pub view_offset: [f32; 3],
    /// `+0x37c` `object_ypr`.
    pub object_ypr: [f32; 3],
    /// `+0x488` `viewSize`.
    pub view_size: [f32; 3],
    /// `+0x4f9`: bit 2 the rectangle shown, bit 3 the wire frame.
    pub view_flags: u8,
    /// `+0x4c0`, `+0x4bc`: the bytes R, G, B, A.
    pub rect_color: [u8; 4],
    pub wire_color: [u8; 4],
    /// `+0x500`.
    pub mode: i32,
    /// `+0x4d0`: the vertical field of view.
    pub fov_y: f32,
    /// The ship (`LoadShip`), its hardpoints and their items
    /// (`LoadEquipment`), the hardpoint list.
    pub hardpoints: super::ship_hardpoints::ShipHardpoints,
    /// `SelHpClass`, `SelWeapon`, `SelShield` (`+0x4fc` to `+0x504`): the
    /// selected item's hp class and mount types, which the draw marks
    /// on the ship (D1143).
    pub selection: super::ship_hardpoints::GoodMount,
    /// `SelInstance` (`+0x508`): the selected equipment instance, -1 for
    /// none.
    pub sel_instance: i64,
}

impl Default for ShipViewControl {
    /// `ShipViewControl::ShipViewControl` (the view's own fields; the
    /// lights and the camera are D1143's).
    fn default() -> Self {
        Self {
            control: WinControl::default(),
            rot_speed: [0.0; 3],
            view_offset: [0.0; 3],
            object_ypr: [0.0; 3],
            view_size: [0.0; 3],
            view_flags: 0,
            rect_color: HUD_CHROME_RGBA,
            wire_color: HUD_CHROME_RGBA,
            mode: 2,
            fov_y: 25.0,
            hardpoints: super::ship_hardpoints::ShipHardpoints::default(),
            selection: super::ship_hardpoints::GoodMount::default(),
            sel_instance: -1,
        }
    }
}

/// The arguments of `ShipViewControl::Init` (the hardpoint left out: the
/// windows that call it pass none).
#[derive(Clone, Debug, Default)]
pub struct ShipViewInit {
    pub rot_speed: [f32; 3],
    pub offset: [f32; 3],
    pub ypr: [f32; 3],
    pub view_size: [f32; 3],
    pub show_rect: bool,
    pub show_wire: bool,
    /// The colours as the reference's dwords (bytes R, G, B, A in memory).
    pub rect_color: u32,
    pub wire_color: u32,
}

impl ShipViewControl {
    /// `ShipViewControl::Init`.
    pub fn init(&mut self, init: &ShipViewInit) {
        self.rot_speed = init.rot_speed;
        self.view_offset = init.offset;
        self.object_ypr = init.ypr;
        self.view_size = init.view_size;
        let mut bits = (self.view_flags & !4) | if init.show_rect { 4 } else { 0 };
        bits = (bits & !8) | if init.show_wire { 8 } else { 0 };
        self.view_flags = bits;
        self.rect_color = init.rect_color.to_le_bytes();
        self.wire_color = init.wire_color.to_le_bytes();
    }

    /// `SelectHpClass`, `SelectEquipDesc` and `SelectGood`, which differ
    /// only in where the hp class comes from: the selection's hp class
    /// and mount types, view flag 0x20 set to `flag` and 0x10 cleared,
    /// no instance.
    pub fn select_mount(&mut self, mount: super::ship_hardpoints::GoodMount, flag: bool) {
        self.selection = mount;
        self.view_flags = (self.view_flags & 0xcf) | if flag { 0x20 } else { 0 };
        self.sel_instance = -1;
    }

    /// `Create`'s INI keys (each tested in turn; `viewSize` skips the
    /// `hardpoint` test, which the port leaves out with the hardpoint).
    fn read_ini(&mut self, ini: &mut neuron_core::ini::IniReader) {
        fn three(ini: &mut neuron_core::ini::IniReader) -> [f32; 3] {
            let y = ini.value_float(1) as f32;
            let x = ini.value_float(0) as f32;
            let z = ini.value_float(2) as f32;
            [x, y, z]
        }
        fn colour(ini: &mut neuron_core::ini::IniReader) -> [u8; 4] {
            // Components 2, 1, 0, then 3; each times 255 through ftol.
            let byte = |v: f32| neuron_core::num::trunc_to_i32(f64::from(v) * 255.0) as u8;
            let v2 = ini.value_float(2) as f32;
            let v1 = ini.value_float(1) as f32;
            let v0 = ini.value_float(0) as f32;
            let b3 = byte(ini.value_float(3) as f32);
            [byte(v0), byte(v1), byte(v2), b3]
        }
        while ini.read_value() {
            if ini.is_value(b"rot_speed") {
                self.rot_speed = three(ini);
            }
            if ini.is_value(b"offset") {
                self.view_offset = three(ini);
            }
            if ini.is_value(b"object_ypr") {
                self.object_ypr = three(ini);
            }
            if ini.is_value(b"viewSize") {
                self.view_size = three(ini);
            }
            if ini.is_value(b"show_rect") {
                let bit = if ini.value_float(0) as f32 != 0.0 {
                    4
                } else {
                    0
                };
                self.view_flags = (self.view_flags & !4) | bit;
            }
            if ini.is_value(b"show_wireframe") {
                let bit = if ini.value_float(0) as f32 != 0.0 {
                    8
                } else {
                    0
                };
                self.view_flags = (self.view_flags & !8) | bit;
            }
            if ini.is_value(b"rect_color") {
                self.rect_color = colour(ini);
            }
            if ini.is_value(b"wire_color") {
                self.wire_color = colour(ini);
            }
        }
    }
}

impl Widget for ShipViewControl {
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
    /// The view's hit test is its screen box (D1143); the control's own
    /// until then.
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    /// Slot 5 is `Win3D`'s own copy of the position, not `WinControl`'s.
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        ui.base_set_position(id, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `ShipViewControl::Create`: `Win3D::Create`, then the INI keys.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        payload: &mut Payload<'_>,
    ) -> bool {
        let _ = ui.base_create(id, parent);
        if let Payload::Ini(ini) = payload {
            self.read_ini(ini);
        }
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `ShipViewControl::Update`: no child walk; the turn of the ship's
    /// instance comes with its mesh (D1143).
    fn update(&mut self, _ui: &mut Ui, _id: NodeId) {}
    /// The view's draw: D1143.
    fn draw(&mut self, _ui: &mut Ui, _id: NodeId, _host: &mut dyn DrawHost) {}
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `ShipViewControl::SetProperty`: 0x19 (bit 3 from the low word) and
    /// 0x4c (the mode); anything else `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::Other(0x19, a, _) => {
                let bit = if a as u16 != 0 { 8 } else { 0 };
                self.view_flags = (self.view_flags & !8) | bit;
                0
            }
            Property::Other(0x4c, a, _) => {
                self.mode = a as i32;
                0
            }
            other => base::property(ui, id, self, other),
        }
    }
}

/// `WINFACTORY<ShipViewControl>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(ShipViewControl::default()));
}

/// `WinControl::CreateShipViewControl`: the control made under `parent`
/// through the factory, then `Init`.
pub fn create_ship_view_control(
    ui: &mut Ui,
    parent: NodeId,
    name: &[u8],
    init: &ShipViewInit,
) -> Option<NodeId> {
    let id = ui.create_by_class(Some(name), CLASS, Some(parent), &mut Payload::None)?;
    if let Some(w) = ui.widget_mut::<ShipViewControl>(id) {
        w.init(init);
    }
    Some(id)
}
