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
//! - multiplayer only, which Phase 6 covers;
//! - a page file the client never loads.
//!
//! - `every_screen_is_classified` fails when a source has a screen the
//!   inventory does not list, or the inventory lists one no source has.
//! - `compared_screens_name_their_comparison` fails when a compared
//!   screen's test file is missing or does not name the screen.
//! - `screens_without_a_comparison` prints the planned screens and fails
//!   when one is planned under anything but [`ALLOWED_PLANS`] (O62: the
//!   report became failing once the list was down to the screens already
//!   planned), so a new screen without a comparison fails CI.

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
    /// brings its comparison. No screen is planned since G5.1's last one
    /// (`MissionLogMoveToNNWindow`, P5.11) was compared; a new screen may be.
    #[allow(dead_code)]
    Planned(&'static str),
    /// A control of another screen, judged with that screen's tree.
    PartOf(&'static str),
    /// Created only in multiplayer (Phase 6).
    Multiplayer,
    /// A page file the client never loads: `menu_enter_state.cpp` opens
    /// only the five `kPage*` pages.
    NotLoaded,
}

/// Where a screen comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Factory,
    Page,
}

use Source::{Factory, Page};
use Status::{Compared, Multiplayer, NotLoaded, PartOf, Planned};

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
        Compared("nn_panels_data.rs", "NeuroNetNavMap"),
    ),
    (
        Factory,
        "NeuroNetStoryStar",
        Compared("nn_panels_data.rs", "NeuroNetStoryStar"),
    ),
    (Factory, "NN_Help", Compared("nn_panels_data.rs", "NN_Help")),
    (
        Factory,
        "NN_CommodityByBase",
        Compared("cargo_data.rs", "NN_CommodityByBase"),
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
    (
        Factory,
        "NN_News",
        Compared("bar_vendors_data.rs", "NN_News"),
    ),
    (
        Factory,
        "NN_MissionVendor",
        Compared("bar_vendors_data.rs", "NN_MissionVendor"),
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
        Compared("nn_panels_data.rs", "NN_Pause"),
    ),
    (
        Factory,
        "NN_LoadSave",
        Compared("nn_panels_data.rs", "NN_LoadSave"),
    ),
    (Factory, "NN_Exit", Compared("nn_panels_data.rs", "NN_Exit")),
    (
        Factory,
        "NN_Confirm",
        Compared("nn_panels_data.rs", "NN_Confirm"),
    ),
    (Factory, "NN_Error", Compared("cargo_data.rs", "NN_Error")),
    (
        Factory,
        "NN_Prompt",
        Compared("nn_panels_data.rs", "NN_Prompt"),
    ),
    (
        Factory,
        "NN_GroupControl",
        Compared("client_context_data.rs", "NN_GroupControl"),
    ),
    // P5.11 (owner, 2026-11-30): the mission windows, a script's offer box
    // and the cargo scanner, stream D's.
    (
        Factory,
        "MissionObjectiveWindow",
        Compared("port_runs_data.rs", "MissionObjectiveWindow"),
    ),
    (
        Factory,
        "MissionLogMoveToNNWindow",
        Compared("port_runs_data.rs", "MissionLogMoveToNNWindow"),
    ),
    (
        Factory,
        "MissionLogMoveFromNNWindow",
        Compared("port_runs_data.rs", "MissionLogMoveFromNNWindow"),
    ),
    (
        Factory,
        "NeuroNetMissionMessage",
        Compared("port_runs_data.rs", "NeuroNetMissionMessage"),
    ),
    // Juni's mission offer in M01A (`mission_offer.txt`, run o1).
    (
        Factory,
        "NN_OfferDialog",
        Compared("port_runs_data.rs", "NN_OfferDialog"),
    ),
    // The whole client's scanner run (n1) against the C++ client's.
    (
        Factory,
        "NN_Scanner",
        Compared(
            "../../../apps/outpost-frontier/tests/hud_flight.rs",
            "NN_Scanner",
        ),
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
    (Page, "page_credits.page", NotLoaded),
    (Page, "page_tutorial.page", NotLoaded),
    (Page, "page_accountselect.page", Multiplayer),
    (Page, "page_characterselect.page", Multiplayer),
    (Page, "page_charactercreate.page", Multiplayer),
    (Page, "page_serverselect.page", Multiplayer),
    (Page, "page_shipcreate.page", NotLoaded),
];

/// The only plans a screen without a comparison may name: stream D's
/// P5.11 windows (owner, 2026-11-30). Every other screen has its
/// comparison.
const ALLOWED_PLANS: &[&str] = &["P5.11 (stream D)"];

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
    let mut unplanned = Vec::new();
    for (source, name, status) in INVENTORY {
        match status {
            Planned(why) => {
                println!("no comparison yet: {name} ({source:?}): {why}");
                planned += 1;
                if !ALLOWED_PLANS.contains(why) {
                    unplanned.push(*name);
                }
            }
            PartOf(screens) => println!("part of {screens}: {name}"),
            NotLoaded => println!("never loaded by the client: {name} ({source:?})"),
            Compared(..) | Multiplayer => {}
        }
    }
    let count = |f: fn(&Status) -> bool| INVENTORY.iter().filter(|(_, _, s)| f(s)).count();
    println!(
        "screens: {} compared (+{} HUD elements), {planned} without a comparison, {} parts, \
         {} multiplayer, {} never loaded",
        count(|s| matches!(s, Compared(..))),
        game_app::hud::FACTORIES.len(),
        count(|s| matches!(s, PartOf(_))),
        count(|s| matches!(s, Multiplayer)),
        count(|s| matches!(s, NotLoaded)),
    );
    assert!(
        unplanned.is_empty(),
        "screens without a comparison outside {ALLOWED_PLANS:?}: {unplanned:?}"
    );
}
