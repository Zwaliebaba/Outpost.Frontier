//! The arrival caption (`NnArrivalText`, `nn_modal.cpp`, the factory class
//! "NN_ArrivalText"): "<SYSTEM> SYSTEM." and its variants, typed out on
//! arrival and torn down after a hold time.
//!
//! The port so far: the construction (`NnArrivalText::NnArrivalText` and
//! `Create`), `EnsureNnArrivalText` ([`ensure`]), `ShowSystemArrival`
//! ([`show_system_arrival`]), `NnArrivalTextShowSystemNow`
//! ([`show_system_now`]) and the caption's `Update` (the letterbox wait,
//! the delay and hold countdowns, the typing, the teardown when a NeuroNet
//! panel, the mission-objective banner or the comm window is up).
//!
//! The player's system's `strid_name` (`PlayerSystemStridName`:
//! `Universe::get_system(GetPlayerStarSystemId())`'s, 0 without a system)
//! is the caller's argument.

use neuron_client::ui::children::{TextInit, create_text_control};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};

use super::main_button::{self, NnMainButton};
use neuron_core::catalog::TextCatalogs;
use neuron_core::math::{Matrix, Vector};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_ArrivalText";
/// The class name as the factory registers it.
const CLASS_NAME: &str = "NN_ArrivalText";

/// The formats: "%s, %s System." (a name and the system), "%s System."
/// and "%s System, %s Space." (the system and its region).
pub const IDS_NAMED_FORMAT: u32 = 0x55c;
pub const IDS_SYSTEM_FORMAT: u32 = 0x55d;
pub const IDS_REGION_FORMAT: u32 = 0x55e;

/// The formats' buffer, in characters (`kArrivalFormatChars`).
const FORMAT_CHARS: usize = 0x80;
/// `G_NnTextScratchCapacity`: each name gets half of scratch A.
const SCRATCH_CHARS: usize = 0x1000;

/// The window (`NnArrivalText`).
#[derive(Default)]
pub struct NnArrivalText {
    pub control: WinControl,
    /// `+0x32c` the "ArrivalText" caption.
    pub caption: Option<NodeId>,
    /// `+0x330`: the hold time once the caption is fully typed.
    pub hold_time: f32,
    /// `+0x334`: the delay before the caption shows.
    pub delay: f32,
    /// `+0x338`: the caption waits for the letterbox to go away.
    pub wait_for_letterbox: bool,
}

impl Widget for NnArrivalText {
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
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `NnArrivalText::Create`: the caption ("PageHeader" at (-0.45, 0.24,
    /// 0), 0.95 x 0.06, anchored at its corner) in the mint colour and
    /// hidden, the offset (0, 0, -1), the position again, the hold time
    /// 2 and the delay 4, then `Win3D::Create` under the window's current
    /// parent (not the argument).
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        _parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let mut caption = None;
        ui.lend(id, self, |ui| {
            caption = create_text_control(
                ui,
                id,
                b"ArrivalText",
                &TextInit {
                    style: Some(b"PageHeader"),
                    position: Vector::new(
                        f32::from_bits(0xbee6_6666),
                        f32::from_bits(0x3e75_c28f),
                        0.0,
                    ),
                    width: f32::from_bits(0x3f73_3333),
                    height: f32::from_bits(0x3d75_c28f),
                    ids: 0,
                    justification: 0,
                    tooltip: 0,
                    corner_anchor: true,
                    ..TextInit::default()
                },
            );
        });
        self.caption = caption;
        if let Some(c) = caption {
            ui.property(c, Property::Colour(palette::MINT.to_le_bytes(), true));
            if let Some(n) = ui.node_mut(c) {
                n.flags &= !(ACTIVE | VISIBLE);
            }
        }
        base::set_offset(ui, id, self, Vector::new(0.0, 0.0, -1.0));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        base::set_position(ui, id, &mut self.control, position);
        self.hold_time = 2.0;
        self.delay = 4.0;
        let parent = ui.parent(id);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NnArrivalText::Update` (`nn_modal.cpp:145-213`): torn down while
    /// the NeuroNet bar has a panel open; while waiting for the letterbox,
    /// the caption hidden while it is up and shown once it is down with
    /// the delay spent; a showing caption with its delay spent torn down
    /// when the mission-objective banner is up; then the children's
    /// update; a hidden caption's delay counted down by the frame time
    /// (shown below zero), a fully typed caption's hold time counted down
    /// (torn down below zero); a caption shown this frame starts typing at
    /// 60 ms a character (property 0x50).
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if main_button_has_active_panel(ui) {
            ui.lend(id, self, |ui| delete_window(ui, id));
            return;
        }
        let Some(caption) = self.caption else {
            ui.base_update(id);
            return;
        };
        if self.wait_for_letterbox {
            if ui.services.letterbox_visible() {
                set_caption_flags(ui, caption, false);
                return;
            }
            if self.delay <= 0.0 {
                set_caption_flags(ui, caption, true);
            }
        }
        let was_visible = caption_visible(ui, caption);
        if self.delay <= 0.0 && was_visible && banner_or_comm_up(ui) {
            ui.lend(id, self, |ui| delete_window(ui, id));
            return;
        }
        ui.base_update(id);
        if !caption_visible(ui, caption) {
            if !banner_or_comm_up(ui) {
                // In double, stored as a float (decision T11).
                #[allow(clippy::cast_possible_truncation)]
                let delay = (f64::from(self.delay) - ui.frame_time) as f32;
                self.delay = delay;
                if self.delay < 0.0 {
                    set_caption_flags(ui, caption, true);
                }
            }
        } else if !caption_typing(ui, caption) {
            #[allow(clippy::cast_possible_truncation)]
            let hold = (f64::from(self.hold_time) - ui.frame_time) as f32;
            self.hold_time = hold;
            if self.hold_time < 0.0 {
                ui.lend(id, self, |ui| delete_window(ui, id));
                return;
            }
        }
        if !was_visible && caption_visible(ui, caption) {
            ui.property(caption, Property::Other(0x50, 1, 0x3c));
        }
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        base::property(ui, id, self, property)
    }
}

/// `NnMainButtonHasActivePanel`: the NeuroNet bar has an open button
/// (`+0x3a8`); false without the bar.
fn main_button_has_active_panel(ui: &Ui) -> bool {
    ui.find_by_name(main_button::CLASS)
        .and_then(|bar| ui.widget::<NnMainButton>(bar))
        .is_some_and(|bar| bar.open_button.is_some())
}

/// `G_MissionObjectiveWindow != nullptr || HudCommIsWindowOpen()`: the
/// mission-objective banner by its name (P5.11's window), else the comm
/// receiver's channel A window open while no letterbox shows.
fn banner_or_comm_up(ui: &mut Ui) -> bool {
    ui.find_by_name(b"MissionObjectiveWindow").is_some() || comm_window_open(ui)
}

/// `HudCommIsWindowOpen`: channel A's window open (`bOpen`) and no
/// letterbox; false without the receiver.
pub fn comm_window_open(ui: &mut Ui) -> bool {
    let open = crate::hud::receiver::find(ui)
        .and_then(|r| ui.widget::<crate::hud::receiver::HudReceiver>(r))
        .is_some_and(|r| r.slots.a.channel.window_open);
    open && !ui.services.letterbox_visible()
}

/// The caption's visible bit.
fn caption_visible(ui: &Ui, caption: NodeId) -> bool {
    ui.node(caption).is_some_and(|n| n.flags & VISIBLE != 0)
}

/// `NnArrivalText::IsCaptionVisible` of the window `window`: its caption's
/// (`+0x32c`) visible bit, not the window's own; false without a caption.
#[must_use]
pub fn is_caption_visible(ui: &Ui, window: NodeId) -> bool {
    ui.widget::<NnArrivalText>(window)
        .and_then(|w| w.caption)
        .is_some_and(|c| caption_visible(ui, c))
}

/// The caption shown (`Flags | 3`) or hidden (`Flags & 0xfc`).
fn set_caption_flags(ui: &mut Ui, caption: NodeId, shown: bool) {
    if let Some(n) = ui.node_mut(caption) {
        if shown {
            n.flags |= ACTIVE | VISIBLE;
        } else {
            n.flags &= !(ACTIVE | VISIBLE);
        }
    }
}

/// The caption's typewriter flag (`+0x362`): still typing.
fn caption_typing(ui: &Ui, caption: NodeId) -> bool {
    ui.node(caption)
        .and_then(|n| n.widget())
        .and_then(|w| w.text_control())
        .is_some_and(|t| t.typewriter)
}

/// `DestroySelf` from inside the window's own methods: each child's tree
/// deleted, `Destroy`, then the window deleted. The client's handle
/// (`G_NnArrivalText`, cleared by the destructor) is a generational id
/// that [`ensure`] and [`destroy`] find dead afterwards.
fn delete_window(ui: &mut Ui, id: NodeId) {
    for child in ui.children(id) {
        ui.delete_tree(child);
    }
    ui.destroy(id);
    ui.delete(id);
}

fn new_window() -> Box<dyn Widget> {
    Box::new(NnArrivalText::default())
}

/// `WINFACTORY<NN_ArrivalText>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, new_window);
}

/// `EnsureNnArrivalText`: the window in `window` while it lives,
/// otherwise `WinFactoryCreate("NN_ArrivalText", "NN_ArrivalText", 0, 0)`
/// into `window`; `None` when the factory makes nothing.
pub fn ensure(ui: &mut Ui, window: &mut Option<NodeId>) -> Option<NodeId> {
    if let Some(id) = *window
        && ui.widget::<NnArrivalText>(id).is_some()
    {
        return Some(id);
    }
    *window = ui.create_by_class(Some(CLASS), CLASS, None, &mut Payload::None);
    *window
}

/// `NnArrivalText::DestroySelf`: each child's tree deleted, the window's
/// `Destroy`, then the window deleted (its destructor clears
/// `G_NnArrivalText`, here `window`).
fn destroy_self(ui: &mut Ui, window: &mut Option<NodeId>, id: NodeId) {
    for child in ui.children(id) {
        ui.delete_tree(child);
    }
    ui.destroy(id);
    ui.delete(id);
    *window = None;
}

/// `NnArrivalTextDestroy`: nothing without the window, else
/// `DestroySelf`. The location controller calls it on every exit.
pub fn destroy(ui: &mut Ui, window: &mut Option<NodeId>) {
    if let Some(id) = *window
        && ui.widget::<NnArrivalText>(id).is_some()
    {
        destroy_self(ui, window, id);
    }
}

/// `NnArrivalTextHurry` (`nn_modal.cpp:375-389`): nothing without the
/// window; a delay above 0 is cut to 1 when above it; otherwise (a NaN
/// too) the window goes (`DestroySelf`).
pub fn hurry(ui: &mut Ui, window: &mut Option<NodeId>) {
    let Some(id) = *window else {
        return;
    };
    let Some(delay) = ui.widget_mut::<NnArrivalText>(id).map(|w| &mut w.delay) else {
        return;
    };
    if *delay > 0.0 {
        if *delay > 1.0 {
            *delay = 1.0;
        }
        return;
    }
    destroy_self(ui, window, id);
}

/// `GetIdsStringWWithRawFallback(ids, buffer, chars)`: the text without
/// its terminator, empty without the catalogs.
pub(crate) fn ids_text(catalogs: Option<&TextCatalogs>, ids: u32, chars: usize) -> Vec<u16> {
    let Some(c) = catalogs else {
        return Vec::new();
    };
    let mut buffer = vec![0; chars];
    let count = c.string_with_card_fallback_into(ids, &mut buffer);
    buffer.truncate(count);
    // The copy stops at an embedded terminator; so does every reader.
    if let Some(end) = buffer.iter().position(|&u| u == 0) {
        buffer.truncate(end);
    }
    buffer
}

/// `_swprintf` of the formats these captions use: each `%s` takes the next
/// argument and `%%` is a percent sign; any other `%` is copied as text
/// (the three formats have no other conversion; D1136).
#[must_use]
pub fn format_strings(format: &[u16], args: &[&[u16]]) -> Vec<u16> {
    const PERCENT: u16 = b'%' as u16;
    const S: u16 = b's' as u16;
    let mut out = Vec::new();
    let mut args = args.iter();
    let mut i = 0;
    while i < format.len() {
        let unit = format[i];
        match (unit, format.get(i + 1).copied()) {
            (PERCENT, Some(S)) => {
                out.extend_from_slice(args.next().copied().unwrap_or_default());
                i += 2;
            }
            (PERCENT, Some(PERCENT)) => {
                out.push(PERCENT);
                i += 2;
            }
            _ => {
                out.push(unit);
                i += 1;
            }
        }
    }
    out
}

/// `CharUpperW`: each character's simple uppercase mapping when it is a
/// single character of the basic plane; surrogates and the characters
/// whose uppercase is longer stay (D1136).
#[must_use]
pub fn char_upper(text: &[u16]) -> Vec<u16> {
    text.iter()
        .map(|&unit| {
            let Some(ch) = char::from_u32(u32::from(unit)) else {
                return unit;
            };
            let mut upper = ch.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => u16::try_from(u32::from(u)).unwrap_or(unit),
                _ => unit,
            }
        })
        .collect()
}

/// The region caption of a system's `strid_name` (`ShowSystemArrival`'s
/// switch over 0x30001..0x30018), 0 for none.
#[must_use]
pub fn region_ids(system_strid: i32) -> u32 {
    match system_strid.cast_unsigned().wrapping_sub(0x30001) {
        0..=4 => 0x4e1,
        5..=10 => 0x4e2,
        11..=16 => 0x4e4,
        17..=0x17 => 0x4e3,
        _ => 0,
    }
}

/// `NnArrivalText::ShowSystemArrival` on the window `id`: it waits for the
/// letterbox; with the system in a region, "%s System, %s Space." with the
/// system and the region, otherwise "%s System." with the system and the
/// delay 2; upper case, the caption's text. `reset_delay` sets the delay
/// to 2 either way. Nothing past the letterbox wait without a system.
pub fn show_system_arrival(ui: &mut Ui, id: NodeId, system_strid: i32, reset_delay: bool) {
    let Some(w) = ui.widget_mut::<NnArrivalText>(id) else {
        return;
    };
    w.wait_for_letterbox = true;
    let caption = w.caption;
    if system_strid == 0 {
        return;
    }
    let region = region_ids(system_strid);
    let catalogs = ui.catalogs.clone();
    let catalogs = catalogs.as_deref();
    let half = SCRATCH_CHARS / 2;
    let system = ids_text(catalogs, system_strid.cast_unsigned(), half);
    let text = if region != 0 {
        let format = ids_text(catalogs, IDS_REGION_FORMAT, FORMAT_CHARS);
        let region = ids_text(catalogs, region, half);
        format_strings(&format, &[&system, &region])
    } else {
        let format = ids_text(catalogs, IDS_SYSTEM_FORMAT, FORMAT_CHARS);
        format_strings(&format, &[&system])
    };
    let text = char_upper(&text);
    if let Some(c) = caption {
        ui.property(c, Property::SetText(Some(&text)));
    }
    if let Some(w) = ui.widget_mut::<NnArrivalText>(id)
        && (region == 0 || reset_delay)
    {
        w.delay = 2.0;
    }
}

/// `NnArrivalText::ShowNamedArrival(name_ids)` on the window `id`: it does
/// not wait for the letterbox; with a name and a system, "%s, %s System."
/// with the name and the system, upper case, the caption's text, and the
/// delay 2.
pub fn show_named_arrival(ui: &mut Ui, id: NodeId, name_ids: u32, system_strid: i32) {
    let Some(w) = ui.widget_mut::<NnArrivalText>(id) else {
        return;
    };
    w.wait_for_letterbox = false;
    let caption = w.caption;
    if name_ids == 0 || system_strid == 0 {
        return;
    }
    let catalogs = ui.catalogs.clone();
    let catalogs = catalogs.as_deref();
    let half = SCRATCH_CHARS / 2;
    let format = ids_text(catalogs, IDS_NAMED_FORMAT, FORMAT_CHARS);
    let name = ids_text(catalogs, name_ids, half);
    let system = ids_text(catalogs, system_strid.cast_unsigned(), half);
    let text = char_upper(&format_strings(&format, &[&name, &system]));
    if let Some(c) = caption {
        ui.property(c, Property::SetText(Some(&text)));
    }
    if let Some(w) = ui.widget_mut::<NnArrivalText>(id) {
        w.delay = 2.0;
    }
}

/// `NnArrivalTextShowNamed(name_ids)`: [`ensure`], then
/// `ShowNamedArrival`.
pub fn show_named(ui: &mut Ui, window: &mut Option<NodeId>, name_ids: u32, system_strid: i32) {
    if let Some(id) = ensure(ui, window) {
        show_named_arrival(ui, id, name_ids, system_strid);
    }
}

/// `kArrivalSecondsPerChar`: the caption types a character each 0.06 s.
const SECONDS_PER_CHAR: f32 = 0.06;

/// `NnArrivalText::ShowBaseArrival(arrival_time)` (`nn_modal.cpp:215-253`)
/// on the window `id`: only `docked`; it does not wait for the letterbox;
/// with both names, "%s, %s System." with the base and the system, upper case,
/// the caption's text. A positive `arrival_time` sets the delay so the
/// typing and the hold end with it (not below 0).
pub fn show_base_arrival(
    ui: &mut Ui,
    id: NodeId,
    docked: bool,
    base_strid: i32,
    system_strid: i32,
    arrival_time: f32,
) {
    if !docked {
        return;
    }
    let Some(w) = ui.widget_mut::<NnArrivalText>(id) else {
        return;
    };
    w.wait_for_letterbox = false;
    let caption = w.caption;
    if base_strid == 0 || system_strid == 0 {
        return;
    }
    let catalogs = ui.catalogs.clone();
    let catalogs = catalogs.as_deref();
    let half = SCRATCH_CHARS / 2;
    let format = ids_text(catalogs, IDS_NAMED_FORMAT, FORMAT_CHARS);
    let base = ids_text(catalogs, base_strid.cast_unsigned(), half);
    let system = ids_text(catalogs, system_strid.cast_unsigned(), half);
    let text = char_upper(&format_strings(&format, &[&base, &system]));
    if let Some(c) = caption {
        ui.property(c, Property::SetText(Some(&text)));
    }
    // `wcslen`, the text up to its terminator.
    let length = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    if arrival_time.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return;
    }
    if let Some(w) = ui.widget_mut::<NnArrivalText>(id) {
        #[allow(clippy::cast_precision_loss)]
        let typed = f64::from(length as f32) * f64::from(SECONDS_PER_CHAR) + f64::from(w.hold_time);
        let delay = (f64::from(arrival_time) - typed) as f32;
        w.delay = if delay < 0.0 { 0.0 } else { delay };
    }
}

/// `NnArrivalTextShowBase`: [`ensure`], then `ShowBaseArrival`.
/// `NnArrivalTextShowRaw(delay, ids)`: the window ensured, its delay set,
/// no wait for the letterbox, and the caption's text the resource's
/// (property `0x1e`).
pub fn show_raw(ui: &mut Ui, window: &mut Option<NodeId>, delay: f32, ids: u32) {
    let Some(id) = ensure(ui, window) else {
        return;
    };
    let Some(w) = ui.widget_mut::<NnArrivalText>(id) else {
        return;
    };
    w.delay = delay;
    w.wait_for_letterbox = false;
    if let Some(caption) = w.caption {
        ui.property(caption, Property::Other(0x1e, ids as usize, 0));
    }
}

pub fn show_base(
    ui: &mut Ui,
    window: &mut Option<NodeId>,
    docked: bool,
    base_strid: i32,
    system_strid: i32,
    arrival_time: f32,
) {
    if let Some(id) = ensure(ui, window) {
        show_base_arrival(ui, id, docked, base_strid, system_strid, arrival_time);
    }
}

/// `NnArrivalTextShowSystemNow`: [`ensure`], then
/// `ShowSystemArrival(true)` with the player's system's `strid_name`.
pub fn show_system_now(ui: &mut Ui, window: &mut Option<NodeId>, system_strid: i32) {
    if let Some(id) = ensure(ui, window) {
        show_system_arrival(ui, id, system_strid, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn the_format_takes_the_names_in_order() {
        assert_eq!(
            format_strings(&w("%s System, %s Space."), &[&w("Omicron"), &w("Edge")]),
            w("Omicron System, Edge Space.")
        );
        assert_eq!(format_strings(&w("100%% %d"), &[]), w("100% %d"));
        assert_eq!(format_strings(&w("%s."), &[]), w("."));
    }

    #[test]
    fn upper_case_maps_single_characters_only() {
        assert_eq!(char_upper(&w("Omicron major é ß")), w("OMICRON MAJOR É ß"));
    }

    #[test]
    fn the_regions_follow_the_strid_ranges() {
        assert_eq!(region_ids(0x30001), 0x4e1);
        assert_eq!(region_ids(0x30005), 0x4e1);
        assert_eq!(region_ids(0x30006), 0x4e2);
        assert_eq!(region_ids(0x3000c), 0x4e4);
        assert_eq!(region_ids(0x30012), 0x4e3);
        assert_eq!(region_ids(0x30018), 0x4e3);
        assert_eq!(region_ids(0x30019), 0);
        assert_eq!(region_ids(0x30031), 0);
        assert_eq!(region_ids(0), 0);
    }

    #[test]
    fn the_base_arrival_types_in_by_its_delay_only_when_docked() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        register(&mut ui.factory);
        let mut window = None;
        show_base(&mut ui, &mut window, false, 7, 9, 5.0);
        let id = window.expect("the window is made even when not docked");
        let w = ui.widget::<NnArrivalText>(id).expect("the widget");
        let (delay, hold) = (w.delay, w.hold_time);
        show_base(&mut ui, &mut window, true, 0, 9, 5.0);
        assert_eq!(
            ui.widget::<NnArrivalText>(id).unwrap().delay,
            delay,
            "no base name"
        );
        assert!(!ui.widget::<NnArrivalText>(id).unwrap().wait_for_letterbox);
        show_base(&mut ui, &mut window, true, 7, 9, 0.0);
        assert_eq!(
            ui.widget::<NnArrivalText>(id).unwrap().delay,
            delay,
            "no time, no delay"
        );
        show_base(&mut ui, &mut window, true, 7, 9, 100.0);
        let d = ui.widget::<NnArrivalText>(id).unwrap().delay;
        // 100 s less the typing (0.06 s a character; no catalogs here, so
        // no characters) and the hold.
        assert_eq!(d, 100.0 - hold);
        show_base(&mut ui, &mut window, true, 7, 9, 0.01);
        assert_eq!(
            ui.widget::<NnArrivalText>(id).unwrap().delay,
            0.0,
            "clamped at 0"
        );
    }

    #[test]
    fn the_named_arrival_needs_a_name_and_a_system_and_holds_two_seconds() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        register(&mut ui.factory);
        let mut window = None;
        show_named(&mut ui, &mut window, 0, 9);
        let id = window.expect("the window is made without a name");
        let delay = |ui: &Ui| ui.widget::<NnArrivalText>(id).expect("live").delay;
        assert_eq!(delay(&ui), 4.0, "Create's delay, untouched");
        assert!(!ui.widget::<NnArrivalText>(id).unwrap().wait_for_letterbox);
        show_named(&mut ui, &mut window, 7, 0);
        assert_eq!(delay(&ui), 4.0, "no system");
        show_named(&mut ui, &mut window, 7, 9);
        assert_eq!(window, Some(id));
        assert_eq!(delay(&ui), 2.0);
    }

    #[test]
    fn destroy_takes_the_window_and_its_caption_and_clears_the_field() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        register(&mut ui.factory);
        let mut window = None;
        destroy(&mut ui, &mut window);
        assert!(window.is_none(), "nothing without a window");
        let id = ensure(&mut ui, &mut window).expect("the window");
        let children = ui.children(id);
        assert!(!children.is_empty());
        destroy(&mut ui, &mut window);
        assert!(window.is_none());
        assert!(!ui.contains(id));
        assert!(children.iter().all(|&c| !ui.contains(c)));
    }

    /// `IsCaptionVisible` reads the caption's visible bit: the shown
    /// window with its caption still hidden (waiting for its delay) is
    /// not a visible caption, which the story star's tick waits for.
    #[test]
    fn the_caption_is_visible_by_its_own_bit_not_the_windows() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        register(&mut ui.factory);
        let mut window = None;
        let id = ensure(&mut ui, &mut window).expect("the window");
        assert!(ui.node(id).is_some_and(|n| n.flags & VISIBLE != 0));
        assert!(!is_caption_visible(&ui, id));
        let caption = ui
            .widget::<NnArrivalText>(id)
            .and_then(|w| w.caption)
            .unwrap();
        set_caption_flags(&mut ui, caption, true);
        assert!(is_caption_visible(&ui, id));
    }

    #[test]
    fn a_hurry_cuts_the_delay_to_one_then_takes_the_window() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        register(&mut ui.factory);
        let mut window = None;
        hurry(&mut ui, &mut window);
        assert!(window.is_none(), "nothing without a window");
        let id = ensure(&mut ui, &mut window).expect("the window");
        let delay = |ui: &Ui| ui.widget::<NnArrivalText>(id).expect("live").delay;
        assert_eq!(delay(&ui), 4.0, "Create's delay");
        hurry(&mut ui, &mut window);
        assert_eq!(delay(&ui), 1.0);
        ui.widget_mut::<NnArrivalText>(id).expect("live").delay = 0.5;
        hurry(&mut ui, &mut window);
        assert_eq!(delay(&ui), 0.5, "a delay up to 1 is kept");
        ui.widget_mut::<NnArrivalText>(id).expect("live").delay = 0.0;
        hurry(&mut ui, &mut window);
        assert!(window.is_none());
        assert!(!ui.contains(id));
    }
}
