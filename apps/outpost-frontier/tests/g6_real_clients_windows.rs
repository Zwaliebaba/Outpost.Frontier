//! Pictures of every window two players use on a server: the dealers, the
//! news, the job board, the bar's panels in the base and in space, with a
//! group, a job and a chat in them, and the cargo scanner. The log says what
//! each picture must show; whoever changes a window looks at them. (The
//! trade's are in `g6_real_clients_together.rs`; what the windows say is
//! tested without a renderer in `remote_login.rs`.)
//!
//! It runs as `g6_real_clients.rs` does, whose module says how.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

#[path = "support/real_clients.rs"]
mod real_clients;
use real_clients::{
    Client, LAUNCH, LEAVE, STOP, Server, dumped_texts, end_both, group_window, install_dir,
    opening, report, states, texts,
};

const CLIENT_WAIT: Duration = Duration::from_secs(1200);

/// A picture: its label, what it must show, and the texts of it that the
/// tree dump has.
type Picture = (&'static str, &'static str, &'static [&'static str]);

const ANN: &[Picture] = &[
    (
        "own-weapons",
        "both guns on Class 2 mounts, an empty Class 3 one, mine, countermeasure; the ship",
        &[
            "Justice Mk I (Class 1)",
            "Gun/Missile-Class 3",
            "Mine",
            "Countermeasure",
        ],
    ),
    (
        "own-equipment",
        "the shield, an empty thruster mount",
        &["INVENTORY"],
    ),
    (
        "own-selected",
        "the first gun marked, its text and its picture",
        &["ITEM INFOCARD"],
    ),
    (
        "equip-dealer",
        "Ann's list with the mounts on the left, the dealer's on the right, the welcome",
        &[
            "DEALER",
            "INVENTORY",
            "Lavablade Mk I (Class 1)",
            "Gun/Missile-Class 3",
        ],
    ),
    (
        "equip-gun-off",
        "the gun last in Ann's list, marked, SELL and its price",
        &["SELL"],
    ),
    (
        "equip-gun-sold",
        "2150 credits, a free Class 2 mount",
        &["CREDITS $2,150"],
    ),
    (
        "commodity-dealer",
        "five goods with their prices, the welcome",
        &["Boron", "DEALER"],
    ),
    ("ship-dealer", "three ships, Ann's own with its price", &[]),
    (
        "ship-chosen",
        "the first ship turning in the view, its price",
        &[],
    ),
    (
        "ship-package",
        "Ann's things on the new ship's mounts, the price",
        &["Cargo Transfer"],
    ),
    ("invite-line", "the chat's line with /invite bob", &[]),
    (
        "job-map",
        "Cinderwell with the job's place, the objectives on the left",
        MAP,
    ),
    (
        "job-status",
        "the player's status, the police's reputation bar",
        STATUS,
    ),
    (
        "job-inventory",
        "one gun, a free Class 2 mount",
        &["INVENTORY", "CREDITS $2,150"],
    ),
    ("job-log", "the objective and the job's text", LOG),
    (
        "job-chat",
        "both players with group 1 and Cinderwell; the history",
        &[],
    ),
    ("job-group", "LEAVE GROUP and that nothing is asked", &[]),
    (
        "job-info",
        "Planet Whiteharbor: ships and goods for sale",
        &["CURRENT INFORMATION"],
    ),
    (
        "briefing",
        "MISSION BRIEFING, CONTINUE, the job's text beside the map",
        BRIEFING,
    ),
    ("space-map", "the job's place, both ships' marks", MAP),
    ("space-status", "the status, more factions", STATUS),
    (
        "space-inventory",
        "one gun, a free Class 2 mount",
        &["INVENTORY", "CREDITS $2,150"],
    ),
    ("space-log", "the objective and the job's text", LOG),
    (
        "space-chat",
        "both players with group 1 and Cinderwell; the history",
        &[],
    ),
    ("space-group", "LEAVE GROUP and that nothing is asked", &[]),
    (
        "space-info",
        "Bob: pilot, attitude, health, shield, the Navy",
        &["STARFLIER"],
    ),
    (
        "scanner",
        "Bob's ship in the view, what he carries",
        &["SCAN CARGO"],
    ),
];

const BOB: &[Picture] = &[
    (
        "own-status",
        "the player's status, the police's reputation bar",
        STATUS,
    ),
    ("own-log", "that there is no job", &["NEURAL NET LOG"]),
    (
        "own-info",
        "Planet Whiteharbor: ships and goods for sale",
        &["CURRENT INFORMATION"],
    ),
    (
        "invitation",
        "Ann's invitation, ACCEPT and DECLINE INVITATION",
        &[],
    ),
    ("bar", "the bar with its people", &[]),
    ("bar-news", "the news, a headline marked, its text", &[]),
    (
        "job-board",
        "five jobs with their pay, the first one's text",
        &["JOB BOARD", "ACCEPT JOB"],
    ),
    (
        "job-chosen",
        "the second job marked, its text",
        &["JOB BOARD", "ACCEPT JOB"],
    ),
    (
        "job-map",
        "Cinderwell with the job's place, the objectives on the left",
        MAP,
    ),
    ("job-log", "the objective and the job's text", LOG),
    (
        "job-chat",
        "both players with group 1 and Cinderwell; the history",
        &[],
    ),
    (
        "briefing",
        "MISSION BRIEFING, CONTINUE, the job's text beside the map",
        BRIEFING,
    ),
    ("space-map", "the job's place, both ships' marks", MAP),
    (
        "space-chat",
        "both players with group 1 and Cinderwell; the history",
        &[],
    ),
];

const MAP: &[&str] = &["CINDERWELL", "PHYSICAL MAP", "Abort Mission"];
const BRIEFING: &[&str] = &["MISSION BRIEFING", "CONTINUE", "CINDERWELL"];
const STATUS: &[&str] = &["PLAYER STATUS", "REPUTATION", "Helion Police, Inc."];
const LOG: &[&str] = &["NEURAL NET LOG"];

/// A panel of the bar opened, taken and closed.
fn panel(label: &str, command: &str) -> String {
    format!(
        "command {command}
wait 150
dump {label}
command {command}
wait 90
"
    )
}

/// The panels of `when`, in this order.
fn panels(when: &str, which: &[(&str, &str)]) -> String {
    let mut script = String::new();
    for (name, command) in which {
        script += &panel(&format!("{when}-{name}"), command);
    }
    script
}

const ALL: &[(&str, &str)] = &[
    ("map", "USER_NAV_MAP"),
    ("status", "USER_PLAYER_STATS"),
    ("inventory", "USER_INVENTORY"),
    ("log", "USER_STORY_STAR"),
    ("chat", "USER_CHAT_WINDOW"),
    ("group", "USER_GROUP_WINDOW"),
    ("info", "USER_HELP"),
];

/// The other room `room` and its button `button`, whose window opens.
fn vendor(room: &str, button: &str, label: &str) -> String {
    format!(
        "clickat {room}
wait 330
clickat {button}
wait 200
dump {label}
"
    )
}

/// The launch with a job: its briefing comes before space and waits for
/// CONTINUE.
const LAUNCH_WITH_A_JOB: &str = "clickat ButtonControl1
wait 150
clickat RoomControl2
waitscreen client 8 1800
wait 90
dump briefing
clickat NavMapContinueButton
waitscreen client 2 1800
";

/// The open window closed; the room's bar comes back slowly.
const CLOSE: &str = "command USER_CANCEL
wait 150
";

/// A line of the chat: letters, `/` and blanks, sent when `label` was taken.
fn say(line: &str, label: &str) -> String {
    let mut script = "command USER_CHAT\nwait 10\n".to_owned();
    for c in line.to_ascii_uppercase().bytes() {
        // `VK_OEM_2` is the slash's key.
        let key = if c == b'/' { 191 } else { c };
        let _ = write!(script, "key {key}\nwait 2\n");
    }
    let _ = write!(script, "wait 10\ndump {label}\nkey 13\nwait 30\n");
    script
}

fn sessions() -> [String; 2] {
    let ann = format!(
        "command USER_INVENTORY
wait 150
dump own-weapons
clickat Filter_Equipment
wait 60
dump own-equipment
clickat Filter_Weapons
wait 30
clickat ItemButton1
wait 60
dump own-selected
command USER_INVENTORY
wait 90
{equipment}clickat EquipToggle1
wait 60
dump equip-gun-off
clickat BuySellTradeButton
wait 60
dump equip-gun-sold
{CLOSE}{goods}{CLOSE}{ships}clickat ShipTraderShipNameFrame0
wait 90
dump ship-chosen
clickat ShipTraderBuyButton
wait 120
dump ship-package
clickat BackToShipDealer
wait 90
{CLOSE}{invite}meet invited 5400
meet group 1200
{hello}meet job 5400
wait 60
{job}{LAUNCH_WITH_A_JOB}{STOP}select player
wait 40
command USER_MANEUVER_GOTO
wait 600
{space}select player
wait 40
command USER_SCAN_CARGO
wait 90
dump scanner
{CLOSE}meet end 7200
{LEAVE}",
        equipment = vendor("ButtonControl4", "RoomControl3", "equip-dealer"),
        goods = vendor("ButtonControl3", "RoomControl2", "commodity-dealer"),
        ships = vendor("ButtonControl5", "RoomControl3", "ship-dealer"),
        invite = say("/invite bob", "invite-line"),
        hello = say("/g hello", "hello-line"),
        job = panels("job", ALL),
        space = panels("space", ALL),
    );
    let some = [ALL[0], ALL[3], ALL[4]];
    let bob = format!(
        "{own}meet invited 7200
wait 60
{accept}meet group 900
{news}{CLOSE}clickat RoomControl2
wait 200
dump job-board
clickat MissionVendorSummaryBox1
wait 60
dump job-chosen
clickat MissionVendorAcceptButton
wait 150
meet job 1200
wait 60
{job}{LAUNCH_WITH_A_JOB}{STOP}wait 700
{space}meet end 7200
{LEAVE}",
        own = panels("own", &[ALL[1], ALL[3], ALL[6]]),
        accept = group_window("invitation", "BtnAccept"),
        news = vendor("ButtonControl2", "RoomControl1", "bar-news").replacen(
            "wait 330\n",
            "wait 330\ndump bar\n",
            1
        ),
        job = panels("job", &some),
        space = panels("space", &[ALL[0], ALL[4]]),
    );
    let opening = |name| {
        let opening = opening(name);
        let base = opening.strip_suffix(LAUNCH);
        base.expect("the opening ends with the launch").to_owned()
    };
    [opening("Ann") + &ann, opening("Bob") + &bob]
}

fn must_show(name: &str, label: &str, must: &str) -> String {
    format!("{name} {label}: must show {must}")
}

/// Each picture was taken and its texts are in it; the log says what else
/// must be seen. The pictures that miss something.
fn check(client: &Client, pictures: &[Picture]) -> Vec<String> {
    let dumps = dumped_texts(client);
    let mut missing = Vec::new();
    println!("--- {}: the pictures", client.name);
    for (label, must, needed) in pictures {
        println!("  {}", must_show(client.name, label, must));
        let Some((_, texts)) = dumps.iter().find(|d| d.0 == *label) else {
            missing.push(format!("{} {label}: not taken", client.name));
            continue;
        };
        for text in *needed {
            if !texts.iter().any(|(_, t)| t.contains(text)) {
                missing.push(format!("{} {label}: no {text:?}", client.name));
            }
        }
    }
    missing
}

#[test]
fn two_real_clients_open_every_window() {
    let Some(bin) = std::env::var_os("OUTPOST_G62").map(PathBuf::from) else {
        println!("OUTPOST_G62 is not set: the pictures of the windows were not taken");
        return;
    };
    let out = std::env::var_os("OUTPOST_G62_OUT").map_or_else(
        || std::env::temp_dir().join(format!("outpost-g62-{}", std::process::id())),
        PathBuf::from,
    );
    let out = out.join("windows");
    std::fs::create_dir_all(out.join("meet")).unwrap();
    let line =
        |name: &'static str| move |(label, must, _): &Picture| must_show(name, label, must) + "\n";
    let list = ANN
        .iter()
        .map(line("Ann"))
        .chain(BOB.iter().map(line("Bob")));
    std::fs::write(out.join("pictures.txt"), list.collect::<String>()).unwrap();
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

    let mut failed = [report(&ann), report(&bob)].concat();
    for client in [&ann, &bob] {
        texts(client);
        println!("--- {}: states {:?}", client.name, states(client));
    }
    failed.extend(check(&ann, ANN));
    failed.extend(check(&bob, BOB));
    assert_eq!(ended, [true; 2], "Ann and Bob ended well");
    assert!(failed.is_empty(), "{failed:#?}");
}
