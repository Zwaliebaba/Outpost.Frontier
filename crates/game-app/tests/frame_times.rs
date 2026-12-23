//! The client's frame-time budget (P6.6, decision O65 (4)), read from the
//! tick profile's file (P6.5): `tick_profile.jsonl`, one line a client
//! frame with the milliseconds of the whole frame (`Tick`) and of its
//! sections, as a build with the feature `tick-profile` writes it, in an
//! oracle run's folder or, when the game is simply played, in the user's.
//!
//! `OUTPOST_FRAME_TIMES` names the file; the test prints a table with a line
//! for each scene and nothing is judged yet: the budget is the owner's to
//! set, after a first run on the owner's machine. Without the variable it
//! prints a notice and returns.
//!
//! The way to a file is to play with such a build for ten minutes
//! (design/frame-times.md). The lines are then the minutes of play, each
//! named by the client's state (`state`, carried to the next one): the
//! menu, space or a base.
//!
//! In a script's run a line's `scene` begins a scene, which lasts to the
//! next one. The frame that carries it is left out, as it holds the script's
//! own work (a screenshot). So are the frame of a change of state (its
//! load), the frames of a loading screen (`loading`) and those that drew
//! nothing (`"drawn":false`). `since`, the time from the last frame's start,
//! holds the wait for the frame rate; it only counts the minutes.
//!
//! The file is to hold no name and no path of the player's: a line with any
//! text but a script's labels is refused.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;

/// 60 and 20 frames a second, in milliseconds: what the table counts.
const SIXTIETH_MS: f64 = 1000.0 / 60.0;
const HITCH_MS: f64 = 50.0;

/// The fields of a line that are no section.
const NOT_SECTIONS: [&str; 8] = [
    "frame", "rec", "scene", "state", "since", "Tick", "loading", "drawn",
];
const MINUTE_MS: f64 = 60_000.0;

/// The client's state by its number in the file (P6.5's: the state after the
/// frame).
fn state_name(state: &str) -> String {
    match state {
        "0" => "space",
        "1" => "base",
        "2" => "menu",
        "3" => "briefing",
        _ => "no state",
    }
    .to_owned()
}

/// The first field of the file that is a text and no script's label.
fn foreign_text(file: &str) -> Option<String> {
    file.lines().flat_map(fields).find_map(|(key, value)| {
        let known = ["rec", "scene"].contains(&key) || ["true", "false"].contains(&value);
        (!known && value.parse::<f64>().is_err()).then(|| key.to_owned())
    })
}

/// The key and raw value of each field of a flat JSON line.
fn fields(line: &str) -> Vec<(&str, &str)> {
    let body = line.trim().trim_start_matches('{').trim_end_matches('}');
    let mut out = Vec::new();
    let mut rest = body;
    while let Some((_, after)) = rest.split_once('"') {
        let Some((key, value)) = after.split_once("\":") else {
            break;
        };
        // A string ends at its quote, anything else at the comma.
        let end = match value.strip_prefix('"') {
            Some(text) => text.find('"').map_or(value.len(), |i| i + 2),
            None => value.find(',').unwrap_or(value.len()),
        };
        out.push((key, value[..end].trim_matches('"')));
        rest = &value[end..];
    }
    out
}

/// One scene's frames.
#[derive(Default)]
struct Scene {
    name: String,
    ticks: Vec<f64>,
    /// The longest frame, its number and its sections, the longest first.
    worst: (f64, u32, Vec<(String, f64)>),
    /// Each section's milliseconds, summed.
    sections: BTreeMap<String, f64>,
}

/// The scenes of a file, in its order. The frames before the first script's
/// label, all of them when the game was played, are cut into the minutes of
/// each state.
fn scenes(file: &str) -> Vec<Scene> {
    let named = |name: String| Scene {
        name,
        ..Scene::default()
    };
    let mut out = vec![named("start, minute 1".to_owned())];
    let (mut state, mut played, mut minute) = ("start".to_owned(), 0.0, 1);
    let mut script = false;
    for line in file.lines() {
        let fields = fields(line);
        let field = |key: &str| fields.iter().find(|f| f.0 == key).map(|f| f.1);
        if field("rec") != Some("tick-profile") {
            continue;
        }
        if let Some(name) = field("scene") {
            script = true;
            out.push(named(name.to_owned()));
            continue;
        }
        if !script {
            played += field("since")
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            let next = field("state").map_or_else(|| state.clone(), state_name);
            if next != state || played >= MINUTE_MS * f64::from(minute) {
                while played >= MINUTE_MS * f64::from(minute) {
                    minute += 1;
                }
                state = next;
                out.push(named(format!("{state}, minute {minute}")));
            }
            // The frame that changed the state holds the new one's load.
            if field("state").is_some() {
                continue;
            }
        }
        if field("loading").is_some() || field("drawn") == Some("false") {
            continue;
        }
        let Some(tick) = field("Tick").and_then(|t| t.parse::<f64>().ok()) else {
            continue;
        };
        let scene = out.last_mut().expect("a scene");
        let mut parts: Vec<(String, f64)> = fields
            .iter()
            .filter(|f| !NOT_SECTIONS.contains(&f.0))
            .filter_map(|f| Some((f.0.to_owned(), f.1.parse().ok()?)))
            .collect();
        for (name, ms) in &parts {
            *scene.sections.entry(name.clone()).or_default() += ms;
        }
        if tick > scene.worst.0 {
            parts.sort_by(|a, b| b.1.total_cmp(&a.1));
            let frame = field("frame").and_then(|f| f.parse().ok()).unwrap_or(0);
            scene.worst = (tick, frame, parts);
        }
        scene.ticks.push(tick);
    }
    out.retain(|s| !s.ticks.is_empty());
    out
}

/// The smallest of the sorted `ticks` that `share` of them do not pass.
fn percentile(ticks: &[f64], share: f64) -> f64 {
    let rank = (ticks.len() as f64 * share).ceil().max(1.0);
    let index = (0..ticks.len()).find(|&i| (i + 1) as f64 >= rank);
    ticks[index.unwrap_or(ticks.len() - 1)]
}

/// The table: a line a scene.
fn table(scenes: &[Scene]) -> String {
    let mut out = String::from(
        "| Scene | Frames | Median | 95 % | 99 % | Longest | Over 16.7 ms | Over 50 ms | Most time (ms a frame) | In the longest frame |\n\
         |---|---|---|---|---|---|---|---|---|---|\n",
    );
    for s in scenes {
        let mut ticks = s.ticks.clone();
        ticks.sort_by(f64::total_cmp);
        let over = |ms: f64| ticks.iter().filter(|&&t| t > ms).count();
        let frames = ticks.len() as f64;
        let mut mean: Vec<(String, f64)> = s
            .sections
            .iter()
            .map(|(k, v)| (k.clone(), v / frames))
            .collect();
        mean.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top = |parts: &[(String, f64)]| {
            let parts = parts.iter().take(4);
            let named: Vec<String> = parts.map(|(k, v)| format!("{k} {v:.1}")).collect();
            named.join(", ")
        };
        let _ = writeln!(
            out,
            "| {} | {} | {:.1} | {:.1} | {:.1} | {:.1} (f{}) | {} | {} | {} | {} |",
            s.name,
            ticks.len(),
            percentile(&ticks, 0.5),
            percentile(&ticks, 0.95),
            percentile(&ticks, 0.99),
            s.worst.0,
            s.worst.1,
            over(SIXTIETH_MS),
            over(HITCH_MS),
            top(&mean),
            top(&s.worst.2),
        );
    }
    out
}

#[test]
fn the_frame_times_are_printed() {
    let Some(path) = std::env::var_os("OUTPOST_FRAME_TIMES") else {
        println!("OUTPOST_FRAME_TIMES is unset: no frame times to print");
        return;
    };
    let file = fs::read(&path).expect("the tick profile's file");
    let file = String::from_utf8_lossy(&file);
    assert_eq!(foreign_text(&file), None, "a text that is no label");
    let scenes = scenes(&file);
    assert!(!scenes.is_empty(), "the file has no frame");
    println!("{}", table(&scenes));
}

#[test]
fn the_table_follows_the_scenes() {
    let line = |frame: u32, more: &str, tick: f64| {
        let render = tick - 2.0;
        format!(
            "{{\"frame\":{frame},\"rec\":\"tick-profile\",{more}\"since\":33.3,\"Tick\":{tick},\"Ui\":0.5,\"Game\":{render},\"Present\":1.5}}\n"
        )
    };
    let mut file = String::from("{\"frame\":0,\"rec\":\"other\",\"Tick\":900}\n");
    file += &line(1, "", 5.0);
    // The named frame, a loading frame and one without a draw are left out.
    file += &line(2, "\"scene\":\"a, base\",", 400.0);
    file += &line(3, "\"loading\":2,", 300.0);
    file += &line(4, "\"drawn\":false,", 200.0);
    for frame in 5..104 {
        file += &line(frame, "", 10.0);
    }
    file += &line(104, "", 60.0);
    let scenes = scenes(&file);
    assert_eq!(
        scenes.iter().map(|s| s.ticks.len()).collect::<Vec<_>>(),
        [1, 100]
    );
    let table = table(&scenes);
    let rows: Vec<&str> = table.lines().skip(2).collect();
    assert_eq!(
        rows,
        [
            "| start, minute 1 | 1 | 5.0 | 5.0 | 5.0 | 5.0 (f1) | 0 | 0 | Game 3.0, Present 1.5, Ui 0.5 | Game 3.0, Present 1.5, Ui 0.5 |",
            "| a, base | 100 | 10.0 | 10.0 | 10.0 | 60.0 (f104) | 1 | 1 | Game 8.5, Present 1.5, Ui 0.5 | Game 58.0, Present 1.5, Ui 0.5 |",
        ]
    );
}

#[test]
fn the_minutes_of_play_are_named_by_the_state() {
    let line = |more: &str, since: f64, tick: f64| {
        format!(
            "{{\"frame\":1,\"rec\":\"tick-profile\",{more}\"since\":{since},\"Tick\":{tick},\"Ui\":1.0}}\n"
        )
    };
    let mut file = line("\"state\":2,", 19_000.0, 700.0);
    file += &line("", 1000.0, 2.0);
    file += &line("\"state\":0,", 20_000.0, 800.0);
    file += &line("", 18_000.0, 3.0);
    file += &line("", 1000.0, 4.0);
    // Over two minutes at the end of one long frame: a load.
    file += &line("\"loading\":9,", 62_000.0, 900.0);
    file += &line("", 100.0, 5.0);
    file += &line("\"state\":1,", 100.0, 600.0);
    file += &line("", 100.0, 6.0);
    let found = scenes(&file);
    let names: Vec<(&str, usize)> = found
        .iter()
        .map(|s| (s.name.as_str(), s.ticks.len()))
        .collect();
    assert_eq!(
        names,
        [
            ("menu, minute 1", 1),
            ("space, minute 1", 2),
            ("space, minute 3", 1),
            ("base, minute 3", 1),
        ]
    );
    assert_eq!(foreign_text(&file), None);
    file += "{\"frame\":7,\"rec\":\"tick-profile\",\"user\":\"some one\",\"Tick\":1}\n";
    assert_eq!(foreign_text(&file).as_deref(), Some("user"));
}
