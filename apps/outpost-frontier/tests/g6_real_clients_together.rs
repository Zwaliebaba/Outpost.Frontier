//! Gate G6.2's second session: what two players do together. Two real
//! clients, `OutpostFrontier.exe`, on one `OutpostServer.exe`: a group with
//! its chat and formation, a trade in space, two trade lanes and a jump
//! gate, a death with the way back, and a player who leaves and logs in
//! again.
//!
//! It runs as `g6_real_clients.rs` does, whose module says how.

use std::path::PathBuf;
use std::time::Duration;

#[path = "support/real_clients.rs"]
mod real_clients;
use neuron_core::id::create_id;
use real_clients::{
    Client, LAUNCH, LEAVE, Server, chat, end_both, field, floats, install_dir, opening, own_ship,
    report, save_of, states, typed, wall,
};

/// How long a client may take: the way to the other system is long.
const CLIENT_WAIT: Duration = Duration::from_secs(1500);

/// The trade window's controls (`NN_Trade`, by their number in it): the
/// player's credits and first item, the quantity's and the trade's accept.
const MY_CREDITS: &str = "IconFrame-000076";
const MY_FIRST_ITEM: &str = "IconFrame-000083";
const QUANTITY_ACCEPT: &str = "QuantAccept-000022";
const TRADE_ACCEPT: &str = "AcceptTradeFrame-000025";

/// The way to the next system: the lane that begins beside the first base,
/// the one after it and the gate at its end.
const LANES: [&str; 2] = ["he01_Trade_Lane_Ring_146", "he01_Trade_Lane_Ring_16"];
const GATE: &str = "he01_to_he03";

/// Both ships stop after the launch, near the ring.
const STOP: &str = "players launch 400
wait 210
command USER_DEC_THROTTLE down
wait 60
command USER_DEC_THROTTLE up
wait 100
meet space 1800
";

/// An offer in the open trade: the row's whole quantity.
fn offer(row: &str) -> String {
    format!(
        "waitfor {TRADE_ACCEPT} 900
wait 60
dump trade
clickat {row}
waitfor {QUANTITY_ACCEPT} 90
wait 15
dump quantity
clickat {QUANTITY_ACCEPT}
wait 30
meet offered 900
wait 60
dump offers
clickat {TRADE_ACCEPT}
wait 60
dump accepted
meet accepted 900
wait 90
dump traded
meet traded 600
"
    )
}

/// Through both lanes and the gate, by the dock command at each.
fn travel() -> String {
    let [first, second] = LANES;
    format!(
        "players way 18000
waitnear {first} 1500 3000
command USER_MANEUVER_DOCK
waitnear {second} 2700 3600
wait 300
dump lane
select {second}
wait 5
command USER_MANEUVER_DOCK
waitnear {GATE} 5000 3600
wait 300
select {GATE}
wait 5
command USER_MANEUVER_DOCK
waitnear {GATE} 1200 3600
dump gate
waitnear he03_to_he01 6000 5400
wait 150
meet there 3600
players there 60
wait 70
contactview there
dump there
"
    )
}

/// The group window, and its button `button` pressed.
fn group_window(label: &str, button: &str) -> String {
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

/// The navigation map, with the group's ships.
const MAP: &str = "command USER_NAV_MAP
wait 150
dump groupmap
command USER_NAV_MAP
wait 60
dump mapclosed
";

fn sessions() -> [String; 2] {
    let (together, travel) = (typed("together"), travel());
    let [first, _] = LANES;
    let ann = format!(
        "{STOP}select player
wait 40
command USER_MANEUVER_GOTO
wait 700
dump beside
command USER_GROUP_INVITE
wait 30
dump invited
meet invited 900
meet group 1200
wait 60
dump group
{MAP}command USER_CHAT
wait 10
key 38
wait 5
{together}dump groupchat
key 13
wait 60
meet groupsaid 900
command USER_TRADE_REQUEST
wait 30
dump asked
meet asked 600
{trade}command USER_MANEUVER_FORMATION
wait 60
meet formation 900
players formation 900
wait 300
dump formation
wait 60
select {first}
wait 5
{travel}meet left 1200
wait 60
dump ungrouped
select player
wait 40
command USER_MANEUVER_GOTO
wait 600
dump duel
players duel 1500
fire target 1200
meet dead 2400
dump won
meet returned 3600
meet back 7200
dump alone
{LEAVE}",
        trade = offer(MY_CREDITS),
    );
    let accept = group_window("invitation", "BtnAccept");
    let accept_trade = group_window("traderequest", "BtnAccept");
    let leave_group = group_window("leavegroup", "BtnLeave");
    // Out by the pause menu, and in again as the same character.
    let out = LEAVE.strip_suffix("quit\n").expect("the script's end");
    let bob = format!(
        "{STOP}meet invited 1800
wait 30
dump invitationlight
{accept}dump group
meet group 900
{MAP}meet groupsaid 1200
wait 60
dump groupchat
meet asked 900
wait 30
dump tradeasked
{accept_trade}{trade}meet formation 900
select {first}
wait 5
players formation 900
command USER_MANEUVER_GOTO
wait 300
dump formation
wait 60
{travel}{leave_group}dump ungrouped
meet left 1200
players duel 1500
waitfor RespawnButtonButton 2400
dump dead
meet dead 2400
clickat RespawnButtonButton
waitscreen client 3 1800
wait 150
players returned
dump returned
meet returned 1200
{out}waitscreen menu 5 600
wait 90
row ServerTable 1
wait 30
dump serversagain
click Connect
waitscreen menu 9 900
wait 90
dump charactersagain
row CharacterTable 1
wait 10
click LoadCharacter
waitscreen client 3 1800
wait 150
players again
dump again
meet back 1200
{LAUNCH}wait 300
dump spaceagain
{LEAVE}",
        trade = offer(MY_FIRST_ITEM),
    );
    [opening("Ann") + &ann, opening("Bob") + &bob]
}

/// The texts on the screen at each dump, which show the way of the session.
fn texts(client: &Client) {
    let mut on = false;
    let mut shown: Vec<String> = Vec::new();
    let print = |label: Option<&str>, shown: &mut Vec<String>| {
        if !shown.is_empty() {
            println!("      {}", shown.join(" | "));
        }
        shown.clear();
        if let Some(label) = label {
            println!("  {} at {label}:", client.name);
        }
    };
    for line in client.records("tree.jsonl") {
        if field(&line, "rec") == Some("dump") {
            print(field(&line, "label"), &mut shown);
            on = true;
        } else if on
            && field(&line, "vis") == Some("true")
            && let Some(text) = field(&line, "text")
            && !text.is_empty()
            && text != "null"
        {
            let name = field(&line, "name").unwrap_or_default();
            shown.push(format!("{name}={text}"));
        }
    }
    print(None, &mut shown);
}

/// The places of the trade window's shown controls in the tree dump
/// `label`. Left out are the scroll bars, whose parts have the places, and
/// an item's icon, which lies on its frame.
fn trade_controls(client: &Client, label: &str) -> Vec<(String, [f32; 2])> {
    let tree = client.records("tree.jsonl");
    let is_dump = |l: &String| field(l, "rec") == Some("dump");
    let nodes: Vec<_> = tree
        .iter()
        .skip_while(|l| !is_dump(l) || field(l, "label") != Some(label))
        .skip(1)
        .take_while(|l| !is_dump(l))
        .collect();
    let name = |l: &str| field(l, "name").unwrap_or_default().to_owned();
    let Some(title) = nodes.iter().find(|l| name(l) == "PlayerName-000003") else {
        return Vec::new();
    };
    nodes
        .iter()
        .filter(|l| field(l, "p") == field(title, "p") && field(l, "vis") == Some("true"))
        .map(|l| {
            let (at, offset) = (floats(l, "pos"), floats(l, "offset"));
            let sum = |n: usize| at[n] + offset.get(n).unwrap_or(&0.0);
            (name(l), [sum(0), sum(1)])
        })
        .filter(|(name, _)| !name.contains("ScrollBar") && !name.starts_with("IconMesh"))
        .collect()
}

/// The trade window in the states a dump surely finds it in (it closes as
/// soon as both have accepted): no two controls on one spot (PT140), and
/// the player, the other and the closing button side by side.
fn check_trade_window(client: &Client) {
    for label in ["trade", "quantity", "offers"] {
        let controls = trade_controls(client, label);
        let who = format!("{} at {label}", client.name);
        assert!(controls.len() > 15, "{who}: {controls:?}");
        for (n, (name, a)) in controls.iter().enumerate() {
            for (other, b) in &controls[..n] {
                let apart = (a[0] - b[0]).hypot(a[1] - b[1]);
                assert!(apart > 0.001, "{who}: {other} and {name} at {a:?}");
            }
        }
        let x = |name: &str| {
            let control = controls.iter().find(|c| c.0.starts_with(name));
            control.map_or(f32::NAN, |c| c.1[0])
        };
        let [mine, close, theirs] = ["PlayerName", "TradeClose", "TargetName"].map(x);
        let apart = mine < theirs - 0.3 && theirs < close - 0.3;
        assert!(apart, "{who}: {mine} {theirs} {close}");
        println!("{who}: {} controls, each in its place", controls.len());
    }
}

/// Where a client had both ships on the way, every five seconds: the own
/// one's place and speed, and the other's distance from it.
fn way(client: &Client) {
    println!("--- {}: the way", client.name);
    let own = own_ship(client);
    let (mut next, mut at) = (0.0, Vec::new());
    for line in client.records("ai.jsonl") {
        if field(&line, "rec") != Some("playership") || field(&line, "label") != Some("way") {
            continue;
        }
        let place = floats(&line, "pos");
        if field(&line, "id") == Some(&own) {
            at = Vec::new();
            if wall(&line) >= next {
                next = wall(&line) + 5000.0;
                let speed = floats(&line, "vel")
                    .iter()
                    .map(|v| v * v)
                    .sum::<f32>()
                    .sqrt();
                println!(
                    "  {} {:?} {speed:.0} m/s",
                    field(&line, "frame").unwrap_or_default(),
                    place.iter().map(|v| v.round()).collect::<Vec<_>>()
                );
                at = place;
            }
        } else if !at.is_empty() {
            let apart = at
                .iter()
                .zip(&place)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>();
            println!("    the other {:.0} m away", apart.sqrt());
        }
    }
}

/// How far the other player's ship was from the own one when a `players`
/// line's record named `label` ended; `None` when it was not there.
fn apart(client: &Client, label: &str) -> Option<f32> {
    let own = own_ship(client);
    let ships = client.records("ai.jsonl");
    let mut ships = ships
        .iter()
        .rev()
        .filter(|l| field(l, "rec") == Some("playership") && field(l, "label") == Some(label));
    let last = ships.next()?;
    let frame = field(last, "frame")?;
    let next = ships.next().filter(|l| field(l, "frame") == Some(frame))?;
    let ids = [last, next].map(|l| field(l, "id") == Some(&own));
    let [a, b] = [last, next].map(|l| floats(l, "pos"));
    let sum = a.iter().zip(&b).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
    (ids[0] != ids[1]).then(|| sum.sqrt())
}

/// The money and the cargo of a save.
fn goods(save: &str) -> Vec<&str> {
    let kept = |l: &&str| {
        ["money", "cargo", "system", "base", "last_base"]
            .iter()
            .any(|k| l.split('=').next().is_some_and(|name| name.trim() == *k))
    };
    save.lines().filter(kept).collect()
}

#[test]
fn two_real_clients_travel_together() {
    let Some(bin) = std::env::var_os("OUTPOST_G62").map(PathBuf::from) else {
        println!("OUTPOST_G62 is not set: Gate G6.2's second session was not run");
        return;
    };
    let out = std::env::var_os("OUTPOST_G62_OUT").map_or_else(
        || std::env::temp_dir().join(format!("outpost-g62-{}", std::process::id())),
        PathBuf::from,
    );
    let out = out.join("together");
    std::fs::create_dir_all(out.join("meet")).unwrap();
    let install = install_dir(&out, false);
    let mut server = Server::start(&bin.join("OutpostServer.exe"), &install, &out);
    let address = server.wait_for("Listening on ");
    server.wait_for("Server running, ready for log in.");

    let exe = bin.join("OutpostFrontier.exe");
    let [ann, bob] = sessions();
    let mut ann = Client::start(&exe, &install, &out, &address, ("Ann", &ann));
    std::thread::sleep(Duration::from_secs(5));
    let mut bob = Client::start(&exe, &install, &out, &address, ("Bob", &bob));
    let ended = end_both([&mut ann, &mut bob], CLIENT_WAIT);
    server.quit();
    println!("--- the server\n{}", server.log.join("\n"));

    let failed = [report(&ann), report(&bob)];
    let saves = [&ann, &bob].map(|client| {
        texts(client);
        way(client);
        println!("--- {}: states {:?}", client.name, states(client));
        let save = save_of(&out, client);
        println!("--- {}'s save: {:#?}", client.name, goods(&save));
        save
    });
    assert_eq!(ended, [true; 2], "Ann and Bob ended well");
    assert!(failed.iter().all(Vec::is_empty), "{failed:#?}");

    for client in [&ann, &bob] {
        let chat = chat(client);
        assert!(chat.iter().any(|l| l == "ann: together"), "{chat:?}");
        for (label, metres) in [("formation", 1000.0), ("there", 10_000.0)] {
            let apart = apart(client, label);
            println!("{} at {label}: the other {apart:?} m away", client.name);
            assert!(apart.is_some_and(|d| d < metres), "{label}: {apart:?}");
        }
    }
    for client in [&ann, &bob] {
        check_trade_window(client);
    }
    // All of Ann's credits against all of Bob's batteries.
    let has = |save: &str, line: &str| save.lines().any(|l| l.starts_with(line));
    let [ann_save, bob_save] = &saves;
    let batteries = format!("cargo = {}, ", create_id(b"ge_s_battery_01"));
    assert!(has(ann_save, "money = 0"));
    assert!(has(ann_save, &format!("{batteries}6,")));
    assert!(has(bob_save, "money = 4000"));
    assert!(!has(bob_save, &batteries));
    // Ann stayed in the other system. Bob died there and came back in his
    // base, left, logged in and launched again.
    assert!(has(ann_save, "system = he03"));
    assert!(has(bob_save, "system = he01"));
    let entered = |client: &Client| {
        let states = states(client);
        ["3", "2"].map(|id| states.iter().filter(|s| *s == id).count())
    };
    assert_eq!(entered(&ann), [1, 1], "bases and spaces");
    assert_eq!(entered(&bob), [3, 2], "bases and spaces");
}
