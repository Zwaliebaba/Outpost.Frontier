//! `OutpostServer.exe` and `OutpostFrontier.exe` as programs of a test: the
//! folder they start in, the server's console, a client driven by an oracle
//! script (design/reference-build.md, section 8) and what it recorded.
//!
//! Windows only, with a desktop. The interface's text catalogs must stand
//! beside the executables (`cargo xtask catalog`).
#![allow(dead_code)] // Each test that includes this uses a part of it.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// How long the server may take to load, and a client to play its script.
const SERVER_WAIT: Duration = Duration::from_secs(300);
const CLIENT_WAIT: Duration = Duration::from_secs(900);

pub fn outdir() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    std::path::absolute(root).expect("the data's folder")
}

pub fn toml_string(path: &Path) -> String {
    format!("{:?}", path.display().to_string())
}

/// A program that ends with the test.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The folder both programs start in: the original's INI files, without the
/// startup movies and, unless `traffic`, without the server's traffic and
/// pirates (`SpacePop`), so that the players' ships are the only ones that
/// move.
pub fn install_dir(out: &Path, traffic: bool) -> PathBuf {
    let dir = out.join("install");
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(outdir()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, dir.join(path.file_name().unwrap())).unwrap();
        }
    }
    let ini = dir.join("OutpostFrontier.ini");
    let text = String::from_utf8_lossy(&std::fs::read(&ini).unwrap()).into_owned();
    let mut kept = String::new();
    for line in text.lines() {
        let word = line.trim_start().to_ascii_lowercase();
        let space_pop = word.starts_with("dll") && word.contains("spacepop");
        if word.starts_with("movie_file") || (space_pop && !traffic) {
            continue;
        }
        if word.starts_with("data path") {
            let _ = writeln!(kept, "data path = {}", outdir().join("data").display());
        } else {
            let _ = writeln!(kept, "{line}");
        }
    }
    std::fs::write(&ini, kept).unwrap();
    dir
}

pub struct Server {
    program: Program,
    lines: Receiver<String>,
    pub log: Vec<String>,
}

impl Server {
    pub fn start(exe: &Path, install: &Path, out: &Path) -> Self {
        let dir = out.join("server");
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("OutpostServer.toml");
        let text = format!(
            "[server]\nname = \"G62\"\nallow_pvp = true\n[network]\naddress = \"127.0.0.1\"\nport = 0\n[paths]\ninstall_dir = {}\nuser_data = {}\n",
            toml_string(install),
            toml_string(&dir.join("user")),
        );
        std::fs::write(&config, text).unwrap();
        let mut child = Command::new(exe)
            .arg("--config")
            .arg(&config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the server starts");
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            program: Program(child),
            lines,
            log: Vec::new(),
        }
    }

    pub fn id(&self) -> u32 {
        self.program.0.id()
    }

    pub fn wait_for(&mut self, prefix: &str) -> String {
        let end = Instant::now() + SERVER_WAIT;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(line) = self.lines.recv_timeout(left) else {
                panic!("the server did not say {prefix:?}: {:#?}", self.log);
            };
            self.log.push(line.clone());
            if let Some(rest) = line.strip_prefix(prefix) {
                return rest.to_owned();
            }
        }
    }

    /// `quit`: the server saves its players and ends well.
    pub fn quit(&mut self) {
        let stdin = self.program.0.stdin.as_mut().unwrap();
        writeln!(stdin, "quit").unwrap();
        self.wait_for("Server stopped.");
        assert!(self.program.0.wait().unwrap().success());
    }
}

/// `key` lines that type `text` (letters and digits).
pub fn typed(text: &str) -> String {
    let mut lines = String::new();
    for c in text.to_ascii_uppercase().bytes() {
        let _ = writeln!(lines, "key {c}\nwait 2");
    }
    lines
}

/// From the main menu to a new character in its base, then into space, in
/// real time: the waits count thirtieths of a second. A line that waits
/// gives up after them, so that every script ends.
pub fn opening(name: &str) -> String {
    let name_typed = typed(name);
    format!(
        "realtime
waitscreen menu 1 1800
wait 60
click text:MULTIPLAYER
wait 30
clickat PromptYes
waitscreen menu 6 300
wait 60
dump account
click SelectServer
waitscreen menu 5 300
wait 150
row ServerTable 1
wait 30
dump servers
click Connect
waitscreen menu 9 900
wait 90
dump characters
click NewCharacter
waitscreen menu 14 300
wait 60
{name_typed}wait 10
dump create
click SelectShip
waitscreen menu 9 600
wait 90
row CharacterTable 1
wait 10
dump character
click LoadCharacter
waitscreen client 3 1800
wait 150
players base
dump base
{LAUNCH}"
    )
}

/// The base's launch: the city, its launch button, space.
pub const LAUNCH: &str = "clickat ButtonControl1
wait 150
clickat RoomControl2
waitscreen client 2 1800
";

/// From the room a landing ends in to the one the login ends in, where
/// [`LAUNCH`] begins.
pub const FROM_THE_DOCK: &str = "clickat ButtonControl1
wait 150
clickat RoomControl2
wait 200
";

/// The dock of the first base, whose ring takes the player in.
pub const DOCK: &str = "select Dock_Ring_he01_01
wait 5
command USER_MANEUVER_DOCK
";

/// The pause menu's disconnect and its question's yes.
pub const LEAVE: &str = "command USER_PAUSE
wait 30
dump pause
clickat PauseButtonBox2
wait 30
dump disconnect
clickat Confirm_delBtnYes
wait 300
dump left
quit
";

/// Both ships stop after the launch, near the ring.
pub const STOP: &str = "players launch 400
wait 210
command USER_DEC_THROTTLE down
wait 60
command USER_DEC_THROTTLE up
wait 100
meet space 1800
";

/// The group window, and its button `button` pressed.
pub fn group_window(label: &str, button: &str) -> String {
    format!(
        "command USER_GROUP_WINDOW
waitfor {button} 150
wait 20
dump {label}
clickat {button}
wait 60
"
    )
}

pub struct Client {
    pub name: &'static str,
    program: Program,
    out: PathBuf,
}

impl Client {
    /// The character's name, which the script types without the shift key.
    pub fn character(&self) -> String {
        self.name.to_ascii_lowercase()
    }

    pub fn start(
        exe: &Path,
        install: &Path,
        out: &Path,
        server: &str,
        (name, script): (&'static str, &str),
    ) -> Self {
        let dir = out.join(name);
        std::fs::create_dir_all(dir.join("user")).unwrap();
        // The low-machine warning is a dialog of its own.
        std::fs::write(
            dir.join("user").join("PerfOptions.ini"),
            "[PerfVersion]\nversion=5\nSkipMachineWarnings=TRUE\n",
        )
        .unwrap();
        let script_path = dir.join("script.txt");
        std::fs::write(&script_path, script).unwrap();
        let log = std::fs::File::create(dir.join("stdout.txt")).unwrap();
        let errors = std::fs::File::create(dir.join("stderr.txt")).unwrap();
        let child = Command::new(exe)
            .arg(format!("+S{server}"))
            .arg("+oracle")
            .arg(&script_path)
            .arg(dir.join("run"))
            .current_dir(install)
            .env("OUTPOST_ORACLE_USER_DIR", dir.join("user"))
            .env("OUTPOST_ORACLE_MEET_DIR", out.join("meet"))
            .env("RUST_BACKTRACE", "1")
            .stdout(log)
            .stderr(errors)
            .spawn()
            .expect("the client starts");
        Self {
            name,
            program: Program(child),
            out: dir,
        }
    }

    pub fn id(&self) -> u32 {
        self.program.0.id()
    }

    /// A file of the client's user folder, empty when it is not there.
    pub fn user_file(&self, name: &str) -> String {
        let bytes = std::fs::read(self.out.join("user").join(name)).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// The client's end, within a quarter of an hour.
    pub fn end(&mut self) {
        self.end_within(CLIENT_WAIT);
    }

    /// The client's end, killed after `wait`, and what it wrote.
    pub fn end_within(&mut self, wait: Duration) {
        let end = Instant::now() + wait;
        while self.running() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(500));
        }
        assert!(self.ended_well(), "{} ended", self.name);
    }

    /// Whether the program still runs.
    pub fn running(&mut self) -> bool {
        self.program.0.try_wait().unwrap().is_none()
    }

    /// What the client wrote, its slow frames left out; whether it ended
    /// well. One that still runs is killed.
    pub fn ended_well(&mut self) -> bool {
        let status = self.program.0.try_wait().unwrap();
        if status.is_none() {
            let _ = self.program.0.kill();
        }
        println!("{}: {status:?}", self.name);
        for file in ["stdout.txt", "stderr.txt"] {
            let text = std::fs::read(self.out.join(file)).unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            let kept: Vec<&str> = text.lines().filter(|l| !l.contains("slow-frame")).collect();
            println!("--- {} {file}\n{}", self.name, kept.join("\n"));
        }
        status.is_some_and(|s| s.success())
    }

    pub fn records(&self, file: &str) -> Vec<String> {
        let path = self.out.join("run").join(file);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }
}

/// The value of `key` in a record's line, a string without its quotes.
pub fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.find(&format!("\"{key}\":"))? + key.len() + 3;
    let rest = &line[at..];
    let end = match rest.as_bytes().first()? {
        b'"' => return rest[1..].split('"').next(),
        b'[' => rest.find(']')? + 1,
        _ => rest.find([',', '}'])?,
    };
    Some(&rest[..end])
}

/// A record's floats: 8 hexadecimal digits each.
pub fn floats(line: &str, key: &str) -> Vec<f32> {
    let value = field(line, key).unwrap_or_default();
    value
        .split(['[', ']', '"', ','])
        .filter(|t| t.len() == 8)
        .filter_map(|t| u32::from_str_radix(t, 16).ok())
        .map(f32::from_bits)
        .collect()
}

pub fn double(line: &str, key: &str) -> f64 {
    let bits = field(line, key).and_then(|w| u64::from_str_radix(w, 16).ok());
    f64::from_bits(bits.unwrap_or(0))
}

pub fn wall(line: &str) -> f64 {
    double(line, "wall")
}

/// What a client recorded, in short: its screens, the ships it had contacts
/// of and its chat. The lines of its script that failed or waited in vain.
pub fn report(client: &Client) -> Vec<String> {
    println!("--- {}: screens", client.name);
    let mut failed = Vec::new();
    for line in client.records("session.jsonl") {
        if field(&line, "ok") == Some("false") || field(&line, "result") == Some("timeout") {
            failed.push(line.clone());
        }
        let commands = field(&line, "text")
            .is_some_and(|t| t.starts_with("select ") || t.starts_with("command USER_MANEUVER"));
        if matches!(field(&line, "rec"), Some("screen" | "meet" | "waitnear")) || commands {
            println!("  {line}");
        }
    }
    for line in client.records("layout.jsonl") {
        if matches!(field(&line, "rec"), Some("contactview" | "contactentry")) {
            println!("  {line}");
        }
    }
    for line in client.records("iclient.jsonl") {
        if field(&line, "m").is_some_and(|m| m.starts_with("IChatClient")) {
            println!("  {line}");
        }
    }
    println!("  chat: {:?}", chat(client));
    failed
}

/// The client states entered, in order.
pub fn states(client: &Client) -> Vec<String> {
    let session = client.records("session.jsonl");
    let entered = session
        .iter()
        .filter(|l| field(l, "rec") == Some("screen") && field(l, "kind") == Some("client"));
    entered
        .filter_map(|l| field(l, "id").map(str::to_owned))
        .collect()
}

/// The chat lines a client got, each as the text in it.
pub fn chat(client: &Client) -> Vec<String> {
    let calls = client.records("iclient.jsonl");
    let texts = calls
        .iter()
        .filter(|l| field(l, "m") == Some("IChatClient::SendCommonChatMsg"))
        .filter_map(|l| field(l, "Data"));
    texts
        .map(|data| {
            let bytes: Vec<u8> = (0..data.len() / 2)
                .filter_map(|i| u8::from_str_radix(&data[2 * i..2 * i + 2], 16).ok())
                .collect();
            let units = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b));
            // The texts' characters among the records' lengths and styles.
            let letters = units.filter(|u| (0x20..0x7f).contains(u));
            letters.filter_map(|u| char::from_u32(u.into())).collect()
        })
        .collect()
}

/// The own ship's id: the one whose record takes no samples.
pub fn own_ship(client: &Client) -> String {
    let ai = client.records("ai.jsonl");
    let own = ai
        .iter()
        .find(|l| field(l, "rec") == Some("playership") && field(l, "samples").is_none());
    own.and_then(|l| field(l, "id"))
        .unwrap_or_else(|| panic!("{} recorded no ship", client.name))
        .to_owned()
}

/// The save file of a player's character on the server.
pub fn save_of(out: &Path, player: &Client) -> String {
    let name = player.character();
    let hex: String = name.encode_utf16().map(|c| format!("{c:04x}")).collect();
    let accounts = out
        .join("server")
        .join("user")
        .join("Accts")
        .join("MultiPlayer");
    let accounts = std::fs::read_dir(accounts).expect("the accounts");
    let files = accounts
        .flatten()
        .filter_map(|a| std::fs::read_dir(a.path()).ok())
        .flat_map(Iterator::flatten)
        .map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|e| e == "fl"));
    let saves = files.filter_map(|f| std::fs::read_to_string(f).ok());
    let mut saves = saves.filter(|t| t.lines().any(|l| l == format!("name = {hex}")));
    saves.next().unwrap_or_else(|| panic!("no save of {name}"))
}

/// Both clients to their end, at most `wait`; whether each ended well. When
/// one ends badly the other has half a minute, as it would only wait for it.
pub fn end_both(clients: [&mut Client; 2], wait: Duration) -> [bool; 2] {
    let [a, b] = clients;
    let mut end = Instant::now() + wait;
    let mut one = false;
    loop {
        let run = [a.running(), b.running()];
        if run == [false; 2] || Instant::now() > end {
            return [a.ended_well(), b.ended_well()];
        }
        let left = [&mut *a, &mut *b].into_iter().zip(run).filter(|c| !c.1);
        let failed = left.into_iter().any(|(c, _)| {
            let status = c.program.0.try_wait().unwrap();
            status.is_some_and(|s| !s.success())
        });
        if failed && !one {
            one = true;
            end = end.min(Instant::now() + Duration::from_secs(30));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The shown texts of each dump of a client: its label, then each control
/// with one, its name and the text. (Lists and running texts are not in the
/// dump; they are in the picture.)
pub fn dumped_texts(client: &Client) -> Vec<(String, Vec<(String, String)>)> {
    let mut dumps: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in client.records("tree.jsonl") {
        if field(&line, "rec") == Some("dump") {
            let label = field(&line, "label").unwrap_or_default();
            dumps.push((label.to_owned(), Vec::new()));
        } else if let Some((_, texts)) = dumps.last_mut()
            && field(&line, "vis") == Some("true")
            && let Some(text) = field(&line, "text")
            && !text.is_empty()
            && text != "null"
        {
            let name = field(&line, "name").unwrap_or_default();
            texts.push((name.to_owned(), text.to_owned()));
        }
    }
    dumps
}

/// The texts on the screen at each dump, which show the way of the session.
pub fn texts(client: &Client) {
    for (label, texts) in dumped_texts(client) {
        println!("  {} at {label}:", client.name);
        if !texts.is_empty() {
            let texts: Vec<String> = texts.iter().map(|(n, t)| format!("{n}={t}")).collect();
            println!("      {}", texts.join(" | "));
        }
    }
}
