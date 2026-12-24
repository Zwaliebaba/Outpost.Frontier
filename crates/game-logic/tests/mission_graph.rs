//! The story missions' trigger graphs: whether each of the fourteen
//! missions can reach its success at all, read off the parsed scripts of
//! `outdir/` without running them.
//!
//! The rules are `support/graph.rs`'s.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use game_logic::content::mission::{self, CHAPTERS};
use game_logic::server::Cx;

#[path = "support/graph.rs"]
mod graph;
#[path = "support/story.rs"]
mod story;

use graph::Mission;

/// The triggers that become active and can never fire, in the reference
/// either:
///
/// - Mission 6: two switches other triggers watch. They wait for a player's
///   death by the label `Player`, which no object carries, and are meant to
///   be only on or off.
/// - Mission 8 and 13: slips of the data (`gangster` where the ships have
///   `gangsters`, `GamaWing_1` where none is). Each would say one line.
const NEVER: [(&str, &[&str]); 3] = [
    ("Mission_06", &["bool_cheating", "bool_2ndrace"]),
    (
        "Mission_08",
        &["gangster1", "gangster2", "gangster3", "gangster4"],
    ),
    ("Mission_13", &["gama1_down", "gama2_down"]),
];

/// How many triggers of each mission nothing activates.
const IDLE: [usize; 14] = [36, 18, 16, 14, 45, 19, 17, 12, 10, 7, 104, 17, 61, 26];

/// `SUCCEED` (`mission_state_from_name`).
fn succeed() -> i32 {
    mission::action::mission_state_from_name(b"SUCCEED")
}

#[test]
fn every_mission_can_reach_its_success() {
    let Some((mut world, mut logic)) = story::started() else {
        println!("outdir/ is missing: no missions");
        return;
    };
    let mut solars = BTreeSet::new();
    for system in world
        .data()
        .universe
        .systems
        .keys()
        .copied()
        .collect::<Vec<_>>()
    {
        for spawn in world.system_solar_spawns(system) {
            solars.insert(spawn.nickname);
        }
    }
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    story::register_player(&mut cx);
    let mut report = String::new();
    let mut stuck = Vec::new();
    for (index, (name, _)) in CHAPTERS.iter().enumerate() {
        let script = story::make(&mut cx, index);
        let m = Mission {
            s: &script,
            dialogs: &cx.logic.content.state.mission_dialogs,
            solars: &solars,
        };
        let r = m.walk();
        let mut never = BTreeSet::new();
        let _ = writeln!(
            report,
            "{}: {} triggers, {} can become active, {} can fire; states {:?}",
            name,
            script.triggers.len(),
            r.active.len(),
            r.fired.len(),
            r.states
        );
        for id in r.active.difference(&r.fired) {
            let why = match script.triggers.get(id) {
                None => "is not in the file".to_owned(),
                Some(t) => t.condition.as_ref().map_or_else(
                    || "has no condition".to_owned(),
                    |c| m.blocked(&r, c).unwrap_or_default(),
                ),
            };
            let _ = writeln!(report, "    {}: {why}", m.trigger(*id));
            never.insert(m.trigger(*id).to_ascii_lowercase());
        }
        let idle = script.triggers.keys().filter(|t| !r.active.contains(t));
        let idle: Vec<_> = idle.map(|t| m.trigger(*t)).collect();
        let _ = writeln!(report, "    nothing activates {}: {idle:?}", idle.len());
        let expected: BTreeSet<_> = NEVER
            .iter()
            .filter(|(mission, _)| mission == name)
            .flat_map(|(_, triggers)| triggers.iter().map(|t| (*t).to_owned()))
            .collect();
        assert_eq!(never, expected, "{report}");
        // What nothing activates never runs, in `Content.dll` either:
        // leftovers of the missions' making. A change of the number is a
        // change of the data or of the parsers.
        assert_eq!(idle.len(), IDLE[index], "{name}: {idle:?}");
        if !r.states.contains(&succeed()) {
            stuck.push((*name).to_owned());
        }
    }
    println!("{report}");
    assert!(stuck.is_empty(), "no success in {stuck:?}\n{report}");
}
