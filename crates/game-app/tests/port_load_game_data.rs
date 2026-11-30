//! The port's own client loading a saved game against the C++ client's
//! (P5.1, the port's `+oracle` beyond the menu): run `port-l1` of the
//! client-oracle job, the Rust `OutpostFrontier.exe +oracle load_game.txt`,
//! against run `l1`, the C++ client's run of the same script from the same
//! user folder (the one run `s2` left). `OUTPOST_CLIENT_ORACLE_ROOT` names
//! the job's output folder, which holds both.
//!
//! - `session.jsonl`: the screen changes, the dumps, the waits and the
//!   script lines' results (`game_app::oracle::compare::session_records`,
//!   with its D1107 and D1114 masks) up to and including the base's first
//!   dump, the script's `loaded`.
//! - `tree.jsonl`: that dump's head and nodes, with the masks of the
//!   port's menu run (`compare::PORT_RUN`) and D290's tolerance; the port's
//!   dump is renumbered to the C++ one's, since a screen the port changes
//!   differently moves the numbers.
//!
//! A comparison that judges nothing fails: the C++ run must have the
//! `loaded` dump and its nodes.

use std::fs;
use std::path::{Path, PathBuf};

use game_app::oracle::compare;

/// The base's first dump in `load_game.txt`.
const BASE_DUMP: &str = "loaded";

fn lines(dir: &Path, file: &str) -> Vec<String> {
    let path = dir.join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(String::from)
        .collect()
}

/// The `dump` record labelled [`BASE_DUMP`] in `session.jsonl`: its index
/// and its dump number.
fn base_dump(session: &[String]) -> Option<(usize, u32)> {
    let label = format!("\"label\":\"{BASE_DUMP}\"");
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

#[test]
fn the_ports_load_game_equals_the_cpp_clients() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    let (port, cpp) = (root.join("port-l1"), root.join("l1"));
    let cpp_session = lines(&cpp, "session.jsonl");
    let port_session = lines(&port, "session.jsonl");
    let (cpp_at, cpp_dump) = base_dump(&cpp_session)
        .unwrap_or_else(|| panic!("the C++ run has no dump labelled {BASE_DUMP}"));
    let port_base = base_dump(&port_session);
    let port_upto = port_base.map_or(port_session.len(), |(i, _)| i + 1);
    let session = report(
        "session.jsonl",
        &compare::session_records(&port_session[..port_upto]),
        &compare::session_records(&cpp_session[..=cpp_at]),
    );

    let cpp_lines = dump_lines(&lines(&cpp, "tree.jsonl"), cpp_dump, cpp_dump);
    assert!(
        cpp_lines.len() > 1,
        "the C++ run's {BASE_DUMP} dump has no nodes"
    );
    let port_lines = port_base.map_or_else(Vec::new, |(_, n)| {
        dump_lines(&lines(&port, "tree.jsonl"), n, cpp_dump)
    });
    let heights = std::env::var_os("OUTPOST_CLIENT_ORACLE_MASK_HEIGHTS").is_none();
    let cpp_tree = compare::tree_records(&cpp_lines, heights, compare::PORT_RUN);
    let mut port_tree = compare::tree_records(&port_lines, heights, compare::PORT_RUN);
    compare::tolerate(&mut port_tree, &cpp_tree, compare::PORT_RUN_TOLERANCES);
    let tree = report("tree.jsonl", &port_tree, &cpp_tree);
    assert!(
        session && tree,
        "the port's load game differs from the C++ client's"
    );
}
