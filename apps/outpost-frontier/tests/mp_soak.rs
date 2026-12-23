//! The multiplayer soak (P6.6, decision O65 (4); Gate G6.3's client half): a
//! real `OutpostFrontier.exe` plays for an hour on a real
//! `OutpostServer.exe`, through [`soak.txt`]'s minute of commands over and
//! over, with a line of chat now and then. This test starts the client and
//! writes its run's folder; game-app's `soak_data.rs` judges the run there
//! as it does the single-player soak: the memory, the log and the end.
//!
//! Windows only, with a desktop. `OUTPOST_MP_SOAK` names the folder of the
//! executables with the text catalogs beside them, `OUTPOST_MP_SOAK_OUT` the
//! folder to write to and `OUTPOST_MP_SOAK_MINUTES` the length (60 without
//! it). `OUTPOST_MP_SOAK_SERVER` is the address of a server that runs
//! already, the load driver's (P6.2); without it the test starts one of its
//! own, with the traffic and the pirates a player's server has.
//!
//! [`soak.txt`]: ../../../CppSource/OutpostFrontier/oracle/soak.txt
#![cfg(windows)]

use std::path::PathBuf;
use std::time::Duration;

#[path = "support/real_clients.rs"]
mod real_clients;
use real_clients::{Client, LEAVE, Server, install_dir, opening, typed};

/// The single-player soak's script, whose cycle this one repeats.
const SOAK: &str = include_str!("../../../CppSource/OutpostFrontier/oracle/soak.txt");

/// The cycles between two lines of chat.
const CHAT_EVERY: u32 = 5;

/// The client's whole script: `minutes` cycles of a minute after the launch
/// and the `space` dump the judge starts from.
fn script(minutes: u32) -> String {
    let cycle = SOAK.split("# cycle\n").nth(1).expect("soak.txt's cycle");
    let hello = typed("still here");
    let mut script = format!("{}wait 300\ndump space\n", opening("Soak"));
    for minute in 0..minutes {
        script += cycle;
        if minute % CHAT_EVERY == 0 {
            // To the system, as the chat window opens.
            script += &format!("command USER_CHAT\nwait 10\n{hello}key 13\nwait 30\n");
        }
    }
    script + LEAVE
}

#[test]
fn a_client_plays_for_an_hour_on_a_server() {
    let Some(bin) = std::env::var_os("OUTPOST_MP_SOAK").map(PathBuf::from) else {
        println!("OUTPOST_MP_SOAK is unset: no soak");
        return;
    };
    let out = std::env::var_os("OUTPOST_MP_SOAK_OUT").map(PathBuf::from);
    let out = out.expect("OUTPOST_MP_SOAK_OUT");
    let minutes = std::env::var("OUTPOST_MP_SOAK_MINUTES")
        .ok()
        .map_or(60, |m| m.parse().expect("the minutes"));
    std::fs::create_dir_all(&out).unwrap();
    let install = install_dir(&out, true);
    let (mut own, address) = match std::env::var("OUTPOST_MP_SOAK_SERVER") {
        Ok(address) => (None, address),
        Err(_) => {
            let mut server = Server::start(&bin.join("OutpostServer.exe"), &install, &out);
            let address = server.wait_for("Listening on ");
            server.wait_for("Server running, ready for log in.");
            (Some(server), address)
        }
    };
    let mut client = Client::start(
        &bin.join("OutpostFrontier.exe"),
        &install,
        &out,
        address.trim(),
        ("Soak", &script(minutes)),
    );
    // Half an hour more than its script, for slow frames.
    client.end_within(Duration::from_secs(u64::from(minutes + 30) * 60));
    // The judge reads the log beside the run's records.
    let dir = out.join("Soak");
    std::fs::copy(
        dir.join("user").join("FLSpew.txt"),
        dir.join("run").join("FLSpew.txt"),
    )
    .expect("the client's log");
    if let Some(server) = own.as_mut() {
        server.quit();
    }
}
