#![forbid(unsafe_code)]
// A window program, as the original's `WinMain` is: a console of its own would
// open beside the game and could take the keyboard and the mouse from it.
#![cfg_attr(windows, windows_subsystem = "windows")]

use game_app::session::{LocalClientEnd, LocalServerRequest, Session};
use game_logic::startup::LocalStartupInfo;
use outpost_frontier::local_server::{RealClock, start_local_server, startup_seed};

/// The program's icon: `ICON103_1.ico`, the original's resource 103
/// (`CppSource/OutpostFrontier/resources/`), copied here.
const ICON: &[u8] = include_bytes!("../resources/OutpostFrontier.ico");

/// `StartServer` in single player: `game-logic`'s in-process server on the
/// loopback (record 0009 point 3), on the oracle's clock in its mode.
fn start(request: &LocalServerRequest) -> Option<(Box<dyn Session>, LocalClientEnd)> {
    let info = LocalStartupInfo {
        install_dir: request.install_dir.clone(),
        user_data: request.user_data.clone(),
        seed: startup_seed(request),
    };
    let clock = if request.oracle {
        RealClock::Fixed
    } else {
        RealClock::Wall(None)
    };
    match start_local_server(&info, clock) {
        Ok((session, client)) => Some((Box::new(session), client)),
        Err(e) => {
            let text = format!("the in-process server did not start: {e}");
            eprintln!("{text}");
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::ERROR,
                &format!("*** ERROR: {text}\n"),
            );
            None
        }
    }
}

fn main() -> std::io::Result<()> {
    game_app::run(&mut start, ICON)
}
