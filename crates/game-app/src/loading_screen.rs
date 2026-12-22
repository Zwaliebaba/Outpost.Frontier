//! The loading screen's interface part (`loading_screen.cpp`): the
//! progress bar window (`LoadingProgressBar`), which `LoadingScreen::
//! CreateProgressBar` makes once, when the intro menu's first frame has
//! settled (`MenuStateDriverUpdate`'s `Flag22c`).
//!
//! The bar shows (and is active) only while the loading screen runs
//! (`G_LoadingScreenStarted`), which [`LoadingScreen::set_started`] hands
//! the window.
//!
//! The screen itself ([`LoadingScreen`], `G_LoadingScreen`) draws whole
//! frames from inside the loads: a start (`LoadingScreenStart`) draws one
//! at once, and each `RefreshLoadingProgress` ([`LoadingScreen::refresh`])
//! one more when a twentieth of a second has passed, through the
//! interface's [`Interface::present_loading_frame`]
//! ([`neuron_client::engine::loading_frame`]).
//!
//! `InitializeEngine` gives the screen the startup picture
//! (`LoadingScreenSetImage`, [`LoadingScreen::set_image`]) and the intro
//! menu's first settled frame drops it (`LoadingScreenReleaseImage`,
//! [`LoadingScreen::release_image`]). While the screen holds the image
//! object its frames draw the picture in place of the clear, whether the
//! picture loaded or not: with the shipped data path it does not (see
//! [`startup_picture_path`]), so those frames draw no picture and no
//! clear, as the reference's do.

use neuron_client::engine::loading_frame::LoadingFrame;
use neuron_client::ui::children::{
    StaticInit, TextInit, create_static_control, create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::{Matrix, Vector};

use crate::client::Interface;

/// The window's name and class name.
pub const NAME: &[u8] = b"LoadingProgressBar";
/// `FRONT_loadingbar.cmp`.
pub const BAR_MESH: &[u8] = b"Interface\\Intro\\objects\\FRONT_loadingbar.cmp";
/// The caption's string id ("LOADING").
pub const CAPTION_IDS: u32 = 0x7c;

/// `LoadingProgressBar`.
#[derive(Default)]
pub struct LoadingProgressBar {
    pub control: WinControl,
    /// `+0x330`: advanced by the frame time modulo the period.
    pub phase: f32,
    /// `+0x334`.
    pub fraction: f32,
    /// `+0x338`: 3 s.
    pub period: f32,
    /// `+0x33c`: "LoadingProgressText".
    pub text: Option<NodeId>,
    /// `+0x340`: "LoadingProgressBar", the bar's mesh.
    pub bar: Option<NodeId>,
    /// `G_LoadingScreenStarted`, as the screen last set it.
    pub started: bool,
}

impl LoadingProgressBar {
    /// `LoadingScreen::Update`'s step of the bar: a negative `dt` resets
    /// the phase and the fraction; otherwise the phase advances by `dt`
    /// (the sum kept unrounded while the period is taken off it) and the
    /// fraction is `dt` capped at 1 (an unordered `dt` gives 1).
    pub fn advance(&mut self, dt: f32) {
        if dt < 0.0 {
            self.phase = 0.0;
            self.fraction = 0.0;
            return;
        }
        let period = f64::from(self.period);
        let mut phase = f64::from(dt) + f64::from(self.phase);
        self.phase = phase as f32;
        if phase > period {
            while phase > period {
                phase -= period;
            }
            self.phase = phase as f32;
        }
        self.fraction = if dt < 1.0 { dt } else { 1.0 };
    }

    /// The constructor: a period of 3 s, inactive.
    #[must_use]
    pub fn new() -> Self {
        Self {
            period: 3.0,
            ..Self::default()
        }
    }

    /// `Update` and `UpdateInactive`'s test: shown and active while the
    /// loading screen runs; `Update` hides it otherwise.
    fn show_while_started(&mut self, ui: &mut Ui, id: NodeId, hide_otherwise: bool) {
        if self.started {
            base::set_hidden_with_children(ui, id, false);
            if let Some(n) = ui.node_mut(id) {
                n.flags |= ACTIVE;
            }
        } else if hide_otherwise {
            base::set_hidden_with_children(ui, id, true);
            if let Some(n) = ui.node_mut(id) {
                n.flags &= !ACTIVE;
            }
        }
    }
}

/// The children `Create` makes, with the window back in its node.
fn create_children(ui: &mut Ui, id: NodeId) -> (Option<NodeId>, Option<NodeId>) {
    let text = create_text_control(
        ui,
        id,
        b"LoadingProgressText",
        &TextInit {
            style: Some(b"PageHeader"),
            position: Vector::new(-0.095, 0.0192, 0.0),
            width: 0.2,
            height: 0.04,
            ids: 0,
            justification: 1,
            tooltip: 0,
            corner_anchor: true,
            ..TextInit::default()
        },
    );
    let bar = create_static_control(
        ui,
        id,
        NAME,
        Some(BAR_MESH),
        &StaticInit {
            offset: Vector::new(0.0, 0.0, -1.0),
            no_wire_render: true,
            ..StaticInit::default()
        },
    );
    (text, bar)
}

impl Widget for LoadingProgressBar {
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
    /// `LoadingProgressBar::Create`: the caption ("PageHeader", centred) and
    /// the bar's mesh, the offset (0, 0, -1), the caption's text (IDS 0x7c),
    /// then `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        if let Some(n) = ui.node_mut(id) {
            n.flags &= !ACTIVE;
        }
        let mut made = (None, None);
        ui.lend(id, self, |ui| made = create_children(ui, id));
        (self.text, self.bar) = made;
        base::set_offset(ui, id, self, Vector::new(0.0, 0.0, -1.0));
        let caption = ui.ids_string(CAPTION_IDS);
        // `GetIdsStringWWithRawFallback(0x7c, buf, 0x20)`: at most 31 units.
        let caption = &caption[..caption.len().min(0x1f)];
        if let Some(text) = self.text {
            ui.property(text, Property::SetText(Some(caption)));
        }
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        self.show_while_started(ui, id, true);
        ui.base_update(id);
    }
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        self.show_while_started(ui, id, false);
        ui.base_update_inactive(id);
    }
    /// Draws nothing.
    fn draw(&mut self, _ui: &mut Ui, _id: NodeId, _host: &mut dyn DrawHost) {}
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

/// `LoadingScreenSetClear(1)` and `LoadingScreenStart` from a window's
/// update (the Load Game page's): `G_LoadingScreenStarted` set for the bar
/// (`G_LoadingScreen.ProgressBar`, found by its class), which the windows
/// updated after the caller read at once; the caller's client sets its own
/// flag ([`LoadingScreen::started`]) when the interface update is over.
/// The clear flag and the start's `Update(-1)` (the screen drawn at once,
/// the bar's phase reset) have no port state (D1105).
pub fn start_from_interface(ui: &mut Ui) {
    if let Some(bar) = ui
        .find_by_class_name(b"LoadingProgressBar")
        .and_then(|id| ui.widget_mut::<LoadingProgressBar>(id))
    {
        bar.started = true;
    }
}

/// The engine's loading frame for a caller that holds the interface out of
/// it ([`crate::client::Interface::with_ui_for_loading`]): the frame
/// presented with the bar's windows in the given interface; whether one
/// was.
pub type PresentLoading<'p> = dyn FnMut(&mut Ui, LoadingFrame<'_>) -> bool + 'p;

/// An interface made of the UI manager and the engine's loading frame, for
/// the loading screen's calls from inside the intro menu's update, which
/// holds the UI manager out of the engine.
pub struct LoadingCx<'u, 'p> {
    pub ui: &'u mut Ui,
    pub present: &'u mut PresentLoading<'p>,
}

impl Interface for LoadingCx<'_, '_> {
    fn ui(&mut self) -> Option<&mut Ui> {
        Some(self.ui)
    }
    fn present_loading_frame(&mut self, frame: LoadingFrame<'_>) -> bool {
        (self.present)(self.ui, frame)
    }
}

/// `InitializeEngine`'s startup picture: `startupscreen_1280` from a
/// surface 1280 pixels wide (`0x500`, compared unsigned), else
/// `startupscreen`; a TGA at 32 bits per pixel, else the `_16` BMP. The
/// reference reads it through the data root with the intro
/// configuration's `TgaPath` not yet read (empty), so the `data/` prefix
/// names a `data` directory inside the data root, which the shipped data
/// does not have: the picture does not load.
#[must_use]
pub fn startup_picture_path(width: u32, color_bpp: i32) -> &'static [u8] {
    match (width >= 0x500, color_bpp == 0x20) {
        (true, true) => b"data/Interface/Intro/images/startupscreen_1280.tga",
        (true, false) => b"data/Interface/Intro/images/startupscreen_1280_16.bmp",
        (false, true) => b"data/Interface/Intro/images/startupscreen.tga",
        (false, false) => b"data/Interface/Intro/images/startupscreen_16.bmp",
    }
}

/// `LoadingScreen::Refresh`'s least time between two of its frames: an
/// update runs only when `0.05f < |dt|`.
const MIN_UPDATE_SECONDS: f32 = 0.05;
/// `Refresh` starts an unstarted screen more than this long after its
/// reset.
const START_AFTER_RESET_SECONDS: f64 = 2.0;

/// The loading screen (`LoadingScreen`, `G_LoadingScreen`).
///
/// Its times are the client clock's seconds (`Timing::read`) where the
/// reference keeps the counter's ticks and converts their difference
/// (`Timing::seconds(Now - Then)`); the two tests compare those
/// differences with 2 s and 0.05 s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoadingScreen {
    /// `+0x24`: the bar, once made.
    pub progress_bar: Option<NodeId>,
    /// `G_LoadingScreenStarted`.
    pub started: bool,
    /// `+0x10`: when `LoadingScreenReset` last ran.
    pub reset_time: f64,
    /// `+0x18`: when `Update` last ran.
    pub last_update_time: f64,
    /// `+0x21`: the black clear when there is no startup image.
    pub clear: bool,
    /// `+0x22`: the bar is drawn.
    pub show_bar: bool,
    /// `+0x23`: `LoadingScreenShutdown` ran.
    pub disabled: bool,
    /// `+0x04` is set: the startup picture's image object, from
    /// `LoadingScreenSetImage` to `LoadingScreenReleaseImage` (the picture
    /// itself is the engine's, loaded or not).
    pub image: bool,
    /// `LoadingScreenReleaseImage` ran where the engine was out of reach;
    /// [`LoadingScreen::finish_image_release`] releases its picture.
    pub image_release_due: bool,
    /// `G_LoadingScreenUpdateCount` and `G_LoadingScreenSkipCount`.
    pub update_count: u32,
    pub skip_count: u32,
    /// The frames `Update` presented (port only: the slow-frame record's
    /// count, [`crate::oracle::timing`]).
    pub presented: u32,
    /// The oracle mode: the bar's draw ticks the materials by 0, as the
    /// instrumented reference's does, since the time between two loading
    /// frames is real time and not the oracle's fixed step.
    pub hold_materials: bool,
}

impl Default for LoadingScreen {
    /// The constructor: the clear and the bar on, not started.
    fn default() -> Self {
        Self {
            progress_bar: None,
            started: false,
            reset_time: 0.0,
            last_update_time: 0.0,
            clear: true,
            show_bar: true,
            disabled: false,
            image: false,
            image_release_due: false,
            update_count: 0,
            skip_count: 0,
            presented: 0,
            hold_materials: false,
        }
    }
}

impl LoadingScreen {
    /// `LoadingScreen::CreateProgressBar`: once, the bar made outside the
    /// factory (`new LoadingProgressBar`, `Create(0, 0)`), then its name and
    /// class name set.
    pub fn create_progress_bar(&mut self, ui: &mut Ui) {
        if self.progress_bar.is_some() {
            return;
        }
        let mut bar = LoadingProgressBar::new();
        bar.started = self.started;
        let id = ui.alloc(Some(Box::new(bar)));
        ui.with_widget(id, false, |w, ui| {
            w.create(ui, id, None, &mut Payload::None)
        });
        if let Some(n) = ui.node_mut(id) {
            n.set_name(Some(NAME));
            n.class_name = Some("LoadingProgressBar");
        }
        self.progress_bar = Some(id);
    }

    /// `LoadingScreenSetImage(name)`: any earlier picture dropped, a new
    /// image object set and the picture `name` loaded into it from the data
    /// root's directory `dir`; whether it loaded.
    pub fn set_image<I: Interface + ?Sized>(
        &mut self,
        interface: &mut I,
        dir: &[u8],
        name: &[u8],
    ) -> bool {
        self.image = true;
        self.image_release_due = false;
        interface.load_loading_image(dir, name)
    }

    /// `LoadingScreenReleaseImage` from inside the menu's update: the image
    /// object dropped at once, the engine's picture by
    /// [`LoadingScreen::finish_image_release`].
    pub fn release_image(&mut self) {
        if self.image {
            self.image = false;
            self.image_release_due = true;
        }
    }

    /// The engine's picture released after [`LoadingScreen::release_image`].
    pub fn finish_image_release<I: Interface + ?Sized>(&mut self, interface: &mut I) {
        if std::mem::take(&mut self.image_release_due) {
            interface.release_loading_image();
        }
    }

    /// `LoadingScreenReset`, which the space and base frames call at their
    /// end: the time kept, the screen no longer started (so the bar hides),
    /// the clear off and the bar on.
    pub fn reset(&mut self, ui: Option<&mut Ui>, now: f64) {
        self.reset_time = now;
        match ui {
            Some(ui) => self.set_started(ui, false),
            None => self.started = false,
        }
        self.clear = false;
        self.show_bar = true;
    }

    /// `G_LoadingScreenStarted` set (by the screen's start and stop), and
    /// handed to the bar, which reads it each frame.
    pub fn set_started(&mut self, ui: &mut Ui, started: bool) {
        self.started = started;
        if let Some(bar) = self
            .progress_bar
            .and_then(|id| ui.widget_mut::<LoadingProgressBar>(id))
        {
            bar.started = started;
        }
    }

    /// `LoadingScreenSetClear(1)` and `LoadingScreenStart`: the clear on,
    /// the screen started and its frame drawn at once with the bar's phase
    /// reset (`Update(-1)`).
    pub fn start<I: Interface + ?Sized>(&mut self, interface: &mut I, now: f64) {
        self.clear = true;
        self.start_screen(interface, now);
    }

    /// `LoadingScreenStart` alone (and `Slot01`): the screen started and
    /// its frame drawn at once with the bar's phase reset (`Update(-1)`).
    pub fn start_screen<I: Interface + ?Sized>(&mut self, interface: &mut I, now: f64) {
        self.started = true;
        if let Some(ui) = interface.ui() {
            self.set_started(ui, true);
        }
        self.update(interface, now, -1.0);
    }

    /// `LoadingScreen::Refresh` (`RefreshLoadingProgress`): nothing once
    /// shut down; an unstarted screen starts (`Slot01`) once more than 2 s
    /// have passed since its reset; a started one draws a frame when more
    /// than 0.05 s have passed since its last (the time stored as a float
    /// for the frame, compared unrounded), else counts a skip.
    pub fn refresh<I: Interface + ?Sized>(&mut self, interface: &mut I, now: f64) {
        if self.disabled {
            return;
        }
        if !self.started {
            if now - self.reset_time > START_AFTER_RESET_SECONDS {
                self.start_screen(interface, now);
            }
            return;
        }
        let seconds = now - self.last_update_time;
        let dt = seconds as f32;
        if f64::from(MIN_UPDATE_SECONDS) < seconds.abs() {
            self.update(interface, now, dt);
            self.update_count += 1;
        } else {
            self.skip_count += 1;
        }
    }

    /// `LoadingScreen::Update(dt)`: the time kept, then one frame (see
    /// [`neuron_client::engine::loading_frame`]): the image object's draw,
    /// else the clear when it is on, and while the screen runs with its bar
    /// shown, the bar's phase advanced by `dt` modulo its period (a
    /// negative `dt` resets it), its fraction `dt` capped at 1, the
    /// materials ticked by the fraction, the mesh drawn and the caption in
    /// the pulse's idle colour.
    pub fn update<I: Interface + ?Sized>(&mut self, interface: &mut I, now: f64, dt: f32) {
        if self.disabled {
            return;
        }
        self.last_update_time = now;
        let mut draws = Vec::new();
        let mut fraction = 0.0;
        let bar_shows = self.show_bar && self.started;
        if bar_shows
            && let Some(id) = self.progress_bar
            && let Some(ui) = interface.ui()
            && let Some(bar) = ui.widget_mut::<LoadingProgressBar>(id)
        {
            bar.advance(dt);
            fraction = bar.fraction;
            let (mesh, text) = (bar.bar, bar.text);
            if let Some(mesh) = mesh {
                draws.push(mesh);
            }
            if let Some(text) = text {
                let colour = neuron_client::ui::pulse::palette::IDLE;
                ui.property(text, Property::Colour(colour.to_le_bytes(), true));
                draws.push(text);
            }
        }
        let frame = LoadingFrame {
            image: self.image,
            clear: self.clear,
            bar: bar_shows
                .then_some((&draws[..], if self.hold_materials { 0.0 } else { fraction })),
        };
        if interface.present_loading_frame(frame) {
            self.presented = self.presented.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::widescreen::Surface;

    /// An interface that notes the loading frames asked of it.
    struct Frames {
        ui: Ui,
        frames: Vec<(bool, Option<(usize, f32)>)>,
    }

    impl Interface for Frames {
        fn ui(&mut self) -> Option<&mut Ui> {
            Some(&mut self.ui)
        }
        fn present_loading_frame(&mut self, frame: LoadingFrame<'_>) -> bool {
            self.frames
                .push((frame.clear, frame.bar.map(|(d, t)| (d.len(), t))));
            true
        }
    }

    fn interface() -> (Frames, LoadingScreen) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut screen = LoadingScreen::default();
        screen.create_progress_bar(&mut ui);
        let frames = Frames {
            ui,
            frames: Vec::new(),
        };
        (frames, screen)
    }

    fn bar(f: &mut Frames, screen: &LoadingScreen) -> (f32, f32, bool) {
        let b =
            f.ui.widget::<LoadingProgressBar>(screen.progress_bar.unwrap())
                .unwrap();
        (b.phase, b.fraction, b.started)
    }

    #[test]
    fn the_bars_phase_wraps_by_its_period_and_its_fraction_is_capped() {
        let mut b = LoadingProgressBar::new();
        b.advance(0.5);
        assert_eq!((b.phase, b.fraction), (0.5, 0.5));
        b.advance(7.0);
        // 7.5 less two periods of 3.
        assert_eq!((b.phase, b.fraction), (1.5, 1.0));
        b.advance(f32::NAN);
        assert_eq!(b.fraction, 1.0, "unordered gives 1");
        b.advance(-1.0);
        assert_eq!((b.phase, b.fraction), (0.0, 0.0));
    }

    #[test]
    fn a_start_draws_at_once_and_a_refresh_draws_after_a_twentieth_of_a_second() {
        let (mut f, mut screen) = interface();
        screen.reset(Some(&mut f.ui), 10.0);
        assert!(!screen.clear, "the reset drops the clear");
        // `LoadingScreenSetClear(1)`, `LoadingScreenStart`: the bar reset
        // and shown in a cleared frame.
        screen.start(&mut f, 10.5);
        assert_eq!(f.frames, [(true, Some((2, 0.0)))]);
        assert_eq!(bar(&mut f, &screen), (0.0, 0.0, true));
        // Within 0.05 s: skipped.
        screen.refresh(&mut f, 10.55);
        assert_eq!((screen.update_count, screen.skip_count), (0, 1));
        assert_eq!(f.frames.len(), 1);
        // Past it: a frame by the time since the last.
        screen.refresh(&mut f, 10.75);
        assert_eq!(screen.update_count, 1);
        assert_eq!(f.frames[1], (true, Some((2, 0.25))));
        assert_eq!(bar(&mut f, &screen), (0.25, 0.25, true));
        assert_eq!(screen.presented, 2);
        // Without the bar: the clear alone.
        screen.show_bar = false;
        screen.refresh(&mut f, 11.0);
        assert_eq!(f.frames[2], (true, None));
        // Shut down: nothing.
        screen.disabled = true;
        screen.refresh(&mut f, 12.0);
        assert_eq!(f.frames.len(), 3);
    }

    /// In the oracle mode the materials' phase after a load does not depend
    /// on the load's real time; the bar itself still moves by it.
    #[test]
    fn the_oracle_mode_holds_the_materials_during_a_load() {
        let (mut f, mut screen) = interface();
        screen.hold_materials = true;
        screen.start(&mut f, 10.5);
        screen.refresh(&mut f, 10.75);
        screen.refresh(&mut f, 13.0);
        assert_eq!(f.frames, [(true, Some((2, 0.0))); 3]);
        assert_eq!(bar(&mut f, &screen), (2.5, 1.0, true));
    }

    #[test]
    fn an_unstarted_screen_starts_two_seconds_after_its_reset() {
        let (mut f, mut screen) = interface();
        screen.reset(Some(&mut f.ui), 100.0);
        screen.refresh(&mut f, 102.0);
        assert!(!screen.started, "two seconds exactly stays");
        assert!(f.frames.is_empty());
        screen.refresh(&mut f, 102.5);
        assert!(screen.started);
        // `Slot01` leaves the clear as the reset set it.
        assert_eq!(f.frames, [(false, Some((2, 0.0)))]);
        assert!(bar(&mut f, &screen).2, "the bar told");
    }

    /// An interface that notes the loading picture's calls and frames.
    #[derive(Default)]
    struct Picture {
        loaded: Vec<Vec<u8>>,
        released: usize,
        images: Vec<bool>,
    }

    impl Interface for Picture {
        fn ui(&mut self) -> Option<&mut Ui> {
            None
        }
        fn load_loading_image(&mut self, dir: &[u8], name: &[u8]) -> bool {
            self.loaded.push([dir, name].concat());
            false
        }
        fn release_loading_image(&mut self) {
            self.released += 1;
        }
        fn present_loading_frame(&mut self, frame: LoadingFrame<'_>) -> bool {
            self.images.push(frame.image);
            true
        }
    }

    #[test]
    fn the_startup_picture_is_chosen_by_the_surfaces_width_and_depth() {
        let path = |w, bpp| String::from_utf8(startup_picture_path(w, bpp).to_vec()).unwrap();
        assert!(path(1280, 32).ends_with("startupscreen_1280.tga"));
        assert!(path(1279, 32).ends_with("/startupscreen.tga"));
        assert!(path(1280, 16).ends_with("startupscreen_1280_16.bmp"));
        assert!(path(1024, 16).ends_with("/startupscreen_16.bmp"));
        assert!(path(1024, 32).starts_with("data/Interface/Intro/images/"));
    }

    /// `LoadingScreenSetImage` sets the image object whether the picture
    /// loads or not, so the frames ask for its draw until the menu's
    /// `LoadingScreenReleaseImage`, whose engine release follows the
    /// update.
    #[test]
    fn the_image_object_holds_from_its_set_to_its_release() {
        let mut p = Picture::default();
        let mut screen = LoadingScreen::default();
        assert!(!screen.set_image(&mut p, b"", b"data/x.tga"));
        assert_eq!(p.loaded, [b"data/x.tga".to_vec()]);
        screen.start_screen(&mut p, 1.0);
        screen.reset(None, 1.0);
        screen.refresh(&mut p, 3.5);
        assert_eq!(p.images, [true, true]);
        screen.release_image();
        assert!(!screen.image);
        assert_eq!(p.released, 0, "not yet");
        screen.finish_image_release(&mut p);
        screen.finish_image_release(&mut p);
        assert_eq!(p.released, 1, "once");
        screen.refresh(&mut p, 3.6);
        assert_eq!(p.images, [true, true, false]);
        // A second release without an image object does nothing.
        screen.release_image();
        screen.finish_image_release(&mut p);
        assert_eq!(p.released, 1);
    }

    /// The menu's calls from inside its update: through a `LoadingCx` the
    /// start draws its frame at once, the bar (in the held interface) with
    /// it, and a refresh past a twentieth of a second draws another.
    #[test]
    fn the_menus_start_draws_through_the_held_interface() {
        let (mut f, mut screen) = interface();
        screen.reset(Some(&mut f.ui), 5.0);
        let mut drawn = Vec::new();
        let mut present = |ui: &mut Ui, frame: LoadingFrame<'_>| {
            let bar = frame
                .bar
                .map(|(d, _)| d.iter().all(|&id| ui.contains(id)).then_some(d.len()));
            drawn.push((frame.clear, bar));
            true
        };
        screen.start(
            &mut LoadingCx {
                ui: &mut f.ui,
                present: &mut present,
            },
            5.5,
        );
        screen.refresh(
            &mut LoadingCx {
                ui: &mut f.ui,
                present: &mut present,
            },
            5.6,
        );
        assert_eq!(drawn, [(true, Some(Some(2))), (true, Some(Some(2)))]);
        assert!(bar(&mut f, &screen).2, "the bar told at the start");
        assert_eq!(screen.presented, 2);
    }
}
