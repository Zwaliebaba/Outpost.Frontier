//! The single-player Load Game page (`game_app::intro::char_select_single`,
//! menu state 18) on the original data in `outdir/`, and, with
//! `OUTPOST_CLIENT_ORACLE_DIR` set to a C++ client-oracle run, its nodes
//! against the page in the run's tree dumps 3 (frame 148, sliding in) and 4
//! (frame 179, at rest); the page is entered at frame 118 (`rtti` left out,
//! decision O53 (4)).
//!
//! The roster is empty here; the C++ run's has no row past the twentieth
//! either (its scroll bar is hidden).

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::client::ClientRequest;
use game_app::intro::char_select_single::{
    CMD_DELETE, MSG_CLICK, PageCharacterSelectSingle, PageLogin, Roster, RosterRow,
    enter_load_game_page, make_page,
};
use game_app::loading_screen::{LoadingProgressBar, LoadingScreen};
use game_app::neuronet::{confirm, error};
use game_app::oracle::json::OracleJson;
use game_app::oracle::tree::{FlatNode, flatten_from, node_fields};
use neuron_client::ui::controls::list_box::UiListBox;
use neuron_client::ui::controls::ui_rich_text::UiTextMsgButton;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::ACTIVE;
use neuron_client::ui::tree::{NodeId, Ui, VISIBLE};
use neuron_client::ui::widescreen::Surface;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::vfs::Host;

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

/// The frame the C++ run enters menu state 18 in.
const ENTER_FRAME: u32 = 118;

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

struct DataFiles(PathBuf);

impl UiServices for DataFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let rel: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = Host::new(self.0.clone()).locate(&rel).ok().flatten()?;
        fs::read(found.path).ok()
    }
}

/// A module's catalog built from its TOML source as `cargo xtask catalog`
/// builds it.
fn catalog(text: &str) -> TextCatalog {
    let module: toml::Table = text.parse().expect("the module's TOML");
    let mut catalog = TextCatalog::new();
    let table = |name: &str| {
        module
            .get(name)
            .and_then(toml::Value::as_table)
            .cloned()
            .unwrap_or_default()
    };
    for (id, value) in table("strings") {
        let units = value.as_str().unwrap_or_default().encode_utf16().collect();
        catalog.add_string(id.parse().unwrap(), units).unwrap();
    }
    for (id, value) in table("cards") {
        let mut bytes = CARD_BOM.to_vec();
        bytes.extend(
            value
                .as_str()
                .unwrap_or_default()
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        catalog.add_card(id.parse().unwrap(), bytes).unwrap();
    }
    catalog
}

/// The client's modules from `outdir/data/text`, in the client's order.
fn catalogs() -> Option<TextCatalogs> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data/text");
    if !dir.is_dir() || !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    }
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = fs::read_to_string(dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    Some(catalogs)
}

fn ui() -> Option<Ui> {
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs()?));
    ui.services = Box::new(DataFiles(data_dir()));
    Some(ui)
}

/// The line without `rtti` and without the font-dependent heights of the
/// text windows.
fn comparable(line: &str) -> String {
    let mut line = line.to_owned();
    if let Some(start) = line.find(",\"rtti\":") {
        let end = line[start + 1..]
            .find(",\"name\":")
            .map_or(line.len(), |i| start + 1 + i);
        line.replace_range(start..end, "");
    }
    for key in ["\"tw\":{", "\"tc\":{"] {
        if let Some(at) = line.find(key)
            && let Some(h) = line[at..].find(",\"h\":\"")
        {
            let start = at + h;
            line.replace_range(start..start + 15, "");
        }
    }
    line
}

/// The page entered with an empty roster and updated by `updates` frames
/// of 1/30 s.
fn page_after(ui: &mut Ui, updates: u32) -> NodeId {
    let page = make_page(ui);
    let roster = Roster {
        status: 1,
        rows: Vec::new(),
    };
    assert!(enter_load_game_page(ui, page, roster), "the page loads");
    for _ in 0..updates {
        ui.update_all(1.0 / 30.0);
    }
    page
}

fn visible(ui: &Ui, id: NodeId) -> bool {
    ui.node(id).is_some_and(|n| n.is(VISIBLE))
}

#[test]
fn the_page_slides_in_and_main_menu_leaves_with_result_one() {
    let Some(mut ui) = ui() else { return };
    let page = page_after(&mut ui, 0);
    let nodes = flatten_from(&ui, page);
    assert_eq!(nodes.len(), 21, "the page, 5 chrome statics, 15 widgets");
    let p = ui.widget::<PageCharacterSelectSingle>(page).unwrap();
    let widgets = [
        p.character_money,
        p.character_rank,
        p.character_location,
        p.character_ship,
        p.load_character,
        p.delete_character,
        p.main_menu,
        p.char_scroll,
        p.char_sel_desc,
        p.char_sel_time,
        p.money_label,
        p.rank_label,
        p.location_label,
        p.ship_label,
        p.screen_title,
    ]
    .map(Option::unwrap);
    assert!(widgets.iter().all(|&w| !visible(&ui, w)));
    for _ in 0..60 {
        ui.update_all(1.0 / 30.0);
    }
    let scroll = widgets[7];
    assert!(
        widgets
            .iter()
            .filter(|&&w| w != scroll)
            .all(|&w| visible(&ui, w))
    );
    assert!(!visible(&ui, scroll), "no more than 20 rows: no bar");
    assert_eq!(
        ui.widget::<PageCharacterSelectSingle>(page)
            .unwrap()
            .slide_t,
        2.0
    );

    game_app::oracle::tree::click(&mut ui, "MainMenu").expect("clicked");
    assert!(!visible(&ui, widgets[6]));
    let mut frames = 0;
    while ui.widget::<PageCharacterSelectSingle>(page).unwrap().result == 0 && frames < 60 {
        ui.update_all(1.0 / 30.0);
        frames += 1;
    }
    let p = ui.widget::<PageCharacterSelectSingle>(page).unwrap();
    assert_eq!(p.result, 1);
    assert!(!p.leaving);
    // 0 down to below -0.5 at 1.5 per second.
    assert_eq!(frames, 11);
}

/// Two saves: "Alpha" (data 1) and "Beta" (data 2).
fn two_saves() -> Vec<RosterRow> {
    ["Alpha", "Beta"]
        .into_iter()
        .zip(1..)
        .map(|(name, data)| RosterRow {
            name: name.encode_utf16().collect(),
            data,
            character_id: format!("{name}.fl").into_bytes(),
            ..RosterRow::default()
        })
        .collect()
}

/// The page entered with the two saves, slid in, and the first row picked.
fn page_with_saves(ui: &mut Ui) -> NodeId {
    let page = make_page(ui);
    let roster = Roster {
        status: 1,
        rows: two_saves(),
    };
    assert!(enter_load_game_page(ui, page, roster), "the page loads");
    for _ in 0..60 {
        ui.update_all(1.0 / 30.0);
    }
    slot23(ui, page, 0xf001, 0, 0);
    page
}

fn slot23(ui: &mut Ui, page: NodeId, msg: u32, a: u32, b: u32) -> bool {
    ui.with_widget(page, false, |w, ui| {
        w.as_any_mut()
            .downcast_mut::<PageCharacterSelectSingle>()
            .unwrap()
            .slot23(ui, page, msg, a, b)
    })
}

fn the_page(ui: &Ui, page: NodeId) -> &PageCharacterSelectSingle {
    ui.widget::<PageCharacterSelectSingle>(page).unwrap()
}

fn rows(ui: &Ui, list: Option<NodeId>) -> (i32, i32) {
    let l = &ui.widget::<UiListBox>(list.unwrap()).unwrap().list;
    (l.item_count, l.selected_index)
}

/// Delete Game's six controls (the bar and the lists, then the buttons)
/// active, and the three buttons interactive.
fn live(ui: &Ui, page: NodeId) -> bool {
    let p = the_page(ui, page);
    let active = [
        p.char_scroll,
        p.char_sel_desc,
        p.char_sel_time,
        p.main_menu,
        p.load_character,
        p.delete_character,
    ]
    .iter()
    .all(|w| ui.node(w.unwrap()).is_some_and(|n| n.is(ACTIVE)));
    let interactive = [p.main_menu, p.load_character, p.delete_character]
        .iter()
        .all(|b| {
            ui.widget::<UiTextMsgButton>(b.unwrap())
                .unwrap()
                .interactive
        });
    active && interactive
}

/// A login manager that answers as it is told and records its calls.
#[derive(Default)]
struct Login {
    destroyed: i32,
    relisted: i32,
    left: Vec<RosterRow>,
    calls: Vec<String>,
}

impl PageLogin for Login {
    fn destroy_character(&mut self, id: &[u8]) -> i32 {
        self.calls
            .push(format!("destroy {}", String::from_utf8_lossy(id)));
        self.destroyed
    }
    fn reload_factions(&mut self) {
        self.calls.push("reload factions".into());
    }
    fn request_character_info(&mut self) -> i32 {
        self.calls.push("character info".into());
        self.relisted
    }
    fn characters(&mut self, _ui: &Ui) -> Vec<RosterRow> {
        self.calls.push("characters".into());
        self.left.clone()
    }
}

/// The client's side of "yes" (decision O70): the page's one request,
/// `FinishDelete` for itself, served with `login`; an error box it raises
/// or deletes asks for the client's timing pause and the server tick's
/// hold or their release, which are noted.
fn finish(ui: &mut Ui, page: NodeId, login: &mut Login) {
    let mut served = Vec::new();
    ui.drain_requests(&mut |ui, request| {
        let request = *request
            .downcast::<ClientRequest>()
            .expect("the client's request");
        served.push(request.clone());
        let ClientRequest::FinishDelete { page } = request else {
            assert!(
                matches!(
                    request,
                    ClientRequest::TimingPause(_) | ClientRequest::ModalTick(_)
                ),
                "the page's request is FinishDelete, the box's the pauses: {request:?}"
            );
            return;
        };
        ui.with_widget(page, (), |w, ui| {
            w.as_any_mut()
                .downcast_mut::<PageCharacterSelectSingle>()
                .unwrap()
                .finish_delete(ui, login);
        });
    });
    assert_eq!(
        served
            .iter()
            .filter(|r| matches!(r, ClientRequest::FinishDelete { .. }))
            .collect::<Vec<_>>(),
        [&ClientRequest::FinishDelete { page }]
    );
}

/// The first press opens the confirm box over the page with the save's
/// name, everything inactive; its "no" makes everything live again.
#[test]
fn delete_game_asks_first_and_no_makes_everything_live_again() {
    let Some(mut ui) = ui() else { return };
    let page = page_with_saves(&mut ui);
    assert!(slot23(&mut ui, page, MSG_CLICK, CMD_DELETE, 0));
    let dialog = confirm::find(&ui).expect("the confirm box");
    assert_eq!(ui.parent(dialog), Some(page));
    let c = ui.widget::<confirm::NnConfirm>(dialog).unwrap();
    assert_eq!(
        String::from_utf16_lossy(&c.question),
        "ARE YOU SURE YOU WANT TO DELETE Alpha?"
    );
    assert_eq!(c.style, b"ConfirmPlayerText");
    assert!(the_page(&ui, page).delete_pending);
    assert!(!live(&ui, page));

    assert_eq!(confirm::click(&mut ui, dialog, false), Some(0));
    assert!(confirm::find(&ui).is_none());
    let p = the_page(&ui, page);
    assert!(!p.delete_pending);
    assert!(p.delete_victim.is_none());
    assert_eq!(ui.pending_requests(), 0, "no asks nothing of the client");
    assert!(live(&ui, page));
    assert_eq!(rows(&ui, p.char_sel_desc), (2, 0));
}

/// Without a selected row the first press opens no box (everything stays
/// inactive until the next press, as in the reference).
#[test]
fn delete_game_without_a_row_opens_no_box() {
    let Some(mut ui) = ui() else { return };
    let page = page_with_saves(&mut ui);
    slot23(&mut ui, page, 0xf001, 0, u32::MAX);
    slot23(&mut ui, page, MSG_CLICK, CMD_DELETE, 0);
    assert!(confirm::find(&ui).is_none());
    assert!(the_page(&ui, page).delete_pending);
}

/// "Yes" empties the lists and sends the record's id; a delete that answers
/// 1 refills the lists from the answer's list without a selection.
#[test]
fn yes_deletes_the_save_and_refills_the_lists() {
    let Some(mut ui) = ui() else { return };
    let page = page_with_saves(&mut ui);
    slot23(&mut ui, page, MSG_CLICK, CMD_DELETE, 0);
    let dialog = confirm::find(&ui).unwrap();
    assert_eq!(confirm::click(&mut ui, dialog, true), Some(1));
    let p = the_page(&ui, page);
    assert_eq!(p.delete_victim.as_deref(), Some(&b"Alpha.fl"[..]));
    assert!(p.entries.is_empty());
    assert_eq!(rows(&ui, p.char_sel_desc).0, 0);
    assert_eq!(rows(&ui, p.char_sel_time).0, 0);
    assert!(live(&ui, page));

    let mut login = Login {
        destroyed: 1,
        left: two_saves()[1..].to_vec(),
        ..Login::default()
    };
    finish(&mut ui, page, &mut login);
    assert_eq!(login.calls, ["destroy Alpha.fl", "characters"]);
    let p = the_page(&ui, page);
    assert!(p.delete_victim.is_none());
    assert_eq!(rows(&ui, p.char_sel_desc), (1, -1));
    assert_eq!(rows(&ui, p.char_sel_time), (1, -1));
    assert_eq!(p.entries.len(), 1);
    assert_eq!(p.result, 0);
    assert!(error::find(&ui).is_none());
    // `ShowDetails(nullptr)`: Load and Delete off.
    let delete = p.delete_character.unwrap();
    assert!(!ui.node(delete).unwrap().is(ACTIVE));
}

/// A failed delete opens the error box 0x73b and asks for the list again;
/// a list that comes refills the lists.
#[test]
fn a_failed_delete_shows_the_error_and_lists_again() {
    let Some(mut ui) = ui() else { return };
    let page = page_with_saves(&mut ui);
    slot23(&mut ui, page, MSG_CLICK, CMD_DELETE, 0);
    let dialog = confirm::find(&ui).unwrap();
    confirm::click(&mut ui, dialog, true);
    let mut login = Login {
        destroyed: 0,
        relisted: 1,
        left: two_saves(),
        ..Login::default()
    };
    finish(&mut ui, page, &mut login);
    assert_eq!(
        login.calls,
        [
            "destroy Alpha.fl",
            "characters",
            "reload factions",
            "character info",
            "characters"
        ]
    );
    assert!(error::find(&ui).is_some(), "NnErrorRunModal(0x73b)");
    let p = the_page(&ui, page);
    assert_eq!(p.slide_t, -2.0);
    assert_eq!(p.result, 0);
    assert_eq!(rows(&ui, p.char_sel_desc).0, 2);
}

/// A failed delete whose list does not come either ends in state 5; with a
/// 2 from the delete there is no box at all.
#[test]
fn a_failed_delete_without_a_list_returns_to_state_five() {
    let Some(mut ui) = ui() else { return };
    for (destroyed, boxes) in [(0, true), (2, false)] {
        let page = page_with_saves(&mut ui);
        slot23(&mut ui, page, MSG_CLICK, CMD_DELETE, 0);
        let dialog = confirm::find(&ui).unwrap();
        confirm::click(&mut ui, dialog, true);
        let mut login = Login {
            destroyed,
            relisted: 0,
            ..Login::default()
        };
        finish(&mut ui, page, &mut login);
        let calls = if boxes { 5 } else { 2 };
        assert_eq!(login.calls.len(), calls, "{:?}", login.calls);
        // 0x73b's box is still up when the page goes on (its modal frames
        // are the client's, D1103), so 0x73c's opens none.
        assert_eq!(error::find(&ui).is_some(), boxes);
        assert_eq!(the_page(&ui, page).result, 5);
        if let Some(e) = error::find(&ui) {
            ui.delete_tree(e);
        }
        ui.destroy(page);
    }
}

/// The load's loading screen starts in the page's own `Update`, within the
/// interface update: the bar has `G_LoadingScreenStarted` at once, and the
/// page holds the flag for the client, before the menu's poll.
#[test]
fn the_load_starts_the_loading_screen_in_the_pages_update() {
    let Some(mut ui) = ui() else { return };
    let mut screen = LoadingScreen::default();
    screen.create_progress_bar(&mut ui);
    let bar = screen.progress_bar.unwrap();
    let page = page_with_saves(&mut ui);
    ui.widget_mut::<PageCharacterSelectSingle>(page)
        .unwrap()
        .intro_base_left = true;
    assert!(!ui.widget::<LoadingProgressBar>(bar).unwrap().started);
    ui.update_all(1.0 / 30.0);
    assert!(ui.widget::<LoadingProgressBar>(bar).unwrap().started);
    let p = the_page(&ui, page);
    assert!(p.loading_screen_started);
    assert_eq!((p.result, p.selected_character), (0xc, 1));
}

#[test]
fn the_page_equals_the_cpp_clients_dumps() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; nothing was compared");
        return;
    };
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    for (dump, frame) in [(3u32, 148u32), (4, 179)] {
        let Some(mut ui) = ui() else { return };
        let prefix = format!("{{\"dump\":{dump},\"i\":");
        let lines: Vec<&str> = text.lines().filter(|l| l.starts_with(&prefix)).collect();
        let at = lines
            .iter()
            .position(|l| l.contains("\"rtti\":\"class PageCharacterSelectSingle\""))
            .expect("the page in the dump");
        let base = i32::try_from(at).unwrap();
        let page = page_after(&mut ui, frame - ENTER_FRAME - 1);
        let port: Vec<String> = flatten_from(&ui, page)
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let placed = FlatNode {
                    parent: if n.parent < 0 { -1 } else { n.parent + base },
                    ..*n
                };
                let mut j = OracleJson::new();
                j.uint("dump", dump);
                node_fields(&mut j, &ui, &placed, base + i32::try_from(i).unwrap());
                comparable(&j.finish())
            })
            .collect();
        let cpp: Vec<String> = lines[at..]
            .iter()
            .take_while(|l| !l.contains("\"d\":0") || l.contains("PageCharacterSelectSingle"))
            .map(|l| comparable(l))
            .collect();
        assert_eq!(cpp.len(), port.len(), "dump {dump}: the page's node count");
        if let Some(i) = cpp.iter().zip(&port).position(|(c, p)| c != p) {
            panic!(
                "dump {dump} node {i} differs:\n  C++:  {}\n  port: {}",
                cpp[i], port[i]
            );
        }
        println!(
            "tree.jsonl dump {dump}: the page's {} nodes equal",
            port.len()
        );
    }
}
