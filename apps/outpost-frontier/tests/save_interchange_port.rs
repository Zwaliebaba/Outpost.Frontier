//! Gate G5.2 (decision O62), direction 2: the C++ build loads the port's
//! save. This test writes the port's saves; the client-oracle job's
//! `save-interchange` job then runs the C++ client on them, and game-app's
//! `tests/save_interchange_data.rs` compares those runs with the C++ runs
//! from the C++ build's own saves.
//!
//! For each point of game-app's `tests/fixtures/save_matrix.txt`, the user
//! folder the point's C++ run started from (`<root>/<cpp>/user-start`, the
//! job's save recipes applied) is loaded through the in-process server as
//! the single-player client loads it: the connection, the login, the
//! character list, and row 0 of the load page (the newest save, the
//! account's `AutoSave.fl`) selected. After two server frames the server
//! writes the slot again as its single-player autosave writes it
//! (`PlayerData_SaveGame(slot, "AutoSave", null, 0x65c)`, which is what
//! `PlayerData_AutoSave` writes: `game_logic::saves::save_game`), over the
//! loaded `AutoSave.fl`. The folder is then copied to
//! `<root>/<cpp>/user-port`, where the C++ run of direction 2 starts.
//!
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the job's output folder; without it
//! the test prints a notice. `OUTPOST_PORT_RUNS` limits the points as it
//! limits the port runs (a point whose port run is not named is skipped).
//! A point whose C++ run left no `user-start` is reported and skipped; a
//! save that cannot be written fails the test.

use std::path::{Path, PathBuf};

use game_app::login::{
    LoginSettings, connect, login_to_server, request_character_info, select_character_by_id,
};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{Session, tick_local_server};
use game_logic::startup::LocalStartupInfo;
use outpost_frontier::local_server::{LocalSession, RealClock, start_local_server};

/// `PlayerData_AutoSave`'s name and text id (`Server/server_savegame.cpp`).
const AUTOSAVE_NAME: &[u8] = b"AutoSave";
const AUTOSAVE_STRID: u32 = 0x65c;

/// The server frames after the select before the save.
const FRAMES_BEFORE_SAVE: u32 = 2;

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("the user folder copy");
    for entry in std::fs::read_dir(from).expect("the user folder") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a file copy");
        }
    }
}

/// The matrix's points: the point's name, its C++ run and its port run.
fn points() -> Vec<(String, String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/game-app/tests/fixtures/save_matrix.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f[0].to_owned(), f[1].to_owned(), f[2].to_owned())
        })
        .collect()
}

/// The `.fl` files under `dir`, with their paths.
fn saves(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(saves(&path));
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("fl"))
        {
            out.push(path);
        }
    }
    out
}

fn frame(
    link: &mut ClientLink<outpost_frontier::local_server::ClientEnd>,
    session: &mut LocalSession,
) {
    tick_local_server(Some(session), false, 1.0 / 30.0, |s| {
        link.deliver_all(Some(s.world()));
    });
}

/// One point: the save loaded and written again; the written file's path,
/// or why not.
fn write_port_save(user: &Path) -> Result<PathBuf, String> {
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.to_path_buf(),
        seed: 0x4f52_4143,
    };
    let (mut session, client) =
        start_local_server(&info, RealClock::Fixed).map_err(|e| format!("the server: {e:?}"))?;
    let mut link = ClientLink::new(client, ClientReceiver::new(true));
    if !link.receiver.startup(1, 0x36d9) {
        return Err("the receiver's startup".into());
    }
    let mut t = 0.0;
    let mut now = || {
        t += 0.001;
        t
    };
    let settings = LoginSettings::single_player(1.0);
    if connect(&mut link, Some(&mut session), &mut now) != 1 {
        return Err("the connection".into());
    }
    if login_to_server(&mut link, Some(&mut session), &settings, &mut now) != 1 {
        return Err("the login".into());
    }
    if request_character_info(&mut link, Some(&mut session), &mut now) != 1 {
        return Err("the character list".into());
    }
    frame(&mut link, &mut session);
    // Row 0 of the load page: the first listed character that is not the
    // restart file (RefillLists).
    let save = link
        .receiver
        .login
        .characters
        .iter()
        .flat_map(|c| c.records.iter())
        .find(|r| r.is_restart == 0)
        .map(|r| r.character_id.clone())
        .ok_or("no save to load")?;
    if save != b"AutoSave.fl" {
        return Err(format!(
            "row 0 is {}, not AutoSave.fl",
            String::from_utf8_lossy(&save)
        ));
    }
    if !select_character_by_id(&mut link, Some(&mut session), &save, &mut now) {
        return Err("the select".into());
    }
    for _ in 0..FRAMES_BEFORE_SAVE {
        frame(&mut link, &mut session);
    }
    let host = session.host();
    let mut cx = host.cx();
    let slot = cx
        .logic
        .players
        .active_ids()
        .next()
        .ok_or("no player's slot")?;
    if !game_logic::saves::save_game(&mut cx, slot, AUTOSAVE_NAME, None, AUTOSAVE_STRID) {
        return Err("the save was not written".into());
    }
    cx.logic
        .saves
        .last_save_path
        .clone()
        .ok_or_else(|| "no save path".into())
}

#[test]
fn the_port_writes_a_save_at_each_matrix_point() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; no save was written");
        return;
    };
    let only = std::env::var("OUTPOST_PORT_RUNS").unwrap_or_default();
    let mut failures = Vec::new();
    let mut written = 0usize;
    for (name, cpp, port) in points() {
        if only.split_whitespace().next().is_some() && !only.split_whitespace().any(|n| n == port) {
            println!("{name}: {port} not run on this branch (OUTPOST_PORT_RUNS)");
            continue;
        }
        let start = root.join(&cpp).join("user-start");
        if !start.is_dir() {
            println!("{name}: the C++ run {cpp} left no user-start; skipped");
            continue;
        }
        let user =
            std::env::temp_dir().join(format!("outpost-save-port-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&user);
        copy_dir(&start, &user);
        match write_port_save(&user) {
            Ok(path) => {
                let text = std::fs::read(&path).unwrap_or_default();
                let sections: Vec<String> = String::from_utf8_lossy(&text)
                    .lines()
                    .filter(|l| l.starts_with('['))
                    .map(str::to_owned)
                    .collect();
                println!(
                    "{name}: {} ({} bytes), sections {}",
                    path.display(),
                    text.len(),
                    sections.join(" ")
                );
                let out = root.join(&cpp).join("user-port");
                let _ = std::fs::remove_dir_all(&out);
                copy_dir(&user, &out);
                for s in saves(&out) {
                    println!("{name}: in user-port, {}", s.display());
                }
                written += 1;
            }
            Err(why) => failures.push(format!("{name}: {why}")),
        }
        let _ = std::fs::remove_dir_all(&user);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(written > 0, "no matrix point's save was written");
}
