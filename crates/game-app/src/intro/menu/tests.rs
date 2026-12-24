use neuron_client::ui::tree::{NodeId, Ui};
use neuron_client::ui::widescreen::Surface;

use super::*;
use crate::loading_screen::PresentLoading;

#[derive(Default)]
struct Host {
    screens: Vec<i32>,
    settled: u32,
    page: bool,
    servers: bool,
    no_account: bool,
    left_base: u32,
    loading_screens: u32,
    /// What `select_character` and `select_auto_save` answer, and the
    /// selections asked (the row data word, -1 for the autosave).
    selects: bool,
    selected: Vec<i32>,
    base: u32,
    latch: i32,
    restart: Option<i32>,
}

impl MenuHost for Host {
    fn note_menu_screen(&mut self, state: i32) {
        self.screens.push(state);
    }
    fn refresh_loading_progress(&mut self, _: &mut Ui, _: &mut PresentLoading<'_>) {}
    fn single_player(&self) -> bool {
        true
    }
    fn show_cursor(&mut self) {}
    fn single_precision(&self) -> bool {
        false
    }
    fn enter_load_game(&mut self, ui: &mut Ui) -> Option<NodeId> {
        self.page.then(|| ui.create_plain(None))
    }
    fn account_valid(&self) -> bool {
        !self.no_account
    }
    fn enter_account(&mut self, ui: &mut Ui) -> Option<NodeId> {
        Some(crate::intro::account_select::make_page(ui))
    }
    fn enter_servers(&mut self, ui: &mut Ui) -> Option<NodeId> {
        self.servers
            .then(|| crate::intro::server_select::make_page(ui))
    }
    fn enter_options(&mut self, ui: &mut Ui) -> NodeId {
        let page = crate::intro::options::make_page(ui);
        crate::intro::options::enter_options_page(ui, page, Default::default());
        page
    }
    fn leave_intro_base(&mut self) {
        self.left_base += 1;
    }
    fn start_loading_screen(&mut self, _: &mut Ui, _: &mut PresentLoading<'_>) {
        self.loading_screens += 1;
    }
    fn first_settled_frame(&mut self, _: &mut Ui) {
        self.settled += 1;
    }
    fn intro_mode_latch(&self) -> i32 {
        self.latch
    }
    fn select_character(&mut self, data: i32) -> bool {
        self.selected.push(data);
        self.selects
    }
    fn select_auto_save(&mut self) -> bool {
        self.selected.push(-1);
        self.selects
    }
    fn restart_character(&mut self) -> Option<i32> {
        self.restart
    }
    fn player_base_id(&self) -> u32 {
        self.base
    }
}

fn start() -> (Ui, MenuNav, Host) {
    let ui = Ui::new(Surface::new(1024, 768));
    let nav = MenuNav {
        current: 1,
        ..MenuNav::default()
    };
    (ui, nav, Host::default())
}

#[test]
fn the_main_menu_is_entered_once_and_the_first_frame_settles_once() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.screens, [1]);
    assert_eq!(host.settled, 1);
    let column = nav.column.expect("the column");
    assert_eq!(nav.active_page, Some(column));
    assert_eq!(
        ui.children(column).len(),
        11,
        "5 meshes, 5 captions, the version"
    );
}

/// `MenuStateDriverUpdate` returns after the poll on a call that entered a
/// state (`TEST BL,BL / JNZ`): that frame has no draw (the client skips it)
/// and no first settled frame, which waits for the next call. This is the
/// creation frame of `menu_flash.txt`'s shots, black in run m1.
#[test]
fn a_call_that_enters_a_state_ends_before_the_draw_and_the_settled_frame() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert!(nav.entered, "state 1 entered");
    assert_eq!(
        host.settled, 0,
        "no first settled frame on the entering call"
    );
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert!(!nav.entered);
    assert_eq!(host.settled, 1);
    let column = nav.column.unwrap();
    ui.widget_mut::<TypeSelect>(column).unwrap().next_state = 3;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert!(!nav.entered, "the poll only moves the state");
    host.page = true;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert!(nav.entered, "3, 2 and 18 entered in one call");
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert!(!nav.entered);
    assert_eq!(host.settled, 1, "the first settled frame runs once");
}

#[test]
fn load_game_goes_through_three_and_two_to_eighteen() {
    let (mut ui, mut nav, mut host) = start();
    host.page = true;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    let column = nav.column.unwrap();
    ui.widget_mut::<TypeSelect>(column).unwrap().next_state = 3;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(nav.current, 3, "the poll takes the column's state");
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.screens, [1, 3, 2, 18]);
    assert_eq!(nav.current, 18);
    assert_ne!(nav.active_page, Some(column));
    // The column was destroyed as the page before it.
    assert!(
        !ui.node(column)
            .unwrap()
            .is(neuron_client::ui::tree::VISIBLE)
    );
}

#[test]
fn a_page_that_does_not_load_returns_to_the_main_menu() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    nav.current = 3;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.screens, [1, 3, 2, 18, 1]);
    assert_eq!(nav.current, 1);
}

#[test]
fn the_load_game_pages_result_and_load_request_are_polled() {
    use crate::intro::char_select_single::{PageCharacterSelectSingle, make_page};
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    let page = make_page(&mut ui);
    nav.current = 18;
    nav.prev = 18;
    nav.active_page = Some(page);
    ui.widget_mut::<PageCharacterSelectSingle>(page)
        .unwrap()
        .load_requested = true;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.left_base, 1);
    let p = ui.widget_mut::<PageCharacterSelectSingle>(page).unwrap();
    assert!(p.intro_base_left);
    assert_eq!(nav.current, 18);
    p.result = 0xc;
    p.selected_character = 7;
    p.loading_screen_started = true;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    // The load's loading screen is the page's own (its `Update`'s), not
    // the poll's.
    assert_eq!(host.loading_screens, 0);
    assert_eq!((nav.character, nav.flag_20c), (7, true));
    assert_eq!(nav.current, 0xc);
}

#[test]
fn a_poll_that_moves_the_state_does_not_run_the_next_states_poll() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    let column = nav.column.unwrap();
    ui.widget_mut::<TypeSelect>(column).unwrap().next_state = 10;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    // State 10's poll would send it back to 1 (no page yet).
    assert_eq!(nav.current, 10);
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.screens, [1, 10]);
}

#[test]
fn state_twelve_selects_the_chosen_character_and_enters_space_in_the_same_frame() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    host.selects = true;
    nav.current = 12;
    nav.character = 1;
    nav.flag_20c = true;
    // Entered 12, then 20, whose poll answers space (no base).
    assert_eq!(nav.driver_update(&mut ui, &mut host, &mut |_, _| false), 2);
    assert_eq!(host.screens, [1, 12, 20]);
    assert_eq!(host.selected, [1]);
    assert_eq!((host.loading_screens, host.left_base), (1, 1));
    // A base's character enters the base's state.
    host.base = 0x4000_0000 | 7;
    assert_eq!(nav.driver_update(&mut ui, &mut host, &mut |_, _| false), 3);
}

#[test]
fn new_game_chooses_the_restart_character_and_enters_space_in_the_same_frame() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    host.selects = true;
    host.restart = Some(3);
    nav.current = 16;
    // 16, 12 and 20 in one frame (`single_player.txt`'s frame 118).
    assert_eq!(nav.driver_update(&mut ui, &mut host, &mut |_, _| false), 2);
    assert_eq!(host.screens, [1, 16, 12, 20]);
    assert_eq!(host.selected, [3]);
    // Without the restart character, back to the main menu.
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    nav.current = 16;
    assert_eq!(nav.driver_update(&mut ui, &mut host, &mut |_, _| false), 0);
    assert_eq!(host.screens, [1, 16, 1]);
    assert!(host.selected.is_empty());
}

#[test]
fn state_twelve_without_a_chosen_character_takes_the_autosave_or_goes_to_five() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    host.latch = 4;
    nav.current = 12;
    assert_eq!(nav.driver_update(&mut ui, &mut host, &mut |_, _| false), 0);
    assert_eq!(host.selected, [-1]);
    assert_eq!(host.left_base, 0, "latch 4 keeps the intro base");
    assert_eq!(nav.current, 1, "no server page: back to the main menu");
    assert_eq!(host.screens, [1, 12, 5, 1]);
}

#[test]
fn multiplayer_goes_through_state_four_to_the_server_page_and_back() {
    let (mut ui, mut nav, mut host) = start();
    host.servers = true;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    nav.current = 4;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.screens, [1, 4, 5]);
    let page = nav.active_page.expect("the server page");
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(nav.current, 5, "the page has no result yet");
    ui.widget_mut::<crate::intro::server_select::PageServerSelect>(page)
        .unwrap()
        .result = 1;
    // The poll takes the result, the next call enters the main menu.
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(nav.current, 1);
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.screens, [1, 4, 5, 1]);
    assert_eq!(nav.active_page, nav.column);
}

#[test]
fn a_player_without_an_account_gets_the_account_page_first() {
    let (mut ui, mut nav, mut host) = start();
    (host.servers, host.no_account) = (true, true);
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    nav.current = 4;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.screens, [1, 4, 6]);
    let page = nav.active_page.expect("the account page");
    ui.widget_mut::<crate::intro::account_select::PageAccountSelect>(page)
        .unwrap()
        .result = 5;
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    assert_eq!(host.screens, [1, 4, 6, 5]);
    assert_ne!(nav.active_page, Some(page));
}

/// The interface at the main menu as the input router's target.
struct MenuTarget(Ui);

impl crate::input_router::InputTarget for MenuTarget {
    fn ui(&mut self) -> Option<&mut Ui> {
        Some(&mut self.0)
    }
    fn modifiers(&self) -> u32 {
        0
    }
    fn ime_char(&mut self, _: u16, _: &mut dyn neuron_client::text_input::ime::ImeContext) -> bool {
        false
    }
    fn window_focus(&mut self, _: bool, _: &mut dyn neuron_client::text_input::ime::ImeContext) {}
}

/// Escape pressed and released through the router, as the window's pump
/// hands `WM_KEYDOWN` and `WM_KEYUP` of `VK_ESCAPE` to it; whether the key
/// down was taken.
fn press_escape(
    target: &mut MenuTarget,
    events: &std::cell::RefCell<crate::hud_events::HudEvents>,
    keymap: &crate::keymap::KeyMap,
    held: &mut Vec<(u32, u32)>,
) -> bool {
    use neuron_client::input::keyboard::{KeyEvent, Modifiers, WM_KEYDOWN, WM_KEYUP};
    let mut ime = neuron_client::text_input::ime::NoIme;
    let route = crate::input_router::KeyRoute {
        events,
        keymap,
        held,
    };
    let mut router = crate::input_router::GameRouter::new(target, &mut ime, route, (0, 0), 0);
    let down = KeyEvent::from_message(WM_KEYDOWN, 0x1b, 0x0001_0001, Modifiers::NONE).unwrap();
    let taken = router.key_event(&down);
    let up = KeyEvent::from_message(WM_KEYUP, 0x1b, 0xc001_0001, Modifiers::NONE).unwrap();
    let _ = router.key_event(&up);
    taken
}

/// Escape at the main menu: the router finds no widget for the raw key,
/// then `keymap.ini`'s `USER_CANCEL` (Escape, key down, in
/// `IDR_ALWAYS_PRESENT`, which the client registers at start) goes to the
/// column `EnterCase1` registered for it, whose `OnEvent` raises `NN_Exit`
/// (`RequestClientQuitDialog`). A second Escape reaches the dialog alone
/// (its input focus), which goes back and deletes itself.
#[test]
fn escape_at_the_main_menu_raises_the_exit_dialog_and_again_closes_it() {
    use crate::hud_events::{EventServices, HudEvents};
    use crate::neuronet::exit;
    use std::cell::RefCell;
    use std::rc::Rc;

    let (mut ui, mut nav, mut host) = start();
    let events = Rc::new(RefCell::new(HudEvents::with_static_handlers()));
    let inner = std::mem::replace(
        &mut ui.services,
        Box::new(neuron_client::ui::services::NoServices),
    );
    ui.services = Box::new(EventServices {
        inner,
        events: Rc::clone(&events),
    });
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    let column = nav.column.expect("the column");
    assert!(
        events
            .borrow()
            .handlers(crate::hud_events::EVENT_CANCEL, 1)
            .contains(&crate::hud_events::Handler::Node(column))
    );

    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../outdir/data/INTERFACE/keymap.ini"
    );
    let text = std::fs::read(path).expect("keymap.ini");
    let mut keymap = crate::keymap::KeyMap::new();
    assert!(keymap.load_base(Some(&text), "KeyMap.ini") > 0);
    let group = keymap
        .find_group(b"IDR_ALWAYS_PRESENT")
        .expect("IDR_ALWAYS_PRESENT");
    keymap.active.insert(0, group);

    let mut held = Vec::new();
    let mut target = MenuTarget(ui);
    assert!(exit::find(&target.0).is_none());
    assert!(press_escape(&mut target, &events, &keymap, &mut held));
    let dialog = exit::find(&target.0).expect("NN_Exit raised by Escape");
    assert_eq!(events.borrow().input_focus(), Some(dialog));
    assert!(held.is_empty());

    assert!(press_escape(&mut target, &events, &keymap, &mut held));
    assert!(!target.0.contains(dialog));
    assert!(exit::find(&target.0).is_none());
    assert_eq!(events.borrow().input_focus(), None);
}

/// Command 4 (Multiplayer) runs the online-play notice as the column's
/// modal prompt; declined it starts nothing; accepted, the latch is set and
/// the column slides out to the server page. Once accepted, the next click
/// does so at once.
#[test]
fn multiplayer_runs_the_notice_and_goes_to_the_server_page() {
    use crate::intro::type_select::{MSG_CLICK, notice_accepted};
    use crate::neuronet::prompt::{self, PromptBox};
    let (mut ui, mut nav, mut host) = start();
    prompt::register(&mut ui.factory);
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    let column = nav.column.unwrap();
    assert!(!notice_accepted());
    assert!(ui.send_broadcast(column, MSG_CLICK, 4, 0));
    let notice = prompt::find(&ui).unwrap();
    assert!(prompt::click(&mut ui, notice, PromptBox::No).is_some());
    assert!(
        !prompt::finish_modal(&mut ui),
        "closed by the click already"
    );
    let c = ui.widget::<TypeSelect>(column).unwrap();
    assert!(!c.animating && c.next_state == 0, "No starts nothing");
    assert!(!notice_accepted());

    assert!(ui.send_broadcast(column, MSG_CLICK, 4, 0));
    assert!(prompt::modal_running(&ui), "the notice's loop");
    let notice = prompt::find(&ui).unwrap();
    assert_eq!(ui.widget::<prompt::NnPrompt>(notice).unwrap().mode, 1);
    // The answer is recorded by the click; the loop's frame closes the
    // prompt and returns into the column.
    ui.property(
        notice,
        neuron_client::ui::tree::Property::FromChild {
            msg: 0x26,
            from: ui
                .widget::<prompt::NnPrompt>(notice)
                .unwrap()
                .yes_box
                .unwrap(),
            value: 0,
        },
    );
    assert!(prompt::modal_running(&ui), "up until the loop's frame ends");
    assert!(prompt::finish_modal(&mut ui));
    assert!(notice_accepted(), "the latch");
    assert_eq!(prompt::find(&ui), None, "no LAN or Internet choice");
    assert!(ui.widget::<TypeSelect>(column).unwrap().animating);
    host.servers = true;
    let mut frames = 0;
    while nav.current != 5 && frames < 120 {
        ui.update_all(1.0 / 30.0);
        nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
        frames += 1;
    }
    assert_eq!(host.screens, [1, 4, 5]);

    // Accepted once: no notice.
    let (mut ui, mut nav, mut host) = start();
    prompt::register(&mut ui.factory);
    nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
    let column = nav.column.unwrap();
    assert!(ui.send_broadcast(column, MSG_CLICK, 4, 0));
    assert_eq!(prompt::find(&ui), None);
    assert!(ui.widget::<TypeSelect>(column).unwrap().animating);
}

/// The column's slide-out after a click on Load Game, 25 steps of 0.05 from
/// 0.35 to -0.9: one that starts in the client's second frame, which the
/// Direct3D 8 device leaves at 24 bits, ends just short of it and takes a
/// frame more (the sky tour's run 51575902498: the page at frame 29).
#[test]
fn a_slide_out_begun_at_24_bits_takes_a_frame_more() {
    let steps = |single: bool| {
        let (mut ui, mut nav, mut host) = start();
        nav.driver_update(&mut ui, &mut host, &mut |_, _| false);
        let column = nav.column.expect("the column");
        ui.send_broadcast(column, crate::intro::type_select::MSG_CLICK, 3, 0);
        let mut steps = 0;
        loop {
            let c = ui.widget_mut::<TypeSelect>(column).expect("it");
            c.single_precision = single && steps == 0;
            if c.phase > 0 {
                return steps;
            }
            assert!(c.animating && steps < 100);
            ui.update_all(1.0 / 30.0);
            steps += 1;
        }
    };
    assert_eq!((steps(false), steps(true)), (25, 26));
}
