//! The multiplayer soak (P6.6, decision O65 (4); Gate G6.3's client half):
//! two real `OutpostFrontier.exe` play for an hour on a real
//! `OutpostServer.exe`, with the traffic and the pirates a player's server
//! has. Both go through [`soak.txt`]'s minute of commands over and over; one
//! writes in the chat now and then, the other docks and launches again.
//!
//! Every ten seconds the test reads what memory each of the three programs
//! has for itself (its private bytes). After the warm-up they must stay
//! under a ceiling and must not grow faster than a limit.
//!
//! Windows only, with a desktop. `OUTPOST_MP_SOAK` names the folder of the
//! executables with the text catalogs beside them, `OUTPOST_MP_SOAK_OUT` the
//! folder to write to and `OUTPOST_MP_SOAK_MINUTES` the length (60 without
//! it).
//!
//! [`soak.txt`]: ../../../CppSource/OutpostFrontier/oracle/soak.txt

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

#[path = "support/real_clients.rs"]
mod real_clients;
use real_clients::{
    Client, DOCK, FROM_THE_DOCK, LAUNCH, LEAVE, Server, field, install_dir, opening, typed,
};

/// The single-player soak's script, whose cycle this one repeats.
const SOAK: &str = include_str!("../../../CppSource/OutpostFrontier/oracle/soak.txt");

/// The cycles between two lines of chat, and between two dockings.
const CHAT_EVERY: u32 = 5;
const DOCK_EVERY: u32 = 5;

/// The first minutes, which are not judged: the loads and the caches.
const WARM_UP: f64 = 10.0;

/// The private bytes' ceiling and their slope's limit, for each program, in
/// MiB and MiB a minute. First values that catch a gross leak only; the
/// measured hour's figures go to the owner for the ones that replace them.
const CEILING: f64 = 1024.0;
const SLOPE: f64 = 16.0;

const MIB: f64 = 1_048_576.0;

/// The ship stops after a launch, near the ring.
const STOP: &str = "wait 210
command USER_DEC_THROTTLE down
wait 60
command USER_DEC_THROTTLE up
";

/// The first cycle of `soak`, whose lines end as the checkout made them.
fn cycle(soak: &str) -> String {
    let lines = soak.lines().skip_while(|l| *l != "# cycle").skip(1);
    let lines: Vec<&str> = lines.take_while(|l| *l != "# cycle").collect();
    assert!(lines.len() > 40, "soak.txt's cycle: {lines:?}");
    lines.join("\n") + "\n"
}

/// Both scripts: `minutes` cycles of a minute after the launch.
fn scripts(minutes: u32) -> [String; 2] {
    let cycle = &cycle(SOAK);
    let hello = typed("still here");
    let start = |name| format!("{}{STOP}wait 90\ndump space\n", opening(name));
    let (mut ann, mut bob) = (start("Ann"), start("Bob"));
    for minute in 1..=minutes {
        ann += cycle;
        bob += cycle;
        if minute % CHAT_EVERY == 0 {
            // To the system, as the chat window opens.
            let _ = write!(ann, "command USER_CHAT\nwait 10\n{hello}key 13\nwait 30\n");
        }
        if minute % DOCK_EVERY == 0 {
            let _ = write!(
                bob,
                "{DOCK}waitscreen client 3 5400\nwait 300\n{FROM_THE_DOCK}{LAUNCH}{STOP}"
            );
        }
    }
    [ann + LEAVE, bob + LEAVE]
}

/// The program that samples the others, which ends with the test.
struct Sampler(Child);

impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Sampler {
    /// Every ten seconds a line `milliseconds,program,private bytes,threads,
    /// handles` for each of the programs that still runs.
    fn start(programs: &[u32], to: &Path) -> Self {
        let ids: Vec<String> = programs.iter().map(u32::to_string).collect();
        let script = format!(
            "while ($true) {{ $t = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds(); \
             foreach ($p in Get-Process -Id {} -ErrorAction SilentlyContinue) \
             {{ \"$t,$($p.Id),$($p.PrivateMemorySize64),$($p.Threads.Count),$($p.HandleCount)\" }}; \
             Start-Sleep -Seconds 10 }}",
            ids.join(",")
        );
        let child = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdout(std::fs::File::create(to).unwrap())
            .spawn()
            .expect("the sampler starts");
        Self(child)
    }
}

/// What a program's memory did after the warm-up, in MiB.
#[derive(Debug, PartialEq)]
struct Figures {
    samples: usize,
    first: f64,
    last: f64,
    peak: f64,
    /// The least squares' slope, MiB a minute.
    slope: f64,
}

/// Each program's samples, as minutes since the first and MiB.
fn samples(text: &str) -> BTreeMap<u32, Vec<(f64, f64)>> {
    let mut out: BTreeMap<u32, Vec<(f64, f64)>> = BTreeMap::new();
    let mut start = None;
    for line in text.lines() {
        let mut parts = line.trim().split(',');
        let mut number = || parts.next()?.parse::<f64>().ok();
        let (Some(at), Some(id), Some(bytes)) = (number(), number(), number()) else {
            continue;
        };
        let start = *start.get_or_insert(at);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let of = out.entry(id as u32).or_default();
        of.push(((at - start) / 60_000.0, bytes / MIB));
    }
    out
}

/// The figures of the samples from minute `from` to `to`.
#[allow(clippy::cast_precision_loss)]
fn figures(samples: &[(f64, f64)], from: f64, to: f64) -> Option<Figures> {
    let part: Vec<_> = samples
        .iter()
        .filter(|s| (from..to).contains(&s.0))
        .collect();
    let n = part.len() as f64;
    let (at, of) = (
        part.iter().map(|s| s.0).sum::<f64>() / n,
        part.iter().map(|s| s.1).sum::<f64>() / n,
    );
    let across: f64 = part.iter().map(|s| (s.0 - at) * (s.0 - at)).sum();
    let along: f64 = part.iter().map(|s| (s.0 - at) * (s.1 - of)).sum();
    Some(Figures {
        samples: part.len(),
        first: part.first()?.1,
        last: part.last()?.1,
        peak: part.iter().map(|s| s.1).fold(0.0, f64::max),
        slope: along / across,
    })
}

/// What splits a client's rise between its owners: the `mem` lines of its
/// run (`game_app::oracle::memory`), one a minute.
fn split(client: &Client) {
    println!(
        "--- {}: frame, then MiB private, held, buffers, model textures; \
         pipelines, live textures, live buffers, model textures, textures made",
        client.name
    );
    for line in client.records("memory.jsonl").iter().step_by(6) {
        let of = |key| field(line, key).and_then(|v| v.parse::<f64>().ok());
        let mib = |key| of(key).unwrap_or(f64::NAN) / MIB;
        let count = |key| of(key).unwrap_or(f64::NAN);
        println!(
            "{:7} {:7.1} {:5.2} {:7.2} {:7.2} {:4} {:5} {:6} {:5} {:6}",
            count("frame"),
            mib("private"),
            mib("held"),
            mib("live_buffer_bytes"),
            mib("model_texture_bytes"),
            count("pipelines"),
            count("live_textures"),
            count("live_buffers"),
            count("model_textures"),
            count("textures"),
        );
    }
}

/// A log's lines, the numbers in them left out, and how often each comes.
fn lines(log: &str) -> Vec<(usize, String)> {
    let mut counted: BTreeMap<String, usize> = BTreeMap::new();
    for line in log.lines().filter(|l| !l.trim().is_empty()) {
        let mut plain = String::new();
        for c in line.chars() {
            if !c.is_ascii_digit() {
                plain.push(c);
            } else if !plain.ends_with('#') {
                plain.push('#');
            }
        }
        *counted.entry(plain).or_default() += 1;
    }
    let mut out: Vec<(usize, String)> = counted.into_iter().map(|(l, n)| (n, l)).collect();
    out.sort_by(|a, b| b.cmp(a));
    out
}

#[test]
fn the_scripts_repeat_the_soaks_cycle() {
    let unix = SOAK.replace("\r\n", "\n");
    assert_eq!(cycle(&unix), cycle(&unix.replace('\n', "\r\n")));
    let [ann, bob] = scripts(20);
    for script in [&ann, &bob] {
        assert_eq!(script.matches("\ncommand USER_NAV_MAP\n").count(), 20);
        assert!(!script.contains('\r') && script.ends_with("quit\n"));
    }
    assert_eq!(ann.matches("command USER_CHAT\n").count(), 4);
    assert_eq!(bob.matches("command USER_MANEUVER_DOCK\n").count(), 4);
}

#[test]
fn the_figures_and_the_lines_are_counted() {
    let mut text = String::from("noise\n");
    for minute in 0..20 {
        let bytes = 104_857_600 + minute * 2_097_152;
        let _ = write!(
            text,
            "{},7,{bytes}\r\n{},9,1048576\r\n",
            minute * 60_000,
            minute * 60_000
        );
    }
    let of = samples(&text);
    let grown = figures(&of[&7], 10.0, 20.0).unwrap();
    assert_eq!((grown.samples, grown.first, grown.last), (10, 120.0, 138.0));
    assert!((grown.slope - 2.0).abs() < 1e-9, "{grown:?}");
    assert_eq!(figures(&of[&9], 10.0, 20.0).unwrap().slope, 0.0);
    assert_eq!(figures(&of[&9], 30.0, 40.0), None);
    assert_eq!(
        lines("ship 12 of 340\n\nend\nship 5 of 6\n"),
        [(2, "ship # of #".to_owned()), (1, "end".to_owned())]
    );
}

#[test]
fn two_clients_play_for_an_hour_on_a_server() {
    let Some(bin) = std::env::var_os("OUTPOST_MP_SOAK").map(PathBuf::from) else {
        println!("OUTPOST_MP_SOAK is not set: the multiplayer soak was not run");
        return;
    };
    let out = std::env::var_os("OUTPOST_MP_SOAK_OUT").map(PathBuf::from);
    let out = out.expect("OUTPOST_MP_SOAK_OUT");
    let minutes = std::env::var("OUTPOST_MP_SOAK_MINUTES").ok();
    let minutes: u32 = minutes.map_or(60, |m| m.parse().expect("the minutes"));
    std::fs::create_dir_all(&out).unwrap();
    let install = install_dir(&out, true);
    let mut server = Server::start(&bin.join("OutpostServer.exe"), &install, &out);
    let address = server.wait_for("Listening on ");
    server.wait_for("Server running, ready for log in.");
    let exe = bin.join("OutpostFrontier.exe");
    let [ann, bob] = scripts(minutes);
    let mut ann = Client::start(&exe, &install, &out, &address, ("Ann", &ann));
    std::thread::sleep(Duration::from_secs(5));
    let mut bob = Client::start(&exe, &install, &out, &address, ("Bob", &bob));

    let programs = [
        ("the server", server.id()),
        ("Ann", ann.id()),
        ("Bob", bob.id()),
    ];
    let memory = out.join("memory.csv");
    let sampler = Sampler::start(&programs.map(|p| p.1), &memory);
    // Half an hour more than the scripts, for slow frames.
    let wait = Duration::from_secs(u64::from(minutes + 30) * 60);
    ann.end_within(wait);
    bob.end_within(wait);
    drop(sampler);
    server.quit();

    println!("--- the server\n{}", server.log.join("\n"));
    for client in [&ann, &bob] {
        println!("--- {}'s log", client.name);
        for (count, line) in lines(&client.user_file("FLSpew.txt")) {
            println!("{count:7} {line}");
        }
        split(client);
    }
    let text = std::fs::read_to_string(&memory).unwrap();
    println!("--- samples: milliseconds, program, bytes, threads, handles");
    // All three, every five minutes.
    for (n, line) in text.lines().enumerate() {
        if (n / programs.len()).is_multiple_of(30) {
            println!("{line}");
        }
    }
    let of = samples(&text);
    let mut over = Vec::new();
    for (name, id) in programs {
        let all = &of[&id];
        for tenth in 0..=(minutes / 10) {
            let from = f64::from(tenth) * 10.0;
            if let Some(f) = figures(all, from, from + 10.0) {
                println!("{name}, minutes {from:.0} to {:.0}: {f:.2?}", from + 10.0);
            }
        }
        // The scripts' length: the clients' ends are not judged.
        let f = figures(all, WARM_UP, f64::from(minutes)).expect("samples after the warm-up");
        println!(
            "{name}: {:.1} -> {:.1} MiB, peak {:.1} of {CEILING}, slope {:.3} of {SLOPE} MiB a minute, {} samples",
            f.first, f.last, f.peak, f.slope, f.samples
        );
        if f.peak > CEILING || f.slope > SLOPE {
            over.push(format!("{name}: {f:?}"));
        }
    }
    assert!(over.is_empty(), "{over:#?}");
    let failed: Vec<String> = [&ann, &bob]
        .iter()
        .flat_map(|c| c.records("session.jsonl"))
        .filter(|l| l.contains("\"ok\":false") || l.contains("\"result\":\"timeout\""))
        .collect();
    assert!(
        failed.is_empty(),
        "{} lines: {:#?}",
        failed.len(),
        &failed[..failed.len().min(40)]
    );
}
