//! Gate G6.2: two real clients, `OutpostFrontier.exe`, on one
//! `OutpostServer.exe`, driven by oracle scripts. The test starts the three
//! programs, waits for them to end and reads what they recorded.
//!
//! The session runs on Windows only, with a desktop, and only when `OUTPOST_G62` names
//! the folder of the two executables (its CI job does); otherwise it prints a
//! notice. `OUTPOST_G62_OUT` is where the records and pictures go.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[path = "support/real_clients.rs"]
mod real_clients;
use real_clients::{
    Client, DOCK, LAUNCH, LEAVE, Server, double, field, floats, install_dir, opening, typed, wall,
};

/// How long Ann fires at Bob, in thirtieths of a second, both guns as fast
/// as they load: his shield, which fills again meanwhile, goes down after
/// about 16 s, and his hull takes the rest, about a tenth of it a second,
/// which must not destroy it.
const FIRE: u32 = 590;

/// Both players' sessions after the launch: Ann watches Bob fly, flies to
/// him, shoots his shield down and damages his hull, writes to the system
/// and to him, docks, launches again and leaves; Bob does the rest. After
/// the docking Ann first clicks while the landing still plays, which must
/// not keep her from launching. The scripts meet between the steps, because
/// their frames do not keep to one clock.
fn sessions() -> [String; 2] {
    let (hello, secret) = (typed("hello"), typed("secret"));
    // Ann stops before Bob looks at her ship: that sends updates, after which
    // he has it where it is. He came while she was flying (see BOUNDS).
    // Her shots go to Bob's ship, her target: straight ahead of hers they
    // reach his shield but may pass beside his hull.
    let ann = format!(
        "players launch 400
wait 210
command USER_DEC_THROTTLE down
wait 60
command USER_DEC_THROTTLE up
wait 140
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
clickat ContactListIcon0
wait 40
dump target
players goto 900
command USER_MANEUVER_GOTO
wait 910
dump beside
meet fight 1200
players fight 1950
fire target {FIRE}
wait 650
dump fought
wait 1300
dump recovered
meet chat 1200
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
wait 200
clickat ButtonControl1
wait 150
clickat RoomControl2
wait 200
{LAUNCH}players again 400
wait 410
contactview again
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
players fight 1950
wait 650
dump fought
wait 1300
dump recovered
meet chat 1200
wait 200
dump chat
meet dock 900
players dock 2700
meet docked 3600
dump docked
wait 60
players again 2400
meet again 3600
contactview again
dump again
wait 400
contactview alone
dump alone
{LEAVE}"
    );
    [opening("Ann") + &ann, opening("Bob") + &bob]
}

/// What a client recorded, in short: its screens, the ships it had contacts
/// of and its chat. The lines of its script that failed or waited in vain.
fn report(client: &Client) -> Vec<String> {
    println!("--- {}: screens", client.name);
    let mut failed = Vec::new();
    for line in client.records("session.jsonl") {
        if field(&line, "ok") == Some("false") || field(&line, "result") == Some("timeout") {
            failed.push(line.clone());
        }
        if matches!(field(&line, "rec"), Some("screen" | "meet")) {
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
fn states(client: &Client) -> Vec<String> {
    let session = client.records("session.jsonl");
    let entered = session
        .iter()
        .filter(|l| field(l, "rec") == Some("screen") && field(l, "kind") == Some("client"));
    entered
        .filter_map(|l| field(l, "id").map(str::to_owned))
        .collect()
}

/// The chat lines a client got, each as the text in it.
fn chat(client: &Client) -> Vec<String> {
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

/// The client's objects but the ships, by kind, in the last frame of `label`:
/// kind, objects, different ones.
fn surroundings(client: &Client, label: &str) -> Vec<[u32; 3]> {
    let ai = client.records("ai.jsonl");
    let last = ai
        .iter()
        .rev()
        .find(|l| field(l, "rec") == Some("players") && field(l, "label") == Some(label))
        .unwrap_or_else(|| panic!("{}: no {label}", client.name));
    let counts: Vec<u32> = field(last, "counts")
        .unwrap_or_default()
        .split(['[', ']', ','])
        .filter_map(|n| n.parse().ok())
        .collect();
    let kinds = counts.as_chunks::<3>().0.iter().copied();
    kinds.filter(|c| c[0] != 1).collect()
}

/// The own ship's id: the one whose record takes no samples.
fn own_ship(client: &Client) -> String {
    let ai = client.records("ai.jsonl");
    let own = ai
        .iter()
        .find(|l| field(l, "rec") == Some("playership") && field(l, "samples").is_none());
    own.and_then(|l| field(l, "id"))
        .unwrap_or_else(|| panic!("{} recorded no ship", client.name))
        .to_owned()
}

/// Before the flight each client has the other's ship, once, and its name
/// in the contact list.
fn they_see_each_other(watcher: &Client, other: &Client) {
    let id = own_ship(other);
    let ai = watcher.records("ai.jsonl");
    let rest: Vec<&String> = ai
        .iter()
        .filter(|l| field(l, "label") == Some("rest"))
        .collect();
    for line in &rest {
        if field(line, "rec") == Some("players") {
            assert_eq!(field(line, "ships"), Some("2"), "{line}");
        }
    }
    let ship = rest
        .iter()
        .rev()
        .find(|l| field(l, "id") == Some(&id))
        .unwrap_or_else(|| panic!("{} does not see {}", watcher.name, other.name));
    assert_eq!(field(ship, "name"), Some(&*other.character()), "{ship}");
    let layout = watcher.records("layout.jsonl");
    let listed = layout.iter().any(|l| {
        field(l, "rec") == Some("contactentry")
            && field(l, "label") == Some("rest")
            && field(l, "id") == Some(&id)
    });
    assert!(listed, "{} has {} in the list", watcher.name, other.name);
}

/// The save file of a player's character on the server.
fn save_of(out: &Path, player: &Client) -> String {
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

/// The hull and shield of `flown`'s ship through the fight, on both
/// clients: when each changed.
fn health(client: &Client, id: &str) -> Vec<(f64, f32, f32)> {
    let ai = client.records("ai.jsonl");
    let mut out: Vec<(f64, f32, f32)> = Vec::new();
    for line in ai.iter().filter(|l| {
        field(l, "rec") == Some("playership")
            && field(l, "label") == Some("fight")
            && field(l, "id") == Some(id)
    }) {
        let of = |key: &str| floats(line, key).pop().unwrap_or(-1.0);
        out.push((wall(line), of("hull"), of("shield")));
    }
    out
}

/// Bob's shield goes down and is full again, on both clients (PT131); what
/// his hull lost is the same on both and in the server's save.
fn compare_health(watcher: &Client, flown: &Client, save: &str) {
    let id = own_ship(flown);
    let (seen, own) = (health(watcher, &id), health(flown, &id));
    let start = own.first().map_or(0.0, |o| o.0);
    let status = save.lines().find_map(|l| l.strip_prefix("hull_status = "));
    let effects = watcher.records("effects.jsonl");
    let bolts = effects.iter().filter(|l| field(l, "rec") == Some("bolt"));
    println!("--- {}'s bolts: {}", watcher.name, bolts.count());
    println!("--- the server's save: hull {status:?}");
    // The save leaves a whole hull out.
    let saved: f32 = status.map_or(1.0, |s| s.trim().parse().expect("a number"));
    for (name, lines) in [(watcher.name, &seen), (flown.name, &own)] {
        println!("--- {}'s ship in the fight, as {name} has it", flown.name);
        let mut last = f64::MIN;
        let mut down = false;
        for (at, hull, shield) in lines {
            if at - last >= 1000.0 || (*shield == 0.0) != down {
                (last, down) = (*at, *shield == 0.0);
                println!(
                    "  {:6.2} s: hull {hull:.4}, shield {shield:.4}",
                    (at - start) / 1000.0
                );
            }
        }
    }
    for (name, lines) in [(watcher.name, &seen), (flown.name, &own)] {
        let least = lines.iter().map(|l| l.2).fold(1.0, f32::min);
        let (_, hull, shield) = *lines.last().expect("the fight");
        assert!(least < 0.15, "{name}: the shield goes down, not to {least}");
        assert_eq!(shield, 1.0, "{name}: the shield is full again");
        assert!(hull < 0.99, "{name}: the hull takes shots, {hull}");
        assert!(
            (hull - saved).abs() < 0.001,
            "{name}: {hull}, saved {saved}"
        );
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
    /// The milliseconds the watcher has moved the ship on since.
    since: f64,
}

fn length(v: impl Iterator<Item = f32>) -> f32 {
    v.map(|c| c * c).sum::<f32>().sqrt()
}

fn number(line: &str, key: &str) -> i64 {
    field(line, key).and_then(|v| v.parse().ok()).unwrap_or(-1)
}

/// The records of the ship `id`.
fn ships_of(lines: &[String], id: &str) -> Vec<Seen> {
    lines
        .iter()
        .filter(|l| field(l, "rec") == Some("playership") && field(l, "id") == Some(id))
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
            since: double(l, "since") * 1000.0,
        })
        .collect()
}

/// How far a ship as another client shows it was away from its place, by the
/// part of the session: each frame's metres, what the way of an update is
/// worth there, and when; then how many frames of the part the other client
/// had the ship in while its owner recorded too, compared or not.
///
/// The way of an update: until it arrives, the other client flies the ship
/// on at the speed it had. The owner's client sends it in the frame after
/// the change, the other takes it in the frame after it came, so it waits
/// for a frame of each. A ship that brakes is then too far on by up to its
/// old speed times those two frames. The case that showed it is run
/// 51311458443's docking: from 80 to 18 m/s before the ring, 9.64 m off,
/// with frames of about 0.04 s and 0.09 s, worth 10 m at 80 m/s. The speed
/// is therefore the ship's greatest in the last second, the frames are the
/// longest of each client around the moment or around the ship's newest
/// update, and a ship that stood for a second gets nothing.
///
/// Do not raise this for a run that goes past it: look for the cause in the
/// port (the conductor, 2026-12-23).
type Apart = Vec<(String, Vec<(f32, f32, f64)>, usize)>;

/// The most metres allowed, by the part of the session, and whether an
/// update's way comes on top: at 80 m/s a frame with a screenshot, which
/// takes a quarter of a second, is worth 20 m, and a ship at rest gets
/// nothing. A ship counts from 5 s after it appeared. Until then, and for a
/// client that comes while the ship is flying until the ship's third or
/// fourth update, the original shows it up to a kilometre off as well: it
/// takes the place the server made the ship at for a sample of its owner's
/// motion (design/reference-build.md, section 8, Gate G6.2).
const BOUNDS: [(&str, f32, bool); 7] = [
    ("rest", 5.0, true),
    ("fly", 15.0, false),
    ("flown", 5.0, false),
    ("goto", 50.0, false),
    ("fight", 0.5, false),
    ("dock", 5.0, true),
    ("again", 5.0, true),
];

/// The most metres allowed in half of a part's frames.
const USUAL: f32 = 3.0;

/// The parts of the session where the ship was too far away.
fn within_bounds(watcher: &Client, apart: &Apart) -> Vec<String> {
    let name = watcher.name;
    let mut out = Vec::new();
    for (label, bound, timed) in BOUNDS {
        let part = apart.iter().find(|a| a.0 == label);
        let (_, frames, had) = part.unwrap_or_else(|| panic!("{name}: no {label}"));
        // Fewer would mean that the comparison looks at the wrong moments.
        if frames.is_empty() || frames.len() * 2 < *had {
            out.push(format!("{name}: {label}, only {} of {had}", frames.len()));
        }
        if frames.is_empty() {
            continue;
        }
        let mut metres: Vec<f32> = frames.iter().map(|f| f.0).collect();
        metres.sort_by(f32::total_cmp);
        let half = metres[metres.len() / 2];
        // The frame that comes closest to its bound, or passes it most.
        let allowed = |f: &(f32, f32, f64)| bound + if timed { f.1 } else { 0.0 };
        let left = |f: &(f32, f32, f64)| allowed(f) - f.0;
        let worst = frames.iter().min_by(|a, b| left(a).total_cmp(&left(b)));
        let worst = worst.expect("a frame");
        println!(
            "{name}: {label} half of {} of {had} frames within {half:.2} m of {USUAL}, the worst {:.2} m of {:.2} at {:.2} s",
            metres.len(),
            worst.0,
            allowed(worst),
            worst.2,
        );
        if half >= USUAL || left(worst) <= 0.0 {
            out.push(format!("{name}: {label}, half {half} m, {worst:?}"));
        }
    }
    out
}

/// The longest frame, in seconds, that ended within 0.3 s of `wall`.
fn longest_frame(ships: &[Seen], wall: f64) -> f64 {
    let pairs = ships.windows(2).filter(|p| p[1].frame == p[0].frame + 1);
    let ended = pairs.filter(|p| (p[1].wall - wall).abs() < 300.0);
    let longest = ended.map(|p| p[1].wall - p[0].wall).fold(0.0, f64::max);
    longest / 1000.0
}

/// How long after a player who docked left space another client still has
/// the ship, in seconds. Both clients fly it into the ring for the same 3 s
/// (PT127), so it goes from both at once.
fn landing_seconds(watcher: &Client, landed: &Client) -> f64 {
    let id = own_ship(landed);
    // The frames up to the ship's first absence: it comes back with the
    // second launch.
    let of = |client: &Client| -> Vec<f64> {
        let ai = client.records("ai.jsonl");
        let docking = ai.iter().filter(|l| {
            field(l, "rec") == Some("playership")
                && field(l, "label") == Some("dock")
                && field(l, "id") == Some(&id)
        });
        let frames: Vec<(i64, f64)> = docking.map(|l| (number(l, "frame"), wall(l))).collect();
        let first = frames.first().expect("the docking").0;
        let whole = (first..).zip(&frames).take_while(|(n, f)| *n == f.0);
        whole.map(|(_, f)| f.1).collect()
    };
    let left = *of(landed).last().expect("the docking");
    let kept = (*of(watcher).last().expect("the docking") - left) / 1000.0;
    println!("{} keeps the landing ship for {kept:.2} s", watcher.name);
    kept
}

/// Where a ship was at `wall` by its owner's records, between the two
/// around it, and the later one; none where they leave a gap.
fn place_at(own: &[Seen], wall: f64) -> Option<(Vec<f32>, &Seen)> {
    let after = own.partition_point(|o| o.wall < wall);
    let (a, b) = (own.get(after.checked_sub(1)?)?, own.get(after)?);
    if b.frame != a.frame + 1 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let part = ((wall - a.wall) / (b.wall - a.wall)) as f32;
    let between = a.pos.iter().zip(&b.pos).map(|(a, b)| a + (b - a) * part);
    Some((between.collect(), b))
}

/// When each frame's newest update was sent, on the wall clock; none for the
/// place the server made the ship at.
///
/// An update carries its time on the owner's clock, which starts at each
/// launch and keeps to the wall clock (`realtime`). How far the two are
/// apart is the middle of what the updates give that name a place the
/// owner's ship had in one record only: in flight, while it recorded.
fn sent(seen: &[Seen], own: &[Seen]) -> Vec<Option<f64>> {
    let mut clocks: Vec<Vec<f64>> = vec![Vec::new()];
    let mut newest = f64::MIN;
    let mut times: Vec<Option<(usize, f64)>> = Vec::new();
    for s in seen {
        let Some((_, time, place)) = s.sample.as_ref().filter(|s| s.0 > 0) else {
            times.push(None);
            continue;
        };
        let time = time * 1000.0;
        if time < newest {
            clocks.push(Vec::new());
        }
        let flight = clocks.len() - 1;
        #[allow(clippy::float_cmp)] // The same update, or another.
        if time != newest {
            newest = time;
            let mut there = own
                .iter()
                .filter(|o| o.wall < s.wall + 100.0 && &o.pos == place);
            if let (Some(o), None) = (there.next(), there.next()) {
                clocks[flight].push(o.wall - time);
            }
        }
        times.push(Some((flight, time)));
    }
    for clock in &mut clocks {
        clock.sort_by(f64::total_cmp);
    }
    let at = |(flight, time): (usize, f64)| {
        let clock = &clocks[flight];
        Some(clock.get(clock.len() / 2)? + time)
    };
    times.into_iter().map(|t| t.and_then(at)).collect()
}

/// An update sent while the owner did not record, from a ship at rest.
#[test]
fn an_update_from_a_standing_ship_has_its_moment() {
    // 30 frames a second, 90 m/s for 2 s, then at rest; nothing is recorded
    // from frame 100 to 199. The owner's clock is 5 s behind the wall's.
    let ship = |frame: i32| Seen {
        label: "rest".into(),
        frame: frame.into(),
        wall: 5000.0 + f64::from(frame) * 1000.0 / 30.0,
        pos: vec![
            0.0,
            0.0,
            3.0 * f32::from(i16::try_from(frame.min(60)).unwrap()),
        ],
        speed: 0.0,
        health: Vec::new(),
        launching: false,
        sample: None,
        since: 0.0,
    };
    let own: Vec<Seen> = (0..100).chain(200..260).map(ship).collect();
    // The updates of the frames, each seen 40 ms later.
    let updates = [(0, 0), (1, 20), (2, 40), (3, 59), (4, 80), (5, 150)];
    let seen: Vec<Seen> = updates
        .iter()
        .map(|&(count, frame)| {
            let s = ship(frame);
            Seen {
                wall: s.wall + 40.0,
                sample: Some((count, f64::from(frame) / 30.0, s.pos.clone())),
                ..s
            }
        })
        .collect();
    let sent = sent(&seen, &own);
    assert_eq!(sent[0], None, "the server's place");
    for (at, (_, frame)) in sent.iter().zip(updates).skip(1) {
        let at = at.expect("a moment");
        assert!((at - ship(frame).wall).abs() < 0.01, "frame {frame}: {at}");
    }
}

/// How `watcher` sees the ship of `flown`, beside what `flown` says of it.
///
/// What the watcher should show follows from the owner's newest update: the
/// place the owner's ship had as long after it sent that ([`sent`]) as the
/// watcher has moved it on since. That leaves the way of the update out,
/// some hundredths of a second. A ship that stands, or had no update yet, is
/// compared with the owner's at once: its body sleeps then, in the original
/// too, and the time since the update stops until the next one wakes it
/// (`do_simulation_controller`, `common_remotephysics.cpp:134`).
fn compare_ships(watcher: &Client, flown: &Client) -> Apart {
    let (watched, flew) = (watcher.records("ai.jsonl"), flown.records("ai.jsonl"));
    let id = own_ship(flown);
    let (seen, own) = (ships_of(&watched, &id), ships_of(&flew, &id));
    println!(
        "--- {} sees {}'s ship {id} in {} frames ({} of its own)",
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
    let mut appeared = 0.0;
    let mut last = (String::new(), 0.0);
    let mut metres: Apart = Vec::new();
    for (s, sent) in seen.iter().zip(sent(&seen, &own)) {
        let Some((count, time, place)) = &s.sample else {
            continue;
        };
        if had != Some(*count) {
            if had.is_none_or(|h| *count < h) {
                appeared = s.wall;
            }
            had = Some(*count);
            println!(
                "  sample {count} at {:7.3} s, frame {}: time {time:.4}, {place:?}, sent {:?} ms before",
                at(s.wall),
                s.frame,
                sent.map(|sent| s.wall - sent),
            );
        }
        let settled = s.wall - appeared >= 5000.0;
        if settled {
            if metres.last().is_none_or(|l| l.0 != s.label) {
                metres.push((s.label.clone(), Vec::new(), 0));
            }
            let part = metres.last_mut().expect("the part");
            part.2 += usize::from(place_at(&own, s.wall).is_some());
        }
        let update = sent.unwrap_or(s.wall);
        let now = if s.speed > 0.0 {
            sent.map_or(s.wall, |sent| sent + s.since)
        } else {
            s.wall
        };
        let Some((pos, o)) = place_at(&own, now) else {
            continue;
        };
        let apart = length(s.pos.iter().zip(&pos).map(|(a, b)| a - b));
        if settled {
            let frames = [&own, &seen]
                .map(|ships| longest_frame(ships, update).max(longest_frame(ships, s.wall)));
            let recent = own
                .iter()
                .filter(|o| (now - 1000.0..=now).contains(&o.wall));
            let speed = recent.map(|o| o.speed).fold(o.speed, f32::max);
            #[allow(clippy::cast_possible_truncation)]
            let way = (f64::from(speed) * (frames[0] + frames[1])) as f32;
            let frame = (apart, way, at(s.wall));
            metres.last_mut().expect("the part").1.push(frame);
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
    metres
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
    let install = install_dir(&out, false);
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
    let apart = [compare_ships(&ann, &bob), compare_ships(&bob, &ann)];
    let landing = landing_seconds(&bob, &ann);

    let failed = [report(&ann), report(&bob)];
    compare_health(&ann, &bob, &save_of(&out, &bob));
    assert!(failed.iter().all(Vec::is_empty), "{failed:#?}");
    for client in [&ann, &bob] {
        let texts = chat(client);
        assert!(texts.iter().any(|t| t.contains("hello")), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("secret")), "{texts:?}");
    }
    they_see_each_other(&ann, &bob);
    they_see_each_other(&bob, &ann);
    let far = [
        within_bounds(&ann, &apart[0]),
        within_bounds(&bob, &apart[1]),
    ];
    assert!(far.iter().all(Vec::is_empty), "{far:#?}");
    assert!(landing.abs() < 0.5, "{landing} s");
    // The base, the launch's three states, space; Ann also the dock and the
    // second launch; then the menu, by the pause menu, and the end.
    assert_eq!(
        states(&ann),
        ["6", "3", "5", "8", "2", "3", "5", "8", "2", "6", "1"]
    );
    assert_eq!(states(&bob), ["6", "3", "5", "8", "2", "6", "1"]);
    // The system is there once, at the first visit and at the second.
    let first = surroundings(&ann, "rest");
    assert!(
        first.iter().all(|[_, count, ids]| count == ids),
        "{first:?}"
    );
    assert_eq!(surroundings(&ann, "again"), first);
}
