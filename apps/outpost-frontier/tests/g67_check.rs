//! Scratch, never merged: the copied folder's game joins the guide's server.
use std::path::PathBuf;

#[path = "support/real_clients.rs"]
mod real_clients;
use real_clients::{Client, LEAVE, opening, typed};

#[test]
fn the_copied_game_joins() {
    let Some(game) = std::env::var_os("G67_GAME").map(PathBuf::from) else {
        return;
    };
    let out = PathBuf::from(std::env::var_os("G67_OUT").unwrap());
    let server = std::env::var("G67_SERVER").unwrap();
    let script = opening("Ann")
        .replace("waitscreen menu 1 1800", "waitscreen menu 1 9000")
        .replace(
            "click Connect\n",
            &format!(
                "click Connect\nwait 30\ndump password\n{}clickat PromptOk\nwait 30\n",
                typed("abc1")
            ),
        );
    let script = format!("{script}wait 150\ndump space\n{LEAVE}");
    let exe = game.join("OutpostFrontier.exe");
    let mut ann = Client::start(&exe, &game, &out, &server, ("Ann", &script));
    ann.end();
    for line in ann.records("session.jsonl") {
        println!("{}", line.chars().take(400).collect::<String>());
    }
}
