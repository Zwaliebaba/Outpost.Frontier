//! The port runs of the client-oracle job (P5.1): the lists in
//! `tests/fixtures/port_runs.txt` and `tests/fixtures/port_run_masks.txt`,
//! read by every test that judges a port run against its C++ run.
//!
//! `port_runs.txt`, one run per line: `name script cpp until trees`
//! (`trees` comma-separated, or `-`). `port_run_masks.txt`, one mask per
//! line: `run dump node key row`, where `dump` is a dump label or `*` for
//! every dump; the node's `key` is replaced by `"*"` on both sides, and
//! the mask is counted under its divergence row (decision O53 (4): masks
//! only for open temporary rows, exact fields, counted).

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
}

/// A line of `port_run_masks.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortRunMask {
    /// The port run it applies to.
    pub run: String,
    /// The dump label, or `None` for every dump.
    pub dump: Option<String>,
    /// The node's name.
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

/// `port_runs.txt`'s runs.
///
/// # Panics
///
/// On a line without its five fields.
#[must_use]
pub fn parse_runs(text: &str) -> Vec<PortRun> {
    fields(text)
        .map(|f| {
            assert_eq!(f.len(), 5, "port_runs.txt: five fields expected: {f:?}");
            PortRun {
                name: f[0].to_string(),
                script: f[1].to_string(),
                cpp: f[2].to_string(),
                until: f[3].to_string(),
                trees: if f[4] == "-" {
                    Vec::new()
                } else {
                    f[4].split(',').map(String::from).collect()
                },
            }
        })
        .collect()
}

/// `port_run_masks.txt`'s masks.
///
/// # Panics
///
/// On a line without its five fields.
#[must_use]
pub fn parse_masks(text: &str) -> Vec<PortRunMask> {
    fields(text)
        .map(|f| {
            assert_eq!(
                f.len(),
                5,
                "port_run_masks.txt: five fields expected: {f:?}"
            );
            PortRunMask {
                run: f[0].to_string(),
                dump: (f[1] != "*").then(|| f[1].to_string()),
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

/// The tree records of one dump (`label`) of port run `run` with the
/// list's masks applied; the masks applied, per row, are added to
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
        .filter(|m| m.run == run && m.dump.as_deref().is_none_or(|d| d == label))
        .collect();
    lines
        .iter()
        .map(|line| {
            let mut line = line.clone();
            for m in &active {
                if !line.contains(&format!("\"name\":\"{}\"", m.node)) {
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
