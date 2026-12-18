//! The single-player soak's scripts (P6.6, decision O65 (4)):
//! `soak.txt` (the short run the port shards make) and `soak_long.txt` (the
//! two-hour run of the dispatch-only soak workflow) are the same opening
//! and the same minute-long cycle, written out (oracle scripts have no
//! loop), and the opening is `hud_scanner.txt`'s, so the run can be judged
//! against the C++ run n1 to `dump space`.

use std::fs;
use std::path::PathBuf;

fn script(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../CppSource/OutpostFrontier/oracle")
        .join(name);
    // A Windows checkout may give the scripts CRLF line ends.
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .replace("\r\n", "\n")
}

/// The script's commands: its lines without comments and blank lines.
fn commands(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// The oracle's frames a minute at its fixed 1/30 s.
const CYCLE_FRAMES: u32 = 1800;

/// `text` split into its opening (to `dump space`), its cycles and its
/// ending: each cycle starts at a `# cycle` line.
fn parts(text: &str) -> (Vec<&str>, Vec<Vec<&str>>, Vec<&str>) {
    let mut chunks = text.split("# cycle\n");
    let opening = commands(chunks.next().expect("an opening"));
    let mut cycles: Vec<Vec<&str>> = chunks.map(commands).collect();
    let last = cycles.last_mut().expect("a cycle");
    let at = last
        .iter()
        .position(|l| l.starts_with("tree soak-end"))
        .expect("the ending");
    let ending = last.split_off(at);
    (opening, cycles, ending)
}

fn waits(lines: &[&str]) -> u32 {
    lines
        .iter()
        .filter_map(|l| l.strip_prefix("wait "))
        .map(|n| n.trim().parse::<u32>().expect("a frame count"))
        .sum()
}

#[test]
fn both_soaks_repeat_one_minute_long_cycle() {
    let mut cycle_of = None;
    for (name, count) in [("soak.txt", 5), ("soak_long.txt", 120)] {
        let text = script(name);
        let (opening, cycles, ending) = parts(&text);
        assert_eq!(cycles.len(), count, "{name}: its cycles");
        assert!(
            text.contains(&format!("{count} times")),
            "{name}: its header's count"
        );
        let first = cycles[0].clone();
        assert!(
            cycles.iter().all(|c| *c == first),
            "{name}: every cycle the same"
        );
        assert_eq!(waits(&first), CYCLE_FRAMES, "{name}: a minute a cycle");
        assert_eq!(ending, ["tree soak-end", "quit"], "{name}: its ending");
        assert_eq!(opening.last(), Some(&"dump space"), "{name}: its opening");
        let owned = |v: &[&str]| v.iter().map(|l| (*l).to_string()).collect::<Vec<String>>();
        let both = (owned(&opening), owned(&first));
        match &cycle_of {
            None => cycle_of = Some(both),
            Some(other) => assert_eq!(*other, both, "{name}: the short soak's opening and cycle"),
        }
    }
}

#[test]
fn the_opening_is_hud_scanners_to_its_space_dump() {
    let scanner = script("hud_scanner.txt");
    let scanner = commands(&scanner);
    let at = scanner
        .iter()
        .position(|l| *l == "dump space")
        .expect("hud_scanner.txt's space dump");
    let soak = script("soak.txt");
    let (opening, _, _) = parts(&soak);
    assert_eq!(opening, scanner[..=at]);
}
