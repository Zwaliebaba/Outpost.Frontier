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

/// A player's session: from the main menu to a new character in its base,
/// then into space, where both record what they see, and out again. A line
/// that waits for a screen gives up after its frames, so that every script
/// ends.
fn script(name: &str) -> String {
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
clickat ButtonControl1
wait 150
dump cityscape
clickat RoomControl2
waitscreen client 2 1800
players space 1500
wait 30
dump space-30
wait 270
dump space-300
contactview space-300
wait 600
dump space-900
wait 600
dump space-1500
quit
"
    )
}

struct Client {
    name: &'static str,
    program: Program,
    out: PathBuf,
}

impl Client {
    fn start(exe: &Path, install: &Path, out: &Path, server: &str, name: &'static str) -> Self {
        let dir = out.join(name);
        std::fs::create_dir_all(dir.join("user")).unwrap();
        // The low-machine warning is a dialog of its own.
        std::fs::write(
            dir.join("user").join("PerfOptions.ini"),
            "[PerfVersion]\nversion=5\nSkipMachineWarnings=TRUE\n",
        )
        .unwrap();
        let script_path = dir.join("script.txt");
        std::fs::write(&script_path, script(name)).unwrap();
        let log = std::fs::File::create(dir.join("stdout.txt")).unwrap();
        let errors = std::fs::File::create(dir.join("stderr.txt")).unwrap();
        let child = Command::new(exe)
            .arg(format!("+S{server}"))
            .arg("+oracle")
            .arg(&script_path)
            .arg(dir.join("run"))
            .current_dir(install)
            .env("OUTPOST_ORACLE_USER_DIR", dir.join("user"))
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

fn wall(line: &str) -> f64 {
    let bits = field(line, "wall").and_then(|w| u64::from_str_radix(w, 16).ok());
    f64::from_bits(bits.unwrap_or(0))
}

/// What a client recorded, in short: its screens, the lines that failed and
/// its frame rate over the flight.
fn report(client: &Client) {
    let session = client.records("session.jsonl");
    println!("--- {}: screens and failed lines", client.name);
    for line in &session {
        let failed = field(line, "ok") == Some("false") || field(line, "result") == Some("timeout");
        if field(line, "rec") == Some("screen") || failed {
            println!("  {line}");
        }
    }
    let ai = client.records("ai.jsonl");
    let players: Vec<&String> = ai
        .iter()
        .filter(|l| field(l, "rec") == Some("players") && field(l, "label") == Some("space"))
        .collect();
    if let (Some(first), Some(last)) = (players.first(), players.last()) {
        let seconds = (wall(last) - wall(first)) / 1000.0;
        println!(
            "  {} frames in space in {seconds:.1} s; first {first}; last {last}",
            players.len()
        );
    }
}

/// How `watcher` sees the ship of `flown`, beside what `flown` says of it at
/// the nearest time: the largest and the last distance.
fn compare_ships(watcher: &Client, flown: &Client) {
    let ships = |client: &Client| -> Vec<String> {
        client
            .records("ai.jsonl")
            .into_iter()
            .filter(|l| field(l, "rec") == Some("playership"))
            .collect()
    };
    let (seen, own) = (ships(watcher), ships(flown));
    // The player's own ship is the one its records have from the first.
    let Some(id) = own.first().and_then(|l| field(l, "id")).map(str::to_owned) else {
        println!("{} recorded no ship", flown.name);
        return;
    };
    let of = |lines: &[String]| -> Vec<(f64, Vec<f32>)> {
        lines
            .iter()
            .filter(|l| field(l, "id") == Some(&id))
            .map(|l| (wall(l), floats(l, "pos")))
            .collect()
    };
    let (seen, own) = (of(&seen), of(&own));
    let mut largest = 0.0_f32;
    let mut last = None;
    for (time, at) in &seen {
        let nearest = own
            .iter()
            .min_by(|a, b| (a.0 - time).abs().total_cmp(&(b.0 - time).abs()));
        let Some((own_time, own_at)) = nearest.filter(|n| (n.0 - time).abs() < 50.0) else {
            continue;
        };
        let apart = at
            .iter()
            .zip(own_at)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>()
            .sqrt();
        largest = largest.max(apart);
        last = Some((apart, time - own_time));
    }
    println!(
        "{} sees {}'s ship {id} in {} frames ({} of its own): at most {largest} m apart, last {last:?}",
        watcher.name,
        flown.name,
        seen.len(),
        own.len(),
    );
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
    let mut ann = Client::start(&exe, &install, &out, &address, "Ann");
    std::thread::sleep(Duration::from_secs(5));
    let mut bob = Client::start(&exe, &install, &out, &address, "Bob");
    ann.end();
    bob.end();
    server.quit();
    println!("--- the server\n{}", server.log.join("\n"));

    for client in [&ann, &bob] {
        report(client);
    }
    compare_ships(&ann, &bob);
    compare_ships(&bob, &ann);
}
