//! What the tours' tests share (`sky_tour.rs`, `base_tour.rs`): two clients'
//! pictures compared without the windows the C++ client's interface tree
//! names, and the records of a dump counted by kind.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use neuron_client::render::compare::{Comparison, STARTING, compare};
use neuron_client::ui::camera::Camera;
use neuron_client::ui::widescreen::Surface;
use neuron_core::image::RgbImage;

/// The raw text of `"key":` in a record, up to its value's end.
pub fn raw<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = &line[line.find(&format!("\"{key}\":"))? + key.len() + 3..];
    let end = match rest.as_bytes().first()? {
        b'[' => rest.find(']')? + 1,
        b'"' => rest[1..].find('"')? + 2,
        _ => rest.find([',', '}'])?,
    };
    Some(&rest[..end])
}

/// A record's floats, written as the hexadecimal of their bits.
pub fn floats(line: &str, key: &str) -> Vec<f64> {
    raw(line, key)
        .unwrap_or_default()
        .split(['[', ']', '"', ','])
        .filter(|s| !s.is_empty())
        .filter_map(|s| u32::from_str_radix(s, 16).ok())
        .map(|b| f64::from(f32::from_bits(b)))
        .collect()
}

/// Pixels, inclusive: left, right, top, bottom.
pub type Rect = [i64; 4];

/// A control without a size of its own (a button's or a frame's mesh) takes
/// this half extent, a little more than the HUD's buttons have.
const MESH_HALF: f64 = 0.02;
/// The pixels added around each rectangle.
const MARGIN: i64 = 4;

/// The rectangles of the windows that show at the dump `label` of
/// `tree.jsonl`: each window's own box where it has a place, and those of its
/// visible controls, projected as the interface's camera does on a surface of
/// `size`. A text takes its width; one without a text shows nothing.
pub fn window_rects(tree: &str, label: &str, size: (u32, u32)) -> Vec<(String, Rect)> {
    let named = format!("\"label\":\"{label}\"");
    let mut lines = tree
        .lines()
        .skip_while(|l| !(l.contains("\"rec\":\"dump\"") && l.contains(&named)));
    let Some(dump) = lines.next().and_then(|head| raw(head, "dump")) else {
        return Vec::new();
    };
    let camera = Camera::win3d(Surface::new(
        i32::try_from(size.0).expect("a width"),
        i32::try_from(size.1).expect("a height"),
    ));
    let (sx, sy) = (f64::from(camera.x_scale), f64::from(camera.y_scale));
    let (cx, cy) = (
        f64::from(camera.screen_center_x),
        f64::from(camera.screen_center_y),
    );

    // A node's window, whether it shows, and its box's half extents.
    struct Shown {
        window: i64,
        half: Vec<f64>,
    }
    let mut shown: BTreeMap<i64, Shown> = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut hull: BTreeMap<i64, Rect> = BTreeMap::new();
    for l in lines.take_while(|l| raw(l, "dump") == Some(dump)) {
        let int = |key| raw(l, key).and_then(|v| v.parse::<i64>().ok());
        let (Some(i), Some(parent)) = (int("i"), int("p")) else {
            continue;
        };
        if raw(l, "vis") != Some("true") || (parent >= 0 && !shown.contains_key(&parent)) {
            continue;
        }
        let window = shown.get(&parent).map_or(i, |p| p.window);
        let half = floats(l, "half");
        shown.insert(
            i,
            Shown {
                window,
                half: half.clone(),
            },
        );
        let name = raw(l, "name").unwrap_or_default().trim_matches('"');
        if parent < 0 {
            names.insert(i, name.to_owned());
        }
        let (pos, offset) = (floats(l, "pos"), floats(l, "offset"));
        if pos.len() < 3 || offset.len() < 3 || half.len() < 2 {
            continue;
        }
        let p: [f64; 3] = std::array::from_fn(|k| pos[k] + offset[k]);
        let sized = half[0] > 0.0 && half[1] > 0.0;
        if p[2] >= 0.0 || (parent < 0 && !(sized && (p[0] != 0.0 || p[1] != 0.0))) {
            continue;
        }
        // Left, right, down and up of the point, and the depth they are at.
        let (extent, depth) = if l.contains("\"tc\":") || l.contains("\"tw\":") {
            if raw(l, "text").is_none_or(|t| t == "null" || t == "\"\"") {
                continue;
            }
            let of = |key| floats(l, key).first().copied().unwrap_or(0.0);
            ([0.0, of("w"), of("h"), of("h")], -p[2])
        } else if sized {
            ([half[0], half[0], half[1], half[1]], -p[2])
        } else {
            // A panel's mesh has the size of its window.
            let of = shown.get(&window).map(|w| &w.half);
            match of.filter(|h| {
                (name.ends_with("Background") || name.ends_with("Frame"))
                    && h.len() >= 2
                    && h[0] > 0.0
            }) {
                Some(h) => ([h[0], h[0], h[1], h[1]], 1.0),
                None => ([MESH_HALF; 4], -p[2]),
            }
        };
        let (x, y) = (cx + p[0] * sx / -p[2], cy + p[1] * sy / -p[2]);
        let [left, right, down, up] = extent;
        // The scale of y is negative: up is a smaller row.
        let r: Rect = [
            (x - left * sx / depth) as i64 - MARGIN,
            (x + right * sx / depth) as i64 + MARGIN,
            (y + up * sy / depth) as i64 - MARGIN,
            (y - down * sy / depth) as i64 + MARGIN,
        ];
        hull.entry(window)
            .and_modify(|h| {
                *h = [
                    h[0].min(r[0]),
                    h[1].max(r[1]),
                    h[2].min(r[2]),
                    h[3].max(r[3]),
                ];
            })
            .or_insert(r);
    }
    hull.into_iter()
        .map(|(w, r)| (names.remove(&w).unwrap_or_default(), r))
        .collect()
}

/// [`compare_without`]'s answer.
pub struct Without {
    /// The numbers over the pixels that count.
    pub result: Comparison,
    pub left_out: u64,
    /// Both pictures with the rectangles painted over.
    pub cpp: RgbImage,
    pub port: RgbImage,
}

/// Both pictures compared with the rectangles left out: painted alike in
/// both, and not counted among the pixels.
pub fn compare_without(
    cpp: &RgbImage,
    port: &RgbImage,
    rects: &[(String, Rect)],
) -> Result<Without, String> {
    let (w, h) = (i64::from(cpp.width), i64::from(cpp.height));
    let mut out = vec![false; (w * h) as usize];
    for (_, [x0, x1, y0, y1]) in rects {
        for y in (*y0).max(0)..=(*y1).min(h - 1) {
            for x in (*x0).max(0)..=(*x1).min(w - 1) {
                out[(y * w + x) as usize] = true;
            }
        }
    }
    let paint = |image: &RgbImage| {
        let mut image = image.clone();
        let pixels = image.rgb.as_chunks_mut::<3>().0;
        for (pixel, _) in pixels.iter_mut().zip(&out).filter(|(_, out)| **out) {
            *pixel = [0; 3];
        }
        image
    };
    let (cpp, port) = (paint(cpp), paint(port));
    let mut r = compare(&cpp, &port, STARTING).map_err(|e| e.to_string())?;
    let left_out = out.iter().filter(|o| **o).count() as u64;
    let counted = r.pixels - left_out;
    if counted == 0 {
        return Err("the HUD's rectangles cover the picture".into());
    }
    r.mean_error *= r.pixels as f64 / counted as f64;
    r.pixels = counted;
    r.passed = r.mismatched as f64 <= STARTING.p * counted as f64 && r.mean_error <= STARTING.m;
    Ok(Without {
        result: r,
        left_out,
        cpp,
        port,
    })
}

/// The records of the dump `label` in `layout.jsonl` (`head`'s record,
/// `scenedump` for a space scene's or `roomdump` for a room's, then as many
/// as it counts), by their kind.
pub fn dump_records(dir: &Path, head: &str, label: &str) -> BTreeMap<String, Vec<String>> {
    let text = fs::read_to_string(dir.join("layout.jsonl")).unwrap_or_default();
    let (kind, named) = (
        format!("\"rec\":\"{head}\""),
        format!("\"label\":\"{label}\""),
    );
    let mut lines = text
        .lines()
        .skip_while(|l| !(l.contains(&kind) && l.contains(&named)));
    let count = lines
        .next()
        .and_then(|head| raw(head, "records")?.parse::<usize>().ok())
        .unwrap_or(0);
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for l in lines.take(count) {
        let kind = raw(l, "rec").unwrap_or_default().trim_matches('"');
        out.entry(kind.to_owned()).or_default().push(l.to_owned());
    }
    out
}

/// A record without its `frame`, and of its `instance` only whether there is
/// one (-1 is none): the engines number them differently, but an effect
/// without one stands still at the system's centre (PT302).
pub fn content(line: &str) -> String {
    let mut out = line.to_owned();
    if let Some(value) = raw(line, "frame") {
        out = out.replacen(&format!("\"frame\":{value}"), "", 1);
    }
    if let Some(value) = raw(line, "instance") {
        let has = if value == "-1" { "none" } else { "one" };
        out = out.replacen(
            &format!("\"instance\":{value}"),
            &format!("\"instance\":{has}"),
            1,
        );
    }
    out
}

/// What the two clients' records of a dump share: each kind's number in the
/// C++ client and in the port, and how many of them are the same but for the
/// numbers of the frame and the engine's instance.
pub fn records_line(cpp: &Path, port: &Path, head: &str, label: &str) -> String {
    let (c, p) = (
        dump_records(cpp, head, label),
        dump_records(port, head, label),
    );
    let kinds: BTreeSet<&String> = c.keys().chain(p.keys()).collect();
    kinds
        .into_iter()
        .map(|k| {
            let (c, p) = (c.get(k), p.get(k));
            let ours: BTreeSet<String> = p.into_iter().flatten().map(|l| content(l)).collect();
            let same = c
                .into_iter()
                .flatten()
                .filter(|l| ours.contains(&content(l)));
            let same = same.count();
            format!(
                "{k} {}/{} ({same} the same)",
                c.map_or(0, Vec::len),
                p.map_or(0, Vec::len)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The numbers of a comparison, as the report and the log give them.
pub fn numbers(r: &Comparison) -> String {
    let share = r.mismatched as f64 * 100.0 / r.pixels as f64;
    format!("{share:.3} %, mean {:.3}", r.mean_error)
}
