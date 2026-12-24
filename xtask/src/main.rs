//! Workspace tooling. Run with `cargo xtask <command>`.
#![forbid(unsafe_code)]

mod catalog;
mod comparisons;
mod graph;
mod imports;
mod ini;
mod lexer;
mod scan;
mod shaders;
mod thn;
mod workspace;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  check-policy   check the crate graph, lint settings, legacy API use, the
                 placement of unsafe code and that a workflow runs every
                 test that compares with the C++
";

fn usage() -> String {
    format!(
        "{USAGE}{}{}{}{}\n{}",
        imports::USAGE,
        catalog::USAGE,
        ini::USAGE,
        shaders::USAGE,
        thn::USAGE
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check-policy") if args.len() == 1 => check_policy(),
        Some("check-imports") => imports::run(&args[1..]),
        Some("ini") => ini::run(&args[1..]),
        Some("catalog") => catalog::run(&args[1..], workspace_root()),
        Some("shaders") => shaders::run(&args[1..], workspace_root()),
        Some("thn-decompile") => thn::run(&args[1..]),
        Some("help" | "--help" | "-h") => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{}", usage());
            ExitCode::from(2)
        }
    }
}

fn check_policy() -> ExitCode {
    let root = workspace_root();
    let workspace = match workspace::Workspace::load(root) {
        Ok(workspace) => workspace,
        Err(error) => {
            eprintln!("check-policy: {error}");
            return ExitCode::FAILURE;
        }
    };

    let mut findings = graph::check(&workspace);
    let scan = scan::scan_workspace(&workspace);
    findings.extend(scan.findings);
    findings.extend(comparisons::check(&workspace));

    if findings.is_empty() {
        println!(
            "check-policy: ok ({} crates, {} files scanned)",
            workspace.members.len(),
            scan.files
        );
        ExitCode::SUCCESS
    } else {
        for finding in &findings {
            eprintln!("{finding}");
        }
        eprintln!("check-policy: {} problem(s)", findings.len());
        ExitCode::FAILURE
    }
}

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the workspace root")
}
