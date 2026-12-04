//! The objective banner and the mission-log icon's flights
//! (`nn_story_star.cpp`'s `MissionObjectiveWindow`,
//! `MissionLogMoveToNNWindow` and `MissionLogMoveFromNNWindow`).
//!
//! The banner shows the story star's front objective (`ShowFrontObjective`)
//! upper-cased on one line: it fades in over half a second (the time runs
//! double while fading in), holds for 2.5 seconds and fades out over a
//! second, then the objective leaves the queue. Another NeuroNet window cuts
//! a banner in its first half straight to the fade-out and keeps the
//! objective; with the HUD not picking it goes at once (unless still fading
//! in). The icon flies from the screen's middle into the mission-log button
//! when the queue empties, and back out when a banner comes after more than
//! half a second idle.
//!
//! The port: the three windows' `Create`, `Update` and the banner's `Draw`
//! and `ShowFrontObjective`. The banner's pop of the queue and its delete
//! are the client's request (decision O70,
//! [`ClientRequest::EndObjectiveBanner`]): the client holds the story
//! star's lists (`story_star_model`) and runs `StoryStarTick` from the
//! NeuroNet bar's update ([`ClientRequest::StoryStarTick`]).

use crate::client::ClientRequest;
use neuron_client::ui::children::{
    ButtonInit, TextInit, create_button_control, create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;
use neuron_core::num::trunc_to_i32;

use super::arrival_text::char_upper;

/// The banner's factory class and window name.
pub const CLASS: &[u8] = b"MissionObjectiveWindow";
const CLASS_NAME: &str = "MissionObjectiveWindow";
/// The icon's flight into the mission-log button.
pub const MOVE_TO_CLASS: &[u8] = b"MissionLogMoveToNNWindow";
const MOVE_TO_NAME: &str = "MissionLogMoveToNNWindow";
/// The icon's flight back out.
pub const MOVE_FROM_CLASS: &[u8] = b"MissionLogMoveFromNNWindow";
const MOVE_FROM_NAME: &str = "MissionLogMoveFromNNWindow";

const ICON_MESH: &[u8] = b"interface\\NeuroNet\\icons\\NN_storystar.3db";
/// The banner's sound (`PlayOrRewindUiSoundSlot(0xf)`), not for a rank-up.
const BANNER_SOUND_SLOT: u32 = 0xf;
/// `G_NnPaletteArgb_679bb0` (0xFFE0C387) as its bytes; the banner's alpha
/// replaces the last.
const BANNER_COLOUR: [u8; 3] = [0x87, 0xc3, 0xe0];
const BANNER_BASE_ALPHA: u8 = 0xff;
/// The NeuroNet windows the banner yields to.
const YIELD_WINDOWS: [&[u8]; 4] = [
    b"NeuroNetMissionMessage",
    b"NN_Trade",
    b"NN_Scanner",
    b"NN_CommodityByBase",
];

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// The mission-log button's spot and the screen's middle.
fn button_spot() -> Vector {
    v(bits(0x3ed0_e561), bits(0x3eeb_020c), bits(0xbfa0_0000))
}
fn middle_spot() -> Vector {
    v(0.0, bits(0x3e94_7ae1), bits(0xbfa0_0000))
}

/// The banner (`MissionObjectiveWindow`).
#[derive(Default)]
pub struct MissionObjectiveWindow {
    pub control: WinControl,
    /// `+0x33c` "MissionObjectiveText".
    pub text: Option<NodeId>,
    /// `+0x328`.
    pub elapsed: f32,
    /// `+0x32c`, `+0x330`.
    pub holding: bool,
    pub fading_in: bool,
    /// `+0x332`.
    pub alpha: u8,
    /// `+0x334`.
    pub hold_time: f32,
    /// `+0x338`: cut short; the objective stays.
    pub interrupted: bool,
    /// The queue's front is the rank-up (no banner sound); given by the
    /// owner.
    pub rank_up: bool,
    /// `G_StoryStarIdleTime` at the banner's making; given by the owner.
    pub idle_time: f32,
    /// Its end asked of the client, which deletes the banner when the
    /// update that ran it returns; nothing more runs or draws in between.
    pub closed: bool,
}

impl MissionObjectiveWindow {
    /// The banner as its constructor leaves it.
    #[must_use]
    pub fn new(rank_up: bool, idle_time: f32) -> Self {
        Self {
            fading_in: true,
            alpha: 0xff,
            hold_time: 2.5,
            rank_up,
            idle_time,
            ..Self::default()
        }
    }

    /// The objective popped unless the banner was cut short, then
    /// `Win3DDeleteTree(this)`: asked of the client (decision O70).
    fn close(&mut self, ui: &mut Ui, id: NodeId) {
        self.closed = true;
        ui.request(ClientRequest::EndObjectiveBanner {
            window: id,
            pop: !self.interrupted,
        });
    }

    /// The HUD not picking (`HudIsMousePickBlocked`) or the local server
    /// held (`ShouldSkipLocalServerTick`).
    fn held(ui: &mut Ui) -> bool {
        crate::hud::contact_list::mouse_pick_blocked(ui) || ui.services.skip_local_server_tick()
    }

    fn mission_message_up(ui: &Ui) -> bool {
        ui.find_by_name(YIELD_WINDOWS[0]).is_some()
    }
}

impl Widget for MissionObjectiveWindow {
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
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    /// `MissionObjectiveWindow::Create`: the multi-line text, the banner
    /// sound unless it announces a rank-up, the icon's flight out after
    /// more than half a second idle (unless one flies), the offset
    /// `{0, 0, -1}`; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let mut text = None;
        ui.lend(id, self, |ui| {
            text = create_text_control(
                ui,
                id,
                b"MissionObjectiveText",
                &TextInit {
                    style: Some(b"MissionObjective"),
                    position: v(bits(0xbf04_1893), bits(0x3e83_126f), 0.0),
                    width: bits(0x3f82_f1aa),
                    height: bits(0x3cf5_c28f),
                    ids: 0,
                    justification: 1,
                    corner_anchor: true,
                    ..TextInit::default()
                },
            );
        });
        self.text = text;
        if let Some(t) = text.and_then(|t| ui.widget_mut::<TextControlWidget>(t)) {
            t.text.text.set_multi_line(true);
        }
        if !self.rank_up {
            ui.services.play_or_rewind_ui_sound_slot(BANNER_SOUND_SLOT);
        }
        if self.idle_time > 0.5 && ui.find_by_name(MOVE_FROM_CLASS).is_none() {
            ui.lend(id, self, |ui| {
                let _ = open_move(ui, false);
            });
        }
        base::set_offset(ui, id, self, v(0.0, 0.0, -1.0));
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `MissionObjectiveWindow::Update`: held without a mission message,
    /// a banner still fading in waits and any other goes; another NeuroNet
    /// window cuts a banner in its first half to the fade-out; then the
    /// frame's time (at most 0.05, doubled while fading in), the hold, and
    /// the alpha of the phase on the text.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if self.closed {
            return;
        }
        let message_up = Self::mission_message_up(ui);
        if Self::held(ui) && !message_up {
            if self.fading_in {
                return;
            }
            self.close(ui, id);
            return;
        }
        let bar = ui.find_by_name(super::main_button::CLASS);
        let other = super::main_button::has_active_panel(ui, bar)
            || crate::base::nav_services::has_service_window(ui)
            || YIELD_WINDOWS.iter().any(|w| ui.find_by_name(w).is_some());
        if other
            && (self.holding || self.fading_in)
            && f64::from(self.hold_time) * 0.5 > f64::from(self.elapsed)
        {
            self.fading_in = false;
            self.holding = false;
            self.elapsed = 0.0;
            self.interrupted = true;
        }
        let mut step = ui.frame_time;
        if step > 0.05 {
            step = f64::from(bits(0x3d4c_cccd));
        }
        if self.fading_in {
            step += step;
        }
        self.elapsed = (step + f64::from(self.elapsed)) as f32;
        if self.holding {
            if self.elapsed < self.hold_time {
                return;
            }
            self.holding = false;
            self.elapsed = (f64::from(self.elapsed) - f64::from(self.hold_time)) as f32;
        }
        let base_alpha = f64::from(BANNER_BASE_ALPHA);
        let alpha = if self.fading_in {
            let mut scale = f64::from(self.elapsed);
            if self.elapsed > 1.0 {
                self.elapsed = (f64::from(self.elapsed) - 1.0) as f32;
                self.fading_in = false;
                self.holding = true;
                scale = 1.0;
            }
            trunc_to_i32(base_alpha * scale) as u8
        } else {
            if self.elapsed > 1.0 {
                self.close(ui, id);
                return;
            }
            BANNER_BASE_ALPHA.wrapping_sub(trunc_to_i32(base_alpha * f64::from(self.elapsed)) as u8)
        };
        self.alpha = alpha;
        if let Some(t) = self.text {
            let [r, g, b] = BANNER_COLOUR;
            ui.property(t, Property::Colour([r, g, b, alpha], true));
        }
    }
    /// `Draw`: held, drawn only under a mission message; never once
    /// closed (the port's deferred delete).
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if self.closed || (Self::held(ui) && !Self::mission_message_up(ui)) {
            return;
        }
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
}

/// The icon's flight (`MissionLogMoveToNNWindow`,
/// `MissionLogMoveFromNNWindow`).
#[derive(Default)]
pub struct MissionLogMove {
    pub control: WinControl,
    /// Into the button (to) or out of it (from).
    pub to_button: bool,
    /// `+0x34c` "DummyMissionLog".
    pub icon: Option<NodeId>,
    /// `ButtonMover` (+0x328).
    pub mover: crate::hud::button_mover::ButtonMover,
}

impl Widget for MissionLogMove {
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
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    /// `Create`: the icon at the flight's start, the mover over 0.3 s into
    /// the button or 0.2 s out of it, no offset; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let (start, end, seconds) = if self.to_button {
            (middle_spot(), button_spot(), bits(0x3e99_999a))
        } else {
            (button_spot(), middle_spot(), bits(0x3e4c_cccd))
        };
        let mut icon = None;
        ui.lend(id, self, |ui| {
            icon = create_button_control(
                ui,
                id,
                b"DummyMissionLog",
                Some(ICON_MESH),
                &ButtonInit {
                    position: start,
                    ..ButtonInit::default()
                },
            );
        });
        self.icon = icon;
        self.mover.start(seconds);
        self.mover.add_button(icon, start, end);
        base::set_offset(ui, id, self, Vector::ZERO);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `Update`: once the flight is over the window deletes itself with its
    /// subtree; otherwise `Win3D`'s, then the mover.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if !self.mover.is_active() {
            ui.lend(id, self, |ui| ui.delete_tree(id));
            return;
        }
        ui.base_update(id);
        let dt = ui.frame_time;
        let _ = self.mover.update(ui, dt);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
}

/// The three `WINFACTORY`s.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || {
        Box::new(MissionObjectiveWindow::new(false, 0.0))
    });
    factory.register(MOVE_TO_NAME, || {
        Box::new(MissionLogMove {
            to_button: true,
            ..MissionLogMove::default()
        })
    });
    factory.register(MOVE_FROM_NAME, || Box::new(MissionLogMove::default()));
}

/// `WinFactoryCreate` of an icon flight at the root, into the button or out
/// of it.
pub fn open_move(ui: &mut Ui, to_button: bool) -> Option<NodeId> {
    let (name, class) = if to_button {
        (MOVE_TO_CLASS, MOVE_TO_NAME)
    } else {
        (MOVE_FROM_CLASS, MOVE_FROM_NAME)
    };
    let id = ui.create(
        Box::new(MissionLogMove {
            to_button,
            ..MissionLogMove::default()
        }),
        Some(class),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(name));
    }
    Some(id)
}

/// `WinFactoryCreate("MissionObjectiveWindow", ...)` at the root, and
/// `ShowFrontObjective` with the front's text (formatted by the owner):
/// upper-cased and on one line.
pub fn open(ui: &mut Ui, rank_up: bool, idle_time: f32, front_text: &[u16]) -> Option<NodeId> {
    let id = ui.create(
        Box::new(MissionObjectiveWindow::new(rank_up, idle_time)),
        Some(CLASS_NAME),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    let shown: Vec<u16> = char_upper(front_text)
        .into_iter()
        .filter(|&c| c != u16::from(b'\n'))
        .collect();
    let text = ui.widget::<MissionObjectiveWindow>(id).and_then(|w| w.text);
    if let Some(t) = text {
        ui.property(t, Property::SetText(Some(&shown)));
    }
    Some(id)
}

/// `G_MissionObjectiveWindow`.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_name(CLASS)
}

/// The banner's destructor's flight: with nothing more pending and no
/// flight into the button, the icon flies in.
pub fn on_banner_deleted(ui: &mut Ui, pending_empty: bool) {
    if pending_empty && ui.find_by_name(MOVE_TO_CLASS).is_none() {
        let _ = open_move(ui, true);
    }
}

#[cfg(test)]
mod tests;
