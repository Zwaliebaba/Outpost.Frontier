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
//! A line's `scene` begins a scene, which lasts to the next one. The frame
//! that carries it is left out, as it holds the script's own work (a
//! screenshot), and so are the frames of a loading screen (`loading`) and
//! those that drew nothing (`"drawn":false`). `since`, the time from the
//! last frame's start, holds the wait for the frame rate and is not read.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;

/// 60 and 20 frames a second, in milliseconds: what the table counts.
const SIXTIETH_MS: f64 = 1000.0 / 60.0;
const HITCH_MS: f64 = 50.0;

/// The fields of a line that are no section.
const NOT_SECTIONS: [&str; 7] = ["frame", "rec", "scene", "since", "Tick", "loading", "drawn"];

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

/// The scenes of a file, in its order; the frames before the first name are
/// `start`.
fn scenes(file: &str) -> Vec<Scene> {
    let mut out = vec![Scene {
        name: "start".to_owned(),
        ..Scene::default()
    }];
    for line in file.lines() {
        let fields = fields(line);
        let field = |key: &str| fields.iter().find(|f| f.0 == key).map(|f| f.1);
        if field("rec") != Some("tick-profile") {
            continue;
        }
        if let Some(name) = field("scene") {
            out.push(Scene {
                name: name.to_owned(),
                ..Scene::default()
            });
            continue;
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
    let scenes = scenes(&String::from_utf8_lossy(&file));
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
            "| start | 1 | 5.0 | 5.0 | 5.0 | 5.0 (f1) | 0 | 0 | Game 3.0, Present 1.5, Ui 0.5 | Game 3.0, Present 1.5, Ui 0.5 |",
            "| a, base | 100 | 10.0 | 10.0 | 10.0 | 60.0 (f104) | 1 | 1 | Game 8.5, Present 1.5, Ui 0.5 | Game 58.0, Present 1.5, Ui 0.5 |",
        ]
    );
}
