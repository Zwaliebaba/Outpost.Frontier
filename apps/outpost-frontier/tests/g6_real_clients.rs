//! Gate G6.2: two real clients, `OutpostFrontier.exe`, on one
//! `OutpostServer.exe`, driven by oracle scripts. The test starts the three
//! programs, waits for them to end and reads what they recorded.
//!
//! It runs on Windows only, with a desktop, and only when `OUTPOST_G62` names
//! the folder of the two executables (its CI job does); otherwise it prints a
//! notice. `OUTPOST_G62_OUT` is where the records and pictures go.
#![cfg(windows)]

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// How long the server may take to load, and a client to play its script.
const SERVER_WAIT: Duration = Duration::from_secs(300);
const CLIENT_WAIT: Duration = Duration::from_secs(900);

fn outdir() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    std::path::absolute(root).expect("the data's folder")
}

fn toml_string(path: &Path) -> String {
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
/// startup movies and, for the server, without the traffic and the pirates
/// (`SpacePop`), so that the two players are the only ships that move.
fn install_dir(out: &Path) -> PathBuf {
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
        if word.starts_with("movie_file") || (word.starts_with("dll") && word.contains("spacepop"))
        {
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

struct Server {
    program: Program,
    lines: Receiver<String>,
    log: Vec<String>,
}

impl Server {
    fn start(exe: &Path, install: &Path, out: &Path) -> Self {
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

    fn wait_for(&mut self, prefix: &str) -> String {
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
    fn quit(&mut self) {
        let stdin = self.program.0.stdin.as_mut().unwrap();
        writeln!(stdin, "quit").unwrap();
        self.wait_for("Server stopped.");
        assert!(self.program.0.wait().unwrap().success());
    }
}

/// `key` lines that type `text` (letters and digits).
fn typed(text: &str) -> String {
    let mut lines = String::new();
    for c in text.to_ascii_uppercase().bytes() {
        let _ = writeln!(lines, "key {c}\nwait 2");
    }
    lines
}

/// From the main menu to a new character in its base, then into space. A
/// line that waits gives up after its frames, so that every script ends.
fn opening(name: &str) -> String {
    let name_typed = typed(name);
    format!(
        "waitscreen menu 1 1800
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
const LAUNCH: &str = "clickat ButtonControl1
wait 150
clickat RoomControl2
waitscreen client 2 1800
";

/// The dock of the first base, whose ring takes the player in.
const DOCK: &str = "select Dock_Ring_he01_01
wait 5
command USER_MANEUVER_DOCK
";

/// The pause menu's disconnect and its question's yes.
const LEAVE: &str = "command USER_PAUSE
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

/// Both players' sessions after the launch: Ann watches Bob fly, flies to
/// him and fires at him, writes to the system and to him, docks, launches
/// again and leaves; Bob does the rest. The scripts meet between the steps,
/// because their frames do not keep to one clock.
fn sessions() -> [String; 2] {
    let shots = "command USER_FIRE_FORWARD\nwait 10\n".repeat(12);
    let aimed = "fire 110\nwait 10\n".repeat(12);
    let (hello, secret) = (typed("hello"), typed("secret"));
    let ann = format!(
        "players launch 400
wait 410
meet space 1800
players rest 90
wait 100
contactview rest
dump rest
meet fly 600
players fly 750
wait 760
meet flown 600
players flown 60
wait 70
dump contacts
contactview contacts
clickat ContactListIcon0
wait 40
dump target
players goto 900
command USER_MANEUVER_GOTO
wait 910
dump beside
meet fight 1200
players fight 600
contactview fight
{shots}wait 150
log aimed
{aimed}wait 210
dump fought
meet chat 600
command USER_CHAT
wait 10
{hello}key 13
wait 60
command USER_CHAT
wait 10
key 40
wait 5
{secret}dump secret
key 13
wait 60
dump chat
meet dock 600
players dock 2700
{DOCK}waitscreen client 3 2700
wait 60
dump docked
meet docked 3600
log early
wait 200
clickat ButtonControl1
wait 150
clickat RoomControl2
wait 200
log room
dump room
clickat ButtonControl1
wait 200
dump city
clickat RoomControl2
wait 200
dump launch
waitscreen client 2 1500
players again 400
wait 410
dump again
meet again 3600
{LEAVE}"
    );
    let bob = format!(
        "players launch 400
wait 410
meet space 1800
players rest 90
wait 100
contactview rest
dump rest
meet fly 600
players fly 750
command USER_INC_THROTTLE down
wait 45
command USER_INC_THROTTLE up
cursor 358 384
command USER_TURN_SHIP
wait 90
cursor 358 307
wait 90
cursor 512 384
command USER_TURN_SHIP
command USER_DEC_THROTTLE down
wait 60
command USER_DEC_THROTTLE up
wait 475
meet flown 600
players flown 60
wait 70
players goto 900
meet fight 2400
players fight 600
wait 610
dump fought
meet chat 900
wait 200
dump chat
meet dock 900
players dock 2700
meet docked 3600
contactview docked
dump docked
wait 60
players again 2400
meet again 3600
dump again
wait 400
contactview alone
dump alone
{LEAVE}"
    );
    [opening("Ann") + &ann, opening("Bob") + &bob]
}

struct Client {
    name: &'static str,
    program: Program,
    out: PathBuf,
}

impl Client {
    fn start(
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

    /// The client's end; what it wrote when it does not end well.
    fn end(&mut self) {
        let end = Instant::now() + CLIENT_WAIT;
        let status = loop {
            if let Some(status) = self.program.0.try_wait().unwrap() {
                break Some(status);
            }
            if Instant::now() > end {
                let _ = self.program.0.kill();
                break None;
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        println!("{}: {status:?}", self.name);
        for file in ["stdout.txt", "stderr.txt"] {
            let text = std::fs::read(self.out.join(file)).unwrap_or_default();
            println!(
                "--- {} {file}\n{}",
                self.name,
                String::from_utf8_lossy(&text)
            );
        }
        assert!(status.is_some_and(|s| s.success()), "{} ended", self.name);
    }

    fn records(&self, file: &str) -> Vec<String> {
        let path = self.out.join("run").join(file);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }
}

/// The value of `key` in a record's line, a string without its quotes.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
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
fn floats(line: &str, key: &str) -> Vec<f32> {
    let value = field(line, key).unwrap_or_default();
    value
        .split(['[', ']', '"', ','])
        .filter(|t| t.len() == 8)
        .filter_map(|t| u32::from_str_radix(t, 16).ok())
        .map(f32::from_bits)
        .collect()
}

fn double(line: &str, key: &str) -> f64 {
    let bits = field(line, key).and_then(|w| u64::from_str_radix(w, 16).ok());
    f64::from_bits(bits.unwrap_or(0))
}

fn wall(line: &str) -> f64 {
    double(line, "wall")
}

/// What a client recorded, in short: its screens, the lines that failed,
/// the ships it had contacts of, its chat and the texts it showed.
fn report(client: &Client) {
    println!("--- {}: screens and failed lines", client.name);
    for line in client.records("session.jsonl") {
        let rec = field(&line, "rec");
        let failed =
            field(&line, "ok") == Some("false") || field(&line, "result") == Some("timeout");
        let text = field(&line, "text").unwrap_or_default();
        let clicked = text.starts_with("click") || text.starts_with("log ");
        if matches!(rec, Some("screen" | "meet")) || failed || clicked {
            println!("  {line}");
        }
    }
    for line in client.records("layout.jsonl") {
        if matches!(field(&line, "rec"), Some("contactview" | "contactentry")) {
            println!("  {line}");
        }
    }
    println!("--- {}: chat and the texts of its trees", client.name);
    for line in client.records("iclient.jsonl") {
        if field(&line, "m").is_some_and(|m| m.starts_with("IChatClient")) {
            println!("  {line}");
        }
    }
    let mut calls = std::collections::BTreeMap::new();
    for line in client.records("iclient.jsonl") {
        let at = field(&line, "frame").and_then(|f| f.parse::<u32>().ok());
        let m = field(&line, "m").unwrap_or_default().to_owned();
        let (count, first, last) = calls.entry(m).or_insert((0, at, at));
        *count += 1;
        *first = (*first).min(at);
        *last = at;
    }
    println!("  calls (count, first and last frame): {calls:?}");
    for line in client.records("effects.jsonl").iter().take(20) {
        println!("  {}", line.chars().take(300).collect::<String>());
    }
    let shown = [
        "rest",
        "target",
        "beside",
        "secret",
        "chat",
        "docked",
        "room",
        "city",
        "launch",
        "alone",
        "pause",
        "disconnect",
        "left",
    ];
    let mut texts = None;
    for line in client.records("tree.jsonl") {
        if let Some(label) = field(&line, "label") {
            texts = shown.contains(&label).then(|| label.to_owned());
            if let Some(label) = &texts {
                println!("  [{label}]");
            }
        }
        let text = field(&line, "text").filter(|t| !t.is_empty() && *t != "null");
        // The base's rooms are buttons without a text.
        let room = matches!(
            texts.as_deref(),
            Some("docked" | "room" | "city" | "launch")
        );
        let button = field(&line, "class").filter(|c| room && c.contains("Button"));
        let text = text.or(button);
        if texts.is_some()
            && field(&line, "vis") == Some("true")
            && let Some(text) = text
        {
            println!("    {}: {text}", field(&line, "name").unwrap_or_default());
        }
    }
}

/// One player's ship in one frame.
struct Seen {
    label: String,
    frame: i64,
    wall: f64,
    pos: Vec<f32>,
    speed: f32,
    health: Vec<f32>,
    launching: bool,
    /// The samples so far, the newest one's time and place.
    sample: Option<(u32, f64, Vec<f32>)>,
}

fn length(v: impl Iterator<Item = f32>) -> f32 {
    v.map(|c| c * c).sum::<f32>().sqrt()
}

fn number(line: &str, key: &str) -> i64 {
    field(line, key).and_then(|v| v.parse().ok()).unwrap_or(-1)
}

/// The records of the ship of the player `player`.
fn ships_of(lines: &[String], player: &str) -> Vec<Seen> {
    lines
        .iter()
        .filter(|l| field(l, "rec") == Some("playership") && field(l, "player") == Some(player))
        .map(|l| Seen {
            label: field(l, "label").unwrap_or_default().to_owned(),
            frame: number(l, "frame"),
            wall: wall(l),
            pos: floats(l, "pos"),
            speed: length(floats(l, "vel").into_iter()),
            health: ["hull", "shield"]
                .iter()
                .flat_map(|k| floats(l, k))
                .collect(),
            launching: field(l, "launching") == Some("true"),
            sample: field(l, "samples").map(|count| {
                let time = double(l, "time");
                (count.parse().unwrap_or(0), time, floats(l, "sample"))
            }),
        })
        .collect()
}

/// How `watcher` sees the ship of `flown`, beside what `flown` says of it.
///
/// A client in the oracle mode steps 1/30 s a frame however long the frame
/// took, so on a slow machine the two clients' game times drift from the
/// wall clock and from each other. What the watcher should show follows
/// from the owner's newest update instead: the place the owner's ship had
/// as many frames after the one it sent as the watcher has had since it
/// came. That frame of the owner's is the one with the update's very
/// place.
fn compare_ships(watcher: &Client, flown: &Client) {
    let (watched, flew) = (watcher.records("ai.jsonl"), flown.records("ai.jsonl"));
    // The own ship is the one that takes no samples.
    let Some(player) = flew
        .iter()
        .find(|l| field(l, "rec") == Some("playership") && field(l, "samples").is_none())
        .and_then(|l| field(l, "player"))
    else {
        println!("{} recorded no ship", flown.name);
        return;
    };
    let (seen, own) = (ships_of(&watched, player), ships_of(&flew, player));
    println!(
        "--- {} sees {}'s ship (player {player}) in {} frames ({} of its own)",
        watcher.name,
        flown.name,
        seen.len(),
        own.len(),
    );
    let start = own.first().map_or(0.0, |o| o.wall);
    let at = |wall: f64| (wall - start) / 1000.0;
    // When the watcher has the ship and when not.
    let mut had = false;
    let mut has: Option<&Seen> = None;
    for line in watched
        .iter()
        .filter(|l| field(l, "rec") == Some("players"))
    {
        let frame = number(line, "frame");
        let now = seen.iter().find(|s| s.frame == frame);
        if now.is_some() != had {
            had = now.is_some();
            println!(
                "  {} {:7.2} s, frame {frame}: {} {:?}",
                field(line, "label").unwrap_or_default(),
                at(wall(line)),
                if had { "appears" } else { "gone, last" },
                now.or(has).map(|s| (&s.pos, s.speed)),
            );
        }
        has = now;
    }
    let mut had = None;
    let mut sent: Option<&Seen> = None;
    let mut came = (0, 0.0);
    let mut last = (String::new(), 0.0);
    let mut largest: Vec<(String, usize, f32)> = Vec::new();
    for s in &seen {
        let Some((count, time, place)) = &s.sample else {
            continue;
        };
        if had != Some(*count) {
            had = Some(*count);
            // The update is in the watcher's world since the frame before
            // this record.
            came = (s.frame - 1, s.wall);
            sent = own
                .iter()
                .filter(|o| o.wall < s.wall + 100.0 && &o.pos == place)
                .max_by(|a, b| a.wall.total_cmp(&b.wall));
            println!(
                "  sample {count} at {:7.3} s, frame {}: time {time:.4}, {place:?}, sent {:?} ms before",
                at(s.wall),
                s.frame,
                sent.map(|o| s.wall - o.wall),
            );
        }
        let Some(o) = sent.and_then(|sent| {
            let frame = sent.frame + s.frame - came.0;
            own.binary_search_by_key(&frame, |o| o.frame)
                .ok()
                .map(|i| &own[i])
        }) else {
            continue;
        };
        let apart = length(s.pos.iter().zip(&o.pos).map(|(a, b)| a - b));
        match largest.last_mut().filter(|l| l.0 == s.label) {
            Some((_, frames, most)) => {
                *frames += 1;
                *most = most.max(apart);
            }
            None => largest.push((s.label.clone(), 1, apart)),
        }
        // The launch five times a second, the rest once.
        let every = if s.label == "launch" { 200.0 } else { 1000.0 };
        if last.0 == s.label && s.wall - last.1 < every {
            continue;
        }
        last = (s.label.clone(), s.wall);
        println!(
            "  {} {:7.2} s: {apart:8.2} m apart; seen {:?} at {:.1} m/s, {:?}; own {:?} at {:.1} m/s, {:?}{}",
            s.label,
            at(s.wall),
            s.pos,
            s.speed,
            s.health,
            o.pos,
            o.speed,
            o.health,
            if o.launching { ", launching" } else { "" },
        );
    }
    println!("  the most apart (label, frames, m): {largest:?}");
    // The frame rate of each part, which the runner gives.
    for (name, lines) in [(watcher.name, &watched), (flown.name, &flew)] {
        let mut rates: Vec<(&str, usize, f64, f64)> = Vec::new();
        for line in lines.iter().filter(|l| field(l, "rec") == Some("players")) {
            let label = field(line, "label").unwrap_or_default();
            let now = wall(line);
            match rates.last_mut().filter(|r| r.0 == label) {
                Some(r) => {
                    r.1 += 1;
                    r.3 = now;
                }
                None => rates.push((label, 0, now, now)),
            }
        }
        let shown: Vec<String> = rates
            .iter()
            .filter(|r| r.3 > r.2)
            .map(|r| {
                #[allow(clippy::cast_precision_loss)]
                let frames = r.1 as f64;
                format!("{} {:.0}", r.0, frames * 1000.0 / (r.3 - r.2))
            })
            .collect();
        println!("  {name}'s frames a second: {}", shown.join(", "));
    }
}

#[test]
fn two_real_clients_play_on_the_server() {
    let Some(bin) = std::env::var_os("OUTPOST_G62").map(PathBuf::from) else {
        println!("OUTPOST_G62 is not set: Gate G6.2's session was not run");
        return;
    };
    let out = std::env::var_os("OUTPOST_G62_OUT").map_or_else(
        || std::env::temp_dir().join(format!("outpost-g62-{}", std::process::id())),
        PathBuf::from,
    );
    std::fs::create_dir_all(&out).unwrap();
    let install = install_dir(&out);
    let mut server = Server::start(&bin.join("OutpostServer.exe"), &install, &out);
    let address = server.wait_for("Listening on ");
    server.wait_for("Server running, ready for log in.");

    let exe = bin.join("OutpostFrontier.exe");
    std::fs::create_dir_all(out.join("meet")).unwrap();
    let [ann, bob] = sessions();
    let mut ann = Client::start(&exe, &install, &out, &address, ("Ann", &ann));
    std::thread::sleep(Duration::from_secs(5));
    let mut bob = Client::start(&exe, &install, &out, &address, ("Bob", &bob));
    ann.end();
    bob.end();
    server.quit();
    println!("--- the server\n{}", server.log.join("\n"));

    report(&ann);
    report(&bob);
    compare_ships(&ann, &bob);
    compare_ships(&bob, &ann);
}
