use std::path::PathBuf;

use super::*;
use crate::oracle::script::RAND_SEED;

fn outdir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../outdir"))
}

fn client_ini() -> Vec<u8> {
    std::fs::read(outdir().join("OutpostFrontier.ini")).unwrap()
}

fn intro_ini() -> Vec<u8> {
    Host::new(outdir().join("data"))
        .read_file(b"interface\\intro.ini")
        .unwrap()
        .data
}

/// An opener that serves `contents` at `path` only, and counts the opens.
fn serve<'a>(
    path: &'static [u8],
    contents: Vec<u8>,
    opens: &'a mut Vec<Vec<u8>>,
) -> impl FnMut(&[u8]) -> Option<Vec<u8>> + 'a {
    move |asked| {
        opens.push(asked.to_vec());
        (asked == path).then(|| contents.clone())
    }
}

#[test]
fn the_shipped_data_path_resolves_twice_and_does_not_open() {
    // The run folder holds OutpostFrontier.ini and the data folder, as in
    // CI's runs: `data path= .\data`.
    let host = Host::new(outdir());
    let root = data_root(&host, b".\\data");
    assert_eq!(root.as_deref(), Some(&b".\\data"[..]));
    let mut state = IntroConfigState::default();
    let mut rand = CrtRand::with_seed(RAND_SEED);
    let mut notes = Vec::new();
    neuron_core::rng::log_draws(true);
    load_client_intro_config(
        &mut state,
        Some(&client_ini()),
        root.as_deref(),
        &mut host_open(&host),
        &mut rand,
        &mut |o| notes.push(o.clone()),
    );
    let draws = neuron_core::rng::take_draws();
    neuron_core::rng::log_draws(false);
    assert_eq!(
        notes,
        [IntroConfigOpen {
            path: b".\\data\\.\\data\\interface\\intro.ini".to_vec(),
            opened: false,
        }]
    );
    // The early return: the start-up values, no logo, no draw.
    assert_eq!(state, IntroConfigState::default());
    assert!(state.draw_scripts);
    assert!(state.logo.text().is_empty());
    assert_eq!(state.intro_base(), "Intro1_Base");
    assert!(draws.is_empty());
    assert_eq!(rand, CrtRand::with_seed(RAND_SEED));
}

#[test]
fn an_absolute_data_path_reads_the_file_and_draws_once() {
    let mut opens = Vec::new();
    let root: &[u8] = b"C:\\Game\\data";
    let mut state = IntroConfigState::default();
    let mut rand = CrtRand::with_seed(RAND_SEED);
    let mut notes = Vec::new();
    neuron_core::rng::log_draws(true);
    load_client_intro_config(
        &mut state,
        Some(&client_ini()),
        Some(root),
        &mut serve(
            b"C:\\Game\\data\\interface\\intro.ini",
            intro_ini(),
            &mut opens,
        ),
        &mut rand,
        &mut |o| notes.push(o.clone()),
    );
    let draws = neuron_core::rng::take_draws();
    neuron_core::rng::log_draws(false);
    assert_eq!(opens, [b"C:\\Game\\data\\interface\\intro.ini".to_vec()]);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].opened);
    assert_eq!(state.tga_path.text(), b"interface\\intro\\images\\");
    assert_eq!(state.screen_type.text(), b"openingscreen.tga");
    assert_eq!(state.screen_exit.text(), b"exit.tga");
    assert_eq!(state.screen_reset.text(), b"startupscreen.tga");
    assert!(state.screen.iter().all(|s| s.text().is_empty()));
    assert!(state.draw_scripts);
    assert_eq!(state.logo.text(), LOGO);
    // One draw from the thread's state, after the seed.
    let mut probe = CrtRand::with_seed(RAND_SEED);
    let first = probe.rand();
    assert_eq!(draws.len(), 1);
    assert_eq!(draws[0].value, first);
    assert_eq!(rand, probe);
    assert_eq!(state.intro_base_pick, (first * 3) / 0x8000);
    assert!((0..3).contains(&state.intro_base_pick));
}

#[test]
fn the_pick_maps_to_the_three_bases() {
    let mut state = IntroConfigState::default();
    for (pick, base) in [
        (0, "Intro1_Base"),
        (1, "Intro2_Base"),
        (2, "Intro3_Base"),
        (3, "Intro1_Base"),
        (-1, "Intro1_Base"),
    ] {
        state.intro_base_pick = pick;
        assert_eq!(state.intro_base(), base);
    }
    // `(rand() * 3) >> 15` over the whole range.
    assert_eq!((0x7fff * 3) / 0x8000, 2);
    assert_eq!((0x2aaa * 3) / 0x8000, 0);
    assert_eq!((0x2aab * 3) / 0x8000, 1);
}

#[test]
fn the_reader_keeps_absent_keys_and_bounds_the_fields() {
    let long = "x".repeat(0x50);
    let text = format!(
        "[Images]\nScreen2 = {long}\nbDrawScripts = false\nother = 1\n[Else]\nTgaPath = no\n"
    );
    let mut state = IntroConfigState::default();
    state.tga_path.0 = b"kept".to_vec();
    state.intro_base_pick = 2;
    let mut rand = CrtRand::with_seed(7);
    let done = load_intro_config_from_ini(
        &mut state,
        b"\\abs\\intro.ini",
        None,
        &mut |p: &[u8]| (p == b"\\abs\\intro.ini").then(|| text.clone().into_bytes()),
        &mut rand,
    );
    assert_eq!(
        done,
        IntroConfigOpen {
            path: b"\\abs\\intro.ini".to_vec(),
            opened: true
        }
    );
    assert_eq!(state.tga_path.text(), b"kept");
    assert_eq!(state.screen[1].text().len(), FIELD_CHARS - 1);
    assert!(!state.draw_scripts);
    assert_eq!(state.logo.text(), LOGO);
    let mut probe = CrtRand::with_seed(7);
    assert_eq!(state.intro_base_pick, (probe.rand() * 3) / 0x8000);

    // An empty file does not open: nothing changes, nothing is drawn.
    let before = state.clone();
    let done = load_intro_config_from_ini(
        &mut state,
        b"x.ini",
        Some(b"data"),
        &mut |_: &[u8]| Some(Vec::new()),
        &mut rand,
    );
    assert_eq!(done.path, b"data\\x.ini");
    assert!(!done.opened);
    assert_eq!(state, before);
    assert_eq!(rand, probe);
}

#[test]
fn without_a_data_root_the_paths_are_empty() {
    let host = Host::new(outdir());
    assert_eq!(data_root(&host, b"missing-data-folder"), None);
    assert_eq!(
        data_root(&host, b".\\data\\").as_deref(),
        Some(&b".\\data"[..])
    );
    let mut notes = Vec::new();
    let mut rand = CrtRand::default();
    load_client_intro_config(
        &mut IntroConfigState::default(),
        Some(b"[Data]\nintro = interface\\intro.ini\n"),
        None,
        &mut |_: &[u8]| None,
        &mut rand,
        &mut |o| notes.push(o.clone()),
    );
    assert_eq!(
        notes,
        [IntroConfigOpen {
            path: Vec::new(),
            opened: false
        }]
    );
}

#[test]
fn every_data_section_intro_key_loads_in_order() {
    let ini =
        b"[Data]\nintro = a.ini\nHUD = h.ini\n[Other]\nintro = no.ini\n[Data]\nintro = \\b.ini\n";
    assert_eq!(intro_values(ini), [b"a.ini".to_vec(), b"\\b.ini".to_vec()]);
    assert_eq!(
        intro_values(&client_ini()),
        [b"interface\\intro.ini".to_vec()]
    );
    assert!(intro_values(b"").is_empty());
}

#[test]
fn an_absolute_intro_value_reads_the_file_under_a_relative_data_path() {
    // The owner's run folders name `intro` by an absolute path
    // (reference-build.md section 3): both resolutions keep it.
    let mut opens = Vec::new();
    let mut state = IntroConfigState::default();
    let mut rand = CrtRand::with_seed(RAND_SEED);
    let mut notes = Vec::new();
    load_client_intro_config(
        &mut state,
        Some(b"[Data]\nintro = C:\\run\\data\\interface\\intro.ini\n"),
        Some(b".\\data"),
        &mut serve(
            b"C:\\run\\data\\interface\\intro.ini",
            intro_ini(),
            &mut opens,
        ),
        &mut rand,
        &mut |o| notes.push(o.clone()),
    );
    assert_eq!(
        notes,
        [IntroConfigOpen {
            path: b"C:\\run\\data\\interface\\intro.ini".to_vec(),
            opened: true,
        }]
    );
    assert_eq!(state.logo.text(), LOGO);
    assert_ne!(rand, CrtRand::with_seed(RAND_SEED));
}
