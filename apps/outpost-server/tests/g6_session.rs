//! Gate G6.1's scripted session (design/migration-plan.md, Phase 6;
//! decision O65 (2)): four clients on one real `OutpostServer` over the
//! original data (`outdir/`) and QUIC on 127.0.0.1. They log in and
//! launch, chat, form a group and break it, trade with each other and with
//! a base they dock at, fight until one is destroyed and comes back, and
//! one loses its connection and joins again.
//!
//! Each part is a step with a name, which a failure gives. After a step
//! each client's event log is compared: the messages it heard that say
//! what the players did, one line each ([`Session::line`]). What the
//! server's own traffic does (NPC ships, their comms, the doors) is left
//! out, as it goes by the server's clock. The server's save files are read
//! after the dock, the drop and the end.
//!
//! The data is the committed `outdir/`; the test returns early with a
//! notice when it is missing.

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use game_sim::protocol::ToClient;
use game_sim::protocol::common::{CommonMessage, FireWeapon};
use game_sim::protocol::to_client::ServerMessage;
use game_sim::protocol::to_server::{
    EnterBase, GfGoodBuy, GfGoodSell, LaunchComplete, MunCollision, ReqAddItem, ReqChangeCash,
    ReqRemoveItem, RequestEvent,
};
use neuron_core::id::create_id;

use support::{
    GROUP_CONTROL, Pilot, Relay, START_BASE, STEP_WAIT, chat_text, data_root, dock_point,
    fresh_dir, join, start_server, step, trade, update_ship,
};

const NAMES: [&str; 4] = ["Ann", "Bob", "Cid", "Dot"];
const ACCOUNTS: [&str; 4] = [
    "0f1e2d3c-4b5a6978-8796a5b4-c3d2e1f0",
    "1f2e3d4c-5b6a7988-97a6b5c4-d3e2f1a0",
    "2f3e4d5c-6b7a8998-a7b6c5d4-e3f2a1b0",
    "3f4e5d6c-7b8a99a8-b7c6d5e4-f3a2b1c0",
];
const ANN: usize = 0;
const BOB: usize = 1;
const CID: usize = 2;
const DOT: usize = 3;

/// The chat ids of local space and of the sender's group.
const LOCAL: u32 = 0x0001_0002;
const GROUP: u32 = 0x0001_0003;

/// The goods that change hands.
const BATTERY: &str = "ge_s_battery_01";
const KIT: &str = "ge_s_repair_01";
const WATER: &str = "commodity_water";
const GOODS: [&str; 3] = [BATTERY, KIT, WATER];

/// The group commands.
const INVITE: u32 = 0;
const LEAVE: u32 = 1;
const JOIN: u32 = 2;

/// The four pilots, and each ship a player has flown with its player.
struct Session {
    pilots: [Pilot; 4],
    ships: Vec<(u32, usize)>,
}

/// The client id a pilot has: the lowest free one as it joins.
fn player_id(who: usize) -> u32 {
    u32::try_from(who + 1).unwrap()
}

fn player_name(id: u32) -> String {
    let index = usize::try_from(id).unwrap().wrapping_sub(1);
    NAMES
        .get(index)
        .map_or_else(|| format!("player {id}"), |n| (*n).to_owned())
}

impl Session {
    fn fly(&mut self, who: usize) {
        self.ships.push((self.pilots[who].ship, who));
    }

    fn owner(&self, ship: u32) -> Option<&'static str> {
        let found = self.ships.iter().rev().find(|s| s.0 == ship);
        found.map(|s| NAMES[s.1])
    }

    /// A message as a line of the event log; none for what the players had
    /// no part in.
    fn line(&self, message: &ToClient) -> Option<String> {
        Some(match message {
            ToClient::Common(CommonMessage::ChatMsg(c)) if c.field_04 == GROUP_CONTROL => {
                let word = |i: usize| u32::from_le_bytes(c.data[i..i + 4].try_into().unwrap());
                let who = player_name(word(4));
                match word(0) {
                    0x3 => format!("group: you invited {who}"),
                    0x4 => format!("group: {who} invited you"),
                    0x5 => format!("group: you joined {who}"),
                    0x6 => format!("group: {who} is with you"),
                    0x7 => "group: you are out".to_owned(),
                    0x8 => format!("group: {who} left"),
                    0xd => "group: no invitation".to_owned(),
                    0x14 => format!("{who} is dead"),
                    other => format!("group: notice {other:#x} about {who}"),
                }
            }
            // The answers to `/echo` are the test's own marks.
            ToClient::Common(CommonMessage::ChatMsg(c)) if c.target_id == c.field_04 => {
                return None;
            }
            ToClient::Common(CommonMessage::ChatMsg(c)) => {
                let to = if c.field_04 == GROUP { "group" } else { "chat" };
                format!("{to}: {}", chat_text(c))
            }
            ToClient::Common(CommonMessage::FireWeapon(f)) => {
                format!("{} fires", self.owner(f.object_id)?)
            }
            ToClient::Common(CommonMessage::PlayerTrade(t)) if t.action == 0x02 => {
                match t.reason {
                    // `StopTradeRequest`, as the trade it asked for starts.
                    0 => "trade request over".to_owned(),
                    1 => "traded".to_owned(),
                    other => format!("trade broken off ({other})"),
                }
            }
            ToClient::Server(ServerMessage::CreateShip(c)) => {
                format!("{}'s ship", self.owner(c.object.obj_id)?)
            }
            ToClient::Server(ServerMessage::DamageObject(d)) if d.damage.destroyed != 0 => {
                let by = self.owner(d.damage.inflictor_id).unwrap_or("nobody");
                format!("{} destroyed by {by}", self.owner(d.object_id)?)
            }
            ToClient::Server(ServerMessage::DestroyObject(d)) => {
                let how = if d.field_04 == 0 { "gone" } else { "wrecked" };
                format!("{}'s ship {how}", self.owner(d.object_id)?)
            }
            ToClient::Server(ServerMessage::Launch(l)) => {
                format!("{} launches", self.owner(l.field_00)?)
            }
            ToClient::Server(ServerMessage::Land(l)) => {
                format!("{} lands", self.owner(l.field_00)?)
            }
            ToClient::Server(ServerMessage::SetCash(c)) => format!("cash {}", c.value),
            ToClient::Server(ServerMessage::SetAddItem(i)) => {
                let item = GOODS.iter().find(|g| create_id(g.as_bytes()) == i.arch_id);
                format!("{} {}", i.count, item.expect("a good of the session"))
            }
            ToClient::Server(ServerMessage::PlayerList(l)) => match l.kind {
                1 => format!("{} is on the server", player_name(l.player_id)),
                2 => format!("{} left the server", player_name(l.player_id)),
                _ => return None,
            },
            ToClient::Server(ServerMessage::MiscObjUpdate(u)) if u.flags == 5 => {
                let group = if u.field_34 == 0 { "no" } else { "a" };
                format!("{} has {group} group", player_name(u.field_24))
            }
            _ => return None,
        })
    }

    /// Each pilot's event log since the last time.
    fn logs(&mut self) -> [Vec<String>; 4] {
        // What one's request makes the server tell another is sent before
        // the first's own answer.
        for pilot in &mut self.pilots {
            pilot.catch_up();
        }
        std::array::from_fn(|i| {
            let heard = self.pilots[i].news();
            let mut log: Vec<String> = heard.iter().filter_map(|m| self.line(m)).collect();
            // The server shows the ships around in no order of its own.
            for run in log.chunk_by_mut(|a, b| a.ends_with("'s ship") && b.ends_with("'s ship")) {
                run.sort();
            }
            log
        })
    }

    /// The event logs since the last time are `expected`.
    #[track_caller]
    fn heard(&mut self, expected: [&[&str]; 4]) {
        let logs = self.logs();
        for (name, (log, expected)) in NAMES.iter().zip(logs.iter().zip(expected)) {
            assert_eq!(log, expected, "{name}'s log of the step");
        }
    }

    /// Everyone in `who` sees the ship of `other`.
    fn see(&mut self, who: &[usize], other: usize) {
        let ship = self.pilots[other].ship;
        for &i in who {
            self.pilots[i].has_heard("another's ship", |m| {
                matches!(m, ToClient::Server(ServerMessage::CreateShip(c)) if c.object.obj_id == ship)
            });
        }
    }

    /// Everyone in `who` hears that `ship` is gone.
    fn miss(&mut self, who: &[usize], ship: u32) {
        for &i in who {
            self.pilots[i].has_heard("the ship's end", |m| {
                matches!(m, ToClient::Server(ServerMessage::DestroyObject(d)) if d.object_id == ship)
            });
        }
    }

    /// `who` asks the ring it launched from for a dock and flies into its
    /// door until it lands.
    fn dock(&mut self, who: usize, door: [f32; 3]) {
        let pilot = &mut self.pilots[who];
        let (ship, ring) = (pilot.ship, pilot.ring);
        pilot.send(RequestEvent {
            event_type: 0,
            arg1: ship,
            arg2: ring,
            arg3: 0,
            field_10: 1,
        });
        pilot.server("the dock's answer", |m| match m {
            ServerMessage::RequestReturned(r) if r.object_id == ship => Some(()),
            _ => None,
        });
        let deadline = Instant::now() + STEP_WAIT;
        let mut time = 10.0;
        while !pilot.seen.iter().rev().any(|m| lands(m, ship)) {
            assert!(Instant::now() < deadline, "{} doesn't land", pilot.name);
            time += 0.05;
            update_ship(pilot, door, time);
            std::thread::sleep(Duration::from_millis(50));
            pilot.take_in();
        }
        pilot.send(EnterBase {
            value: create_id(START_BASE),
        });
    }
}

/// Whether `message` is the landing of `ship`.
fn lands(message: &ToClient, ship: u32) -> bool {
    matches!(message, ToClient::Server(ServerMessage::Land(l)) if l.field_00 == ship)
}

/// The values of `key` in a save file, in their order.
fn saved(file: &Path, key: &str) -> Vec<String> {
    let text = std::fs::read_to_string(file).expect("the save");
    text.lines()
        .filter_map(|l| l.split_once(" = "))
        .filter(|(k, _)| *k == key)
        .map(|(_, v)| v.trim().to_owned())
        .collect()
}

/// The save has these values of `key` now or soon: the server hands a save
/// over and goes on before it is on the disk.
fn is_saved(file: &Path, key: &str, values: &[&str]) {
    let deadline = Instant::now() + STEP_WAIT;
    while saved(file, key) != values && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(saved(file, key), values, "{key}");
}

/// The goods in a save's hold, each with its count.
fn cargo(file: &Path) -> Vec<(&'static str, i32)> {
    let line = |l: &String| {
        let mut words = l.split(',').map(str::trim);
        let id: u32 = words.next()?.parse().ok()?;
        let good = GOODS.iter().find(|g| create_id(g.as_bytes()) == id)?;
        Some((*good, words.next()?.parse().ok()?))
    };
    let lines = saved(file, "cargo");
    let goods = lines
        .iter()
        .map(|l| line(l).expect("a good of the session"));
    goods.collect()
}

/// Where a save has the ship.
fn position(file: &Path) -> [f32; 3] {
    let pos = saved(file, "pos").pop().expect("a place in space");
    let numbers: Vec<f32> = pos.split(',').map(|n| n.trim().parse().unwrap()).collect();
    numbers.try_into().expect("three numbers")
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [x, y, z] = std::array::from_fn(|i| a[i] - b[i]);
    (x * x + y * y + z * z).sqrt()
}

/// Each player's save file: the one that holds its character's name.
fn save_files(user: &Path) -> [PathBuf; 4] {
    let accounts = std::fs::read_dir(user.join("Accts/MultiPlayer")).expect("the accounts");
    let mut files = Vec::new();
    for account in accounts.flatten().filter(|a| a.path().is_dir()) {
        let saves = std::fs::read_dir(account.path()).expect("an account");
        files.extend(saves.flatten().map(|f| f.path()));
    }
    files.retain(|f| f.extension().is_some_and(|e| e == "fl"));
    assert_eq!(files.len(), 4, "a file for each character: {files:?}");
    NAMES.map(|name| {
        let hex: String = name.encode_utf16().map(|c| format!("{c:04x}")).collect();
        let mine = files.iter().find(|f| saved(f, "name") == [hex.clone()]);
        mine.expect("the character's file").clone()
    })
}

#[test]
fn four_clients_play_a_session() {
    let Some(root) = data_root("Gate G6.1's session") else {
        return;
    };
    let dir = fresh_dir("g6");
    let mut server = start_server(&dir, "allow_pvp = true\n");
    let (address, fingerprint) = server.ready();
    let base = create_id(START_BASE);

    step("four players log in and launch");
    // Cid's line to the server is the one that breaks.
    let line = Relay::to(address);
    let pilots = [ANN, BOB, CID, DOT].map(|i| {
        let to = if i == CID { line.address } else { address };
        join(to, &fingerprint, ACCOUNTS[i], NAMES[i], player_id(i))
    });
    let mut s = Session {
        pilots,
        ships: Vec::new(),
    };
    for who in [ANN, BOB, CID, DOT] {
        s.fly(who);
    }
    s.see(&[ANN, BOB, CID], DOT);
    for (i, log) in s.logs().iter().enumerate() {
        for (other, name) in NAMES.iter().enumerate() {
            let line = if i == other {
                format!("{name} launches")
            } else {
                format!("{name}'s ship")
            };
            assert_eq!(log.iter().filter(|l| **l == line).count(), 1, "{log:?}");
        }
    }

    step("local chat");
    s.pilots[ANN].say(LOCAL, "hello");
    s.pilots[ANN].catch_up();
    s.pilots[DOT].say(0x0001_0000, "/l hello to you");
    let both: &[&str] = &["chat: Ann: hello", "chat: Dot: hello to you"];
    s.heard([both; 4]);

    step("a group forms");
    s.pilots[CID].group(JOIN, 1);
    s.pilots[CID].catch_up();
    s.pilots[ANN].group(INVITE, 2);
    s.pilots[ANN].catch_up();
    s.pilots[BOB].group(JOIN, 1);
    s.pilots[BOB].catch_up();
    s.heard([
        &[
            "Ann has a group",
            "group: you invited Bob",
            "group: Bob is with you",
            "Bob has a group",
        ],
        &[
            "Ann has a group",
            "group: Ann invited you",
            "group: you joined Ann",
            "group: Ann is with you",
            "Bob has a group",
        ],
        &["group: no invitation", "Ann has a group", "Bob has a group"],
        &["Ann has a group", "Bob has a group"],
    ]);

    step("group chat");
    s.pilots[BOB].say(GROUP, "ours");
    s.heard([&["group: Bob: ours"], &["group: Bob: ours"], &[], &[]]);

    step("the group breaks");
    s.pilots[BOB].group(LEAVE, 0);
    s.pilots[BOB].catch_up();
    s.pilots[ANN].say(GROUP, "alone");
    s.pilots[ANN].group(LEAVE, 0);
    s.heard([
        &[
            "group: Bob left",
            "Bob has no group",
            "group: Ann: alone",
            "group: you are out",
            "Ann has no group",
        ],
        &["group: you are out", "Bob has no group", "Ann has no group"],
        &["Bob has no group", "Ann has no group"],
        &["Bob has no group", "Ann has no group"],
    ]);

    step("two players trade");
    let [ann, bob, ..] = &mut s.pilots;
    trade(ann, bob);
    s.heard([
        &["cash 2400", "1 ge_s_battery_01", "traded"],
        &["trade request over", "cash 1600", "traded"],
        &[],
        &[],
    ]);

    step("two players dock");
    let door = dock_point(&root, b"he01", s.pilots[ANN].ring);
    for who in [ANN, BOB] {
        s.dock(who, door);
        let ship = s.pilots[who].ship;
        for other in s.pilots.iter_mut().skip(who + 1) {
            other.has_heard("the landing", |m| lands(m, ship));
        }
    }
    s.heard([
        &["Ann lands"],
        &["Ann lands", "Bob lands"],
        &["Ann lands", "Bob lands"],
        &["Ann lands", "Bob lands"],
    ]);
    // The players' trade is saved with the dock.
    let files = save_files(&dir.join("user"));
    is_saved(&files[ANN], "money", &["2400"]);
    is_saved(&files[BOB], "money", &["1600"]);
    assert_eq!(cargo(&files[ANN]), [(BATTERY, 4), (KIT, 3)]);
    assert_eq!(cargo(&files[BOB]), [(BATTERY, 2), (KIT, 3)]);

    step("two players trade with the base");
    // What the client sends for a deal: the good for Content, then the item
    // and the money.
    let (water, kit) = (create_id(WATER.as_bytes()), create_id(KIT.as_bytes()));
    let ann = &mut s.pilots[ANN];
    ann.send(GfGoodBuy {
        field_00: base,
        field_04: 0,
        field_08: water,
        field_0c: 5,
    });
    ann.send(ReqAddItem {
        arch_id: water,
        count: 5,
        health: 1.0,
        mounted: 0,
        hardpoint: Vec::new(),
    });
    ann.send(ReqChangeCash { value: -100 });
    let bob = &mut s.pilots[BOB];
    let kits = bob.cargo.iter().find(|c| c.arch_id == kit);
    let kits = u32::from(kits.expect("the package's kits").id);
    bob.send(GfGoodSell {
        field_00: base,
        field_04: kit,
        field_08: 1,
    });
    bob.send(ReqRemoveItem {
        equip_id: kits,
        count: 1,
    });
    bob.send(ReqChangeCash { value: 50 });
    s.heard([
        &["5 commodity_water", "cash 2300"],
        &["cash 1650"],
        &[],
        &[],
    ]);

    step("a player launches again");
    s.pilots[ANN].launch(base);
    s.fly(ANN);
    s.see(&[CID, DOT], ANN);
    s.see(&[ANN], CID);
    s.see(&[ANN], DOT);
    s.heard([
        &["Ann launches", "Cid's ship", "Dot's ship"],
        &[],
        &["Ann's ship"],
        &["Ann's ship"],
    ]);
    // The base's deal is saved with the launch.
    is_saved(&files[ANN], "money", &["2300"]);
    assert_eq!(cargo(&files[ANN]), [(BATTERY, 4), (KIT, 3), (WATER, 5)]);

    step("two players fight");
    let (cid, dot) = (s.pilots[CID].ship, s.pilots[DOT].ship);
    for (who, ship) in [(CID, cid), (DOT, dot)] {
        // The end of the launch, which ends the ship's protection.
        s.pilots[who].send(LaunchComplete {
            field_00: base,
            field_04: ship,
        });
        s.pilots[who].catch_up();
    }
    let at = s.pilots[DOT].position;
    let shooter = &mut s.pilots[CID];
    let hardpoints = shooter.equipped.clone();
    shooter.send_common(FireWeapon {
        object_id: cid,
        target: FireWeapon::target_from(at),
        hardpoints,
    });
    // The shooter's client reports each hit of its guns; the server takes
    // the shield's and the hull's points.
    let destroyed = |m: &ToClient| {
        matches!(m, ToClient::Server(ServerMessage::DamageObject(d))
            if d.object_id == dot && d.damage.destroyed != 0)
    };
    let mut hits = 0;
    while !shooter.seen.iter().rev().any(destroyed) {
        hits += 1;
        assert!(hits < 500, "the ship outlives {hits} hits");
        shooter.send(MunCollision {
            field_00: create_id(b"li_gun01_mark01_ammo"),
            field_04: cid,
            object_id: dot,
            field_0c: 1,
            hit_position: at,
        });
        shooter.catch_up();
    }
    assert!(hits > 10, "the ship is gone after {hits} hits");
    s.miss(&[ANN, CID, DOT], dot);
    let end = ["Dot destroyed by Cid", "Dot is dead", "Dot's ship wrecked"];
    s.heard([
        &["Cid fires", end[0], end[1], end[2]],
        &["Dot is dead"],
        &end,
        &["Cid fires", end[0], end[1], end[2]],
    ]);

    step("the destroyed player comes back");
    let record = s.pilots[DOT].character.clone().expect("a character");
    s.pilots[DOT].select(record);
    s.pilots[DOT].send(EnterBase { value: base });
    s.pilots[DOT].launch(base);
    s.fly(DOT);
    s.see(&[ANN, CID], DOT);
    s.see(&[DOT], ANN);
    s.see(&[DOT], CID);
    s.heard([
        &["Dot is on the server", "Dot has no group", "Dot's ship"],
        &["Dot is on the server", "Dot has no group"],
        &["Dot is on the server", "Dot has no group", "Dot's ship"],
        &[
            "Ann is on the server",
            "Ann has no group",
            "Bob is on the server",
            "Bob has no group",
            "Cid is on the server",
            "Cid has no group",
            "Dot is on the server",
            "Dot has no group",
            "Dot launches",
            "Ann's ship",
            "Cid's ship",
        ],
    ]);

    step("a player's connection breaks");
    let from = s.pilots[CID].position;
    let there = [from[0] + 500.0, from[1], from[2]];
    // The server takes the ship where its client last said it is.
    let deadline = Instant::now() + STEP_WAIT;
    let ship = s.pilots[CID].ship;
    let mut time = 1000.0;
    loop {
        assert!(Instant::now() < deadline, "nobody sees Cid move");
        time += 0.1;
        update_ship(&mut s.pilots[CID], there, time);
        std::thread::sleep(Duration::from_millis(50));
        s.pilots[ANN].take_in();
        let moved = s.pilots[ANN].seen.iter().rev().any(|m| {
            matches!(m, ToClient::Common(CommonMessage::UpdateObject(u))
                if u.object_id == ship && (u.position[0] - there[0]).abs() < 1.0)
        });
        if moved {
            break;
        }
    }
    s.heard([&[]; 4]);
    line.cut();
    // Back at once, the player finds the account still taken: the server
    // hasn't noticed yet.
    let mut early = Pilot::connect(address, &fingerprint, ACCOUNTS[CID], "Cid", 5);
    assert_eq!(early.login(), 1, "the account is in use");
    drop(early);
    for who in [ANN, BOB, DOT] {
        s.pilots[who].has_heard("Cid's leave", |m| {
            matches!(m, ToClient::Server(ServerMessage::PlayerList(l))
                if l.kind == 2 && l.player_id == player_id(CID))
        });
    }
    // In space.
    is_saved(&files[CID], "base", &[]);
    let place = position(&files[CID]);
    assert!(
        apart(place, there) < 1.0,
        "saved at {place:?}, not {there:?}"
    );

    step("the player joins again");
    let mut cid = Pilot::log_in(address, &fingerprint, ACCOUNTS[CID], "Cid", player_id(CID));
    let list = cid.characters();
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].money, list[0].base_id), (2000, 0));
    cid.select(list[0].clone());
    // Into space where the connection broke, without a ring. (The launch
    // sets the ship back by its mounting point, as the C++ does.)
    cid.enter_space();
    assert_eq!(cid.ring, 0);
    let place = cid.position;
    assert!(
        apart(place, there) < 10.0,
        "back at {place:?}, not {there:?}"
    );
    s.pilots[CID] = cid;
    s.fly(CID);
    s.see(&[ANN, DOT], CID);
    s.see(&[CID], ANN);
    s.see(&[CID], DOT);
    let back = [
        "Cid's ship gone",
        "Cid left the server",
        "Cid is on the server",
        "Cid has no group",
        "Cid's ship",
    ];
    s.heard([
        &back,
        &back[1..4],
        &[
            "Ann is on the server",
            "Ann has no group",
            "Bob is on the server",
            "Bob has no group",
            "Cid is on the server",
            "Cid has no group",
            "Dot is on the server",
            "Dot has no group",
            "Cid launches",
            "Ann's ship",
            "Dot's ship",
        ],
        &back,
    ]);

    step("the server stops");
    server.quit();
    assert_eq!(saved(&files[ANN], "money"), ["2300"]);
    assert_eq!(cargo(&files[ANN]), [(BATTERY, 4), (KIT, 3), (WATER, 5)]);
    assert_eq!(saved(&files[ANN], "base"), [""; 0]);
    assert_eq!(saved(&files[BOB], "money"), ["1650"]);
    assert_eq!(cargo(&files[BOB]), [(BATTERY, 2), (KIT, 2)]);
    assert_eq!(saved(&files[BOB], "base"), ["he01_01_Base"]);
    for who in [CID, DOT] {
        assert_eq!(saved(&files[who], "money"), ["2000"]);
        assert_eq!(cargo(&files[who]), [(BATTERY, 3), (KIT, 3)]);
        assert_eq!(saved(&files[who], "base"), [""; 0]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
