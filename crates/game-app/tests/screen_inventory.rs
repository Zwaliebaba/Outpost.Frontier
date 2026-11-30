//! Gate G5's screen inventory, G5.1 (decision O62): every screen the C++
//! single-player client can open, and the client-oracle tree comparison that
//! judges each.
//!
//! The screens come from three sources:
//! - the client's window factories: every `WINFACTORY` the game owns
//!   (`neuron_client::ui::factory::CLASSES` with [`Owner::Game`]); the
//!   toolkit's generic controls are parts of screens, not screens;
//! - the front-end's page files (`outdir/data/INTERFACE/INTRO/*.page`);
//! - the HUD's elements (`game_app::hud::FACTORIES`, the `HUDFACTORY`
//!   chain), all compared by `hud_data.rs` ([`HUD_STATUS`]).
//!
//! The roots the client makes as plain `WinControl`s by name (the
//! briefing parent, the loading bar, the base's walk panel) are not
//! factories; the start-up's (`BriefingParentWindow`, `LoadingProgressBar`,
//! `ToolTip`, `Rollover`) are judged by `boot_interface_data.rs` and
//! `loading_screen_data.rs`, and the walk panel is P6.3's walk mode.
//!
//! [`INVENTORY`] classifies each one:
//! - compared, naming the test that judges its tree;
//! - planned, naming the work package that brings its comparison;
//! - part of another screen;
//! - multiplayer only, which Phase 6 covers.
//!
//! - `every_screen_is_classified` fails when a source has a screen the
//!   inventory does not list, or the inventory lists one no source has.
//! - `compared_screens_name_their_comparison` fails when a compared
//!   screen's test file is missing or does not name the screen.
//! - `screens_without_a_comparison` prints the planned screens. It is a
//!   report for now (O62: "the test can start as a report"). It becomes
//!   failing once the list is down to the screens already planned.

use std::collections::BTreeSet;
use std::path::PathBuf;

use neuron_client::ui::factory::{CLASSES, Owner};

/// Where a screen's tree comparison stands.
#[derive(Clone, Copy, Debug)]
enum Status {
    /// Compared with the C++ client's dump: the test file under
    /// `crates/game-app/tests/` and a text it contains (the screen's class
    /// or the dump label it reads).
    Compared(&'static str, &'static str),
    /// Not compared yet; the work package (or the open question) that
    /// brings its comparison.
    Planned(&'static str),
    /// A control of another screen, judged with that screen's tree.
    PartOf(&'static str),
    /// Created only in multiplayer (Phase 6).
    Multiplayer,
}

/// Where a screen comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Factory,
    Page,
}

use Source::{Factory, Page};
use Status::{Compared, Multiplayer, PartOf, Planned};

/// Every screen of the three sources, with its status.
const INVENTORY: &[(Source, &str, Status)] = &[
    // The NeuroNet bar and its panels.
    (
        Factory,
        "NN_MainButton",
        Compared("neuronet_data.rs", "NN_MainButton"),
    ),
    (
        Factory,
        "NN_ArrivalText",
        Compared("neuronet_data.rs", "NN_ArrivalText"),
    ),
    (
        Factory,
        "NN_PlayerInfo",
        Compared("player_info_data.rs", "NN_PlayerInfo"),
    ),
    (
        Factory,
        "NeuroNetNavMap",
        Planned("P5.10: claude/p5-stream-a-navmap"),
    ),
    (
        Factory,
        "NeuroNetStoryStar",
        Planned("P5.10: claude/p5-stream-a-nn-panels"),
    ),
    (
        Factory,
        "NN_Help",
        Planned("P5.10: claude/p5-stream-a-nn-panels"),
    ),
    (
        Factory,
        "NN_CommodityByBase",
        Planned("P5.10: the inventory's commodity-by-base view"),
    ),
    // The base screens.
    (Factory, "NavBar", Compared("navbar_data.rs", "NavBar")),
    (
        Factory,
        "NN_Repair",
        Compared("repair_data.rs", "NN_Repair"),
    ),
    (
        Factory,
        "NN_ShipTrader",
        Compared("ship_trader_data.rs", "NN_ShipTrader"),
    ),
    (
        Factory,
        "NN_Dealer",
        Compared("dealer_data.rs", "NN_Dealer"),
    ),
    (
        Factory,
        "NN_Inventory",
        Compared("dealer_data.rs", "NN_Inventory"),
    ),
    (Factory, "NN_News", Planned("P5.10: the bar's news vendor")),
    (
        Factory,
        "NN_MissionVendor",
        Planned("P5.10: the bar's mission vendor"),
    ),
    (
        Factory,
        "CargoBarControl",
        PartOf("NN_Repair, NN_Inventory"),
    ),
    (Factory, "ShipViewControl", PartOf("NN_ShipTrader")),
    // The shared windows and dialogs.
    (
        Factory,
        "NN_Preferences",
        Compared("client_run_data.rs", "menu_walk"),
    ),
    (
        Factory,
        "NN_Pause",
        Planned("P5.10: claude/p5-stream-a-pause"),
    ),
    (
        Factory,
        "NN_LoadSave",
        Planned("P5.10: claude/p5-stream-a-pause"),
    ),
    (
        Factory,
        "NN_Exit",
        Planned("P5.2: TypeSelect's cancel (D1102)"),
    ),
    (
        Factory,
        "NN_Confirm",
        Planned("P5.10: the pause menu's quit"),
    ),
    (
        Factory,
        "NN_Error",
        Planned("P5.1: the connection and login errors (D1109)"),
    ),
    (Factory, "NN_Prompt", Planned("P5.10: the NeuroNet prompts")),
    (
        Factory,
        "NN_GroupControl",
        Compared("client_context_data.rs", "NN_GroupControl"),
    ),
    // The mission windows: no oracle script runs a mission yet.
    (
        Factory,
        "MissionObjectiveWindow",
        Planned("not in the plan: a mission run"),
    ),
    (
        Factory,
        "MissionLogMoveToNNWindow",
        Planned("not in the plan: a mission run"),
    ),
    (
        Factory,
        "MissionLogMoveFromNNWindow",
        Planned("not in the plan: a mission run"),
    ),
    (
        Factory,
        "NeuroNetMissionMessage",
        Planned("not in the plan: a mission run"),
    ),
    (
        Factory,
        "NN_OfferDialog",
        Planned("not in the plan: a script's bar offer"),
    ),
    // Space.
    (
        Factory,
        "NN_Scanner",
        Planned("not in the plan: the cargo scanner (P5.7 or P5.10)"),
    ),
    // Multiplayer.
    (Factory, "ChatControl", Multiplayer),
    (Factory, "ChatTextInputDisplay", Multiplayer),
    (Factory, "BlockingDialog", Multiplayer),
    (Factory, "ServerFilterDialog", Multiplayer),
    (Factory, "NN_NetworkOperation", Multiplayer),
    (Factory, "NN_Trade", Multiplayer),
    (Factory, "UIShipViewControl", Multiplayer),
    (Factory, "UIWinDeform", Multiplayer),
    // The front-end's pages.
    (
        Page,
        "page_charselectsingle.page",
        Compared("page_data.rs", "PAGE_FILE"),
    ),
    (Page, "page_credits.page", Planned("P5.2: the credits")),
    (
        Page,
        "page_tutorial.page",
        Planned("P5.2: the tutorial page"),
    ),
    (Page, "page_accountselect.page", Multiplayer),
    (Page, "page_characterselect.page", Multiplayer),
    (Page, "page_charactercreate.page", Multiplayer),
    (Page, "page_serverselect.page", Multiplayer),
    (Page, "page_shipcreate.page", Multiplayer),
];

/// The HUD's elements: `hud_data.rs` compares all of them with the C++
/// client's first dump in space.
const HUD_STATUS: Status = Compared("hud_data.rs", "huditem");

fn tests_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn pages() -> BTreeSet<String> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data/INTERFACE/INTRO");
    std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_ascii_lowercase())
        .filter(|n| n.ends_with(".page"))
        .collect()
}

fn listed(source: Source) -> BTreeSet<String> {
    INVENTORY
        .iter()
        .filter(|(s, _, _)| *s == source)
        .map(|(_, n, _)| n.to_ascii_lowercase())
        .collect()
}

#[test]
fn every_screen_is_classified() {
    let factories: BTreeSet<String> = CLASSES
        .iter()
        .filter(|(_, owner)| *owner == Owner::Game)
        .map(|(n, _)| n.to_ascii_lowercase())
        .collect();
    for (source, found) in [(Factory, factories), (Page, pages())] {
        let listed = listed(source);
        let missing: Vec<_> = found.difference(&listed).collect();
        let stale: Vec<_> = listed.difference(&found).collect();
        assert!(
            missing.is_empty(),
            "{source:?} screens not in the inventory: {missing:?}"
        );
        assert!(
            stale.is_empty(),
            "{source:?} entries no source has: {stale:?}"
        );
    }
    assert_eq!(game_app::hud::FACTORIES.len(), 11, "the HUD's elements");
}

#[test]
fn compared_screens_name_their_comparison() {
    let hud = game_app::hud::FACTORIES
        .iter()
        .map(|_| ("HUD element", HUD_STATUS));
    let all = INVENTORY.iter().map(|&(_, n, s)| (n, s)).chain(hud);
    let mut compared = 0;
    for (name, status) in all {
        let Compared(file, needle) = status else {
            continue;
        };
        let path = tests_dir().join(file);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{name}: {}: {e}", path.display()));
        assert!(
            text.contains(needle),
            "{name}: {file} does not name {needle:?}"
        );
        compared += 1;
    }
    // A comparison of nothing fails.
    assert!(compared > 0);
    println!("{compared} screens name their comparison");
}

#[test]
fn screens_without_a_comparison() {
    let mut planned = 0;
    for (source, name, status) in INVENTORY {
        match status {
            Planned(why) => {
                println!("no comparison yet: {name} ({source:?}): {why}");
                planned += 1;
            }
            PartOf(screens) => println!("part of {screens}: {name}"),
            Compared(..) | Multiplayer => {}
        }
    }
    let count = |f: fn(&Status) -> bool| INVENTORY.iter().filter(|(_, _, s)| f(s)).count();
    println!(
        "screens: {} compared (+{} HUD elements), {planned} without a comparison, {} parts, \
         {} multiplayer",
        count(|s| matches!(s, Compared(..))),
        game_app::hud::FACTORIES.len(),
        count(|s| matches!(s, PartOf(_))),
        count(|s| matches!(s, Multiplayer)),
    );
}
