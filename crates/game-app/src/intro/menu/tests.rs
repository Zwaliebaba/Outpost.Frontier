use neuron_client::ui::tree::{NodeId, Ui};
use neuron_client::ui::widescreen::Surface;

use super::*;

#[derive(Default)]
struct Host {
    screens: Vec<i32>,
    settled: u32,
    page: bool,
    left_base: u32,
    loading_screens: u32,
    /// What `select_character` and `select_auto_save` answer, and the
    /// selections asked (the row data word, -1 for the autosave).
    selects: bool,
    selected: Vec<i32>,
    base: u32,
    latch: i32,
}

impl MenuHost for Host {
    fn note_menu_screen(&mut self, state: i32) {
        self.screens.push(state);
    }
    fn refresh_loading_progress(&mut self) {}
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
    fn enter_options(&mut self, ui: &mut Ui) -> NodeId {
        let page = crate::intro::options::make_page(ui);
        crate::intro::options::enter_options_page(ui, page, Default::default());
        page
    }
    fn leave_intro_base(&mut self) {
        self.left_base += 1;
    }
    fn start_loading_screen(&mut self) {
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
    nav.driver_update(&mut ui, &mut host);
    nav.driver_update(&mut ui, &mut host);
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
    nav.driver_update(&mut ui, &mut host);
    assert!(nav.entered, "state 1 entered");
    assert_eq!(
        host.settled, 0,
        "no first settled frame on the entering call"
    );
    nav.driver_update(&mut ui, &mut host);
    assert!(!nav.entered);
    assert_eq!(host.settled, 1);
    let column = nav.column.unwrap();
    ui.widget_mut::<TypeSelect>(column).unwrap().next_state = 3;
    nav.driver_update(&mut ui, &mut host);
    assert!(!nav.entered, "the poll only moves the state");
    host.page = true;
    nav.driver_update(&mut ui, &mut host);
    assert!(nav.entered, "3, 2 and 18 entered in one call");
    nav.driver_update(&mut ui, &mut host);
    assert!(!nav.entered);
    assert_eq!(host.settled, 1, "the first settled frame runs once");
}

#[test]
fn load_game_goes_through_three_and_two_to_eighteen() {
    let (mut ui, mut nav, mut host) = start();
    host.page = true;
    nav.driver_update(&mut ui, &mut host);
    let column = nav.column.unwrap();
    ui.widget_mut::<TypeSelect>(column).unwrap().next_state = 3;
    nav.driver_update(&mut ui, &mut host);
    assert_eq!(nav.current, 3, "the poll takes the column's state");
    nav.driver_update(&mut ui, &mut host);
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
    nav.driver_update(&mut ui, &mut host);
    nav.current = 3;
    nav.driver_update(&mut ui, &mut host);
    assert_eq!(host.screens, [1, 3, 2, 18, 1]);
    assert_eq!(nav.current, 1);
}

#[test]
fn the_load_game_pages_result_and_load_request_are_polled() {
    use crate::intro::char_select_single::{PageCharacterSelectSingle, make_page};
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host);
    let page = make_page(&mut ui);
    nav.current = 18;
    nav.prev = 18;
    nav.active_page = Some(page);
    ui.widget_mut::<PageCharacterSelectSingle>(page)
        .unwrap()
        .load_requested = true;
    nav.driver_update(&mut ui, &mut host);
    assert_eq!(host.left_base, 1);
    let p = ui.widget_mut::<PageCharacterSelectSingle>(page).unwrap();
    assert!(p.intro_base_left);
    assert_eq!(nav.current, 18);
    p.result = 0xc;
    p.selected_character = 7;
    p.loading_screen_requested = true;
    nav.driver_update(&mut ui, &mut host);
    assert_eq!(host.loading_screens, 1);
    assert_eq!((nav.character, nav.flag_20c), (7, true));
    assert_eq!(nav.current, 0xc);
}

#[test]
fn a_poll_that_moves_the_state_does_not_run_the_next_states_poll() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host);
    let column = nav.column.unwrap();
    ui.widget_mut::<TypeSelect>(column).unwrap().next_state = 10;
    nav.driver_update(&mut ui, &mut host);
    // State 10's poll would send it back to 1 (no page yet).
    assert_eq!(nav.current, 10);
    nav.driver_update(&mut ui, &mut host);
    assert_eq!(host.screens, [1, 10]);
}

#[test]
fn state_twelve_selects_the_chosen_character_and_enters_space_in_the_same_frame() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host);
    host.selects = true;
    nav.current = 12;
    nav.character = 1;
    nav.flag_20c = true;
    // Entered 12, then 20, whose poll answers space (no base).
    assert_eq!(nav.driver_update(&mut ui, &mut host), 2);
    assert_eq!(host.screens, [1, 12, 20]);
    assert_eq!(host.selected, [1]);
    assert_eq!((host.loading_screens, host.left_base), (1, 1));
    // A base's character enters the base's state.
    host.base = 0x4000_0000 | 7;
    assert_eq!(nav.driver_update(&mut ui, &mut host), 3);
}

#[test]
fn state_twelve_without_a_chosen_character_takes_the_autosave_or_goes_to_five() {
    let (mut ui, mut nav, mut host) = start();
    nav.driver_update(&mut ui, &mut host);
    host.latch = 4;
    nav.current = 12;
    assert_eq!(nav.driver_update(&mut ui, &mut host), 0);
    assert_eq!(host.selected, [-1]);
    assert_eq!(host.left_base, 0, "latch 4 keeps the intro base");
    assert_eq!(nav.current, 5, "nothing was selected");
}
