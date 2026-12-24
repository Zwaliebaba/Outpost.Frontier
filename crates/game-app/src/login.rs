//! The single-player connect and login (`CLoginMgr`, `login_mgr.cpp`;
//! `connect_flow.cpp`; `WaitForServerResponse`, `connect_handshake.cpp`;
//! work package P5.3, record 0009).
//!
//! Each step sends one request and then waits for its answer outside the
//! frame loop: the wait runs the server's pump (`G_Server->Update()`, the
//! client's delivery then the server's) until the receiver sets the
//! response flag, the server drops the client or the time runs out; it never
//! runs the server's frame. That is why the C++ client's IClient log has the
//! whole login at frame 0.

use game_sim::object::World;
use game_sim::protocol::to_server::{Login, ReqDifficultyScale, RequestCharInfo};
use game_sim::protocol::{ClientMessage, CommonMessage, ToClient, ToServer};
use neuron_core::diag::{self, DumpFlags};
use neuron_core::net::transport::Transport;

use game_sim::protocol::to_client::CharacterRecord;
use game_sim::protocol::to_server::{CreateNewChar, DestroyChar, SelectCharacter};

use crate::receiver::{ClientLink, ClientReceiver};
use crate::session::{Session, tick_modal_server};

/// The single-player wait's limit in seconds (`WaitForServerResponse`'s
/// `SpTimeout` from every caller here).
pub const SP_TIMEOUT: f64 = 60.0;

/// The pause between two looks at a remote server's answers.
const REMOTE_POLL: std::time::Duration = std::time::Duration::from_millis(1);

/// `G_LoginMgr.LoginName` in single player (`menu_enter_state.cpp:225`).
pub const SINGLE_PLAYER_NAME: &str = "SinglePlayer";

/// The login's settings (`CLoginMgr`'s fields the menus set).
#[derive(Clone, Debug, PartialEq)]
pub struct LoginSettings {
    /// `LoginName`.
    pub name: Vec<u16>,
    /// `LoginPassword`.
    pub password: Vec<u16>,
    /// `ReqDifficultyScale`'s value after a single-player login: 0 under
    /// `+G`, else performance option slot 6.
    pub difficulty_scale: f32,
}

impl LoginSettings {
    /// A remote server's login (menu state 2): the account's `name` for the
    /// server, no password. The difficulty is single player's alone.
    #[must_use]
    pub fn remote(name: &str) -> Self {
        Self {
            name: name.encode_utf16().collect(),
            password: Vec::new(),
            difficulty_scale: 0.0,
        }
    }

    /// The single-player login (`MenuNavStartSinglePlayer`): `SinglePlayer`
    /// with an empty password.
    #[must_use]
    pub fn single_player(difficulty_scale: f32) -> Self {
        Self {
            name: SINGLE_PLAYER_NAME.encode_utf16().collect(),
            password: Vec::new(),
            difficulty_scale,
        }
    }
}

/// `WaitForServerResponse(bResponse, 5.0f, 60.0f)` in single player: the
/// server's pump until `done` holds, the server drops the client or the
/// session ends, or `now` has moved past the limit since the start (an equal
/// time keeps waiting, as the x87 test does). The single-player answer is
/// always 1.
pub fn wait_for_server_response<T, S>(
    link: &mut ClientLink<T>,
    session: Option<&mut S>,
    done: impl Fn(&ClientReceiver) -> bool,
    now: &mut dyn FnMut() -> f64,
) -> i32
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    wait_for_server_response_refreshing(link, session, done, now, &mut |_| {})
}

/// [`wait_for_server_response`] with the loading screen's refresh after
/// each of the server's ticks (`IServer::Update`, whose dispatches call
/// `RefreshLoadingProgress` in the reference; D1305), at the time then.
pub fn wait_for_server_response_refreshing<T, S>(
    link: &mut ClientLink<T>,
    mut session: Option<&mut S>,
    done: impl Fn(&ClientReceiver) -> bool,
    now: &mut dyn FnMut() -> f64,
    refresh: &mut dyn FnMut(f64),
) -> i32
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    let start = now();
    while !done(&link.receiver) && !link.receiver.login.server_disconnected {
        let Some(s) = session.as_deref_mut() else {
            break;
        };
        tick_modal_server(Some(s), true, |s| link.deliver_all(Some(s.world())));
        refresh(now());
        if SP_TIMEOUT < now() - start {
            break;
        }
        // A server of its own answers through the network thread: the wait
        // leaves it the processor.
        if !link.receiver.single_player {
            std::thread::sleep(REMOTE_POLL);
        }
    }
    1
}

/// The wait of a base's or the space state's entry: in single player
/// [`wait_for_server_response_refreshing`]. On a remote server each look at
/// the answer also asks `look`, with the seconds since the wait's start,
/// whether to go on ([`crate::entry_wait::EntryWait::look`], D1312).
pub fn wait_in_entry<T, S>(
    link: &mut ClientLink<T>,
    mut session: Option<&mut S>,
    done: impl Fn(&ClientReceiver) -> bool,
    now: &mut dyn FnMut() -> f64,
    refresh: &mut dyn FnMut(f64),
    look: &mut dyn FnMut(f64) -> bool,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    if link.receiver.single_player {
        wait_for_server_response_refreshing(link, session, done, now, refresh);
        return;
    }
    let start = now();
    while !done(&link.receiver) && !link.receiver.login.server_disconnected {
        let Some(s) = session.as_deref_mut() else {
            break;
        };
        tick_modal_server(Some(s), true, |s| link.deliver_all(Some(s.world())));
        let at = now();
        refresh(at);
        if SP_TIMEOUT < at - start || !look(at - start) {
            break;
        }
        std::thread::sleep(REMOTE_POLL);
    }
}

/// `CLoginMgr::Connect(true)` in single player: the notice, then the wait
/// for `OnConnect` (rpclocal's `Connect` makes the connection; here the
/// loopback has it already). A connected client is not disconnected first:
/// the in-process server lives as long as its session.
pub fn connect<T, S>(
    link: &mut ClientLink<T>,
    session: Option<&mut S>,
    now: &mut dyn FnMut() -> f64,
) -> i32
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    link.receiver.login.connected = false;
    diag::dump(
        DumpFlags::NOTICE,
        "Client\\LoginMgr.cpp(351) : NOTICE:General:Starting single player game.\n",
    );
    wait_for_server_response(link, session, |r| r.login.connected, now)
}

/// `CLoginMgr::Login` up to its wait: false without a connection.
pub fn send_login<T>(
    link: &mut ClientLink<T>,
    settings: &LoginSettings,
    create_account: bool,
) -> bool
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    if !link.receiver.login.connected {
        return false;
    }
    link.receiver.login.login_response = false;
    let message = Login {
        create_flag: u8::from(create_account),
        account_name: bounded(&settings.name, 0x27),
        second: bounded(&settings.password, 0x0f),
    };
    link.send(ToServer::Client(ClientMessage::Login(message)));
    true
}

/// `CLoginMgr::Login`: nothing without a connection; otherwise the login
/// with `create_account` as its create flag and the name and password
/// bounded to 39 and 15 units, then the wait. A single-player login that
/// answers 3 then sends `ReqDifficultyScale`. The answer is 1 when logged
/// in, else 0.
pub fn login<T, S>(
    link: &mut ClientLink<T>,
    mut session: Option<&mut S>,
    settings: &LoginSettings,
    create_account: bool,
    now: &mut dyn FnMut() -> f64,
) -> i32
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    if !send_login(link, settings, create_account) {
        return 0;
    }
    let result = wait_for_server_response(
        link,
        session.as_deref_mut(),
        |r| r.login.login_response,
        now,
    );
    if result != 1 || link.receiver.login.login_status != 3 {
        return 0;
    }
    if session.is_some() {
        link.send(ToServer::Client(ClientMessage::ReqDifficultyScale(
            ReqDifficultyScale {
                value: settings.difficulty_scale,
            },
        )));
    }
    result
}

/// `LoginToServer` in single player: a login without the create flag, and
/// when it answers status 2 (no user data yet) a second one with it. True
/// when logged in; otherwise the caller shows the error box the status
/// names (`NnErrorRunModal`, which the toolkit's screens bring) and shuts
/// the connection down.
pub fn login_to_server<T, S>(
    link: &mut ClientLink<T>,
    mut session: Option<&mut S>,
    settings: &LoginSettings,
    now: &mut dyn FnMut() -> f64,
) -> i32
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    if session.is_none() {
        return 0;
    }
    let mut result = login(link, session.as_deref_mut(), settings, false, now);
    if result != 1 && link.receiver.login.login_status == 2 {
        result = login(link, session, settings, true, now);
    }
    result
}

/// `ConnectToServer`'s error box after `CLoginMgr::Connect`'s `result`
/// (not 1): ids 0x73e for 4 and 0x73f for 6 whatever happened; any other
/// result shows 0x73d unless the server already dropped the client
/// (`G_bServerDisconnected`).
#[must_use]
pub fn connect_error_ids(result: i32, dropped: bool) -> Option<u32> {
    match result {
        4 => Some(0x73e),
        6 => Some(0x73f),
        _ if dropped => None,
        _ => Some(0x73d),
    }
}

/// `LoginToServer`'s error box after `CLoginMgr::Login`'s `result` (not 1)
/// and the login status byte: none for result 2; else ids 0x742 for status
/// 0, 0x753 for 1 and 0x743 for 7 whatever happened, any other status 0x739
/// unless the server already dropped the client.
#[must_use]
pub fn login_error_ids(result: i32, status: u8, dropped: bool) -> Option<u32> {
    if result == 2 {
        return None;
    }
    match status {
        0 => Some(0x742),
        1 => Some(0x753),
        7 => Some(0x743),
        _ if dropped => None,
        _ => Some(0x739),
    }
}

/// `CLoginMgr::RequestCharacterInfo`: the list asked for and waited for; 0
/// without a server.
pub fn request_character_info<T, S>(
    link: &mut ClientLink<T>,
    session: Option<&mut S>,
    now: &mut dyn FnMut() -> f64,
) -> i32
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    if session.is_none() {
        return 0;
    }
    send_request_characters(link);
    wait_for_server_response(link, session, |r| r.login.character_info_arrived, now)
}

/// `CLoginMgr::DestroyCharacter` (`login_mgr.cpp:871-882`): the list
/// freed as `RequestCharacterInfo` frees it, `IServer::DestroyCharacter`
/// sent and the list's answer waited for (the server sends the list again
/// after the delete); 0 without a server.
pub fn destroy_character<T, S>(
    link: &mut ClientLink<T>,
    session: Option<&mut S>,
    id: &[u8],
    now: &mut dyn FnMut() -> f64,
) -> i32
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    if session.is_none() {
        return 0;
    }
    send_destroy_character(link, id);
    wait_for_server_response(link, session, |r| r.login.character_info_arrived, now)
}

/// `CLoginMgr::RequestCharacterInfo` up to its wait.
pub fn send_request_characters<T>(link: &mut ClientLink<T>)
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    link.receiver.login.character_info_arrived = false;
    link.receiver.login.characters = None;
    link.send(ToServer::Client(ClientMessage::RequestCharInfo(
        RequestCharInfo {},
    )));
}

/// `CLoginMgr::CreateNewCharacter` up to its wait: the list freed and the
/// character asked for; the server answers with the list.
pub fn send_create_character<T>(link: &mut ClientLink<T>, character: CreateNewChar)
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    link.receiver.login.character_info_arrived = false;
    link.receiver.login.characters = None;
    link.send(ToServer::Client(ClientMessage::CreateNewChar(character)));
}

/// `CLoginMgr::DestroyCharacter` up to its wait.
pub fn send_destroy_character<T>(link: &mut ClientLink<T>, id: &[u8])
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    link.receiver.login.character_info_arrived = false;
    link.receiver.login.characters = None;
    link.send(ToServer::Client(ClientMessage::DestroyChar(DestroyChar {
        character_id: id.to_vec(),
    })));
}

/// `CLoginMgr::FindRestartCharacter`: the first listed character with
/// `bIsRestart` set (the new game's `Restart.fl`).
#[must_use]
pub fn find_restart_character(receiver: &ClientReceiver) -> Option<&CharacterRecord> {
    listed(receiver).find(|r| r.is_restart != 0)
}

/// `CLoginMgr::FindAutoSaveCharacter`: the first with `bIsAutoSave` set.
#[must_use]
pub fn find_auto_save_character(receiver: &ClientReceiver) -> Option<&CharacterRecord> {
    listed(receiver).find(|r| r.is_auto_save != 0)
}

fn listed(receiver: &ClientReceiver) -> impl Iterator<Item = &CharacterRecord> {
    receiver
        .login
        .characters
        .iter()
        .flat_map(|c| c.records.iter())
}

/// `CLoginMgr::SelectCharacterById`: the listed character with the id
/// selected; false when none has it.
pub fn select_character_by_id<T, S>(
    link: &mut ClientLink<T>,
    session: Option<&mut S>,
    id: &[u8],
    now: &mut dyn FnMut() -> f64,
) -> bool
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    let record = listed(&link.receiver)
        .find(|r| r.character_id == id)
        .cloned();
    select_character(link, session, record.as_ref(), now)
}

/// `CLoginMgr::SelectCharacter`: false without a record; otherwise
/// `Field_0x21c` cleared, `CharacterSelect` sent and waited for; false
/// unless the server verified it, else the record becomes the player's
/// (`ApplyCharacterSelectEquipFields`: its equipment list replaces the
/// player's, `SyncPlayerEquipDescListbaseline`; its other fields are
/// P5.4's) and the answer is true.
pub fn select_character<T, S>(
    link: &mut ClientLink<T>,
    mut session: Option<&mut S>,
    record: Option<&CharacterRecord>,
    now: &mut dyn FnMut() -> f64,
) -> bool
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
    S: Session + ?Sized,
{
    let Some(record) = record else {
        return false;
    };
    send_select_character(link, &record.character_id);
    wait_for_server_response(
        link,
        session.as_deref_mut(),
        |r| r.login.char_select_verified,
        now,
    );
    if !link.receiver.login.char_select_verified {
        return false;
    }
    apply_selected_character(link, session.as_deref().map(|s| s.world_ref()), record);
    true
}

/// `CLoginMgr::SelectCharacter` up to its wait.
pub fn send_select_character<T>(link: &mut ClientLink<T>, id: &[u8])
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    link.receiver.login.char_select_verified = false;
    link.send(ToServer::Client(ClientMessage::SelectCharacter(
        SelectCharacter {
            character_id: id.to_vec(),
        },
    )));
}

/// `ApplyCharacterSelectEquipFields`, once the server verified the
/// selection: the record's ship, equipment and money become the player's.
pub fn apply_selected_character<T>(
    link: &mut ClientLink<T>,
    world: Option<&World>,
    record: &CharacterRecord,
) where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    link.receiver.player.ship_arch = record.ship_archetype;
    link.receiver
        .player
        .sync_equipment(record.equipment.clone());
    link.receiver.player.credits = record.money;
    // The base or the system: a base (`SetPlayerStarSystemIdbaseline(0)`,
    // then `SetPlayerBaseIdbaseline`) makes its system the player's.
    let mut selected = record.clone();
    if selected.base_id & 0x3fff_ffff != 0 {
        selected.system_id = 0;
        crate::receiver::set_player_base(&mut selected, record.base_id, world);
    }
    let system = selected.system_id;
    link.receiver.login.selected = Some(selected);
    if let Some(world) = world {
        mark_system_visited(link, world, system);
    }
}

/// `MarkPlayerSystemVisited` (`character_select_equip.cpp:448-458`), the
/// end of `SetPlayerStarSystemIdbaseline` and `SetPlayerBaseIdbaseline`:
/// the player's system, unless its own visit byte has 0x80 (never on the
/// map) or 0x01 (always there), is marked visited and the server told,
/// which keeps it in the save. The universe map shows its star from then
/// on. Entering a base marks its system too (`base::gameflow`).
pub fn mark_system_visited<T>(link: &mut ClientLink<T>, world: &World, system: u32)
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    let Some(system_visit) = world.data().universe.systems.get(&system).map(|s| s.visit) else {
        return;
    };
    if system_visit & 0x81 != 0 {
        return;
    }
    let mut notices = Vec::new();
    crate::hud::visits::set_visit_flags(
        &mut link.receiver.player.visited,
        system,
        system_visit | 1,
        &mut notices,
    );
    for data in notices {
        link.send(ToServer::Common(CommonMessage::SetVisitedState(
            game_sim::protocol::common::SetVisitedState { data },
        )));
    }
}

/// `wcsncpy(dst, src, n + 1)` then `dst[n] = 0`: at most `n` units, up to
/// the first NUL.
fn bounded(units: &[u16], n: usize) -> Vec<u16> {
    units
        .iter()
        .copied()
        .take_while(|&u| u != 0)
        .take(n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_bounded_as_wcsncpy_leaves_them() {
        let long: Vec<u16> = (0..60).map(|i| 0x41 + (i % 26)).collect();
        assert_eq!(bounded(&long, 0x27).len(), 0x27);
        assert_eq!(bounded(&[0x41, 0, 0x42], 0x0f), [0x41]);
        let sp = LoginSettings::single_player(1.0);
        assert_eq!(String::from_utf16_lossy(&sp.name), "SinglePlayer");
    }

    /// The connect's box: 4 and 6 always, any other result unless the
    /// server dropped the client.
    #[test]
    fn the_connects_box_follows_the_result() {
        assert_eq!(connect_error_ids(4, true), Some(0x73e));
        assert_eq!(connect_error_ids(6, true), Some(0x73f));
        assert_eq!(connect_error_ids(0, false), Some(0x73d));
        assert_eq!(connect_error_ids(0, true), None);
    }

    /// The login's box: none for result 2; statuses 0, 1 and 7 always, any
    /// other unless the server dropped the client.
    #[test]
    fn the_logins_box_follows_the_status() {
        assert_eq!(login_error_ids(2, 6, false), None);
        assert_eq!(login_error_ids(0, 0, true), Some(0x742));
        assert_eq!(login_error_ids(0, 1, true), Some(0x753));
        assert_eq!(login_error_ids(0, 7, true), Some(0x743));
        assert_eq!(login_error_ids(0, 6, false), Some(0x739));
        assert_eq!(login_error_ids(0, 6, true), None);
    }
}
