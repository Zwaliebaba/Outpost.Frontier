//! The scripted clients of Gate G3's and Gate G6.1's tests: the server's
//! process with its console, and pilots, each a `QuicClient`
//! (`neuron-client`, a dev-only dependency of this package) speaking
//! game-sim's multiplayer messages.
#![allow(dead_code, reason = "each test uses its own part")]

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, WorldConfig};
use game_sim::protocol::common::{ChatMsg, CommonMessage, PlayerTrade, UpdateObject};
use game_sim::protocol::rdl::{RdlRecord, extract_text, write_records};
use game_sim::protocol::records::EquipRecord;
use game_sim::protocol::to_client::{CharacterRecord, ServerMessage};
use game_sim::protocol::to_server::{
    CreateNewChar, EnterBase, ExitBase, Login, RequestCharInfo, RequestCreateShip, RequestLaunch,
    SelectCharacter,
};
use game_sim::protocol::{
    ClientMessage, GAME_BUILD, MultiplayerToClient, MultiplayerToServer, ToClient, ToServer,
    quantise_orientation,
};
use neuron_client::net::{ConnectConfig, QuicClient, SERVER_CONNECTION};
use neuron_core::id::create_id;
use neuron_core::net::pin::ServerTrust;
use neuron_core::net::transport::{Transport, TransportEvent};
use neuron_core::vfs::Host;

pub type Client = QuicClient<MultiplayerToServer, MultiplayerToClient>;

pub const START_WAIT: Duration = Duration::from_secs(300);
pub const STEP_WAIT: Duration = Duration::from_secs(60);

/// The base a new character of `newcharacter.ini`'s first faction starts
/// in.
pub const START_BASE: &[u8] = b"he01_01_Base";

thread_local! {
    static STEP: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Names what the session does from here on; a failure names the step.
pub fn step(name: &str) {
    println!("step: {name}");
    STEP.with(|s| name.clone_into(&mut s.borrow_mut()));
}

fn current_step() -> String {
    STEP.with(|s| s.borrow().clone())
}

/// The data's root; `None`, with a notice, without the data.
pub fn data_root(what: &str) -> Option<PathBuf> {
    let root = outdir();
    if root.join("OutpostFrontier.ini").is_file() {
        return Some(root);
    }
    println!("outdir/ is missing: {what} was not run");
    None
}

/// A fresh directory for a test's server.
pub fn fresh_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// The server process; killed when the test ends early.
pub struct Server {
    pub child: Child,
    lines: Receiver<String>,
    pub log: Vec<String>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// The address and the certificate's fingerprint, once the server runs.
    pub fn ready(&mut self) -> (SocketAddr, String) {
        let address = self.wait_for("Listening on ", START_WAIT);
        let fingerprint = self.wait_for("Certificate fingerprint ", STEP_WAIT);
        self.wait_for("Server running, ready for log in.", STEP_WAIT);
        (address.parse().expect("an address"), fingerprint)
    }

    /// `quit`: the server saves its players, stops and ends well.
    pub fn quit(&mut self) {
        self.command("quit");
        self.ended();
    }

    /// The server says that it stopped and ends well.
    pub fn ended(&mut self) {
        self.wait_for("Server stopped.", STEP_WAIT);
        let status = self.child.wait().expect("the server ends");
        assert!(status.success());
    }

    /// The next line of the server's output that starts with `prefix`.
    pub fn wait_for(&mut self, prefix: &str, wait: Duration) -> String {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    self.log.push(line.clone());
                    if let Some(rest) = line.strip_prefix(prefix) {
                        return rest.to_owned();
                    }
                }
                Err(_) => panic!(
                    "{}: no line starting {prefix:?}; the server wrote:\n{}",
                    current_step(),
                    self.log.join("\n")
                ),
            }
        }
    }

    pub fn command(&mut self, line: &str) {
        let stdin = self.child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{line}").expect("the console takes the line");
        stdin.flush().expect("flush");
    }
}

/// The save files under the server's user-data folder, sorted.
pub fn save_files(user: &Path) -> Vec<PathBuf> {
    let accounts = std::fs::read_dir(user.join("Accts/MultiPlayer")).expect("the accounts");
    let mut files = Vec::new();
    for account in accounts.flatten().filter(|a| a.path().is_dir()) {
        let saves = std::fs::read_dir(account.path()).expect("an account");
        files.extend(saves.flatten().map(|f| f.path()));
    }
    files.retain(|f| f.extension().is_some_and(|e| e == "fl"));
    files.sort();
    files
}

/// Starts the server on `outdir/` with its files in `dir`; `options` are
/// more lines of its configuration's `[server]`.
pub fn start_server(dir: &Path, options: &str) -> Server {
    start(
        dir,
        options,
        Command::new(
            std::env::var_os("OUTPOST_SERVER_EXE")
                .unwrap_or_else(|| env!("CARGO_BIN_EXE_OutpostServer").into()),
        ),
    )
}

/// [`start_server`] with a console of the server's own on Windows, as when
/// a player starts it.
pub fn start_server_with_console(dir: &Path, options: &str) -> Server {
    #[allow(unused_mut, reason = "Windows only")]
    let mut command = Command::new(
        std::env::var_os("OUTPOST_SERVER_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_OutpostServer").into()),
    );
    #[cfg(windows)]
    {
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        use std::os::windows::process::CommandExt;
        // Hidden: Windows then gives the console a window of its own and not
        // to the default terminal, whose stand-in for it ignores a close.
        const SW_HIDE: u16 = 0;
        command
            .creation_flags(CREATE_NEW_CONSOLE)
            .show_window(SW_HIDE);
    }
    start(dir, options, command)
}

fn start(dir: &Path, options: &str, mut command: Command) -> Server {
    let config = dir.join("OutpostServer.toml");
    let text = format!(
        "[server]\nname = \"G3\"\n{options}[network]\naddress = \"127.0.0.1\"\nport = 0\n[paths]\ninstall_dir = {}\nuser_data = {}\n",
        toml_string(&outdir()),
        toml_string(&dir.join("user")),
    );
    std::fs::write(&config, text).unwrap();
    let mut child = command
        .arg("--config")
        .arg(&config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("the server starts");
    let stdout = child.stdout.take().unwrap();
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    Server {
        child,
        lines,
        log: Vec::new(),
    }
}

/// Asks the console window of the process `id` to close, as its X does.
/// This process shares its own console with the test's runner, so a
/// PowerShell goes to the other console and sends the message.
#[cfg(windows)]
pub fn close_window(id: u32) {
    const SCRIPT: &str = r#"
Add-Type -Namespace Win -Name Api -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern bool FreeConsole();
[DllImport("kernel32.dll")] public static extern bool AttachConsole(uint id);
[DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow();
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
'@
[Win.Api]::FreeConsole() | Out-Null
if (-not [Win.Api]::AttachConsole($env:OUTPOST_CLOSE_ID)) { exit 2 }
$window = [Win.Api]::GetConsoleWindow()
[Win.Api]::FreeConsole() | Out-Null
if ($window -eq 0) { exit 3 }
# WM_CLOSE
if (-not [Win.Api]::PostMessageW($window, 0x10, 0, 0)) { exit 4 }
exit 0
"#;
    let sent = Command::new("powershell")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            SCRIPT,
        ])
        .env("OUTPOST_CLOSE_ID", id.to_string())
        .status()
        .expect("powershell runs");
    assert!(sent.success(), "{sent}");
}

pub fn toml_string(path: &Path) -> String {
    format!("{:?}", path.display().to_string())
}

pub fn send(client: &mut Client, message: impl Into<ClientMessage>) {
    client
        .send(
            SERVER_CONNECTION,
            MultiplayerToServer(ToServer::Client(message.into())),
        )
        .expect("the connection is open");
}

pub fn send_common(client: &mut Client, message: impl Into<CommonMessage>) {
    client
        .send(
            SERVER_CONNECTION,
            MultiplayerToServer(ToServer::Common(message.into())),
        )
        .expect("the connection is open");
}

/// Polls until `pick` takes a message; every message seen is kept.
pub fn expect<T>(
    client: &mut Client,
    seen: &mut Vec<ToClient>,
    what: &str,
    mut pick: impl FnMut(&ToClient) -> Option<T>,
) -> T {
    let deadline = Instant::now() + STEP_WAIT;
    while Instant::now() < deadline {
        while let Some(event) = client.poll() {
            match event {
                TransportEvent::Message { message, .. } => {
                    let message = message.0;
                    let found = pick(&message);
                    seen.push(message);
                    if let Some(found) = found {
                        return found;
                    }
                }
                TransportEvent::Disconnected { reason, .. } => {
                    panic!(
                        "{}: disconnected ({reason:?}) waiting for {what}",
                        current_step()
                    )
                }
                TransportEvent::Connected(_) => {}
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // The other ships' updates would hide the rest.
    let told = seen
        .iter()
        .filter(|m| !matches!(m, ToClient::Common(CommonMessage::UpdateObject(_))));
    let told: Vec<&ToClient> = told.collect();
    let last = &told[told.len().saturating_sub(8)..];
    let names: Vec<&str> = told.iter().rev().take(40).rev().map(|m| name(m)).collect();
    panic!(
        "{}: no {what}; the client last received {names:?}, of these the last {last:#?}",
        current_step()
    );
}

pub fn name(message: &ToClient) -> &'static str {
    match message {
        ToClient::Common(m) => m.name(),
        ToClient::Server(m) => m.name(),
    }
}

/// A pilot: its account and character, its connection, what it received,
/// and once it launched its ship, the ring it launched from, where, its
/// mounted equipment and its cargo.
pub struct Pilot {
    pub account: String,
    pub name: String,
    pub id: u32,
    pub client: Client,
    pub seen: Vec<ToClient>,
    pub character: Option<CharacterRecord>,
    pub ship: u32,
    pub ring: u32,
    pub position: [f32; 3],
    pub equipped: Vec<u16>,
    pub cargo: Vec<EquipRecord>,
    marks: u32,
    told: usize,
}

impl Pilot {
    /// [`Self::connect`], then the login, which creates `account` when it
    /// is new, and succeeds.
    pub fn log_in(
        address: SocketAddr,
        fingerprint: &str,
        account: &str,
        name: &str,
        id: u32,
    ) -> Self {
        let mut pilot = Self::connect(address, fingerprint, account, name, id);
        assert_eq!(pilot.login(), 3, "the login succeeds");
        pilot
    }

    /// The handshake, the client id (`id`, the lowest free one, or any for
    /// 0) and the message of the day.
    pub fn connect(
        address: SocketAddr,
        fingerprint: &str,
        account: &str,
        name: &str,
        id: u32,
    ) -> Self {
        let mut client = Client::connect(ConnectConfig::new(
            vec![address],
            GAME_BUILD,
            account,
            "",
            ServerTrust::FirstUse,
        ))
        .expect("the client starts");
        let deadline = Instant::now() + STEP_WAIT;
        loop {
            match client.poll() {
                Some(TransportEvent::Connected(_)) => break,
                Some(TransportEvent::Disconnected { reason, .. }) => panic!("refused: {reason:?}"),
                _ => {}
            }
            assert!(Instant::now() < deadline, "no handshake");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            client
                .server_fingerprint()
                .map(|f| f.to_string())
                .as_deref(),
            Some(fingerprint)
        );
        let mut pilot = Self {
            account: account.to_owned(),
            name: name.to_owned(),
            id,
            client,
            seen: Vec::new(),
            character: None,
            ship: 0,
            ring: 0,
            position: [0.0; 3],
            equipped: Vec::new(),
            cargo: Vec::new(),
            marks: 0,
            told: 0,
        };
        let connected = pilot.server("CONNECTRESPONSE", |m| match m {
            ServerMessage::ConnectResponse(r) => Some(r.value),
            _ => None,
        });
        if id == 0 {
            pilot.id = connected;
        }
        assert_eq!(connected, pilot.id, "the lowest free client id");
        pilot.server("the message of the day", |m| match m {
            ServerMessage::MiscObjUpdate(u) if u.flags == 0x10 => Some(()),
            _ => None,
        });
        pilot
    }

    /// The login with the pilot's account, and the server's answer: 3 for
    /// a success.
    pub fn login(&mut self) -> u8 {
        self.send(Login {
            create_flag: 1,
            account_name: self.account.encode_utf16().collect(),
            second: Vec::new(),
        });
        self.server("LOGINRESPONSE", |m| match m {
            ServerMessage::LoginResponse(r) => Some(r.value),
            _ => None,
        })
    }

    pub fn send(&mut self, message: impl Into<ClientMessage>) {
        send(&mut self.client, message);
    }

    pub fn send_common(&mut self, message: impl Into<CommonMessage>) {
        send_common(&mut self.client, message);
    }

    /// [`expect`] over the messages of both kinds.
    pub fn hear<T>(&mut self, what: &str, pick: impl FnMut(&ToClient) -> Option<T>) -> T {
        let what = format!("{what} for {}", self.name);
        expect(&mut self.client, &mut self.seen, &what, pick)
    }

    /// [`expect`] over the server's own messages.
    pub fn server<T>(
        &mut self,
        what: &str,
        mut pick: impl FnMut(&ServerMessage) -> Option<T>,
    ) -> T {
        self.hear(what, |m| match m {
            ToClient::Server(m) => pick(m),
            ToClient::Common(_) => None,
        })
    }

    /// [`expect`] over the messages both sides send.
    pub fn common<T>(
        &mut self,
        what: &str,
        mut pick: impl FnMut(&CommonMessage) -> Option<T>,
    ) -> T {
        self.hear(what, |m| match m {
            ToClient::Common(m) => pick(m),
            ToClient::Server(_) => None,
        })
    }

    /// [`Self::hear`], unless it heard it since the last [`Self::news`].
    pub fn has_heard(&mut self, what: &str, is: impl Fn(&ToClient) -> bool) {
        if !self.seen[self.told..].iter().any(&is) {
            self.hear(what, |m| is(m).then_some(()));
        }
    }

    /// What it heard since the last time.
    pub fn news(&mut self) -> Vec<ToClient> {
        self.catch_up();
        let news = self.seen[self.told..].to_vec();
        self.told = self.seen.len();
        news
    }

    /// What has arrived, kept without a look.
    pub fn take_in(&mut self) {
        while let Some(event) = self.client.poll() {
            match event {
                TransportEvent::Message { message, .. } => self.seen.push(message.0),
                TransportEvent::Disconnected { reason, .. } => {
                    panic!(
                        "{}: {} disconnected ({reason:?})",
                        current_step(),
                        self.name
                    )
                }
                TransportEvent::Connected(_) => {}
            }
        }
    }

    /// A chat line to a chat id.
    pub fn say(&mut self, target: u32, text: &str) {
        let line = RdlRecord::Text(text.encode_utf16().collect());
        let (data, whole) = write_records(&[line], 0x400);
        assert!(whole);
        self.chat(target, data);
    }

    /// A group command (0 invite, 1 leave, 2 join) about the player `id`.
    pub fn group(&mut self, command: u32, id: u32) {
        let data = [command.to_le_bytes(), id.to_le_bytes()].concat();
        self.chat(GROUP_CONTROL, data);
    }

    fn chat(&mut self, target_id: u32, data: Vec<u8>) {
        self.send_common(ChatMsg {
            data,
            target_id,
            field_04: self.id,
        });
    }

    /// Everything the server sent before now has arrived: it answers a
    /// chat command after what it said before (`/echo`).
    pub fn catch_up(&mut self) {
        self.marks += 1;
        let mark = format!("mark {}", self.marks);
        self.say(0, &format!("/echo {mark}"));
        self.common("its own echo", |m| {
            matches!(m, CommonMessage::ChatMsg(c) if chat_text(c) == mark).then_some(())
        });
    }

    /// The account's characters.
    pub fn characters(&mut self) -> Vec<CharacterRecord> {
        self.send(RequestCharInfo {});
        self.server("CHARACTERINFO", |m| match m {
            ServerMessage::CharacterInfo(c) => Some(c.records.clone()),
            _ => None,
        })
    }

    /// A new character of `newcharacter.ini`'s first faction.
    pub fn create_character(&mut self) {
        let base = create_id(START_BASE);
        self.send(CreateNewChar {
            name: self.name.encode_utf16().collect(),
            faction: create_id(b"new_player"),
            base,
            package: create_id(b"ge_fighter"),
            pilot: create_id(b"rellan"),
        });
        let record = self.server("the new character", |m| match m {
            ServerMessage::CharacterInfo(c) => c.records.first().cloned(),
            _ => None,
        });
        assert_eq!(String::from_utf16_lossy(&record.name), self.name);
        assert_eq!(record.base_id, base);
        self.character = Some(record);
    }

    /// The character selected, its record as the character list has it.
    pub fn select(&mut self, record: CharacterRecord) {
        self.send(SelectCharacter {
            character_id: record.character_id.clone(),
        });
        self.server("CHARSELECTVERIFIED", |m| match m {
            ServerMessage::CharSelectVerified(_) => Some(()),
            _ => None,
        });
        self.character = Some(record);
    }

    /// Out of `base`: the base left and the launch from its docking ring.
    pub fn launch(&mut self, base: u32) {
        self.send(ExitBase { value: base });
        self.enter_space();
        assert_ne!(self.ring, 0, "the launch is from the base's docking ring");
    }

    /// Into space, where the server puts the ship: its id reserved, then
    /// the launch.
    pub fn enter_space(&mut self) {
        self.send(RequestCreateShip {});
        let ship = self.server("REQUESTCREATESHIPRESP", |m| match m {
            ServerMessage::RequestCreateShipResp(r) => Some(r.field_04),
            _ => None,
        });
        assert_ne!(ship, 0);
        self.send(RequestLaunch { value: ship });
        let (launched, ring, position) = self.server("LAUNCH", |m| match m {
            ServerMessage::Launch(l) => Some((l.field_00, l.field_04, l.position)),
            _ => None,
        });
        assert_eq!(launched, ship);
        let record = self.character.as_ref().expect("a character");
        let part = |mounted: bool| {
            let items = record.equipment.iter();
            items.filter(move |e| (e.equipped != 0) == mounted).cloned()
        };
        self.equipped = part(true).map(|e| e.id).collect();
        self.cargo = part(false).collect();
        (self.ship, self.ring, self.position) = (ship, ring, position);
    }
}

/// A line between one client and the server that can be cut: the datagrams
/// go through until [`Relay::cut`], then neither side hears the other, as
/// when a player's network goes; [`Relay::narrow`] makes the way to the
/// client a slow line.
pub struct Relay {
    pub address: SocketAddr,
    cut: Arc<AtomicBool>,
    /// The bytes a second the way to the client carries, 0 for no limit.
    rate: Arc<AtomicU32>,
}

/// What a slow line holds back before it drops datagrams, in seconds of
/// its rate.
const LINE_BUFFER: f64 = 0.5;

impl Relay {
    pub fn to(server: SocketAddr) -> Self {
        let bind = || UdpSocket::bind("127.0.0.1:0").expect("a socket");
        let (front, back) = (Arc::new(bind()), Arc::new(bind()));
        back.connect(server).expect("the server's address");
        let relay = Self {
            address: front.local_addr().expect("an address"),
            cut: Arc::new(AtomicBool::new(false)),
            rate: Arc::new(AtomicU32::new(0)),
        };
        let client = Arc::new(Mutex::new(None));
        // The way to the client: each datagram when the line has sent it.
        let (line, sent) = mpsc::channel::<(Instant, Vec<u8>)>();
        {
            let (front, client) = (Arc::clone(&front), Arc::clone(&client));
            std::thread::spawn(move || {
                for (due, datagram) in sent {
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    let to = *client.lock().unwrap();
                    if let Some(to) = to {
                        let _ = front.send_to(&datagram, to);
                    }
                }
            });
        }
        for outward in [true, false] {
            let (front, back) = (Arc::clone(&front), Arc::clone(&back));
            let (client, cut) = (Arc::clone(&client), Arc::clone(&relay.cut));
            let rate = Arc::clone(&relay.rate);
            let line = line.clone();
            let from = if outward { &front } else { &back };
            // So that the thread sees the cut without a datagram.
            from.set_read_timeout(Some(Duration::from_millis(100)))
                .expect("a timeout");
            std::thread::spawn(move || {
                let mut buffer = [0; 0x1_0000];
                // When the slow line has sent what it took so far.
                let mut free = Instant::now();
                while !cut.load(Ordering::Relaxed) {
                    if outward {
                        if let Ok((n, from)) = front.recv_from(&mut buffer) {
                            *client.lock().unwrap() = Some(from);
                            let _ = back.send(&buffer[..n]);
                        }
                    } else if let Ok(n) = back.recv(&mut buffer) {
                        let rate = f64::from(rate.load(Ordering::Relaxed));
                        let now = Instant::now();
                        if rate > 0.0 {
                            let waits = free.saturating_duration_since(now);
                            if waits.as_secs_f64() > LINE_BUFFER {
                                continue;
                            }
                            free = free.max(now) + Duration::from_secs_f64(n as f64 / rate);
                        }
                        let _ = line.send((free.max(now), buffer[..n].to_vec()));
                    }
                }
            });
        }
        relay
    }

    /// The way to the client carries `rate` bytes a second from now on; a
    /// datagram that finds half a second's worth waiting is lost.
    pub fn narrow(&self, rate: u32) {
        self.rate.store(rate, Ordering::Relaxed);
    }

    pub fn cut(&self) {
        self.cut.store(true, Ordering::Relaxed);
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.cut();
    }
}

/// Where a ship docks at the solar `ring` of `system`, as a client's own
/// world over the data has it: the launch point of its first docking
/// sphere (a launch is from a ring's second).
pub fn dock_point(root: &Path, system: &[u8], ring: u32) -> [f32; 3] {
    let config =
        DataConfig::read(&Host::new(root.to_path_buf()), b"OutpostFrontier.ini").expect("the data");
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let assets = Assets::new(root.join("data"));
    let mut world = World::new(Arc::new(data), WorldConfig::default()).with_assets(assets);
    let system = create_id(system);
    world.load_system(system);
    let _ = world.load_system_solars(system);
    let ring = world.find(ring).expect("the ring");
    let (sphere, at, _) = world.launch_pos(ring, 0);
    assert!(sphere, "a docking sphere");
    [at.x, at.y, at.z]
}

/// The chat id a group's notices come from and its commands go to.
pub const GROUP_CONTROL: u32 = 0x0001_0004;

/// A chat line's text, with its sender's name where the server put it.
pub fn chat_text(chat: &ChatMsg) -> String {
    String::from_utf16_lossy(&extract_text(&chat.data, 0x400).0)
}

/// One client from the handshake to the launch: a new account, its empty
/// character list, a new character `name`, its selection, the base it
/// starts in and the launch from it.
pub fn join(address: SocketAddr, fingerprint: &str, account: &str, name: &str, id: u32) -> Pilot {
    let mut pilot = Pilot::log_in(address, fingerprint, account, name, id);
    assert_eq!(
        pilot.characters().len(),
        0,
        "a new account has no character"
    );
    pilot.create_character();
    let record = pilot.character.clone().expect("the new character");
    pilot.select(record);
    let base = create_id(START_BASE);
    pilot.send(EnterBase { value: base });
    pilot.launch(base);
    pilot
}

/// `FLPACKET_COMMON_UPDATEOBJECT` of the pilot's own ship.
pub fn update_ship(pilot: &mut Pilot, position: [f32; 3], time: f32) {
    let update = UpdateObject {
        flags: 0,
        object_id: pilot.ship,
        position,
        orientation: quantise_orientation([1.0, 0.0, 0.0, 0.0]),
        extra: 0,
        update_time: time,
    };
    pilot
        .client
        .send(
            SERVER_CONNECTION,
            MultiplayerToServer(ToServer::Common(update.into())),
        )
        .expect("the connection is open");
}

pub fn player_trade(action: u8) -> PlayerTrade {
    PlayerTrade {
        action,
        ..PlayerTrade::default()
    }
}

/// The next `PLAYER_TRADE` of `action` naming `ship` (0 for the end of a
/// trade, which names none) the pilot hears.
pub fn heard_trade(pilot: &mut Pilot, action: u8, ship: u32, what: &str) -> PlayerTrade {
    expect(&mut pilot.client, &mut pilot.seen, what, |m| match m {
        ToClient::Common(CommonMessage::PlayerTrade(t))
            if t.action == action && t.target_player == ship =>
        {
            Some(t.clone())
        }
        _ => None,
    })
}

/// The pilot's next cash (`SETCASH`).
pub fn heard_cash(pilot: &mut Pilot) -> u32 {
    expect(&mut pilot.client, &mut pilot.seen, "SETCASH", |m| match m {
        ToClient::Server(ServerMessage::SetCash(c)) => Some(c.value),
        _ => None,
    })
}

/// A trade between the two pilots (P3.10b), each starting with the
/// package's 2000: the second (client 2) asks the first (client 1), who
/// starts it; the second offers one shield battery and 500, the first
/// 100; both accept and the trade ends with reason 1, the second with
/// 1600 and the first with 2400.
pub fn trade(first: &mut Pilot, second: &mut Pilot) {
    let (one, two) = (first.ship, second.ship);
    send_common(
        &mut second.client,
        PlayerTrade {
            target_player: 1,
            ..player_trade(0x20)
        },
    );
    heard_trade(first, 0x20, two, "the trade request");
    send_common(
        &mut first.client,
        PlayerTrade {
            target_player: 2,
            ..player_trade(0x01)
        },
    );
    heard_trade(first, 0x01, two, "the first's trade");
    heard_trade(second, 0x01, one, "the second's trade");

    let battery = create_id(b"ge_s_battery_01");
    let item = second
        .cargo
        .iter()
        .find(|e| e.arch_id == battery)
        .cloned()
        .expect("the package's shield batteries");
    send_common(
        &mut second.client,
        PlayerTrade {
            equip_arch_id: battery,
            equip_count: 1,
            equip_health: item.health,
            equip_id: item.id,
            ..player_trade(0x08)
        },
    );
    let offered = heard_trade(first, 0x08, two, "the offered battery");
    assert_eq!(
        (offered.equip_arch_id, offered.equip_count, offered.equip_id),
        (battery, 1, item.id)
    );
    send_common(
        &mut second.client,
        PlayerTrade {
            money: 500,
            ..player_trade(0x04)
        },
    );
    assert_eq!(
        heard_trade(first, 0x04, two, "the second's money").money,
        500
    );
    send_common(
        &mut first.client,
        PlayerTrade {
            money: 100,
            ..player_trade(0x04)
        },
    );
    assert_eq!(
        heard_trade(second, 0x04, one, "the first's money").money,
        100
    );

    send_common(
        &mut second.client,
        PlayerTrade {
            accepted: true,
            ..player_trade(0x40)
        },
    );
    assert!(heard_trade(first, 0x40, two, "the second's acceptance").accepted);
    send_common(
        &mut first.client,
        PlayerTrade {
            accepted: true,
            ..player_trade(0x40)
        },
    );
    assert_eq!(heard_cash(second), 1600);
    assert_eq!(heard_cash(first), 2400);
    for pilot in [&mut *first, &mut *second] {
        assert_eq!(heard_trade(pilot, 0x02, 0, "the trade's end").reason, 1);
    }
}
