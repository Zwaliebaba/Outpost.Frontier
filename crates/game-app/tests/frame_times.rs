//! The client's frame-time budget (P6.6, decision O65 (4)), read from the
//! tick profile's file (P6.5): `tick_profile.jsonl`, one line a client
//! frame with the milliseconds of the whole frame (`Tick`) and of its
//! sections, as a build with the feature `tick-profile` writes it
//! (`game_app::oracle::tick_log`), in an oracle run's folder or, when the
//! game is simply played, in the user's.
//!
//! `OUTPOST_FRAME_TIMES` names the file; the test prints a table with a line
//! for each scene and one for all of them. Nothing is judged yet: the budget
//! is the owner's to set, after a first run on the owner's machine. Without
//! the variable it prints a notice and returns.
//!
//! The way to a file is to play with such a build for ten minutes
//! (design/frame-times.md). The lines are then the minutes of play, each
//! named by the client's state (`state`, carried to the next one): the
//! menu, space or a base. In a script's run a line's `scene` begins a scene,
//! which lasts to the next one.
//!
//! The game shows each picture at the monitor's next refresh, and waits for
//! it in `Present`, together with the graphics card's work on the frame. So
//! `Tick` is never shorter than the monitor's interval, however fast the
//! machine is, and says nothing by itself. Two times do:
//!
//! - the work: `Tick` without `Present`, what the game itself computed;
//! - the interval: from one frame's start to the next one's (the next
//!   line's `since`), how long the picture stood. At 60 pictures a second it
//!   is 16.7 ms, and 33.3 ms after a picture that was not ready, whether the
//!   game or the graphics card was late. [`LATE_MS`] is between the two.
//!
//! Left out are the frame that carries a scene's name, as it holds the
//! script's own work (a screenshot), the frame of a change of state (its
//! load), the frames of a loading screen (`loading`) and those that drew
//! nothing (`"drawn":false`).
//!
//! The file is to hold no name and no path of the player's: a line with any
//! text but a script's labels is refused.

use std::fmt::Write as _;
use std::fs;

/// The proposed budget: 99 % of the frames' work under the first, no
/// interval over the third; the second is one and a half refreshes at 60 a
/// second.
const WORK_MS: f64 = 1000.0 / 60.0;
const LATE_MS: f64 = 25.0;
const HITCH_MS: f64 = 50.0;

/// The sections that make up a frame's work without counting anything
/// twice; the others are parts of them, or `Game`, which holds most.
const PARTS: [&str; 7] = [
    "Ui", "Server", "Objects", "Physics", "WorldFx", "Sound", "Render",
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

/// One frame that counts.
#[derive(Clone)]
struct Frame {
    number: u32,
    /// `Tick` without `Present`.
    work: f64,
    /// To the next frame's start; none in the file's last line.
    interval: Option<f64>,
    /// [`PARTS`] and, last, the rest of the work.
    parts: [f64; PARTS.len() + 1],
}

/// One scene's frames.
#[derive(Clone, Default)]
struct Scene {
    name: String,
    frames: Vec<Frame>,
}

/// The scenes of a file, in its order. The frames before the first script's
/// label, all of them when the game was played, are cut into the minutes of
/// each state.
fn scenes(file: &str) -> Vec<Scene> {
    let named = |name: String| Scene {
        name,
        frames: Vec::new(),
    };
    let mut out = vec![named("start, minute 1".to_owned())];
    let (mut state, mut played, mut minute) = ("start".to_owned(), 0.0, 1);
    let mut script = false;
    // The last line's frame counts, and its scene is this one.
    let mut last: Option<usize> = None;
    for line in file.lines() {
        let fields = fields(line);
        let field = |key: &str| fields.iter().find(|f| f.0 == key).map(|f| f.1);
        let number = |key: &str| field(key).and_then(|v| v.parse::<f64>().ok());
        if field("rec") != Some("tick-profile") {
            continue;
        }
        let since = number("since");
        if let Some(scene) = last.take() {
            let frame = out[scene].frames.last_mut().expect("the last frame");
            frame.interval = since;
        }
        if let Some(name) = field("scene") {
            script = true;
            out.push(named(name.to_owned()));
            continue;
        }
        if !script {
            played += since.unwrap_or(0.0);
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
        let Some(tick) = number("Tick") else {
            continue;
        };
        let work = tick - number("Present").unwrap_or(0.0);
        let mut parts = [0.0; PARTS.len() + 1];
        for (part, name) in parts.iter_mut().zip(PARTS) {
            *part = number(name).unwrap_or(0.0);
        }
        parts[PARTS.len()] = (work - parts.iter().sum::<f64>()).max(0.0);
        last = Some(out.len() - 1);
        out.last_mut().expect("a scene").frames.push(Frame {
            number: field("frame").and_then(|f| f.parse().ok()).unwrap_or(0),
            work,
            interval: None,
            parts,
        });
    }
    out.retain(|s| !s.frames.is_empty());
    out
}

/// The smallest of the sorted `times` that `share` of them do not pass.
fn percentile(times: &[f64], share: f64) -> f64 {
    let rank = (times.len() as f64 * share).ceil().max(1.0);
    let index = (0..times.len()).find(|&i| (i + 1) as f64 >= rank);
    index.map_or(0.0, |i| times[i])
}

/// The three largest of a frame's parts.
fn largest(parts: &[f64]) -> String {
    let names = PARTS.iter().copied().chain(["rest"]);
    let mut parts: Vec<(&str, f64)> = names.zip(parts.iter().copied()).collect();
    parts.sort_by(|a, b| b.1.total_cmp(&a.1));
    let named: Vec<String> = parts[..3]
        .iter()
        .map(|(k, v)| format!("{k} {v:.1}"))
        .collect();
    named.join(", ")
}

/// The table: a line a scene, then one for all of them. Times are
/// milliseconds; a share of the frames follows its count.
fn table(scenes: &[Scene]) -> String {
    let mut out = String::from(
        "| Scene | Frames | Pictures a second | Late (over 25 ms) | Over 50 ms | Longest | Work: half | 99 % | Longest | Over 16.7 ms | Most work (a frame) | In the longest |\n\
         |---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let all = Scene {
        name: "all".to_owned(),
        frames: scenes.iter().flat_map(|s| s.frames.clone()).collect(),
    };
    for s in scenes.iter().chain([&all]) {
        let mut work: Vec<f64> = s.frames.iter().map(|f| f.work).collect();
        work.sort_by(f64::total_cmp);
        let mut shown: Vec<f64> = s.frames.iter().filter_map(|f| f.interval).collect();
        shown.sort_by(f64::total_cmp);
        let over = |times: &[f64], ms: f64| {
            let count = times.iter().filter(|&&t| t > ms).count();
            let share = count as f64 / times.len().max(1) as f64 * 100.0;
            format!("{count} ({share:.1} %)")
        };
        let seconds = shown.iter().sum::<f64>() / 1000.0;
        let rate = if seconds > 0.0 {
            shown.len() as f64 / seconds
        } else {
            0.0
        };
        let worst = s
            .frames
            .iter()
            .max_by(|a, b| a.work.total_cmp(&b.work))
            .expect("a frame");
        let mean: Vec<f64> = (0..=PARTS.len())
            .map(|i| s.frames.iter().map(|f| f.parts[i]).sum::<f64>() / work.len() as f64)
            .collect();
        let _ = writeln!(
            out,
            "| {} | {} | {rate:.1} | {} | {} | {:.1} | {:.1} | {:.1} | {:.1} (f{}) | {} | {} | {} |",
            s.name,
            work.len(),
            over(&shown, LATE_MS),
            over(&shown, HITCH_MS),
            percentile(&shown, 1.0),
            percentile(&work, 0.5),
            percentile(&work, 0.99),
            worst.work,
            worst.number,
            over(&work, WORK_MS),
            largest(&mean),
            largest(&worst.parts),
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
    // Each frame waits in `Present` until the monitor takes it.
    let line = |frame: u32, more: &str, since: f64, work: f64| {
        let (tick, game) = (work + 6.0, work - 0.5);
        let render = game - 1.0;
        format!(
            "{{\"frame\":{frame},\"rec\":\"tick-profile\",{more}\"since\":{since},\"Tick\":{tick},\"Ui\":0.5,\"Server\":0.0,\"Game\":{game},\"Render\":{render},\"Present\":6.0}}\n"
        )
    };
    let mut file = String::from("{\"frame\":0,\"rec\":\"other\",\"Tick\":900}\n");
    file += &line(1, "", 0.0, 5.0);
    // The named frame, a loading frame and one without a draw are left out,
    // and so is the interval each begins.
    file += &line(2, "\"scene\":\"a, base\",", 20.0, 400.0);
    file += &line(3, "\"loading\":2,", 500.0, 300.0);
    file += &line(4, "\"drawn\":false,", 500.0, 200.0);
    file += &line(5, "", 500.0, 10.0);
    for frame in 6..104 {
        file += &line(frame, "", 20.0, 10.0);
    }
    file += &line(104, "", 20.0, 60.0);
    file += &line(105, "\"scene\":\"b\",", 70.0, 10.0);
    let scenes = scenes(&file);
    let table = table(&scenes);
    let rows: Vec<&str> = table.lines().skip(2).collect();
    assert_eq!(
        rows,
        [
            "| start, minute 1 | 1 | 50.0 | 0 (0.0 %) | 0 (0.0 %) | 20.0 | 5.0 | 5.0 | 5.0 (f1) | 0 (0.0 %) | Render 3.5, rest 1.0, Ui 0.5 | Render 3.5, rest 1.0, Ui 0.5 |",
            "| a, base | 100 | 48.8 | 1 (1.0 %) | 1 (1.0 %) | 70.0 | 10.0 | 10.0 | 60.0 (f104) | 1 (1.0 %) | Render 9.0, rest 1.0, Ui 0.5 | Render 58.5, rest 1.0, Ui 0.5 |",
            "| all | 101 | 48.8 | 1 (1.0 %) | 1 (1.0 %) | 70.0 | 10.0 | 10.0 | 60.0 (f104) | 1 (1.0 %) | Render 8.9, rest 1.0, Ui 0.5 | Render 58.5, rest 1.0, Ui 0.5 |",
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
        .map(|s| (s.name.as_str(), s.frames.len()))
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
