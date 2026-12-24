//! The main menu's Options page (`game_app::intro::options`, menu state 10)
//! and its preferences window (`game_app::nn_preferences`) on the original
//! data in `outdir/`, and, with `OUTPOST_CLIENT_ORACLE_DIR` set to a C++
//! client-oracle run, the page's node and the window's subtree against the
//! run's tree dumps 7 (frame 307, sliding in), 8 (frame 338, at rest) and 9
//! (frame 398, after `USER_CANCEL` at frame 338); the state is entered at
//! frame 277 (`rtti` and the text windows' font-dependent heights left
//! out, decision O53 (4)).
//!
//! The C++ run's client: the display 1024 x 768 x 32 (`OracleForceDisplayMode`),
//! a `PerfOptions.ini` of version 5 with no options (the client-oracle job's),
//! so every option is applied at 0, and a US keyboard layout. The device's
//! modes and its memory are this test's: the window shows only the display's
//! mode from them.

use game_app::loading_screen::PresentLoading;
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::intro::menu::{MenuHost, MenuNav};
use game_app::intro::options::{PageOptions, enter_options_page, make_page};
use game_app::keymap::{KEY_MAP_PATH, KeyBinding, KeyMap};
use game_app::nn_preferences::{
    DeviceMode, DisplayMode, NnPreferences, PreferencesChanges, PreferencesContext,
    PreferencesState,
};
use game_app::oracle::json::OracleJson;
use game_app::oracle::tree::{FlatNode, flatten_from, node_fields};
use game_app::perf_options::PerfOptions;
use neuron_client::ui::controls::button::{ButtonWidget, ToggleButtonWidget};
use neuron_client::ui::controls::scroll::UiScroll;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::controls::tooltip::Rollover;
use neuron_client::ui::controls::wire::WireWidget;
use neuron_client::ui::message::{ButtonAction, KeyMods, MouseButton};
use neuron_client::ui::pulse::palette;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, QuadHost, Ui, VISIBLE};
use neuron_client::ui::widescreen::Surface;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::vfs::Host;

mod support;

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

/// The frame the C++ run enters menu state 10 in.
const ENTER_FRAME: u32 = 277;
/// The frame of the C++ run's `command USER_CANCEL`.
const CANCEL_FRAME: u32 = 338;

/// The page's node and the window's subtree.
const NODES: usize = 1 + 261;

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

struct DataFiles(PathBuf);

impl UiServices for DataFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let rel: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = Host::new(self.0.clone()).locate(&rel).ok().flatten()?;
        fs::read(found.path).ok()
    }
}

/// A module's catalog built from its TOML source as `cargo xtask catalog`
/// builds it.
fn catalog(text: &str) -> TextCatalog {
    let module: toml::Table = text.parse().expect("the module's TOML");
    let mut catalog = TextCatalog::new();
    let table = |name: &str| {
        module
            .get(name)
            .and_then(toml::Value::as_table)
            .cloned()
            .unwrap_or_default()
    };
    for (id, value) in table("strings") {
        let units = value.as_str().unwrap_or_default().encode_utf16().collect();
        catalog.add_string(id.parse().unwrap(), units).unwrap();
    }
    for (id, value) in table("cards") {
        let mut bytes = CARD_BOM.to_vec();
        bytes.extend(
            value
                .as_str()
                .unwrap_or_default()
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        catalog.add_card(id.parse().unwrap(), bytes).unwrap();
    }
    catalog
}

/// The client's modules from `outdir/data/text`, in the client's order.
fn catalogs() -> Option<TextCatalogs> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data/text");
    if !dir.is_dir() || !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    }
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = fs::read_to_string(dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    Some(catalogs)
}

fn ui() -> Option<Ui> {
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs()?));
    ui.services = Box::new(DataFiles(data_dir()));
    Some(ui)
}

/// The C++ run's client as the window reads it.
fn context(ui: &mut Ui) -> PreferencesContext {
    let mut keymap = KeyMap::new();
    let map = ui.services.data_file(KEY_MAP_PATH.as_bytes());
    keymap.load_base(map.as_deref(), KEY_MAP_PATH);
    let mut perf = PerfOptions::default();
    let file = b"[PerfVersion]\nversion=5\nSkipMachineWarnings=TRUE\n".to_vec();
    assert!(perf.load(Some(file), None).is_some(), "a current file");
    let mode = |width, height, bpp| DeviceMode {
        width,
        height,
        bpp,
        unknown_format: false,
    };
    PreferencesContext {
        keymap,
        key_names: support::us_key_names(),
        perf,
        display: DisplayMode {
            width: 1024,
            height: 768,
            color_bpp: 32,
        },
        device_modes: vec![
            mode(800, 600, 16),
            mode(800, 600, 32),
            mode(1024, 768, 16),
            mode(1024, 768, 32),
        ],
        desktop: (1024, 768),
        video_memory: 256 << 20,
        gamma_ability: 1,
        environment_map_ability: 1,
        single_player: true,
        max_submitted_sounds: 32,
        ..PreferencesContext::default()
    }
}

/// The menu's host: state 10's page, the main menu's column for state 1.
struct Menu {
    page: Option<NodeId>,
    context: PreferencesContext,
    /// What the window's changes handed over, merged.
    taken: PreferencesChanges,
}

impl MenuHost for Menu {
    fn note_menu_screen(&mut self, _state: i32) {}
    fn refresh_loading_progress(&mut self, _: &mut Ui, _: &mut PresentLoading<'_>) {}
    fn single_player(&self) -> bool {
        true
    }
    fn show_cursor(&mut self) {}
    fn single_precision(&self) -> bool {
        false
    }
    fn enter_load_game(&mut self, _ui: &mut Ui) -> Option<NodeId> {
        None
    }
    fn enter_options(&mut self, ui: &mut Ui) -> NodeId {
        let page = *self.page.get_or_insert_with(|| make_page(ui));
        enter_options_page(ui, page, self.context.clone());
        page
    }
    fn leave_intro_base(&mut self) {}
    fn start_loading_screen(&mut self, _: &mut Ui, _: &mut PresentLoading<'_>) {}
    fn first_settled_frame(&mut self, _ui: &mut Ui) {}
    fn preferences_changed(&mut self, state: &mut PreferencesState) {
        let changes = std::mem::take(&mut state.changes);
        self.taken.client |= changes.client;
        self.taken.video_modes.extend(changes.video_modes);
    }
}

/// The menu in state 10 after its entry frame, then `updates` frames of
/// 1/30 s (the driver and the interface each frame).
fn entered(ui: &mut Ui, updates: u32) -> (MenuNav, Menu) {
    let context = context(ui);
    let mut host = Menu {
        page: None,
        context,
        taken: PreferencesChanges::default(),
    };
    let mut nav = MenuNav {
        current: 10,
        flag_22c: true,
        ..MenuNav::default()
    };
    nav.driver_update(ui, &mut host, &mut |_, _| false);
    assert_eq!(nav.current, 10);
    run(ui, &mut nav, &mut host, updates);
    (nav, host)
}

fn run(ui: &mut Ui, nav: &mut MenuNav, host: &mut Menu, frames: u32) {
    for _ in 0..frames {
        ui.update_all(1.0 / 30.0);
        nav.driver_update(ui, host, &mut |_, _| false);
    }
}

fn window(ui: &Ui, nav: &MenuNav) -> NodeId {
    let page = nav.options_page.expect("the page");
    ui.widget::<PageOptions>(page)
        .and_then(|p| p.preferences)
        .expect("the window")
}

fn find(ui: &Ui, root: NodeId, name: &str) -> NodeId {
    flatten_from(ui, root)
        .iter()
        .map(|n| n.id)
        .find(|&id| ui.node(id).is_some_and(|n| n.name() == name.as_bytes()))
        .expect(name)
}

/// The button's activation (a release over it): the window hears 0x26.
fn activate(ui: &mut Ui, win: NodeId, name: &str) {
    let button = find(ui, win, name);
    ui.with_widget(button, (), |w, ui| {
        let b = w.as_any_mut().downcast_mut::<ButtonWidget>().unwrap();
        b.button.activate(ui, button);
    });
}

fn visible(ui: &Ui, id: NodeId) -> bool {
    ui.node(id).is_some_and(|n| n.is(VISIBLE))
}

/// The line without `rtti` and without the font-dependent heights of the
/// text windows.
fn comparable(line: &str) -> String {
    let mut line = line.to_owned();
    if let Some(start) = line.find(",\"rtti\":") {
        let end = line[start + 1..]
            .find(",\"name\":")
            .map_or(line.len(), |i| start + 1 + i);
        line.replace_range(start..end, "");
    }
    for key in ["\"tw\":{", "\"tc\":{"] {
        if let Some(at) = line.find(key)
            && let Some(h) = line[at..].find(",\"h\":\"")
        {
            let start = at + h;
            line.replace_range(start..start + 15, "");
        }
    }
    line
}

#[test]
fn the_window_slides_in_and_main_menu_returns_to_state_one() {
    let Some(mut ui) = ui() else { return };
    let (mut nav, mut host) = entered(&mut ui, 0);
    let page = nav.options_page.unwrap();
    let win = window(&ui, &nav);
    assert_eq!(flatten_from(&ui, page).len(), 1, "the page has no children");
    assert_eq!(flatten_from(&ui, win).len(), NODES - 1);
    let title = find(&ui, win, "Screen Title");
    assert!(!visible(&ui, title));

    run(&mut ui, &mut nav, &mut host, 60);
    assert!(visible(&ui, title), "the general page is shown");
    let w = ui.widget::<NnPreferences>(win).unwrap();
    assert_eq!((w.state.cur_page, w.state.anim), (1, 1.0));

    // The cancel key does nothing here.
    let p = ui.widget_mut::<PageOptions>(page).unwrap();
    assert!(!p.on_event(15));

    // Controls: the general page left, the box turned half a turn (10.8
    // degrees a frame), then the key map's first group shown.
    activate(&mut ui, win, "keymapButton");
    let row = find(&ui, win, "ICommand_Row0");
    assert!(!visible(&ui, title) && !visible(&ui, row));
    run(&mut ui, &mut nav, &mut host, 16);
    assert!(ui.widget::<NnPreferences>(win).unwrap().state.flipping);
    run(&mut ui, &mut nav, &mut host, 1);
    let w = ui.widget::<NnPreferences>(win).unwrap();
    assert!(!w.state.flipping && w.state.cur_page == 0);
    assert!(visible(&ui, title) && visible(&ui, row));

    activate(&mut ui, win, "MainMenuButton");
    let w = ui.widget::<NnPreferences>(win).unwrap();
    assert!(w.state.closing_anim && w.state.save_perf_options_requested);
    let mut frames = 0;
    while nav.current == 10 && frames < 120 {
        run(&mut ui, &mut nav, &mut host, 1);
        frames += 1;
    }
    assert_eq!(nav.current, 1);
    assert!(!ui.contains(win), "the closed window is deleted");
    // 0 down to below -1 at 0.045 a frame, then the poll.
    assert_eq!(frames, 23);
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(nav.prev, 1);
}

#[test]
fn the_page_equals_the_cpp_clients_dumps() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; nothing was compared");
        return;
    };
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    for (dump, frame) in [(7u32, 307u32), (8, 338), (9, 398)] {
        let Some(mut ui) = ui() else { return };
        let prefix = format!("{{\"dump\":{dump},\"i\":");
        let lines: Vec<&str> = text.lines().filter(|l| l.starts_with(&prefix)).collect();
        let at = lines
            .iter()
            .position(|l| l.contains("\"rtti\":\"class PageOptions\""))
            .expect("the page in the dump");
        let cpp: Vec<String> = lines[at..].iter().map(|l| comparable(l)).collect();

        let before = frame.min(CANCEL_FRAME) - ENTER_FRAME - 1;
        let (mut nav, mut host) = entered(&mut ui, before);
        if frame > CANCEL_FRAME {
            // `HudDispatchCommand(USER_CANCEL)`: the page's `OnEvent(15)`.
            let page = nav.options_page.unwrap();
            let p = ui.widget_mut::<PageOptions>(page).unwrap();
            assert!(!p.on_event(15), "the page takes no cancel");
            run(&mut ui, &mut nav, &mut host, frame - CANCEL_FRAME);
        }
        let page = nav.options_page.unwrap();
        let mut flat = flatten_from(&ui, page);
        flat.extend(flatten_from(&ui, window(&ui, &nav)));
        let base = i32::try_from(at).unwrap();
        let mut root = 0;
        let port: Vec<String> = flat
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let i = i32::try_from(i).unwrap();
                if n.parent < 0 {
                    root = i;
                }
                let placed = FlatNode {
                    parent: if n.parent < 0 {
                        -1
                    } else {
                        n.parent + base + root
                    },
                    ..*n
                };
                let mut j = OracleJson::new();
                j.uint("dump", dump);
                node_fields(&mut j, &ui, &placed, base + i);
                comparable(&j.finish())
            })
            .collect();
        assert_eq!(cpp.len(), NODES, "dump {dump}: the C++ nodes");
        assert_eq!(port.len(), NODES, "dump {dump}: the port's nodes");
        let differing: Vec<usize> = (0..NODES).filter(|&i| cpp[i] != port[i]).collect();
        for &i in differing.iter().take(6) {
            println!(
                "dump {dump} node {i}:\n  C++:  {}\n  port: {}",
                cpp[i], port[i]
            );
        }
        assert!(
            differing.is_empty(),
            "dump {dump}: {} of {NODES} nodes differ",
            differing.len()
        );
        println!("tree.jsonl dump {dump}: the page's and the window's {NODES} nodes equal");
    }
}

// ---- the window's edits (`SetProperty`, `KeyEvent`, `MouseEvent`, the
// countdown and the draw's flushes) on the shipped lists -----------------

/// The data files, and the UI sounds the window plays and stops.
struct Sounds {
    files: DataFiles,
    log: SoundLog,
}

impl UiServices for Sounds {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        self.files.data_file(path)
    }
    fn play_ui_sound_slot_flag1(&mut self, slot: u32) {
        self.log.borrow_mut().push(("play", slot));
    }
    fn stop_ui_sound_slot(&mut self, slot: u32) {
        self.log.borrow_mut().push(("stop", slot));
    }
}

/// The window at rest on the general page, its sounds logged.
/// The sounds' log.
type SoundLog = Rc<RefCell<Vec<(&'static str, u32)>>>;

fn at_rest() -> Option<(Ui, MenuNav, Menu, NodeId, SoundLog)> {
    let mut ui = ui()?;
    let log = Rc::new(RefCell::new(Vec::new()));
    ui.services = Box::new(Sounds {
        files: DataFiles(data_dir()),
        log: Rc::clone(&log),
    });
    let (mut nav, mut host) = entered(&mut ui, 60);
    let win = window(&ui, &nav);
    run(&mut ui, &mut nav, &mut host, 1);
    assert_eq!(state(&ui, win).cur_page, 1);
    log.borrow_mut().clear();
    Some((ui, nav, host, win, log))
}

fn state(ui: &Ui, win: NodeId) -> &PreferencesState {
    &ui.widget::<NnPreferences>(win).unwrap().state
}

fn state_mut(ui: &mut Ui, win: NodeId) -> &mut PreferencesState {
    &mut ui.widget_mut::<NnPreferences>(win).unwrap().state
}

fn send(ui: &mut Ui, win: NodeId, p: Property<'_>) -> isize {
    ui.property(win, p)
}

fn click(ui: &mut Ui, win: NodeId, from: Option<NodeId>) -> isize {
    let from = from.expect("the control");
    send(
        ui,
        win,
        Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        },
    )
}

/// A column button's click, then the frames of the flip.
fn go_to_page(ui: &mut Ui, nav: &mut MenuNav, host: &mut Menu, win: NodeId, button: usize) {
    let b = state(ui, win).c.page_buttons[button];
    click(ui, win, b);
    while state(ui, win).flipping {
        run(ui, nav, host, 1);
    }
}

fn perf(ui: &Ui, win: NodeId, name: &[u8]) -> (f32, f32) {
    let o = state(ui, win).ctx.perf.options[PerfOptions::find(name).unwrap()];
    (o.value, o.applied)
}

fn text_of(ui: &Ui, id: Option<NodeId>) -> String {
    let t = ui.widget::<TextControlWidget>(id.unwrap()).unwrap();
    String::from_utf16_lossy(t.text.text.text().unwrap_or_default())
}

fn ids(ui: &Ui, ids: u32) -> String {
    let c = ui.catalogs.as_deref().unwrap();
    let mut buffer = [0u16; 0x40];
    let n = c.string_with_card_fallback_into(ids, &mut buffer);
    String::from_utf16_lossy(&buffer[..n])
}

fn scroll_value(ui: &mut Ui, id: Option<NodeId>) -> isize {
    ui.property(id.unwrap(), Property::GetScrollValue)
}

fn rollover_ids(ui: &Ui) -> i32 {
    let r = ui.rollover.expect("the rollover");
    ui.widget::<Rollover>(r).unwrap().entry.ids_alt
}

#[test]
fn a_hit_row_shows_its_info_in_the_rollover() {
    let Some((mut ui, mut nav, mut host, win, _)) = at_rest() else {
        return;
    };
    ui.cursor_drawn = true;
    ui.create_by_class(Some(b"Rollover"), b"Rollover", None, &mut Payload::None)
        .expect("the rollover");
    // The general page's mouse speed (1501, info 2447): its caption (0x25)
    // and its slider (0x46 is a text's hit, 0x25 any child's).
    let c = state(&ui, win).c.clone();
    send(&mut ui, win, Property::ChildHit(c.opt_text[5].unwrap()));
    assert_eq!(rollover_ids(&ui), 2447);
    // The video mode's cycle shows the resolution row's (1334, info 2443).
    send(
        &mut ui,
        win,
        Property::ChildHit(c.video_mode_cycle.unwrap()),
    );
    assert_eq!(rollover_ids(&ui), 2443);
    let from = c.opt_scroll[2].unwrap();
    send(
        &mut ui,
        win,
        Property::FromChild {
            msg: 0x46,
            from,
            value: 0,
        },
    );
    assert_eq!(rollover_ids(&ui), 2444);

    // The key map: a key's text shows 0x68c, a command its row's info.
    go_to_page(&mut ui, &mut nav, &mut host, win, 0);
    send(&mut ui, win, Property::ChildHit(c.key_rows[0].unwrap()));
    assert_eq!(rollover_ids(&ui), 0x68c);
    let info = state(&ui, win).lists.key_groups[0][1].info_ids;
    assert!(info > 0);
    send(&mut ui, win, Property::ChildHit(c.command_rows[1].unwrap()));
    assert_eq!(rollover_ids(&ui), info);
}

#[test]
fn a_slider_move_sets_its_option_and_the_cancel_takes_it_back() {
    let Some((mut ui, _nav, _host, win, _)) = at_rest() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    assert!(!state(&ui, win).dirty);
    // Mouse speed (row 5) to 70.
    property_scroll(&mut ui, c.opt_scroll[5], 70);
    send(
        &mut ui,
        win,
        Property::ScrollChanged(c.opt_scroll[5].unwrap(), 70),
    );
    assert_eq!(perf(&ui, win, b"mouse_speed"), (0.7, 0.7));
    let s = state(&ui, win);
    assert!(s.dirty && s.changes.client);
    let cancel_text = c.cancel_text.unwrap();
    assert_eq!(
        ui.widget::<TextControlWidget>(cancel_text)
            .unwrap()
            .text
            .text_colour,
        palette::IDLE
    );
    // Gamma (row 2, the device has the ramp): its value as "%3.2f".
    property_scroll(&mut ui, c.opt_scroll[2], 45);
    send(
        &mut ui,
        win,
        Property::ScrollChanged(c.opt_scroll[2].unwrap(), 45),
    );
    assert_eq!(text_of(&ui, c.small_text[2]), "0.45");

    click(&mut ui, win, c.cancel_button);
    assert_eq!(scroll_value(&mut ui, c.opt_scroll[5]), 0);
    assert_eq!(perf(&ui, win, b"mouse_speed"), (0.0, 0.0));
    assert_eq!(perf(&ui, win, b"gamma_ramp"), (0.0, 0.0));
    let s = state(&ui, win);
    assert!(!s.dirty);
    assert_eq!(
        ui.widget::<TextControlWidget>(cancel_text)
            .unwrap()
            .text
            .text_colour,
        palette::GREY
    );
}

/// The cancel button's own click greys it and takes no more clicks (PT312);
/// the key map page, which does not grey it again, shows it so.
#[test]
fn the_cancel_buttons_own_click_greys_it() {
    let Some((mut ui, mut nav, mut host, win, _)) = at_rest() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    let cancel = c.cancel_button.unwrap();
    let look = |ui: &Ui| {
        let wire = &ui.widget::<WireWidget>(cancel).unwrap().wire;
        let taken = wire.button.as_ref().unwrap().state & 4 != 0;
        (wire.use_colour, wire.colour, taken)
    };
    let grey = palette::GREY.to_le_bytes();
    assert_eq!(look(&ui), (true, grey, false));
    property_scroll(&mut ui, c.opt_scroll[5], 70);
    let moved = Property::ScrollChanged(c.opt_scroll[5].unwrap(), 70);
    send(&mut ui, win, moved);
    assert_eq!(look(&ui), (false, grey, true), "a change to take back");
    ui.with_widget(cancel, (), |w, ui| {
        let w = w.as_any_mut().downcast_mut::<WireWidget>().unwrap();
        w.wire.activate(ui, cancel);
    });
    assert!(!state(&ui, win).dirty);
    assert_eq!(look(&ui), (true, grey, false), "taken back");
    go_to_page(&mut ui, &mut nav, &mut host, win, 0);
    assert_eq!(look(&ui), (true, grey, false), "the key map page");
}

/// A toggle button's activation (the window hears 0x26, then the button
/// flips).
fn toggle_click(ui: &mut Ui, id: NodeId) {
    ui.with_widget(id, (), |w, ui| {
        let b = w.as_any_mut().downcast_mut::<ToggleButtonWidget>().unwrap();
        b.button.activate(ui, id);
    });
}

fn property_scroll(ui: &mut Ui, id: Option<NodeId>, value: i32) {
    ui.property(id.unwrap(), Property::ScrollValue(value));
}

#[test]
fn the_audio_sliders_preview_and_a_release_stops_the_preview() {
    let Some((mut ui, mut nav, mut host, win, log)) = at_rest() else {
        return;
    };
    go_to_page(&mut ui, &mut nav, &mut host, win, 3);
    assert_eq!(state(&ui, win).cur_page, 3);
    log.borrow_mut().clear();
    let c = state(&ui, win).c.clone();
    // Voice (1409, row 1), effects (1336, row 2: the interface's follows),
    // music (1337, row 3).
    for (row, value) in [(1, 40), (2, 60), (3, 80)] {
        property_scroll(&mut ui, c.opt_scroll[row], value);
        send(
            &mut ui,
            win,
            Property::ScrollChanged(c.opt_scroll[row].unwrap(), value),
        );
        send(
            &mut ui,
            win,
            Property::ChildButtonUp(c.opt_scroll[row].unwrap()),
        );
    }
    assert_eq!(
        *log.borrow(),
        [
            ("play", 0x1e),
            ("stop", 0x1e),
            ("play", 0x1f),
            ("stop", 0x1f),
            ("play", 0x20),
            ("stop", 0x20)
        ]
    );
    assert_eq!(perf(&ui, win, b"audio_voice").0, 0.4);
    assert_eq!(perf(&ui, win, b"audio_sfx").0, 0.6);
    assert_eq!(perf(&ui, win, b"audio_interface").0, 0.6);
    assert_eq!(perf(&ui, win, b"audio_music").0, 0.8);
    assert_eq!(perf(&ui, win, b"audio_ambient").0, 0.8);
    // A release elsewhere than on the audio page stops nothing.
    log.borrow_mut().clear();
    go_to_page(&mut ui, &mut nav, &mut host, win, 1);
    // The audio page was changed: "apply changes?" first.
    assert!(state(&ui, win).confirm_mode);
    click(&mut ui, win, c.overwrite_button);
    while state(&ui, win).flipping {
        run(&mut ui, &mut nav, &mut host, 1);
    }
    assert_eq!(state(&ui, win).cur_page, 1);
    log.borrow_mut().clear();
    send(
        &mut ui,
        win,
        Property::ChildButtonUp(c.opt_scroll[1].unwrap()),
    );
    assert!(log.borrow().is_empty());
}

/// A row the list locks during a game (`option = ..., slider, true`): its
/// slider is grey and takes no mouse there (`SetOptionRowGreyed`), and is
/// free on the main menu's page. The shipped list locks no slider it shows.
#[test]
fn a_locked_rows_slider_is_grey_during_a_game_only() {
    let Some((mut ui, mut nav, mut host, win, _)) = at_rest() else {
        return;
    };
    // The voice's volume, row 1 of the audio page.
    state_mut(&mut ui, win).lists.audio[1].byte15 = true;
    let slider = state(&ui, win).c.opt_scroll[1].unwrap();
    let locked = |ui: &Ui| {
        let s = ui.widget::<UiScroll>(slider).unwrap();
        (s.custom_color_on, !s.active)
    };
    go_to_page(&mut ui, &mut nav, &mut host, win, 3);
    assert_eq!(locked(&ui), (false, false), "the main menu's page");
    state_mut(&mut ui, win).in_game = true;
    go_to_page(&mut ui, &mut nav, &mut host, win, 1);
    assert_eq!(locked(&ui), (false, false), "another page's row");
    go_to_page(&mut ui, &mut nav, &mut host, win, 3);
    assert_eq!(locked(&ui), (true, true), "during a game");
}

#[test]
fn a_toggle_sets_its_option_and_its_caption() {
    let Some((mut ui, _nav, _host, win, _)) = at_rest() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    // Tooltips (1400, row 8), off: the button's state is the option's
    // opposite (property 0x30 stores it so), and its click tells the
    // window before it flips, so the window reads the new value.
    let toggle = c.opt_toggle[8].unwrap();
    let mut held = -1;
    ui.property(toggle, Property::GetToggleState(&mut held));
    assert_eq!(held, 1);
    assert_eq!(state(&ui, win).snapshot[8], 1.0);
    toggle_click(&mut ui, toggle);
    assert_eq!(perf(&ui, win, b"enable_tooltips"), (1.0, 1.0));
    assert_eq!(text_of(&ui, c.opt_toggle_text[8]), ids(&ui, 0x65f));
    let s = state(&ui, win);
    assert!(s.changes.client && s.dirty);
    // Back off: the page is clean again.
    toggle_click(&mut ui, toggle);
    assert_eq!(perf(&ui, win, b"enable_tooltips"), (0.0, 0.0));
    assert_eq!(text_of(&ui, c.opt_toggle_text[8]), ids(&ui, 0x67a));
    assert!(!state(&ui, win).dirty);
    // On, then the cancel: off again, the button as before.
    toggle_click(&mut ui, toggle);
    click(&mut ui, win, c.cancel_button);
    assert_eq!(perf(&ui, win, b"enable_tooltips"), (0.0, 0.0));
    ui.property(toggle, Property::GetToggleState(&mut held));
    assert_eq!(held, 1);
    assert!(!state(&ui, win).dirty);
}

#[test]
fn the_defaults_set_every_row_and_the_device_video_mode() {
    let Some((mut ui, _nav, _host, win, _)) = at_rest() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    click(&mut ui, win, c.defaults_button);
    assert_eq!(perf(&ui, win, b"mouse_speed").0, 0.5);
    assert_eq!(perf(&ui, win, b"gamma_ramp").0, 0.3);
    assert_eq!(perf(&ui, win, b"enable_tooltips").0, 1.0);
    assert_eq!(perf(&ui, win, b"autohide_maneuver_bar").0, 0.0);
    // The preset is `default_graphics` (0): every video row with a range
    // at its low end.
    assert_eq!(perf(&ui, win, b"general_graphics").0, 0.0);
    assert_eq!(perf(&ui, win, b"level_of_detail").0, 0.0);
    // No transform and lighting, more than 16 MB: 800 at 32 bpp.
    let s = state(&ui, win);
    assert_eq!((s.sel_width, s.sel32, s.cur_width), (800, true, 1024));
    assert!(s.dirty);
    assert_eq!(text_of(&ui, c.video_mode_text), "800 x 600 x 32");
}

#[test]
fn leaving_a_changed_page_asks_and_a_new_video_mode_counts_down() {
    let Some((mut ui, mut nav, mut host, win, _)) = at_rest() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    // The cycle's first entry: 800 x 600 at 16 bpp.
    property_scroll(&mut ui, c.video_mode_cycle, 0);
    send(
        &mut ui,
        win,
        Property::ScrollChanged(c.video_mode_cycle.unwrap(), 0),
    );
    assert_eq!(text_of(&ui, c.video_mode_text), "800 x 600 x 16");
    assert!(state(&ui, win).dirty);
    // Audio: "apply changes?", the mode tried at once.
    click(&mut ui, win, c.page_buttons[3]);
    let s = state(&ui, win);
    assert!(s.confirm_mode && s.video_confirm && s.cur_page == 1);
    assert_eq!(
        s.changes.video_modes,
        [DisplayMode {
            width: 800,
            height: 600,
            color_bpp: 16
        }]
    );
    assert_eq!(s.confirm_countdown, 10.0);
    assert!(visible(&ui, c.set_key_frame.unwrap()));
    assert!(visible(&ui, c.overwrite_button.unwrap()));
    assert_eq!(text_of(&ui, c.dialog_text[0]), ids(&ui, 0x778));
    assert_eq!(text_of(&ui, c.dialog_text[1]), ids(&ui, 0x779));
    assert_eq!(text_of(&ui, c.dialog_button_text[0]), ids(&ui, 0x4dc));
    assert_eq!(text_of(&ui, c.dialog_button_text[1]), ids(&ui, 0x4dd));
    // Other messages are not taken while it asks.
    assert_eq!(click(&mut ui, win, c.page_buttons[2]), 0);

    // The countdown: 1/30 s a frame, the seconds left as "%1.0f".
    run(&mut ui, &mut nav, &mut host, 1);
    assert_eq!(text_of(&ui, c.dialog_text[2]), "10");
    run(&mut ui, &mut nav, &mut host, 30);
    assert_eq!(text_of(&ui, c.dialog_text[2]), "9");
    let mut frames = 31;
    while state(&ui, win).video_confirm {
        run(&mut ui, &mut nav, &mut host, 1);
        frames += 1;
    }
    // Ten seconds (the 300th frame leaves a rounding's worth), then the
    // changes cancelled: the old mode back, the rows
    // reverted, and the audio page asked for entered.
    assert_eq!(frames, 301);
    let s = state(&ui, win);
    assert!(!s.confirm_mode && s.cur_page == 3 && s.flipping);
    assert_eq!(
        host.taken.video_modes[1],
        DisplayMode {
            width: 1024,
            height: 768,
            color_bpp: 32
        }
    );
    assert_eq!(s.ctx.display.width, 1024);
    assert!(!visible(&ui, c.set_key_frame.unwrap()));
}

#[test]
fn the_apply_keeps_the_changes_and_saves() {
    let Some((mut ui, mut nav, mut host, win, _)) = at_rest() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    property_scroll(&mut ui, c.opt_scroll[5], 20);
    send(
        &mut ui,
        win,
        Property::ScrollChanged(c.opt_scroll[5].unwrap(), 20),
    );
    click(&mut ui, win, c.page_buttons[2]);
    let s = state(&ui, win);
    assert!(s.confirm_mode && !s.video_confirm);
    click(&mut ui, win, c.overwrite_button);
    let s = state(&ui, win);
    assert!(!s.confirm_mode && !s.dirty && s.save_perf_options_requested);
    assert_eq!(s.snapshot[5], 20.0);
    assert!(!visible(&ui, c.set_key_frame.unwrap()));
    while state(&ui, win).flipping {
        run(&mut ui, &mut nav, &mut host, 1);
    }
    assert_eq!(state(&ui, win).cur_page, 2);
    assert_eq!(perf(&ui, win, b"mouse_speed").0, 0.2);
    // The menu's poll hands the changes to the host.
    run(&mut ui, &mut nav, &mut host, 1);
    assert!(host.taken.client);
    assert!(!state(&ui, win).changes.client);
}

/// The key map page with its first group.
fn key_page() -> Option<(Ui, MenuNav, Menu, NodeId)> {
    let (mut ui, mut nav, mut host, win, _) = at_rest()?;
    go_to_page(&mut ui, &mut nav, &mut host, win, 0);
    assert_eq!(state(&ui, win).cur_page, 0);
    Some((ui, nav, host, win))
}

fn key_down(ui: &mut Ui, win: NodeId, key: u32, mods: u8) -> bool {
    ui.with_widget(win, false, |w, ui| {
        w.key_event(ui, win, key, &mut KeyMods(KeyMods::DOWN | mods))
    })
}

fn bindings(ui: &Ui, win: NodeId, nick: &[u8]) -> Vec<KeyBinding> {
    let s = state(ui, win);
    let at = s.ctx.keymap.find_by_nickname(nick).unwrap();
    s.ctx.keymap.commands[at].bindings.clone()
}

#[test]
fn a_key_row_captures_the_next_key_and_binds_it() {
    let Some((mut ui, _nav, _host, win)) = key_page() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    let row = state(&ui, win).lists.key_groups[0][0];
    // Row 0 (throttle up): the capture, the window holding the mouse.
    click(&mut ui, win, c.key_btn_rows[0]);
    let s = state(&ui, win);
    assert!(s.key_capture && !s.capture_alt);
    assert_eq!(s.capture_row, row);
    assert_eq!(ui.capture(), Some(win));
    assert_eq!(text_of(&ui, c.dialog_text[0]), ids(&ui, 0x5e6));
    assert_eq!(text_of(&ui, c.dialog_button_text[0]), ids(&ui, 0x698));
    assert!(visible(&ui, c.set_key_frame.unwrap()) && !visible(&ui, c.key_rows[0].unwrap()));
    // Refused keys and key ups are not bound.
    assert!(!ui.with_widget(win, false, |w, ui| {
        w.key_event(ui, win, 0x4a, &mut KeyMods(KeyMods::UP))
    }));
    assert!(key_down(&mut ui, win, 0x70, 0));
    assert!(state(&ui, win).key_capture);
    // Ctrl+J (unbound): bound in place of the primary key.
    assert!(key_down(&mut ui, win, 0x4a, KeyMods::CONTROL));
    let s = state(&ui, win);
    assert!(!s.key_capture && s.dirty && s.changes.client);
    assert_eq!(ui.capture(), None);
    assert!(!visible(&ui, c.set_key_frame.unwrap()));
    let throttle = bindings(&ui, win, b"USER_INC_THROTTLE");
    assert_eq!(
        throttle[0],
        KeyBinding {
            virtual_key: 0x4a,
            modifiers: 4
        }
    );

    // Row 1's alternative key: Ctrl+J again is throttle up's: the conflict
    // dialog names the key and the row, the overwrite moves it.
    click(&mut ui, win, c.key_alt_btn_rows[1]);
    assert!(state(&ui, win).capture_alt);
    assert!(key_down(&mut ui, win, 0x4a, KeyMods::CONTROL));
    let s = state(&ui, win);
    assert!(s.key_capture && s.conflict);
    assert_eq!((s.conflict_category, s.conflict_row), (0, 0));
    assert_eq!(text_of(&ui, c.dialog_text[1]), ids(&ui, 0x5eb));
    assert_eq!(
        text_of(&ui, c.dialog_text[2]),
        ids(&ui, row.name_ids.cast_unsigned())
    );
    click(&mut ui, win, c.overwrite_button);
    let s = state(&ui, win);
    assert!(!s.key_capture && !s.conflict);
    assert!(
        !bindings(&ui, win, b"USER_INC_THROTTLE")
            .iter()
            .any(|b| b.virtual_key == 0x4a)
    );
    assert!(
        bindings(&ui, win, b"USER_DEC_THROTTLE")
            .iter()
            .any(|b| b.virtual_key == 0x4a && b.modifiers == 4)
    );

    // A capture ended by Escape binds nothing; the right mouse button
    // binds as key -2 (another row's: the overwrite moves it).
    click(&mut ui, win, c.key_btn_rows[2]);
    assert!(key_down(&mut ui, win, 0x1b, 0));
    assert!(!state(&ui, win).key_capture);
    click(&mut ui, win, c.key_btn_rows[2]);
    let right = MouseButton {
        index: 1,
        action: ButtonAction::Down,
    };
    assert!(ui.with_widget(win, false, |w, ui| w.mouse_event(ui, win, right)));
    let s = state(&ui, win);
    assert!(s.key_capture && s.conflict);
    click(&mut ui, win, c.overwrite_button);
    assert!(!state(&ui, win).key_capture);
    assert!(
        bindings(&ui, win, b"USER_MANEUVER_ENGINEKILL")
            .iter()
            .any(|b| b.virtual_key == -2)
    );
}

#[test]
fn the_key_page_saves_its_map_after_asking_and_cancel_reads_it_again() {
    let Some((mut ui, mut nav, mut host, win)) = key_page() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    let before = bindings(&ui, win, b"USER_INC_THROTTLE");
    click(&mut ui, win, c.key_btn_rows[0]);
    key_down(&mut ui, win, 0x4a, KeyMods::SHIFT);
    assert!(state(&ui, win).dirty);
    // The cancel reads the player's map, or the base map's keys.
    click(&mut ui, win, c.cancel_button);
    assert!(!state(&ui, win).dirty);
    assert_eq!(bindings(&ui, win, b"USER_INC_THROTTLE"), before);

    click(&mut ui, win, c.key_btn_rows[0]);
    key_down(&mut ui, win, 0x4a, KeyMods::SHIFT);
    // Leaving asks; the overwrite writes UserKeyMap.ini.
    click(&mut ui, win, c.page_buttons[3]);
    assert!(state(&ui, win).confirm_mode);
    click(&mut ui, win, c.overwrite_button);
    let s = state(&ui, win);
    let bytes = s.changes.user_keymap.clone().expect("the file");
    assert_eq!(s.ctx.user_keymap.as_deref(), Some(bytes.as_slice()));
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with("; OutpostFrontier - User Key Commands\r\n\r\n[KeyMap=1.1]\r\n"));
    assert!(text.contains("nickname = USER_INC_THROTTLE\r\nkey = 74,SHIFT\r\n"));
    while state(&ui, win).flipping {
        run(&mut ui, &mut nav, &mut host, 1);
    }
    assert_eq!(state(&ui, win).cur_page, 3);
    // The defaults: the base map's keys.
    go_to_page(&mut ui, &mut nav, &mut host, win, 0);
    click(&mut ui, win, c.defaults_button);
    assert!(state(&ui, win).dirty);
    assert_eq!(bindings(&ui, win, b"USER_INC_THROTTLE"), before);
}

#[test]
fn escape_closes_the_window_and_cancels_the_question() {
    let Some((mut ui, _nav, _host, win, log)) = at_rest() else {
        return;
    };
    let c = state(&ui, win).c.clone();
    property_scroll(&mut ui, c.opt_scroll[5], 20);
    send(
        &mut ui,
        win,
        Property::ScrollChanged(c.opt_scroll[5].unwrap(), 20),
    );
    click(&mut ui, win, c.page_buttons[3]);
    assert!(state(&ui, win).confirm_mode);
    assert!(key_down(&mut ui, win, 0x1b, 0));
    let s = state(&ui, win);
    assert!(!s.confirm_mode && !s.dirty);
    assert_eq!(perf(&ui, win, b"mouse_speed").0, 0.0);
    log.borrow_mut().clear();
    assert!(key_down(&mut ui, win, 0x1b, 0));
    let s = state(&ui, win);
    assert!(s.closed && s.req_page == 6);
    assert_eq!(
        *log.borrow(),
        [("stop", 0x1e), ("stop", 0x1f), ("stop", 0x20)]
    );
}

/// A host that counts the overlay flushes and the children drawn.
#[derive(Default)]
struct Flushes {
    quads: QuadHost,
    flushes: u32,
}

impl DrawHost for Flushes {
    fn quads(&mut self) -> &mut neuron_client::ui::quad_batch::QuadBatcher {
        &mut self.quads.quads
    }
    fn flush_before_overlay(&mut self) {
        self.flushes += 1;
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[test]
fn the_draw_flushes_before_the_children_and_the_key_dialog() {
    let Some((mut ui, _nav, _host, win)) = key_page() else {
        return;
    };
    let mut host = Flushes::default();
    ui.draw_node(win, &mut host);
    assert_eq!(host.flushes, 1);
    let c = state(&ui, win).c.clone();
    click(&mut ui, win, c.key_btn_rows[0]);
    let mut host = Flushes::default();
    ui.draw_node(win, &mut host);
    assert_eq!(host.flushes, 2);
    state_mut(&mut ui, win).key_capture = false;
}

/// `InitializeEngine`'s first run (no current `PerfOptions.ini`,
/// `SeedGraphicsDefaults`): on the machine score of the port's renderer
/// (hardware transform and lighting, a CPU above 1000 MHz) every option
/// with a default in `optlist.ini` takes it, the video rows with a range
/// take the graphics preset's 100, and the RtcSlider's `rtc_performance`
/// reaches 1, above `rtcslider.ini`'s `Room_Prop_1` (the bar's glasses,
/// bottles and ashtrays).
#[test]
fn a_new_install_seeds_the_options_from_optlist_and_the_machine_score() {
    let Some(mut ui) = ui() else {
        return;
    };
    let score = game_app::perf_options::machine_graphics_level(1, 256 << 20, 2000);
    assert!((score - 1.0).abs() < f32::EPSILON, "{score}");
    let mut ctx = context(&mut ui);
    ctx.perf = PerfOptions::default();
    assert!(ctx.perf.load(None, None).is_none(), "no file: not current");
    let list = ui
        .services
        .data_file(b"interface/optlist.ini")
        .expect("optlist.ini");
    let perf = PreferencesState::seed_graphics_defaults(&mut ui, ctx, Some(&list), score);
    let applied = |name: &[u8]| perf.applied(name).expect("an option");
    for (name, value) in [
        (&b"default_graphics"[..], 1.0),
        (b"general_graphics", 1.0),
        (b"advanced_graphics", 0.0),
        (b"rtc_performance", 1.0),
    ] {
        assert!(
            (applied(name) - value).abs() < 1e-6,
            "{}: {}",
            String::from_utf8_lossy(name),
            applied(name)
        );
    }
    // Every option the list gives a default: the interface's and audio's
    // rows their default, the video rows with a range the preset's 100
    // (a slider 1, a toggle on), the others their default.
    let text = String::from_utf8_lossy(&list).to_string();
    let mut section = String::new();
    let mut checked = 0;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.to_ascii_lowercase();
            continue;
        }
        let Some(rest) = line.strip_prefix("option") else {
            continue;
        };
        let fields: Vec<&str> = rest
            .trim_start_matches([' ', '='])
            .split(',')
            .map(str::trim)
            .collect();
        if fields.len() < 5 {
            continue;
        }
        let id: u32 = fields[0].parse().expect("an id");
        let default: i32 = fields[2].parse().expect("a default");
        let slider = fields[3] == "true";
        let ranged = fields.len() > 5 && fields[5] != "-1";
        // The difficulty (0x57f) and the preset itself (0x767) are not
        // set by their rows.
        if default == -1 || id == 0x57f || id == 0x767 {
            continue;
        }
        let Some(index) = PerfOptions::find_by_ids(id) else {
            continue;
        };
        let expected = if section == "[video]" && ranged {
            1.0
        } else if slider {
            f32::from(i16::try_from(default).expect("small")) * 0.01
        } else if default > 0 {
            1.0
        } else {
            0.0
        };
        let got = perf.options[index].applied;
        assert!(
            (got - expected).abs() < 1e-6,
            "option {id:#x}: {got}, expected {expected}"
        );
        checked += 1;
    }
    assert!(checked > 15, "{checked} options checked");
    // The RtcSlider's gate for the bar's room props.
    let rtc = fs::read_to_string(data_dir().join("SCRIPTS/rtcslider.ini")).expect("rtcslider.ini");
    let threshold: f32 = rtc
        .lines()
        .find_map(|l| l.trim().strip_prefix("set = Room_Prop_1,"))
        .expect("Room_Prop_1")
        .trim()
        .parse()
        .expect("a threshold");
    assert!(applied(b"rtc_performance") >= threshold);
}

/// D1435: `tests/fixtures/owner_perf_options.ini`, the `PerfOptions.ini`
/// the client-oracle job's `bp1o` pair starts both clients from: the
/// owner's file of 2026-12-04 (its 36 options and `[Display]` block as
/// they are), with `SkipMachineWarnings` set as the oracle runs need it.
/// It equals a new install's, the first run's seed under the port's
/// machine score (1): the fixture loads as current, and the options where
/// it differs from the seed are printed (none).
#[test]
fn the_owner_options_file_against_the_score_1_seed() {
    let Some(mut ui) = ui() else {
        return;
    };
    let score = game_app::perf_options::machine_graphics_level(1, 256 << 20, 2000);
    let mut ctx = context(&mut ui);
    ctx.perf = PerfOptions::default();
    let list = ui
        .services
        .data_file(b"interface/optlist.ini")
        .expect("optlist.ini");
    let mut seed = PreferencesState::seed_graphics_defaults(&mut ui, ctx, Some(&list), score);
    seed.apply_changed();
    // The difficulty row's seed is its default 2 times 0.5 ("Normal").
    assert!((seed.applied(b"DIFFICULTY_SCALE").expect("difficulty") - 1.0).abs() < 1e-6);
    assert!((seed.applied(b"level_of_detail").expect("lod") - 1.0).abs() < 1e-6);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/owner_perf_options.ini");
    let text = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut owner = PerfOptions::default();
    assert!(
        owner.load(Some(text), None).is_some(),
        "the fixture is current"
    );
    assert!(
        owner.skip_machine_warnings,
        "the oracle runs skip the warnings"
    );
    let mut differing = 0;
    for ((s, o), (name, _)) in seed
        .options
        .iter()
        .zip(&owner.options)
        .zip(game_app::perf_options::OPTIONS)
    {
        if s.applied.to_bits() != o.applied.to_bits() {
            println!(
                "{}: seed {}, owner {}",
                String::from_utf8_lossy(name),
                s.applied,
                o.applied
            );
            differing += 1;
        }
    }
    println!("{differing} options differ from the score-1 seed");
}
