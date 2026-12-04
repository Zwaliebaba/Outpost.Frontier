//! D1151: the player information sheet's statistics in single player. The
//! sheet's once-a-second request (`IServer::RequestPlayerStats`) reaches
//! the in-process server's handling (`OnPlayerStatsRequest`, unchanged),
//! whose answer comes back through IClient slot 94
//! (`SendCommonRequestPlayerStats`) and fills the open sheet.

use std::path::PathBuf;

use game_app::login::{
    LoginSettings, connect, find_restart_character, login_to_server, request_character_info,
    select_character_by_id,
};
use game_app::neuronet::player_info::{
    self, NnPlayerInfo, PlayerInfoInput, PlayerStats, deliver_player_stats, stats_request,
};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::tick_local_server;
use game_logic::startup::LocalStartupInfo;
use neuron_client::ui::tree::Ui;
use neuron_client::ui::widescreen::Surface;
use outpost_frontier::local_server::{RealClock, start_local_server};

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn the_sheets_request_comes_back_through_slot_94_and_fills_the_sheet() {
    let user = std::env::temp_dir().join(format!("outpost-player-stats-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&user);
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let (mut session, client) =
        start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
    let mut link = ClientLink::new(client, ClientReceiver::new(false));
    assert!(link.receiver.startup(1, 0x36d9));
    let mut t = 0.0;
    let mut now = || {
        t += 0.001;
        t
    };
    let settings = LoginSettings::single_player(1.0);
    assert_eq!(connect(&mut link, Some(&mut session), &mut now), 1);
    assert!(login_to_server(
        &mut link,
        Some(&mut session),
        &settings,
        &mut now
    ));
    assert_eq!(
        request_character_info(&mut link, Some(&mut session), &mut now),
        1
    );
    let restart = find_restart_character(&link.receiver)
        .map(|r| r.character_id.clone())
        .expect("the new game's character");
    assert!(select_character_by_id(
        &mut link,
        Some(&mut session),
        &restart,
        &mut now
    ));
    let tick = |link: &mut ClientLink<_>, session: &mut _| {
        tick_local_server(Some(session), false, 1.0 / 30.0, |s| {
            link.deliver_all(Some(game_app::session::Session::world(s)));
        });
    };
    tick(&mut link, &mut session);
    link.receiver.player.player_stats.clear();

    // The sheet's request, as the client serves it.
    link.send(stats_request());
    for _ in 0..3 {
        tick(&mut link, &mut session);
    }
    let blocks = std::mem::take(&mut link.receiver.player.player_stats);
    assert_eq!(blocks.len(), 1, "one answer through slot 94");
    let stats = PlayerStats::from_block(&blocks[0]).expect("a whole block");
    println!("{stats:?}");
    assert!(stats.worth > 0, "the new game's worth");
    assert!(!stats.reputations.is_empty(), "the factions' feelings");

    // An open sheet takes it.
    let mut ui = Ui::new(Surface::new(1024, 768));
    player_info::register(&mut ui.factory);
    assert_eq!(deliver_player_stats(&mut ui, &blocks), 0, "no sheet open");
    let button = ui.alloc(None);
    // The sheet reads the player's visit map: the factions met.
    let input = PlayerInfoInput {
        single_player: true,
        affiliation: u32::MAX,
        visit_flags: link.receiver.player.visited.clone(),
        ..PlayerInfoInput::default()
    };
    let id = player_info::make(&mut ui, button, input).expect("the sheet");
    assert!(
        ui.widget::<NnPlayerInfo>(id).unwrap().factions.is_empty(),
        "no rows before the answer"
    );
    assert_eq!(deliver_player_stats(&mut ui, &blocks), 1);
    let sheet = ui.widget::<NnPlayerInfo>(id).expect("the sheet");
    println!("{} faction rows", sheet.factions.len());
    assert!(!sheet.factions.is_empty(), "the met factions' rows");
    assert!(
        sheet.factions.iter().all(|f| stats
            .reputations
            .iter()
            .any(|&(g, a)| g == f.group && a == f.attitude)),
        "each row from the answer"
    );
    let _ = std::fs::remove_dir_all(&user);
}
