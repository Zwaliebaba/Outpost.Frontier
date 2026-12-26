//! The multiplayer soak (P6.6, decision O65 (4); Gate G6.3's client half):
//! two real `OutpostFrontier.exe` play for an hour on a real
//! `OutpostServer.exe`, with the traffic and the pirates a player's server
//! has. Both go through [`soak.txt`]'s minute of commands over and over; one
//! writes in the chat now and then, the other docks and launches again.
//!
//! Every ten seconds the test reads what memory each of the three programs
//! has for itself (its private bytes) and prints what they did after the
//! warm-up. The growth is that of the highest value of every five minutes,
//! since a client in a base has far less than one in space. No limit is set
//! on either yet: that is the owner's to decide.
//!
//! Windows only, with a desktop. `OUTPOST_MP_SOAK` names the folder of the
//! executables with the text catalogs beside them, `OUTPOST_MP_SOAK_OUT` the
//! folder to write to and `OUTPOST_MP_SOAK_MINUTES` the length (60 without
//! it).
//!
//! Three more ask what a docking leaves in a client's memory, and are left
//! out in the soak the limits are for: `OUTPOST_MP_SOAK_DOCK_MINUTES` is how
//! often a client docks (5 without it), `OUTPOST_MP_SOAK_BOTH` (`true`) lets
//! Ann do all that Bob does and Bob all that Ann does, and
//! `OUTPOST_MP_SOAK_SEGMENT` (`Ann` or `Bob`) names the client that runs as
//! `OutpostFrontierSegment.exe`, the workflow's copy whose manifest asks for
//! Windows' segment heap.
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

/// The cycles between two lines of chat, and between two dockings unless
/// the run says otherwise.
const CHAT_EVERY: u32 = 5;
const DOCK_EVERY: u32 = 5;

/// The first minutes, which are not judged: the loads and the caches.
const WARM_UP: f64 = 10.0;

/// The minutes whose highest value counts for the growth.
const CREST: f64 = 5.0;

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

/// What a run plays.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan {
    /// The cycles of a minute after the launch.
    minutes: u32,
    /// The cycles between two dockings.
    dock_every: u32,
    /// Both clients chat and dock; else Ann chats and Bob docks.
    both: bool,
}

impl Plan {
    /// The plan of the soak's variables, read by `var`.
    fn read(var: impl Fn(&str) -> Option<String>) -> Self {
        let number = |name, default| {
            let given = var(name).filter(|v| !v.is_empty());
            given.map_or(default, |v| v.parse().unwrap_or_else(|_| panic!("{name}")))
        };
        let dock_every = number("OUTPOST_MP_SOAK_DOCK_MINUTES", DOCK_EVERY);
        assert!(dock_every > 0, "OUTPOST_MP_SOAK_DOCK_MINUTES");
        Self {
            minutes: number("OUTPOST_MP_SOAK_MINUTES", 60),
            dock_every,
            both: var("OUTPOST_MP_SOAK_BOTH").as_deref() == Some("true"),
        }
    }

    /// A client's script.
    fn script(self, name: &str) -> String {
        let cycle = &cycle(SOAK);
        let hello = typed("still here");
        let mut out = format!("{}{STOP}wait 90\ndump space\n", opening(name));
        for minute in 1..=self.minutes {
            out += cycle;
            if minute % CHAT_EVERY == 0 && (self.both || name == "Ann") {
                // To the system, as the chat window opens.
                let _ = write!(out, "command USER_CHAT\nwait 10\n{hello}key 13\nwait 30\n");
            }
            if minute % self.dock_every == 0 && (self.both || name == "Bob") {
                let _ = write!(
                    out,
                    "{DOCK}waitscreen client 3 5400\nwait 300\n{FROM_THE_DOCK}{LAUNCH}{STOP}"
                );
            }
        }
        out + LEAVE
    }

    /// The longest a client may take: a docking takes about a minute, and
    /// half an hour more is for slow frames.
    fn longest(self) -> Duration {
        let dockings = self.minutes / self.dock_every;
        Duration::from_secs(u64::from(self.minutes + 2 * dockings + 30) * 60)
    }

    /// The minute up to which a program's samples are judged: the cycles'
    /// length, as the clients' ends are not judged. Where both dock often
    /// the scripts are much longer, and the last minutes are left out.
    fn until(self, samples: &[(f64, f64)]) -> f64 {
        if self.both {
            samples.last().map_or(0.0, |s| s.0 - 3.0)
        } else {
            f64::from(self.minutes)
        }
    }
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
fn figures(samples: &[(f64, f64)], from: f64, to: f64) -> Option<Figures> {
    let part: Vec<_> = samples
        .iter()
        .copied()
        .filter(|s| (from..to).contains(&s.0))
        .collect();
    Some(Figures {
        samples: part.len(),
        first: part.first()?.1,
        last: part.last()?.1,
        peak: part.iter().map(|s| s.1).fold(0.0, f64::max),
        slope: slope(&part),
    })
}

/// The least squares' slope.
#[allow(clippy::cast_precision_loss)]
fn slope(part: &[(f64, f64)]) -> f64 {
    let n = part.len() as f64;
    let (at, of) = (
        part.iter().map(|s| s.0).sum::<f64>() / n,
        part.iter().map(|s| s.1).sum::<f64>() / n,
    );
    let across: f64 = part.iter().map(|s| (s.0 - at) * (s.0 - at)).sum();
    let along: f64 = part.iter().map(|s| (s.0 - at) * (s.1 - of)).sum();
    along / across
}

/// The highest sample of every whole [`CREST`] from minute `from` to `to`,
/// at the window's middle.
fn crests(samples: &[(f64, f64)], from: f64, to: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut start = from;
    while start + CREST <= to {
        if let Some(f) = figures(samples, start, start + CREST) {
            out.push((start + CREST / 2.0, f.peak));
        }
        start += CREST;
    }
    out
}

/// How many textures of each kind a client has more (or fewer) from its
/// frame `from` to `to`, from its `tex` lines.
fn kept_textures(lines: &[String], from: f64, to: f64) -> Vec<(i32, String)> {
    let mut kept: BTreeMap<String, i32> = BTreeMap::new();
    for line in lines {
        let frame = field(line, "frame").and_then(|f| f.parse::<f64>().ok());
        if !frame.is_some_and(|f| (from..to).contains(&f)) {
            continue;
        }
        for (key, by) in [("added", 1), ("gone", -1)] {
            let list = field(line, key).unwrap_or_default();
            for kind in list.trim_matches(['[', ']']).split(',') {
                let kind = kind.trim_matches('"');
                if !kind.is_empty() {
                    *kept.entry(kind.to_owned()).or_default() += by;
                }
            }
        }
    }
    let mut out: Vec<_> = kept.into_iter().map(|(kind, n)| (n, kind)).collect();
    out.retain(|(n, _)| *n != 0);
    out.sort_by_key(|(n, _)| -n);
    out
}

/// How fast a client's memory rises in one state, from its `mem` lines
/// (`game_app::oracle::memory`) of the frames `from` to `to`: MiB an hour of
/// the private bytes, what is allocated in the heap, what the heap holds
/// free, what the process has beside the heap, and the run's own lines.
fn rates(lines: &[String], state: &str, from: f64, to: f64) -> Option<(usize, [f64; 5])> {
    let rows: Vec<(f64, [f64; 5])> = lines
        .iter()
        .filter(|line| field(line, "state") == Some(state))
        .filter_map(|line| {
            let of = |key| field(line, key)?.parse::<f64>().ok();
            let mib = |key| Some(of(key)? / MIB);
            let (all, used, heap) = (mib("private")?, mib("heap")?, mib("heap_committed")?);
            let row = [all, used, heap - used, all - heap, mib("held")?];
            Some((of("frame")?, row))
        })
        .filter(|(frame, _)| (from..to).contains(frame))
        .collect();
    let part = |n: usize| -> Vec<_> { rows.iter().map(|(f, r)| (f / 108_000.0, r[n])).collect() };
    (rows.len() > 2).then(|| (rows.len(), [0, 1, 2, 3, 4].map(|n| slope(&part(n)))))
}

/// What splits a client's rise between its owners: the `mem` lines of its
/// run (`game_app::oracle::memory`), one a minute.
fn split(client: &Client) {
    println!(
        "--- {}: frame, then MiB private, heap, the system's for the heap, held, \
         buffers, model textures; pipelines, live textures, live buffers, model textures, \
         textures made, font pages, those in use, state, names, instances, numbered buffers, \
         animations, sounds, effects",
        client.name
    );
    for line in client.records("memory.jsonl").iter().step_by(6) {
        let of = |key| field(line, key).and_then(|v| v.parse::<f64>().ok());
        let mib = |key| of(key).unwrap_or(f64::NAN) / MIB;
        let count = |key| of(key).unwrap_or(f64::NAN);
        println!(
            "{:7} {:7.1} {:7.1} {:7.1} {:5.2} {:7.2} {:7.2} {:4} {:5} {:6} {:5} {:6} {:4} {:4} \
             {:2} {:4} {:5} {:4} {:4} {:4} {:4}",
            count("frame"),
            mib("private"),
            mib("heap"),
            mib("heap_committed"),
            mib("held"),
            mib("live_buffer_bytes"),
            mib("model_texture_bytes"),
            count("pipelines"),
            count("live_textures"),
            count("live_buffers"),
            count("model_textures"),
            count("textures"),
            count("font_pages"),
            count("font_pages_used"),
            count("state"),
            count("names"),
            count("instances"),
            count("numbered_buffers"),
            count("animations"),
            count("sounds"),
            count("effects"),
        );
    }
    let (from, to) = (WARM_UP * 1800.0, f64::INFINITY);
    let lines = client.records("memory.jsonl");
    let last = lines.last().and_then(|l| field(l, "frame")?.parse().ok());
    let middle = f64::midpoint(from, last.unwrap_or(from));
    for (part, from, to) in [
        ("all", from, to),
        ("first half", from, middle),
        ("second half", middle, to),
    ] {
        for (place, state) in [("space", "0"), ("the base", "1")] {
            if let Some((n, [all, used, free, beside, held])) = rates(&lines, state, from, to) {
                println!(
                    "{}, {part}, in {place} ({n} samples), MiB an hour: private {all:.1}, \
                     allocated in the heap {used:.1}, free in the heap {free:.1}, \
                     beside the heap {beside:.1}, the run's own lines {held:.1}",
                    client.name
                );
            }
        }
    }
    let kept = kept_textures(&client.records("textures.jsonl"), from, to);
    println!("textures kept since the warm-up: {kept:?}");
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
    let plan = |vars: &[(&str, &str)]| {
        Plan::read(|name| {
            let of = vars.iter().find(|v| v.0 == name)?;
            Some(of.1.to_owned())
        })
    };
    // The workflow hands an input that was not given as an empty string.
    let plain = plan(&[("OUTPOST_MP_SOAK_DOCK_MINUTES", "")]);
    assert_eq!(
        (plain.minutes, plain.dock_every, plain.both),
        (60, 5, false)
    );
    assert_eq!(plain.longest(), Duration::from_secs(114 * 60));
    let counted = |plan: Plan| {
        ["Ann", "Bob"].map(|name| {
            let script = plan.script(name);
            assert_eq!(script.matches("\ncommand USER_NAV_MAP\n").count(), 20);
            assert!(!script.contains('\r') && script.ends_with("quit\n"));
            let of = |line| script.matches(line).count();
            (
                of("command USER_CHAT\n"),
                of("command USER_MANEUVER_DOCK\n"),
            )
        })
    };
    let short = plan(&[("OUTPOST_MP_SOAK_MINUTES", "20")]);
    assert_eq!(counted(short), [(4, 0), (0, 4)]);
    assert_eq!(short.until(&[(0.0, 1.0), (31.0, 1.0)]), 20.0);
    let often = plan(&[
        ("OUTPOST_MP_SOAK_MINUTES", "20"),
        ("OUTPOST_MP_SOAK_DOCK_MINUTES", "2"),
        ("OUTPOST_MP_SOAK_BOTH", "true"),
    ]);
    assert_eq!(counted(often), [(4, 10), (4, 10)]);
    assert_eq!(often.until(&[(0.0, 1.0), (31.0, 1.0)]), 28.0);
    assert_eq!(often.script("Ann").len(), often.script("Bob").len());
}

#[test]
fn a_states_rise_is_split_an_hour() {
    let lines: Vec<String> = (0..10)
        .map(|n: u32| {
            let (hour, state) = (f64::from(n) / 10.0, u32::from(n % 3 == 2));
            let mib = |of: f64| (of * MIB).round();
            format!(
                "{{\"frame\":{},\"private\":{},\"heap\":{},\"heap_committed\":{},\"held\":{},\"state\":{state}}}",
                n * 10_800,
                mib(500.0 + 20.0 * hour),
                mib(300.0 + 5.0 * hour),
                mib(400.0 + 15.0 * hour),
                mib(3.0 * hour)
            )
        })
        .collect();
    let (n, of) = rates(&lines, "0", 0.0, f64::INFINITY).expect("space");
    assert_eq!(n, 7);
    for (rate, expected) in of.iter().zip([20.0, 5.0, 10.0, 5.0, 3.0]) {
        assert!((rate - expected).abs() < 1e-3, "{of:?}");
    }
    assert_eq!(rates(&lines, "1", 50_000.0, f64::INFINITY), None);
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
    // A stay in the base, with far less, does not count.
    let docks: Vec<_> = (0..40)
        .map(|n| {
            let minute = f64::from(n);
            let base = if n % 5 == 3 { 130.0 } else { 0.0 };
            (minute, 500.0 + 0.5 * minute - base)
        })
        .collect();
    let crests = crests(&docks, 10.0, 40.0);
    assert_eq!((crests.len(), crests[0]), (6, (12.5, 507.0)));
    assert!((slope(&crests) - 0.5).abs() < 1e-9);
    let tex = [
        r#"{"frame":10,"rec":"tex","live":1,"added":["8x8/21/4"],"removed":0,"gone":[]}"#,
        r#"{"frame":30,"rec":"tex","live":3,"added":["8x8/21/4","9x9/21/1"],"removed":0,"gone":[]}"#,
        r#"{"frame":40,"rec":"tex","live":2,"added":[],"removed":1,"gone":["9x9/21/1"]}"#,
    ]
    .map(str::to_owned);
    assert_eq!(kept_textures(&tex, 20.0, 50.0), [(1, "8x8/21/4".into())]);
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
    let plan = Plan::read(|name| std::env::var(name).ok());
    let segment = std::env::var("OUTPOST_MP_SOAK_SEGMENT").unwrap_or_default();
    println!("{plan:?}, the segment heap: {segment:?}");
    std::fs::create_dir_all(&out).unwrap();
    let install = install_dir(&out, true);
    let mut server = Server::start(&bin.join("OutpostServer.exe"), &install, &out);
    let address = server.wait_for("Listening on ");
    server.wait_for("Server running, ready for log in.");
    let start = |name| {
        let exe = if segment == name {
            "OutpostFrontierSegment.exe"
        } else {
            "OutpostFrontier.exe"
        };
        let script = plan.script(name);
        Client::start(&bin.join(exe), &install, &out, &address, (name, &script))
    };
    let mut ann = start("Ann");
    std::thread::sleep(Duration::from_secs(5));
    let mut bob = start("Bob");

    // Ann stays in space, Bob docks and launches, unless both do both.
    let programs = [
        ("the server", server.id()),
        ("Ann", ann.id()),
        ("Bob", bob.id()),
    ];
    let memory = out.join("memory.csv");
    let sampler = Sampler::start(&programs.map(|p| p.1), &memory);
    ann.end_within(plan.longest());
    bob.end_within(plan.longest());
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
    for (name, id) in programs {
        let all = &of[&id];
        let until = plan.until(all);
        for tenth in 0..=u32::try_from(plan.longest().as_secs() / 600).unwrap() {
            let from = f64::from(tenth) * 10.0;
            if let Some(f) = figures(all, from, from + 10.0) {
                println!("{name}, minutes {from:.0} to {:.0}: {f:.2?}", from + 10.0);
            }
        }
        let f = figures(all, WARM_UP, until).expect("samples after the warm-up");
        let crests = crests(all, WARM_UP, until);
        let growth = slope(&crests);
        println!(
            "{name}: {:.1} -> {:.1} MiB, peak {:.1}, growth {growth:.3} MiB a minute \
             (over all {} samples {:.3}); the highest of every five minutes: {:.1?}",
            f.first,
            f.last,
            f.peak,
            f.samples,
            f.slope,
            crests.iter().map(|c| c.1).collect::<Vec<_>>()
        );
    }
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
