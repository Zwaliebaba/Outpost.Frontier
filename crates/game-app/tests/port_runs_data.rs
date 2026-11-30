//! The port's own client against the C++ client on the oracle scripts of
//! `tests/fixtures/port_runs.txt` (P5.1, the port's `+oracle` beyond the
//! menu). Each line names a port run of the client-oracle job (the Rust
//! `OutpostFrontier.exe +oracle <script>`), the C++ run it is judged
//! against (the same script from the same starting user folder), the dump
//! that ends the session comparison and the dumps whose trees are compared.
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the job's output folder, which holds
//! both runs.
//!
//! - `session.jsonl`: the screen changes, the dumps, the waits and the
//!   script lines' results (`game_app::oracle::compare::session_records`,
//!   with its D1107 and D1114 masks) up to and including the `until` dump.
//! - `tree.jsonl`: each listed dump's head and nodes, with the masks of the
//!   port's menu run (`compare::PORT_RUN`) and D290's tolerance; the port's
//!   dump is renumbered to the C++ one's, since a screen the port changes
//!   differently moves the numbers.
//!
//! A comparison that judges nothing fails: each C++ run must have its
//! dumps and their nodes, and the list must name a run.

use std::fs;
use std::path::{Path, PathBuf};

use game_app::oracle::compare;

/// A line of `port_runs.txt`.
struct PortRun {
    name: String,
    cpp: String,
    until: String,
    trees: Vec<String>,
}

fn port_runs() -> Vec<PortRun> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/port_runs.txt");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            assert_eq!(f.len(), 5, "port_runs.txt: five fields expected: {l}");
            PortRun {
                name: f[0].to_string(),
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
fn lines(dir: &Path, file: &str) -> Vec<String> {
    let path = dir.join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(String::from)
        .collect()
}

/// The `dump` record labelled `label` in `session.jsonl`: its index and
/// its dump number.
fn labelled_dump(session: &[String], label: &str) -> Option<(usize, u32)> {
    let label = format!("\"label\":\"{label}\"");
    session.iter().enumerate().find_map(|(i, l)| {
        if !(l.contains("\"rec\":\"dump\"") && l.contains(&label)) {
            return None;
        }
        let rest = &l[l.find("\"dump\":")? + 7..];
        let end = rest.find(|c: char| !c.is_ascii_digit())?;
        Some((i, rest[..end].parse().ok()?))
    })
}

/// The tree lines of dump `dump`, renumbered to `to`.
fn dump_lines(tree: &[String], dump: u32, to: u32) -> Vec<String> {
    let from = format!("\"dump\":{dump},");
    let into = format!("\"dump\":{to},");
    tree.iter()
        .filter(|l| l.contains(&from))
        .map(|l| l.replacen(&from, &into, 1))
        .collect()
}

fn report(file: &str, port: &compare::Masked, cpp: &compare::Masked) -> bool {
    println!(
        "{file} masks: port {}; C++ {}",
        port.summary(),
        cpp.summary()
    );
    let (port, cpp) = (&port.lines, &cpp.lines);
    assert!(
        !cpp.is_empty(),
        "{file}: the C++ run has no records to compare"
    );
    let equal = port.iter().zip(cpp).filter(|(a, b)| a == b).count();
    if port == cpp {
        println!("{file}: {equal} records equal");
        return true;
    }
    println!(
        "{file}: {equal} of {} records equal at the same place ({} in the port's run)",
        cpp.len(),
        port.len()
    );
    for (i, (a, b)) in port
        .iter()
        .zip(cpp)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .take(8)
    {
        println!("  record {i}:\n    port: {a}\n    C++:  {b}");
    }
    if port.len() < cpp.len() {
        println!("  first C++ record the port lacks: {}", cpp[port.len()]);
    }
    false
}

/// One port run against its C++ run; true when every comparison is equal.
fn compare_run(root: &Path, run: &PortRun) -> bool {
    println!("== {} against {}", run.name, run.cpp);
    let (port, cpp) = (root.join(&run.name), root.join(&run.cpp));
    let cpp_session = lines(&cpp, "session.jsonl");
    let port_session = if port.join("session.jsonl").exists() {
        lines(&port, "session.jsonl")
    } else {
        println!("{}: the port's run wrote no session.jsonl", run.name);
        Vec::new()
    };
    let (cpp_at, _) = labelled_dump(&cpp_session, &run.until)
        .unwrap_or_else(|| panic!("{}: no dump labelled {}", run.cpp, run.until));
    let port_upto =
        labelled_dump(&port_session, &run.until).map_or(port_session.len(), |(i, _)| i + 1);
    let mut equal = report(
        "session.jsonl",
        &compare::session_records(&port_session[..port_upto]),
        &compare::session_records(&cpp_session[..=cpp_at]),
    );
    let heights = std::env::var_os("OUTPOST_CLIENT_ORACLE_MASK_HEIGHTS").is_none();
    for label in &run.trees {
        let (_, cpp_dump) = labelled_dump(&cpp_session, label)
            .unwrap_or_else(|| panic!("{}: no dump labelled {label}", run.cpp));
        let cpp_lines = dump_lines(&lines(&cpp, "tree.jsonl"), cpp_dump, cpp_dump);
        assert!(
            cpp_lines.len() > 1,
            "{}: the {label} dump has no nodes",
            run.cpp
        );
        let port_lines = labelled_dump(&port_session, label).map_or_else(Vec::new, |(_, n)| {
            dump_lines(&lines(&port, "tree.jsonl"), n, cpp_dump)
        });
        let cpp_tree = compare::tree_records(&cpp_lines, heights, compare::PORT_RUN);
        let mut port_tree = compare::tree_records(&port_lines, heights, compare::PORT_RUN);
        compare::tolerate(&mut port_tree, &cpp_tree, compare::PORT_RUN_TOLERANCES);
        equal &= report(&format!("tree.jsonl {label}"), &port_tree, &cpp_tree);
    }
    equal
}

#[test]
fn the_port_runs_equal_the_cpp_clients() {
    let runs = port_runs();
    assert!(!runs.is_empty(), "port_runs.txt names no run");
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    let differing: Vec<&str> = runs
        .iter()
        .filter(|run| !compare_run(&root, run))
        .map(|run| run.name.as_str())
        .collect();
    assert!(
        differing.is_empty(),
        "port runs differing from the C++ client's: {differing:?}"
    );
}
