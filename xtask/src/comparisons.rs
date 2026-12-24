//! Every test that compares with the C++ is run by a workflow with its
//! folder. Such a test reads the folder from an `OUTPOST_` variable and
//! passes with a notice when it is unset, so that `cargo test` works
//! anywhere; one that no workflow names would check nothing for ever.
//!
//! The match is by text: rustfmt's layout gives the functions of a test
//! program, and a workflow's steps give the variables and the `cargo test`
//! commands. A step has the variables it names and those of its job.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::graph::Finding;
use crate::lexer::{is_ident, strip_rust_comments};
use crate::workspace::Workspace;

/// Variables that choose something and name no folder to compare with. A
/// name ending in `_` stands for all that begin so.
const OPTIONS: &[&str] = &[
    "OUTPOST_BLESS_VECTORS",
    "OUTPOST_CLIENT_ORACLE_MASK_HEIGHTS",
    // `outdir/data`, or needed beside another folder.
    "OUTPOST_DATA_DIR",
    "OUTPOST_G62_OUT",
    "OUTPOST_LOAD_",
    // A test that runs itself again sets it.
    "OUTPOST_LOCAL_TIME_CHILD",
    "OUTPOST_PANIC_CONFIG",
    "OUTPOST_PORT_RUNS",
    "OUTPOST_SERVER_EXE",
    "OUTPOST_VOLUME_",
];

/// Test programs that are run by hand, and why.
const BY_HAND: &[(&str, &str)] = &[
    (
        "frame_times",
        "prints a run's frame times (design/frame-times.md) and compares nothing",
    ),
    (
        "render_image_replay",
        "replays the owner's recorded traces on their graphics card (design/g4-runbook.md)",
    ),
];

pub fn check(workspace: &Workspace) -> Vec<Finding> {
    let mut commands = Vec::new();
    for path in files(&workspace.root.join(".github/workflows"), "yml") {
        commands.extend(commands_of(&read(&path)));
    }
    let mut findings = Vec::new();
    for member in &workspace.members {
        let tests = workspace.root.join(&member.dir).join("tests");
        for (program, sources) in programs(&tests) {
            if BY_HAND.iter().any(|(name, _)| *name == program) {
                continue;
            }
            for (test, folders) in comparisons(&sources) {
                let run = |c: &Command| c.runs(&member.name, &program, &test, &folders);
                if !commands.iter().any(run) {
                    let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
                    findings.push(Finding {
                        location: format!("{}/tests/{program}", member.dir),
                        message: format!(
                            "no workflow runs `{test}` with {} set, so it compares nothing in \
                             CI; add it to a workflow, or to BY_HAND in \
                             xtask/src/comparisons.rs with the reason",
                            folders.join(" and ")
                        ),
                    });
                }
            }
        }
    }
    findings
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// The files of `dir` with the extension, sorted.
fn files(dir: &Path, extension: &str) -> Vec<std::path::PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut out: Vec<_> = entries
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == extension))
        .collect();
    out.sort();
    out
}

/// The test programs of a package by name, each with its own source first
/// and then its modules' (`support/`, the folder of its name, or the files
/// beside a `main.rs`).
fn programs(tests: &Path) -> BTreeMap<String, Vec<String>> {
    let sources =
        |dir: &Path| -> Vec<String> { files(dir, "rs").iter().map(|p| read(p)).collect() };
    let support = sources(&tests.join("support"));
    let mut out = BTreeMap::new();
    for path in files(tests, "rs") {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let mut all = vec![read(&path)];
        all.extend(sources(&tests.join(&*name)));
        if all[0].contains("mod support;") {
            all.extend(support.iter().cloned());
        }
        out.insert(name.into_owned(), all);
    }
    for entry in fs::read_dir(tests).into_iter().flatten().flatten() {
        if entry.path().join("main.rs").is_file() {
            let mut all = sources(&entry.path());
            all.extend(support.iter().cloned());
            out.insert(entry.file_name().to_string_lossy().into_owned(), all);
        }
    }
    out
}

/// The tests of a program that read a folder, with the folders' variables.
fn comparisons(sources: &[String]) -> Vec<(String, BTreeSet<String>)> {
    let sources: Vec<String> = sources.iter().map(|s| strip_rust_comments(s)).collect();
    let mut functions: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut constants: BTreeMap<&str, &str> = BTreeMap::new();
    let mut tests = BTreeSet::new();
    for source in &sources {
        for (name, body, test) in functions_of(source) {
            functions.entry(name).or_default().push(body);
            if test {
                tests.insert(name);
            }
        }
        for line in source.lines() {
            if let Some((name, value)) = line.split_once(": &str = \"")
                && let (Some(name), Some(value)) =
                    (name.split(' ').next_back(), value.split('"').next())
                && value.starts_with("OUTPOST_")
            {
                constants.insert(name, value);
            }
        }
    }
    let mut out = Vec::new();
    for test in tests {
        let (mut seen, mut open) = (BTreeSet::from([test]), vec![test]);
        let mut folders = BTreeSet::new();
        while let Some(name) = open.pop() {
            for body in functions.get(name).into_iter().flatten() {
                folders.extend(variables(body));
                for (at, word) in words(body) {
                    if let Some(value) = constants.get(word) {
                        folders.insert((*value).to_owned());
                    }
                    if body[at + word.len()..].starts_with('(')
                        && let Some((&name, _)) = functions.get_key_value(word)
                        && seen.insert(name)
                    {
                        open.push(name);
                    }
                }
            }
        }
        let option = |v: &String| {
            let is = |o: &&str| v == o || o.ends_with('_') && v.starts_with(*o);
            OPTIONS.iter().any(is)
        };
        folders.retain(|v| !option(v));
        if !folders.is_empty() {
            out.push((test.to_owned(), folders));
        }
    }
    out
}

/// The `"OUTPOST_..."` strings of a function, but for those it sets for a
/// program it starts (`.env("OUTPOST_...", ..)`).
fn variables(body: &str) -> impl Iterator<Item = String> + '_ {
    body.match_indices("\"OUTPOST_").filter_map(|(at, _)| {
        let name = body[at + 1..].split('"').next()?;
        let whole = name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
        (whole && !body[..at].ends_with(".env(")).then(|| name.to_owned())
    })
}

/// The identifiers of a text with their places.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split(|c| !is_ident(c))
        .map(move |w| (w.as_ptr() as usize - text.as_ptr() as usize, w))
        .filter(|(_, w)| !w.is_empty())
}

/// The functions of a source as rustfmt lays them out: from the line with
/// `fn` to the first line that closes at its indentation.
fn functions_of(source: &str) -> Vec<(&str, &str, bool)> {
    let mut out = Vec::new();
    let mut test = false;
    for line in source.lines() {
        let code = line.trim_start();
        test |= code == "#[test]";
        let signature = code.split_once('(').map_or(code, |(s, _)| s);
        let Some(name) = signature.split("fn ").nth(1) else {
            continue;
        };
        let name = name.split('<').next().unwrap_or(name);
        if !name.chars().all(is_ident) || signature.contains('"') {
            continue;
        }
        let start = line.as_ptr() as usize - source.as_ptr() as usize;
        let close = format!("\n{}}}", &line[..line.len() - code.len()]);
        let rest = &source[start..];
        let end = if line.ends_with('}') {
            line.len()
        } else {
            rest.find(&close).unwrap_or(rest.len())
        };
        out.push((name, &rest[..end], std::mem::take(&mut test)));
    }
    out
}

/// A `cargo test` of a workflow.
#[derive(Debug, Default)]
struct Command {
    packages: Vec<String>,
    /// The test programs named; none for all.
    programs: Vec<String>,
    /// The names its tests must hold one of; none for all.
    filters: Vec<String>,
    skipped: Vec<String>,
    variables: BTreeSet<String>,
}

impl Command {
    fn runs(&self, package: &str, program: &str, test: &str, folders: &BTreeSet<String>) -> bool {
        let one_of =
            |list: &[String], name: &str| list.is_empty() || list.iter().any(|x| x == name);
        one_of(&self.packages, package)
            && one_of(&self.programs, program)
            && (self.filters.is_empty() || self.filters.iter().any(|f| test.contains(f.as_str())))
            && !self.skipped.iter().any(|s| test.contains(s.as_str()))
            && folders.is_subset(&self.variables)
    }
}

/// The commands of a workflow, each with its step's variables and its job's.
fn commands_of(workflow: &str) -> Vec<Command> {
    let mut out = Vec::new();
    for job in blocks(workflow, "  ") {
        let steps = blocks(job, "      - ");
        let shared = steps
            .first()
            .map(|head| names_set(head))
            .unwrap_or_default();
        for step in steps {
            let mut variables = names_set(step);
            variables.extend(shared.iter().cloned());
            for line in step.lines() {
                let Some((_, command)) = line.split_once("cargo test ") else {
                    continue;
                };
                if line.trim_start().starts_with('#') || command.contains("--lib") {
                    continue;
                }
                let mut c = command_of(command, step);
                c.variables.clone_from(&variables);
                out.push(c);
            }
        }
    }
    out
}

fn command_of(command: &str, step: &str) -> Command {
    let mut c = Command::default();
    let mut words = command.split([' ', '"', '|']).filter(|w| !w.is_empty());
    while let Some(word) = words.next() {
        let mut next = || words.next().unwrap_or_default().to_owned();
        match word {
            "-p" => c.packages.push(next()),
            "--skip" => c.skipped.push(next()),
            "--test" => match next() {
                // `foreach ($test in 'a', 'b')`.
                name if name.starts_with('$') => {
                    c.programs
                        .extend(step.split('\'').skip(1).step_by(2).map(str::to_owned));
                }
                name => c.programs.push(name),
            },
            "--target" | "--features" | "--exact" => {
                next();
            }
            // The rest of the line is the shell's.
            "2>&1" => break,
            _ if word.chars().all(is_ident) => c.filters.push(word.to_owned()),
            _ => {}
        }
    }
    c
}

/// The text cut before each line that begins with `start` and goes on there.
fn blocks<'a>(text: &'a str, start: &str) -> Vec<&'a str> {
    let mut cuts = vec![0];
    for line in text.lines() {
        let begins = |rest: &str| !rest.starts_with([' ', '#']);
        if line.strip_prefix(start).is_some_and(begins) {
            cuts.push(line.as_ptr() as usize - text.as_ptr() as usize);
        }
    }
    cuts.push(text.len());
    cuts.windows(2).map(|w| &text[w[0]..w[1]]).collect()
}

/// The variables a step sets: `NAME: value` or `$env:NAME = value`.
fn names_set(step: &str) -> BTreeSet<String> {
    let set = |line: &str| {
        let line = line.trim_start().trim_start_matches("$env:");
        let name = line.split([':', ' ']).next()?;
        let then = &line[name.len()..];
        (name.starts_with("OUTPOST_") && (then.starts_with(": ") || then.starts_with(" = ")))
            .then(|| name.to_owned())
    };
    step.lines().filter_map(set).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST: &str = r#"
const RUNS: &str = "OUTPOST_RUNS_DIR";

fn folder() -> Option<PathBuf> {
    std::env::var_os("OUTPOST_ORACLE_DIR").map(PathBuf::from)
}

#[test]
fn the_draws_equal() {
    let Some(dir) = folder() else {
        println!("notice: OUTPOST_ORACLE_DIR is not set");
        return;
    };
}

#[test]
fn the_runs_equal() {
    let runs = std::env::var_os(RUNS);
}

#[test]
fn it_adds() {
    let blessed = std::env::var_os("OUTPOST_BLESS_VECTORS");
    Command::new("x").env("OUTPOST_CHILD_DIR", "y");
}
"#;

    const WORKFLOW: &str = r#"
jobs:
  data:
    env:
      OUTPOST_RUNS_DIR: runs
    steps:
      - name: One
        run: |
          $env:OUTPOST_ORACLE_DIR = "$out"
          foreach ($test in 'draws', 'steps') {
            cargo test --locked -p game -- --nocapture --skip slow
            cargo test --locked -p game --test $test -- data_dump_ --nocapture
          }
      - name: Two
        run: cargo test -p game --test runs -- --nocapture
"#;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|&n| n.to_owned()).collect()
    }

    #[test]
    fn a_test_has_the_folders_its_functions_read() {
        assert_eq!(
            comparisons(&[TEST.to_owned()]),
            [
                ("the_draws_equal".to_owned(), set(&["OUTPOST_ORACLE_DIR"])),
                ("the_runs_equal".to_owned(), set(&["OUTPOST_RUNS_DIR"])),
            ]
        );
    }

    #[test]
    fn a_command_runs_what_it_names_with_its_steps_folders() {
        let c = commands_of(WORKFLOW);
        let oracle = set(&["OUTPOST_ORACLE_DIR"]);
        let runs = set(&["OUTPOST_RUNS_DIR"]);
        assert_eq!(c.len(), 3, "{c:#?}");
        assert!(c[0].runs("game", "any", "the_draws_equal", &oracle));
        assert!(!c[0].runs("other", "any", "the_draws_equal", &oracle));
        assert!(!c[0].runs("game", "any", "the_slow_ones", &oracle));
        // The loop's programs, with the filter.
        assert!(c[1].runs("game", "steps", "data_dump_x", &oracle));
        assert!(!c[1].runs("game", "steps", "the_draws_equal", &oracle));
        assert!(!c[1].runs("game", "runs", "data_dump_x", &oracle));
        // The job's folder is every step's, a step's its own.
        assert!(c[2].runs("game", "runs", "the_runs_equal", &runs));
        assert!(!c[2].runs("game", "runs", "the_draws_equal", &oracle));
    }
}
