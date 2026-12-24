//! The intro menu's state machine (`menu_enter_state.cpp`): `FMenuNavState`,
//! `EnterMenuState` and `MenuStateDriverUpdate`'s transitions and polls.
//!
//! Ported so far: the main menu (state 1, the column of
//! [`super::type_select`]), states 2 and 3 of the single-player Load Game
//! path (3 → 2 → 18), state 18's entry as a hook of the host (the Load Game
//! page of [`super::char_select_single`]), state 10's entry as a hook of the
//! host (the Options page of [`super::options`]), states 4 and 5's (the
//! server page of [`super::server_select`]) and state 5's poll, state 1's
//! poll of the column, state 10's and state 18's polls of their pages, the
//! leave of state 10, the new game's state 16 (the restart character chosen,
//! stream D for P5.7's comm run), state 12's entry and state 20's poll (the
//! chosen character selected and the game entered), and the first settled
//! frame's loading-screen step. The account page's state 6 and the
//! character pages' states 8, 9, 14 and 15 are hooks of the host too. The
//! other states (the return from the game) come with their screens;
//! until then their entry leaves the state as it is (`default:` of the
//! switch).
//!
//! The frame's draw (`BeginClientRenderFrame` up to the present) is the
//! host's: the intro scene, the logo and the interface.

use neuron_client::ui::tree::{NodeId, Ui};

use super::account_select::PageAccountSelect;
use super::char_create::PageCharacterCreate;
use super::char_select::PageCharacterSelect;
use super::char_select_single::PageCharacterSelectSingle;
use super::options::PageOptions;
use super::server_select::{ConnectRequest, PageServerSelect};
use super::type_select::{TypeSelect, build_column, make_column};
use crate::loading_screen::PresentLoading;

/// What the menu needs from the client around it.
pub trait MenuHost {
    /// `OracleNoteScreen("menu", state)` (oracle instrumentation, P0.5).
    fn note_menu_screen(&mut self, state: i32);
    /// `RefreshLoadingProgress`: the loading screen's frames drawn in the
    /// interface `ui` through `present`, inside the menu's update.
    fn refresh_loading_progress(&mut self, ui: &mut Ui, present: &mut PresentLoading<'_>);
    /// `SinglePlayer()`.
    fn single_player(&self) -> bool;
    /// `SetClientMouseCursorDrawFlag(1)`.
    fn show_cursor(&mut self);
    /// The frame's x87 precision is 24 bits (the client's first frames,
    /// D1400).
    fn single_precision(&self) -> bool;
    /// State 18: the Load Game page (`PAGE_CharSelectSingle`) made and
    /// shown; its node, `None` when the page did not load. A host keeps one
    /// page node ([`super::char_select_single::make_page`]) and calls
    /// [`super::char_select_single::enter_load_game_page`] with the roster.
    fn enter_load_game(&mut self, ui: &mut Ui) -> Option<NodeId>;
    /// State 10: the Options page (`PageOptions`) made and shown; its node.
    /// A host keeps one page node ([`super::options::make_page`]) and calls
    /// [`super::options::enter_options_page`] with the preferences window's
    /// context.
    fn enter_options(&mut self, ui: &mut Ui) -> NodeId;
    /// State 4: there is a whole multiplayer account
    /// (`CPlayerAccount::LoadAccount` and `VerifyAccount`).
    fn account_valid(&self) -> bool {
        true
    }
    /// State 4: the server the client has shut down, the login manager
    /// reset, multiplayer on.
    fn enter_multiplayer(&mut self) {}
    /// State 1 back from multiplayer: `MenuNavStartSinglePlayer`; false
    /// when it fails.
    fn restart_single_player(&mut self) -> bool {
        true
    }
    /// State 5: `ShutdownServerConnection`.
    fn shutdown_server(&mut self) {}
    /// `PageServerSelect::ConnectToServer` with the password known: the
    /// client begins to connect; the answer comes from
    /// [`Self::take_answer`].
    fn connect(&mut self, ui: &mut Ui, request: &ConnectRequest) {
        let _ = (ui, request);
    }
    /// State 2: `LoginToServer` begun; false when there is no server. The
    /// answer comes from [`Self::take_answer`].
    fn login(&mut self, ui: &mut Ui) -> bool {
        let _ = ui;
        false
    }
    /// The answer of the connect or the login begun, once it is there and
    /// its error box, if any, has closed.
    fn take_answer(&mut self) -> Option<bool> {
        None
    }
    /// State 9: the character page (`PageCharacterSelect`) made and shown
    /// for the current server and its list asked for; its node, `None` when
    /// the page did not load.
    fn enter_characters(&mut self, ui: &mut Ui) -> Option<NodeId> {
        let _ = ui;
        None
    }
    /// State 12 in multiplayer: `SelectCharacterById` begun; false when the
    /// list has no such character. The answer comes from
    /// [`Self::take_answer`].
    fn select_remote_character(&mut self, ui: &mut Ui, id: &[u8]) -> bool {
        let _ = (ui, id);
        false
    }
    /// State 19, back from the game on the same server: the character list
    /// asked for again; false without a server. The answer comes from
    /// [`Self::take_characters`].
    fn ask_characters_again(&mut self, ui: &mut Ui) -> bool {
        let _ = ui;
        false
    }
    /// The answer to [`Self::ask_characters_again`], once it is there.
    fn take_characters(&mut self) -> Option<bool> {
        None
    }
    /// The character played last (`GetPlayerCharacterNamebaseline`), by its
    /// `CHARACTER_ID`.
    fn last_character(&self) -> Option<Vec<u8>> {
        None
    }
    /// State 14: the creation page (`PageCharacterCreate`) made and shown
    /// for the first faction's pick; its node, `None` when the page did not
    /// load.
    fn enter_create(&mut self, ui: &mut Ui) -> Option<NodeId> {
        let _ = ui;
        None
    }
    /// State 14's frame: the character created on the server.
    fn serve_create(&mut self, ui: &mut Ui, page: NodeId) {
        let _ = (ui, page);
    }
    /// State 9's frame: what the page asks of the server and what the
    /// server answered.
    fn serve_characters(&mut self, ui: &mut Ui, page: NodeId) {
        let _ = (ui, page);
    }
    /// State 6: the account page (`PageAccountSelect`) made and shown; its
    /// node, `None` when the page did not load.
    fn enter_account(&mut self, ui: &mut Ui) -> Option<NodeId> {
        let _ = ui;
        None
    }
    /// State 5: the server page (`PageServerSelect`) made and shown over
    /// the client's address book; its node, `None` when the page did not
    /// load.
    fn enter_servers(&mut self, ui: &mut Ui) -> Option<NodeId> {
        let _ = ui;
        None
    }
    /// The Load Game page asked to load: the intro base left when the
    /// intro draws its scripts (`GetIntroConfigState()->bDrawScripts`,
    /// `LeaveIntroBase`).
    fn leave_intro_base(&mut self);
    /// State 12's loading screen (`LoadingScreenSetClear(1)`,
    /// `LoadingScreenStart`): its frame drawn at once, as
    /// [`MenuHost::refresh_loading_progress`] draws.
    fn start_loading_screen(&mut self, ui: &mut Ui, present: &mut PresentLoading<'_>);
    /// The first settled frame: the loading screen's progress bar made, its
    /// startup image dropped, its clearing stopped
    /// (`LoadingScreenCreateProgressBar`, `LoadingScreenReleaseImage`,
    /// `LoadingScreenSetClear(0)`).
    fn first_settled_frame(&mut self, ui: &mut Ui);
    /// `GIntroModeLatch`.
    fn intro_mode_latch(&self) -> i32 {
        0
    }
    /// State 12: `G_LoginMgr.SelectCharacterById` on the character of the
    /// Load Game page's row data word `data`; false when it failed.
    fn select_character(&mut self, data: i32) -> bool {
        let _ = data;
        false
    }
    /// State 16: `G_LoginMgr.FindRestartCharacter`, as the data word
    /// [`MenuHost::select_character`] takes; `None` without one.
    fn restart_character(&mut self) -> Option<i32> {
        None
    }
    /// State 12 without a chosen character: `FindAutoSaveCharacter`, and
    /// `SelectCharacterById` on it; false without an autosave or when the
    /// selection failed.
    fn select_auto_save(&mut self) -> bool {
        false
    }
    /// `GetPlayerBaseIdbaseline()`: the selected character's base.
    fn player_base_id(&self) -> u32 {
        0
    }
    /// State 10's poll: what the preferences window did to the client's
    /// globals in the reference (its options, its key map, the files it
    /// writes, the video mode it sets), taken from the window
    /// ([`crate::nn_preferences::PreferencesState::changes`] and its save
    /// request).
    fn preferences_changed(&mut self, state: &mut crate::nn_preferences::PreferencesState) {
        let _ = state;
    }
}

/// `FMenuNavState`: the parts the ported states use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuNav {
    /// `+0x04`.
    pub current: i32,
    /// `+0x08`.
    pub prev: i32,
    /// `+0x228`: the page or column shown (slot 10 on it before each
    /// change).
    pub active_page: Option<NodeId>,
    /// `+0x22c`: the first settled frame has run.
    pub flag_22c: bool,
    /// `+0x22d`: set by the multiplayer path; state 1 then restarts single
    /// player.
    pub flag_22d: bool,
    /// The column (`G_TypeSelect`), made on first use.
    pub column: Option<NodeId>,
    /// `+0xc`: the character the game starts with (the Load Game page's
    /// row data word).
    pub character: i32,
    /// `+0x20c`.
    pub flag_20c: bool,
    /// The multiplayer page's choice, by its `CHARACTER_ID`.
    pub remote_character: Vec<u8>,
    /// The Options page (`G_PageOptions`), once state 10 was entered.
    pub options_page: Option<NodeId>,
    /// `bDidEnter` (`BL`) of the last [`Self::driver_update`]: it entered a
    /// state, so the C++ returned before the intro scene's update and the
    /// frame's draw, and the client draws no frame either.
    pub entered: bool,
}

impl MenuNav {
    /// `ReleaseActivePageInternal`: slot 10 (`Destroy`) on the shown page.
    pub fn release_active_page(&mut self, ui: &mut Ui) {
        if let Some(page) = self.active_page.take() {
            ui.destroy(page);
        }
    }

    /// `EnterMenuState(nav, state)`.
    pub fn enter_state(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn MenuHost,
        present: &mut PresentLoading<'_>,
        state: i32,
    ) {
        host.note_menu_screen(state);
        host.refresh_loading_progress(ui, present);
        match state {
            // `Flag22d`: back from multiplayer, single player starts again.
            1 => {
                if std::mem::take(&mut self.flag_22d) && !host.restart_single_player() {
                    self.current = 13;
                }
                self.enter_main_menu(ui, host);
            }
            9 => {
                self.release_active_page(ui);
                match host.enter_characters(ui) {
                    Some(page) => self.active_page = Some(page),
                    None => self.current = 1,
                }
            }
            // Single player goes straight to the Load Game page. In
            // multiplayer the client logs in to the server it connected to;
            // the reference waits for the answer here, the port in the
            // state's poll.
            2 => {
                if host.single_player() {
                    self.current = 18;
                } else {
                    host.start_loading_screen(ui, present);
                    if !host.account_valid() {
                        self.current = 5;
                    } else if !host.login(ui) {
                        self.current = 4;
                    }
                }
            }
            3 => self.current = 2,
            // The multiplayer client from the main menu: without a whole
            // account the account page first.
            4 => {
                host.enter_multiplayer();
                self.flag_22d = true;
                self.current = if host.account_valid() { 5 } else { 6 };
                host.start_loading_screen(ui, present);
            }
            5 => {
                host.start_loading_screen(ui, present);
                host.shutdown_server();
                self.release_active_page(ui);
                host.show_cursor();
                match host.enter_servers(ui) {
                    Some(page) => self.active_page = Some(page),
                    None => self.current = 1,
                }
            }
            6 => {
                self.release_active_page(ui);
                host.show_cursor();
                match host.enter_account(ui) {
                    Some(page) => self.active_page = Some(page),
                    None => self.current = 1,
                }
            }
            10 => {
                self.release_active_page(ui);
                let page = host.enter_options(ui);
                self.options_page = Some(page);
                self.active_page = Some(page);
            }
            12 if host.single_player() => self.enter_game(ui, host, present),
            // In multiplayer the server's answer is waited for in the
            // state's poll.
            12 => {
                host.start_loading_screen(ui, present);
                if host.intro_mode_latch() != 4 {
                    host.leave_intro_base();
                }
                if !host.select_remote_character(ui, &self.remote_character) {
                    self.current = 5;
                }
            }
            // Back from the character's creation.
            8 | 15 => self.current = 9,
            14 => {
                self.release_active_page(ui);
                match host.enter_create(ui) {
                    Some(page) => self.active_page = Some(page),
                    None => self.current = 9,
                }
            }
            // Back from the game (latch 2 or 4): the list again, answered
            // in the state's poll.
            0x13 => {
                if !host.ask_characters_again(ui) {
                    self.current = 5;
                }
            }
            // New Game: the restart character chosen, then state 12; none
            // (`FDUMP` "New game character file not found") goes back to 1.
            16 => match host.restart_character() {
                Some(data) => {
                    self.character = data;
                    self.flag_20c = true;
                    self.current = 0xc;
                }
                None => self.current = 1,
            },
            18 => {
                self.release_active_page(ui);
                match host.enter_load_game(ui) {
                    Some(page) => self.active_page = Some(page),
                    None => self.current = 1,
                }
            }
            _ => {}
        }
        host.refresh_loading_progress(ui, present);
    }

    /// `EnterMenuState` case 12: the loading screen; the intro base left
    /// (the host's, when the intro draws its scripts) unless the latch is 4;
    /// the chosen character selected (`Flag20c`), else the autosave; then
    /// state 20 (into the game) or, when nothing was selected, 5.
    /// `G_LoginMgr.DestroyGun` on the way has nothing to release: the port
    /// keeps no gun wrapper.
    fn enter_game(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn MenuHost,
        present: &mut PresentLoading<'_>,
    ) {
        host.start_loading_screen(ui, present);
        if host.intro_mode_latch() != 4 {
            host.leave_intro_base();
        }
        let selected = if self.flag_20c {
            host.select_character(self.character)
        } else {
            host.select_auto_save()
        };
        host.refresh_loading_progress(ui, present);
        self.current = if selected { 0x14 } else { 5 };
    }

    /// `EnterCase1`: the column built again, registered for `USER_CANCEL`
    /// and shown.
    fn enter_main_menu(&mut self, ui: &mut Ui, host: &mut dyn MenuHost) {
        host.show_cursor();
        self.release_active_page(ui);
        let column = *self.column.get_or_insert_with(|| make_column(ui));
        build_column(ui, column, host.single_precision());
        ui.services
            .register_event(column, crate::hud_events::EVENT_CANCEL);
        self.active_page = Some(column);
    }

    /// State 9's poll: the intro base left for the character's load, then
    /// the page's result with the character chosen.
    fn poll_characters(&mut self, ui: &mut Ui, host: &mut dyn MenuHost, page: NodeId) {
        let Some(p) = ui.widget_mut::<PageCharacterSelect>(page) else {
            return;
        };
        if p.load_requested {
            host.leave_intro_base();
            p.intro_base_left = true;
        }
        // The result is not cleared: the next entry's `Create` does it.
        if p.result != 0 {
            self.current = p.result;
            self.remote_character = p.selected.clone().unwrap_or_default();
        }
    }

    /// State 19's answers. With the list there, latch 2 shows the character
    /// page; latch 4 selects the character played last and goes back into
    /// the game. A failure leads to the server page, where the reference
    /// stays in the state (D1313).
    fn poll_back_from_the_game(&mut self, ui: &mut Ui, host: &mut dyn MenuHost) {
        if let Some(listed) = host.take_characters() {
            if !listed {
                self.current = 5;
            } else if host.intro_mode_latch() == 2 {
                self.current = 9;
            } else {
                let last = host.last_character();
                if !last.is_some_and(|id| host.select_remote_character(ui, &id)) {
                    self.current = 5;
                }
            }
        } else if let Some(selected) = host.take_answer() {
            self.current = if selected { 0x14 } else { 5 };
        }
    }

    /// State 5's poll.
    fn poll_servers(&mut self, ui: &mut Ui, host: &mut dyn MenuHost, page: NodeId) {
        let Some(p) = ui.widget_mut::<PageServerSelect>(page) else {
            return;
        };
        let request = p.connect_requested.take();
        if p.result != 0 {
            self.current = std::mem::take(&mut p.result);
            return;
        }
        if let Some(request) = request {
            host.connect(ui, &request);
        }
        if host.take_answer() == Some(true) {
            ui.with_widget(page, (), |w, ui| {
                if let Some(p) = w.as_any_mut().downcast_mut::<PageServerSelect>() {
                    p.leave_connected(ui);
                }
            });
        }
    }

    /// `MenuStateDriverUpdate`'s state part: leave and enter states until
    /// the state settles, then the state's poll; then (after the host's
    /// draw) the first settled frame's step. Answers the transition code:
    /// state 20's poll gives 3 (a base) or 2 (space), else 0. A call that
    /// entered a state returns after the poll ([`Self::entered`]): no
    /// scene update, no draw and no first settled frame that frame.
    pub fn driver_update(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn MenuHost,
        present: &mut PresentLoading<'_>,
    ) -> i32 {
        let mut transition = 0;
        self.entered = false;
        while self.current != self.prev {
            self.entered = true;
            host.refresh_loading_progress(ui, present);
            // Leaving 5 comes with its screen. Leaving 10 goes to state 1
            // when `GOptionsChild_67c20c` is missing or inactive; nothing
            // ever sets it, so always.
            if self.prev == 10 {
                self.current = 1;
            }
            host.refresh_loading_progress(ui, present);
            self.prev = self.current;
            self.enter_state(ui, host, present, self.current);
            host.refresh_loading_progress(ui, present);
        }
        // One poll, the settled state's (the C++'s `switch` over its byte
        // table): a state the poll moves to is entered by the next call.
        match self.current {
            1 => {
                if let Some(next) = self
                    .column
                    .and_then(|c| ui.widget::<TypeSelect>(c))
                    .map(|c| c.next_state)
                    && next != 0
                {
                    self.current = next;
                    if next == 0xc {
                        host.refresh_loading_progress(ui, present);
                    }
                }
            }
            // `LoginToServer`'s answer.
            2 => {
                if let Some(logged_in) = host.take_answer() {
                    self.current = if logged_in { 9 } else { 4 };
                }
            }
            12 => {
                if let Some(selected) = host.take_answer() {
                    self.current = if selected { 0x14 } else { 5 };
                }
            }
            // Poll index 5: the single-player start failed, client state 1
            // quits.
            13 => transition = 1,
            0x13 => self.poll_back_from_the_game(ui, host),
            // Poll index 1: the server page's result, cleared once taken;
            // before it `ConnectToServer`, whose answer the page waits for
            // in the reference.
            5 => {
                if let Some(page) = self.active_page {
                    self.poll_servers(ui, host, page);
                }
            }
            // Poll index 2: the account page's.
            6 => {
                if let Some(p) = self
                    .active_page
                    .and_then(|p| ui.widget_mut::<PageAccountSelect>(p))
                    && p.result != 0
                {
                    self.current = std::mem::take(&mut p.result);
                }
            }
            // Poll index 3: the character page.
            9 => {
                if let Some(page) = self.active_page {
                    host.serve_characters(ui, page);
                    self.poll_characters(ui, host, page);
                }
            }
            // Poll index 6: the creation page's result, not cleared.
            14 => {
                if let Some(page) = self.active_page {
                    host.serve_create(ui, page);
                    if let Some(p) = ui.widget::<PageCharacterCreate>(page)
                        && p.result != 0
                    {
                        self.current = p.result;
                    }
                }
            }
            10 => self.poll_options(ui, host),
            18 => self.poll_load_game(ui, host),
            // Poll index 9: into the game, its base's state or space's.
            0x14 => {
                transition = if host.player_base_id() & 0x3fff_ffff != 0 {
                    3
                } else {
                    2
                };
            }
            _ => {}
        }
        // `TEST BL,BL / JNZ`: a frame that entered a state ends here.
        if self.entered {
            return transition;
        }
        if !self.flag_22c {
            host.first_settled_frame(ui);
            self.flag_22c = true;
        }
        transition
    }

    /// Poll index 4 (state 10): without a preferences window, state 1; a
    /// closed one is deleted and state 1 follows; else the page's result
    /// becomes the state, cleared once taken.
    fn poll_options(&mut self, ui: &mut Ui, host: &mut dyn MenuHost) {
        let Some(page) = self.options_page else {
            self.current = 1;
            return;
        };
        let window = ui
            .widget::<PageOptions>(page)
            .and_then(|p| p.preferences)
            .filter(|&w| ui.contains(w));
        let Some(window) = window else {
            self.current = 1;
            if let Some(p) = ui.widget_mut::<PageOptions>(page) {
                p.preferences = None;
                p.result = 0;
            }
            return;
        };
        let closed = ui
            .widget_mut::<crate::nn_preferences::NnPreferences>(window)
            .is_some_and(|w| {
                host.preferences_changed(&mut w.state);
                w.state.closed
            });
        let Some(p) = ui.widget_mut::<PageOptions>(page) else {
            return;
        };
        if closed {
            p.preferences = None;
            p.result = 0;
            ui.delete_tree(window);
            self.current = 1;
            return;
        }
        if p.result != 0 {
            self.current = p.result;
            p.result = 0;
        }
    }

    /// Poll index 8 (state 18): the page's load request leaves the intro
    /// base and tells the page; its result becomes the state, with its
    /// character (the result is not cleared: the page's next `Create`
    /// clears it). The load's loading screen is the page's own `Update`'s.
    fn poll_load_game(&mut self, ui: &mut Ui, host: &mut dyn MenuHost) {
        let Some(page) = self.active_page else { return };
        let Some(p) = ui.widget_mut::<PageCharacterSelectSingle>(page) else {
            return;
        };
        if p.load_requested {
            host.leave_intro_base();
            p.intro_base_left = true;
        }
        if p.result != 0 {
            self.current = p.result;
            self.character = p.selected_character;
            self.flag_20c = true;
        }
    }
}

#[cfg(test)]
mod tests;
