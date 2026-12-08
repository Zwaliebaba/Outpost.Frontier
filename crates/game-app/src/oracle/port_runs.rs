//! The port runs of the client-oracle job (P5.1): the lists in
//! `tests/fixtures/port_runs.txt` and `tests/fixtures/port_run_masks.txt`,
//! read by every test that judges a port run against its C++ run.
//!
//! `port_runs.txt`, one run per line: `name script cpp until trees
//! [streams]` (`trees` comma-separated, or `-`; `streams` an optional
//! comma list of `iclient` and `audio`, or `-`, whose files are compared
//! up to the frame of the `until` dump, inclusive). `port_run_masks.txt`,
//! one mask per line: `run dump node key row`. For a tree mask `dump` is a
//! dump label or `*` for every dump and `node` the node's name; for a
//! stream mask `dump` is the stream's file (`iclient.jsonl`,
//! `audio.jsonl`) and `node` the record's method (its `m`, exact). The
//! record's `key` (its first occurrence, nested arguments included) is
//! replaced by `"*"` on both sides, and the mask is counted under its
//! divergence row (decision O53 (4): masks only for open temporary rows,
//! exact fields, counted).

/// A file of a run besides the session and the trees, compared record by
/// record up to the `until` dump's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    /// `iclient.jsonl`: the calls into the client's event interface.
    IClient,
    /// `audio.jsonl`: the game's calls into the client's sounds.
    Audio,
    /// `session.jsonl`'s `fade` records: the fade to black as each frame
    /// begins, when it changed (`OracleFade`).
    Fade,
    /// `mission.jsonl`: the in-process server's trigger engine
    /// (`OracleMissionTraceLive`), judged without the records' frames.
    Mission,
    /// `session.jsonl`'s `hudgate` records: the HUD's draw gate as each
    /// frame begins, when it changed (`OracleHudGate`: the active space
    /// camera, the letterbox, the cursor flag, whether the HUD rendered,
    /// the target panel's mode; P5.7, PT17). A stream mask on
    /// `session.jsonl` names the fade's records, not these.
    HudGate,
}

impl Stream {
    /// The name in `port_runs.txt`'s `streams` field.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Stream> {
        match name {
            "iclient" => Some(Stream::IClient),
            "audio" => Some(Stream::Audio),
            "fade" => Some(Stream::Fade),
            "mission" => Some(Stream::Mission),
            "hudgate" => Some(Stream::HudGate),
            _ => None,
        }
    }

    /// The file under a run's folder, also a stream mask's `dump` field.
    #[must_use]
    pub fn file(self) -> &'static str {
        match self {
            Stream::IClient => "iclient.jsonl",
            Stream::Audio => "audio.jsonl",
            Stream::Fade | Stream::HudGate => "session.jsonl",
            Stream::Mission => "mission.jsonl",
        }
    }

    fn from_file(file: &str) -> Option<Stream> {
        [
            Stream::IClient,
            Stream::Audio,
            Stream::Fade,
            Stream::Mission,
        ]
        .into_iter()
        .find(|s| s.file() == file)
    }
}

/// A line of `port_runs.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortRun {
    /// The port run's output folder under `oracle-out`.
    pub name: String,
    /// The oracle script.
    pub script: String,
    /// The C++ run judged against.
    pub cpp: String,
    /// The dump label that ends the session comparison (inclusive).
    pub until: String,
    /// The dump labels whose trees are compared.
    pub trees: Vec<String>,
    /// The streams compared up to the `until` dump's frame.
    pub streams: Vec<Stream>,
}

/// A line of `port_run_masks.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortRunMask {
    /// The port run it applies to.
    pub run: String,
    /// The dump label, or `None` for every dump (a tree mask).
    pub dump: Option<String>,
    /// The stream, for a stream mask; it never applies to a tree.
    pub stream: Option<Stream>,
    /// The node's name, or a stream record's method.
    pub node: String,
    /// The node record's key whose value is masked.
    pub key: String,
    /// The divergence row that allows it.
    pub row: String,
}

fn fields(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split_whitespace().collect())
}

/// A comma list, or `-` for none.
fn list(field: &str) -> Vec<&str> {
    if field == "-" {
        Vec::new()
    } else {
        field.split(',').collect()
    }
}

/// `port_runs.txt`'s runs.
///
/// # Panics
///
/// On a line without its five fields (or six, with `streams`), or with an
/// unknown stream.
#[must_use]
pub fn parse_runs(text: &str) -> Vec<PortRun> {
    fields(text)
        .map(|f| {
            assert!(
                f.len() == 5 || f.len() == 6,
                "port_runs.txt: five or six fields expected: {f:?}"
            );
            PortRun {
                name: f[0].to_string(),
                script: f[1].to_string(),
                cpp: f[2].to_string(),
                until: f[3].to_string(),
                trees: list(f[4]).into_iter().map(String::from).collect(),
                streams: f.get(5).map_or_else(Vec::new, |s| {
                    list(s)
                        .into_iter()
                        .map(|n| {
                            Stream::from_name(n).unwrap_or_else(|| {
                                panic!("port_runs.txt: unknown stream {n:?}: {f:?}")
                            })
                        })
                        .collect()
                }),
            }
        })
        .collect()
}

/// `port_run_masks.txt`'s masks.
///
/// # Panics
///
/// On a line without its five fields, or a stream mask whose method is
/// `*`.
#[must_use]
pub fn parse_masks(text: &str) -> Vec<PortRunMask> {
    fields(text)
        .map(|f| {
            assert_eq!(
                f.len(),
                5,
                "port_run_masks.txt: five fields expected: {f:?}"
            );
            let stream = Stream::from_file(f[1]);
            assert!(
                stream.is_none() || f[2] != "*",
                "port_run_masks.txt: a stream mask names its method: {f:?}"
            );
            PortRunMask {
                run: f[0].to_string(),
                dump: (stream.is_none() && f[1] != "*").then(|| f[1].to_string()),
                stream,
                node: f[2].to_string(),
                key: f[3].to_string(),
                row: f[4].to_string(),
            }
        })
        .collect()
}

/// The end (exclusive) of the JSON value starting at `start` in `line`.
fn value_end(line: &[u8], start: usize) -> usize {
    let mut i = start;
    match line.get(i) {
        Some(b'"') => {
            i += 1;
            while i < line.len() {
                match line[i] {
                    b'\\' => i += 2,
                    b'"' => return i + 1,
                    _ => i += 1,
                }
            }
            line.len()
        }
        Some(b'[' | b'{') => {
            let mut depth = 0usize;
            let mut in_string = false;
            while i < line.len() {
                let c = line[i];
                if in_string {
                    match c {
                        b'\\' => i += 1,
                        b'"' => in_string = false,
                        _ => {}
                    }
                } else {
                    match c {
                        b'"' => in_string = true,
                        b'[' | b'{' => depth += 1,
                        b']' | b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                return i + 1;
                            }
                        }
                        _ => {}
                    }
                }
                i += 1;
            }
            line.len()
        }
        _ => {
            while i < line.len() && !matches!(line[i], b',' | b'}' | b']') {
                i += 1;
            }
            i
        }
    }
}

/// `line` with the value of its top-level `key` replaced by `"*"`; `None`
/// when the record has no such key.
#[must_use]
pub fn mask_key(line: &str, key: &str) -> Option<String> {
    let pattern = format!("\"{key}\":");
    let at = line.find(&pattern)? + pattern.len();
    let end = value_end(line.as_bytes(), at);
    Some(format!("{}\"*\"{}", &line[..at], &line[end..]))
}

/// `lines` with the `active` masks applied, each to the records that
/// contain the text `selector` gives for it; the masks applied, per row,
/// are added to `counts`.
fn masked(
    lines: &[String],
    active: &[&PortRunMask],
    selector: impl Fn(&PortRunMask) -> String,
    counts: &mut Vec<(String, usize)>,
) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            let mut line = line.clone();
            for m in active {
                if !line.contains(&selector(m)) {
                    continue;
                }
                if let Some(masked) = mask_key(&line, &m.key) {
                    line = masked;
                    match counts.iter_mut().find(|(r, _)| *r == m.row) {
                        Some((_, n)) => *n += 1,
                        None => counts.push((m.row.clone(), 1)),
                    }
                }
            }
            line
        })
        .collect()
}

/// The tree records of one dump (`label`) of port run `run` with the
/// list's tree masks applied; the masks applied, per row, are added to
/// `counts`.
#[must_use]
pub fn apply_masks(
    lines: &[String],
    masks: &[PortRunMask],
    run: &str,
    label: &str,
    counts: &mut Vec<(String, usize)>,
) -> Vec<String> {
    let active: Vec<&PortRunMask> = masks
        .iter()
        .filter(|m| {
            m.run == run && m.stream.is_none() && m.dump.as_deref().is_none_or(|d| d == label)
        })
        .collect();
    masked(
        lines,
        &active,
        |m| format!("\"name\":\"{}\"", m.node),
        counts,
    )
}

/// The number after a record's leading `{"frame":`.
#[must_use]
pub fn record_frame(line: &str) -> Option<u32> {
    let rest = line.strip_prefix("{\"frame\":")?;
    let end = rest.find(|c: char| !c.is_ascii_digit())?;
    rest[..end].parse().ok()
}

/// The records of `stream` of port run `run` up to frame `until`
/// (inclusive), with the list's masks for that stream applied; the masks
/// applied, per row, are added to `counts`. A record without a frame
/// ends the records kept, as does the first one past `until`.
#[must_use]
pub fn stream_records(
    lines: &[String],
    until: u32,
    masks: &[PortRunMask],
    run: &str,
    stream: Stream,
    counts: &mut Vec<(String, usize)>,
) -> Vec<String> {
    let upto: Vec<String> = lines
        .iter()
        .take_while(|l| record_frame(l).is_some_and(|f| f <= until))
        .filter(|l| match stream {
            Stream::Fade => is_fade_record(l),
            Stream::HudGate => is_hud_gate_record(l),
            _ => true,
        })
        .map(|l| {
            if stream == Stream::Mission {
                without_frame(l)
            } else {
                l.clone()
            }
        })
        .collect();
    let active: Vec<&PortRunMask> = masks
        .iter()
        .filter(|m| m.run == run && m.stream == Some(stream))
        .collect();
    masked(&upto, &active, |m| format!("\"m\":\"{}\"", m.node), counts)
}

/// A record without its leading frame (`{"frame":N,` becomes `{`): the
/// mission trace's records are judged in order, not by the frame each
/// client's tick ran them on.
#[must_use]
pub fn without_frame(line: &str) -> String {
    let Some(rest) = line.strip_prefix("{\"frame\":") else {
        return line.to_owned();
    };
    let Some(end) = rest.find(|c: char| !c.is_ascii_digit()) else {
        return line.to_owned();
    };
    match rest[end..].strip_prefix(',') {
        Some(fields) => format!("{{{fields}"),
        None => line.to_owned(),
    }
}

/// A `session.jsonl` line is a `fade` record.
#[must_use]
pub fn is_fade_record(line: &str) -> bool {
    line.contains("\"rec\":\"fade\"")
}

/// Whether a `session.jsonl` line is a `hudgate` record.
#[must_use]
pub fn is_hud_gate_record(line: &str) -> bool {
    line.contains("\"rec\":\"hudgate\"")
}

/// A comparison of the port's records with the C++ run's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every record equal, and as many: the count.
    Equal(usize),
    /// The records equal at the same place, of the C++ run's.
    Differ { equal: usize, cpp: usize },
    /// The C++ run has no record: nothing was judged, which fails.
    NothingJudged,
}

impl Verdict {
    /// Whether the comparison passes.
    #[must_use]
    pub fn passes(&self) -> bool {
        matches!(self, Verdict::Equal(_))
    }
}

/// The port's records against the C++ run's.
#[must_use]
pub fn judge(port: &[String], cpp: &[String]) -> Verdict {
    if cpp.is_empty() {
        return Verdict::NothingJudged;
    }
    if port == cpp {
        return Verdict::Equal(cpp.len());
    }
    let equal = port.iter().zip(cpp).filter(|(a, b)| a == b).count();
    Verdict::Differ {
        equal,
        cpp: cpp.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_parse() {
        let runs = parse_runs("# c\nport-l1 load_game.txt l1 loaded loaded,later\nx s c u -\n");
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].trees, ["loaded", "later"]);
        assert!(runs[1].trees.is_empty());
        let masks = parse_masks("port-t1 * A text D1\nport-t1 d B pos D2\n");
        assert_eq!(masks[0].dump, None);
        assert_eq!(masks[1].dump.as_deref(), Some("d"));
        assert!(runs.iter().all(|r| r.streams.is_empty()));
    }

    #[test]
    fn the_streams_field_is_optional() {
        let runs = parse_runs("a s c u t\nb s c u - iclient,audio\nc s c u t -\nd s c u t audio\n");
        assert!(runs[0].streams.is_empty());
        assert_eq!(runs[1].streams, [Stream::IClient, Stream::Audio]);
        assert!(runs[1].trees.is_empty());
        assert!(runs[2].streams.is_empty());
        assert_eq!(runs[3].streams, [Stream::Audio]);
        let masks = parse_masks("r iclient.jsonl SendX a D1421\nr audio.jsonl Snd r D1\n");
        assert_eq!(masks[0].stream, Some(Stream::IClient));
        assert_eq!(masks[0].dump, None);
        assert_eq!(masks[1].stream, Some(Stream::Audio));
    }

    #[test]
    #[should_panic(expected = "unknown stream")]
    fn an_unknown_stream_is_refused() {
        let _ = parse_runs("a s c u t server\n");
    }

    #[test]
    #[should_panic(expected = "five or six fields")]
    fn a_seventh_field_is_refused() {
        let _ = parse_runs("a s c u t iclient x\n");
    }

    #[test]
    #[should_panic(expected = "names its method")]
    fn a_stream_mask_names_its_method() {
        let _ = parse_masks("r iclient.jsonl * a D1421\n");
    }

    #[test]
    fn a_stream_is_compared_up_to_the_until_frame_with_its_masks() {
        let cpp: Vec<String> = [
            r#"{"frame":0,"seq":1,"slot":10,"m":"Startup","a":{"MaxPlayers":1}}"#,
            r#"{"frame":291,"seq":2,"slot":30,"m":"SendTarget","a":{"Ship":13,"Target":12}}"#,
            r#"{"frame":291,"seq":3,"slot":31,"m":"Other","a":{"Ship":13,"Target":12}}"#,
            r#"{"frame":300,"seq":4,"slot":15,"m":"Shutdown","a":{}}"#,
        ]
        .map(String::from)
        .to_vec();
        let mut port = cpp.clone();
        port[1] = port[1].replace("\"Target\":12", "\"Target\":14");
        port[3] = r#"{"frame":300,"seq":4,"slot":15,"m":"Late","a":{}}"#.to_string();
        // Without masks the frame 291 record differs; the frame 300 one is past `until`.
        let mut counts = Vec::new();
        let c = stream_records(&cpp, 291, &[], "r", Stream::IClient, &mut counts);
        let p = stream_records(&port, 291, &[], "r", Stream::IClient, &mut counts);
        assert_eq!(c.len(), 3);
        assert_eq!(judge(&p, &c), Verdict::Differ { equal: 2, cpp: 3 });
        assert!(counts.is_empty());
        // A mask takes the method's field only, in its stream and run only.
        let masks = parse_masks(
            "r iclient.jsonl SendTarget Target D1421\n\
             r audio.jsonl SendTarget Ship D1\n\
             other iclient.jsonl SendTarget Ship D2\n\
             r * SendTarget Ship D3\n",
        );
        let c = stream_records(&cpp, 291, &masks, "r", Stream::IClient, &mut counts);
        let mut port_counts = Vec::new();
        let p = stream_records(&port, 291, &masks, "r", Stream::IClient, &mut port_counts);
        assert_eq!(
            c[1],
            r#"{"frame":291,"seq":2,"slot":30,"m":"SendTarget","a":{"Ship":13,"Target":"*"}}"#
        );
        assert_eq!(c[2], cpp[2]);
        assert_eq!(judge(&p, &c), Verdict::Equal(3));
        assert!(judge(&p, &c).passes());
        assert_eq!(counts, [("D1421".to_string(), 1)]);
        assert_eq!(port_counts, counts);
        // A tree takes its own masks (D3) and no stream mask (D1421).
        let mut tree_counts = Vec::new();
        let line = r#"{"i":1,"name":"SendTarget","Target":1,"Ship":2}"#.to_string();
        let out = apply_masks(&[line], &masks, "r", "d", &mut tree_counts);
        assert_eq!(
            out[0],
            r#"{"i":1,"name":"SendTarget","Target":1,"Ship":"*"}"#
        );
        assert_eq!(tree_counts, [("D3".to_string(), 1)]);
    }

    #[test]
    fn a_comparison_without_cpp_records_fails() {
        let none: Vec<String> = Vec::new();
        let one = vec![r#"{"frame":0,"m":"A"}"#.to_string()];
        assert_eq!(judge(&none, &none), Verdict::NothingJudged);
        assert!(!judge(&one, &none).passes());
        assert_eq!(judge(&none, &one), Verdict::Differ { equal: 0, cpp: 1 });
        // Every record past `until`: nothing is kept, and nothing judged.
        let kept = stream_records(&one, 0, &[], "r", Stream::Audio, &mut Vec::new());
        assert_eq!(kept.len(), 1);
        let late = vec![r#"{"frame":5,"m":"A"}"#.to_string()];
        let kept = stream_records(&late, 4, &[], "r", Stream::Audio, &mut Vec::new());
        assert_eq!(judge(&kept, &kept), Verdict::NothingJudged);
        assert_eq!(record_frame(r#"{"frame":291,"seq":2}"#), Some(291));
        let mission = [
            r#"{"frame":191,"rec":"activate","trigger":7}"#.to_owned(),
            r#"{"frame":192,"rec":"fire","trigger":7,"event":4294967295}"#.to_owned(),
            r#"{"frame":900,"rec":"state","from":0,"to":1}"#.to_owned(),
        ];
        let kept = stream_records(&mission, 192, &[], "r", Stream::Mission, &mut Vec::new());
        assert_eq!(
            kept,
            [
                r#"{"rec":"activate","trigger":7}"#,
                r#"{"rec":"fire","trigger":7,"event":4294967295}"#
            ]
        );
        assert_eq!(Stream::from_name("mission"), Some(Stream::Mission));
        // The session's fade and hudgate records: each stream keeps its own.
        let session = [
            r#"{"frame":10,"rec":"fade","level":"3f800000"}"#.to_owned(),
            r#"{"frame":10,"rec":"hudgate","camera":"docking"}"#.to_owned(),
            r#"{"frame":11,"rec":"dump","dump":4}"#.to_owned(),
        ];
        assert_eq!(Stream::from_name("hudgate"), Some(Stream::HudGate));
        assert_eq!(Stream::HudGate.file(), "session.jsonl");
        let gates = stream_records(&session, 11, &[], "r", Stream::HudGate, &mut Vec::new());
        assert_eq!(gates, [session[1].clone()]);
        let fades = stream_records(&session, 11, &[], "r", Stream::Fade, &mut Vec::new());
        assert_eq!(fades, [session[0].clone()]);
        assert_eq!(record_frame(r#"{"seq":2}"#), None);
    }

    #[test]
    fn a_mask_replaces_one_value() {
        let line = r#"{"i":3,"name":"R","pos":["1","2"],"text":"a\"b,c","vis":true}"#;
        assert_eq!(
            mask_key(line, "pos").unwrap(),
            r#"{"i":3,"name":"R","pos":"*","text":"a\"b,c","vis":true}"#
        );
        assert_eq!(
            mask_key(line, "text").unwrap(),
            r#"{"i":3,"name":"R","pos":["1","2"],"text":"*","vis":true}"#
        );
        assert_eq!(
            mask_key(line, "vis").unwrap(),
            r#"{"i":3,"name":"R","pos":["1","2"],"text":"a\"b,c","vis":"*"}"#
        );
        assert_eq!(mask_key(line, "none"), None);
        let masks = parse_masks("r d R text D9\nr other R pos D9\n");
        let mut counts = Vec::new();
        let out = apply_masks(&[line.to_string()], &masks, "r", "d", &mut counts);
        assert!(out[0].contains(r#""text":"*""#) && out[0].contains(r#""pos":["1","2"]"#));
        assert_eq!(counts, [("D9".to_string(), 1)]);
    }
}
