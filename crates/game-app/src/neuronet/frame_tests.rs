//! The NeuroNet windows whose `Draw` reaches `WinControl::Draw` (or
//! `WinControl::DrawStaticMesh`) submit the frame mesh their `Create` set,
//! in the HUD chrome tint, before their children (the navigation map after
//! its panels).

use super::*;
use neuron_client::ui::control::{ControlMesh, MeshLoader, PlainControl};
use neuron_client::ui::pulse::HUD_CHROME_RGBA;
use neuron_client::ui::quad_batch::QuadBatcher;
use neuron_client::ui::tree::{DrawHost, MeshPass, NodeId, Payload};
use neuron_client::ui::widescreen::Surface;
use neuron_core::math::{Matrix, Transform, Vector};
use std::cell::RefCell;
use std::rc::Rc;

/// A mesh whose engine instance is the loader's count when it was loaded.
struct CountedMesh {
    instance: u32,
    transform: Transform,
}

impl ControlMesh for CountedMesh {
    fn transform(&self) -> Transform {
        self.transform
    }
    fn set_position(&mut self, position: Vector) {
        self.transform.translation = position;
    }
    fn set_orientation(&mut self, orientation: Matrix) {
        self.transform.rotation = orientation;
    }
    fn set_transform(&mut self, transform: Transform) {
        self.transform = transform;
    }
    fn hardpoint(&self, _: &[u8]) -> Option<Transform> {
        None
    }
    fn aabb(&self) -> Option<[f32; 6]> {
        Some([0.4, -0.4, 0.3, -0.3, 0.0, 0.0])
    }
    fn engine_instance(&self) -> Option<u32> {
        Some(self.instance)
    }
}

/// A loader that numbers the meshes it gives and keeps their paths.
struct CountingLoader(Rc<RefCell<Vec<Vec<u8>>>>);

impl MeshLoader for CountingLoader {
    fn load(&mut self, path: &[u8], _: &[u8]) -> Option<Box<dyn ControlMesh>> {
        let mut paths = self.0.borrow_mut();
        paths.push(path.to_vec());
        Some(Box::new(CountedMesh {
            instance: u32::try_from(paths.len() - 1).expect("few meshes"),
            transform: Transform::IDENTITY,
        }))
    }
}

/// A draw host that keeps the submitted instances and their passes in
/// order.
#[derive(Default)]
struct MeshHost {
    quads: QuadBatcher,
    meshes: Vec<(u32, MeshPass)>,
    log: neuron_client::ui::immediate::ImmediateLog,
    /// The immediate calls made before each mesh.
    calls_before: Vec<usize>,
}

impl DrawHost for MeshHost {
    fn immediate(&mut self) -> Option<&mut dyn neuron_client::ui::immediate::Immediate> {
        Some(&mut self.log)
    }
    fn quads(&mut self) -> &mut QuadBatcher {
        &mut self.quads
    }
    fn submit_mesh(&mut self, mesh: &dyn ControlMesh, pass: MeshPass) {
        self.calls_before.push(self.log.calls.len());
        self.meshes
            .push((mesh.engine_instance().expect("an instance"), pass));
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

const FRAME_PASS: MeshPass = MeshPass::Body {
    tint: HUD_CHROME_RGBA,
    front_cull: false,
    scale: 1.0,
};

/// An interface with the counting loader, the factories the windows make
/// themselves through, and a bare control for the bar's panel button.
fn ui() -> (Ui, NodeId) {
    let mut ui = Ui::new(Surface::new(1024, 768));
    register(&mut ui.factory);
    ui.mesh_loader = Some(Box::new(CountingLoader(Rc::default())));
    let button = ui
        .create(
            Box::new(PlainControl::default()),
            None,
            None,
            &mut Payload::None,
        )
        .expect("the button");
    (ui, button)
}

/// The window's own mesh: its path is `path`; drawn, its instance is
/// submitted once, in the HUD chrome tint, with the children's meshes all
/// after it (`first`) or all before it (the navigation map).
fn assert_frame(ui: &mut Ui, id: NodeId, path: &[u8], first: bool) {
    let control = ui.win_control(id).expect("a control");
    assert_eq!(control.mesh_path, path);
    let frame = control
        .mesh
        .as_ref()
        .and_then(|m| m.engine_instance())
        .expect("the frame mesh");
    let mut host = MeshHost::default();
    ui.draw_node(id, &mut host);
    let at = if first {
        host.meshes.first()
    } else {
        host.meshes.last()
    };
    assert_eq!(at, Some(&(frame, FRAME_PASS)), "{:?}", host.meshes);
    assert_eq!(
        host.meshes.iter().filter(|&&(i, _)| i == frame).count(),
        1,
        "the frame once"
    );
    assert!(host.meshes.len() > 1, "the children too: {:?}", host.meshes);
}

const INFO_WINDOW: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";

#[test]
fn the_bars_panels_draw_their_frame_under_their_children() {
    let (mut ui, button) = ui();
    let id = player_info::make(&mut ui, button, player_info::PlayerInfoInput::default())
        .expect("the player information");
    assert_frame(&mut ui, id, INFO_WINDOW, true);

    let (mut ui, button) = self::ui();
    let id = help::make(&mut ui, button, help::HelpInput::default()).expect("the help");
    assert_frame(&mut ui, id, INFO_WINDOW, true);

    let (mut ui, button) = self::ui();
    let id = story_star::make(&mut ui, button, story_star::StoryStarInput::default())
        .expect("the mission log");
    let path = ui.win_control(id).expect("a control").mesh_path.clone();
    assert!(!path.is_empty());
    assert_frame(&mut ui, id, &path, true);

    let (mut ui, button) = self::ui();
    let id = inventory::open_own(&mut ui, button, &inventory::InventoryInput::default())
        .expect("the inventory");
    inventory::open_window(&mut ui, id);
    assert_frame(&mut ui, id, INFO_WINDOW, true);
}

/// PT215: the group window too.
#[test]
fn the_group_window_draws_its_frame_under_its_children() {
    let (mut ui, _) = ui();
    crate::chat::group_control::register(&mut ui.factory);
    let class = crate::chat::group_control::CLASS;
    let id = ui
        .create_by_class(Some(class), class, None, &mut Payload::None)
        .expect("the group window");
    let path = b"Interface\\intro\\objects\\MULTI_attentionreq'd.cmp";
    assert_frame(&mut ui, id, path, true);
}

#[test]
fn the_base_windows_draw_their_frame_under_their_children() {
    let (mut ui, _) = ui();
    // In a base, with the cursor.
    ui.services = Box::new(Docked(false));
    ui.cursor_drawn = true;
    let id = repair::open(&mut ui).expect("the repair window");
    let path = ui.win_control(id).expect("a control").mesh_path.clone();
    assert_frame(&mut ui, id, &path, true);

    let (mut ui, _) = self::ui();
    let input = ship_trader::ShipTraderInput {
        rows: vec![ship_trader::ShipRow {
            good_id: 1,
            package: true,
            ..ship_trader::ShipRow::default()
        }],
        single_player: true,
        ..ship_trader::ShipTraderInput::default()
    };
    let id = ship_trader::open(&mut ui, input).expect("the ship dealer");
    let path = ui.win_control(id).expect("a control").mesh_path.clone();
    assert_frame(&mut ui, id, &path, true);

    let (mut ui, _) = self::ui();
    let id = commodity_by_base::open(&mut ui, commodity_by_base::CommodityByBaseInput::default())
        .expect("the commodity table");
    let path = ui.win_control(id).expect("a control").mesh_path.clone();
    assert_frame(&mut ui, id, &path, true);
}

/// The navigation map draws its side panels first, its
/// `navmap_background.cmp` frame after them, and its tools over the frame
/// (`NeuroNetNavMap::Draw`'s lists); the base list's titles stay undrawn
/// outside filter mode 7.
#[test]
fn the_navigation_map_draws_its_frame_between_its_panels_and_its_tools() {
    let (mut ui, button) = ui();
    let id = navmap::make(
        &mut ui,
        button,
        navmap::NavMapInput::default(),
        &navmap::SharedNavMapStatics::default(),
        &neuron_core::rng::SharedCrtState::default(),
    )
    .expect("the navigation map");
    let control = ui.win_control(id).expect("a control");
    assert_eq!(
        control.mesh_path,
        b"Interface\\NeuroNet\\NavMap\\NewNavMap\\navmap_background.cmp"
    );
    let frame = control
        .mesh
        .as_ref()
        .and_then(|m| m.engine_instance())
        .expect("the frame mesh");
    let c = ui
        .widget::<navmap::NeuroNetNavMap>(id)
        .expect("the map")
        .c
        .clone();
    let instance = |ui: &Ui, node: Option<NodeId>| {
        ui.win_control(node.expect("the control"))
            .and_then(|w| w.mesh.as_ref())
            .and_then(|m| m.engine_instance())
            .expect("its mesh")
    };
    let (left, close) = (instance(&ui, c.left_window), instance(&ui, c.close_button));
    let mut host = MeshHost::default();
    ui.draw_node(id, &mut host);
    let order: Vec<u32> = host.meshes.iter().map(|&(i, _)| i).collect();
    let at = |i: u32| order.iter().position(|&o| o == i);
    assert_eq!(
        order.iter().filter(|&&i| i == frame).count(),
        1,
        "{order:?}"
    );
    assert!(at(left) < at(frame), "{order:?}");
    assert!(at(frame) < at(close), "{order:?}");
    assert!(host.meshes.contains(&(frame, FRAME_PASS)));

    // The objective row under the cursor comes after the others (PT209).
    // The rows are lines: each gets a child with a mesh to find it by.
    let rows = c.objectives.map(|row| {
        use neuron_client::ui::children::{StaticInit, create_static_control};
        let row = row.expect("a row");
        ui.node_mut(row).expect("alive").flags |= 3;
        let init = StaticInit::default();
        let probe = create_static_control(&mut ui, row, b"Probe", Some(b"probe.3db"), &init);
        ui.node_mut(probe.expect("the probe")).expect("alive").flags |= 3;
        instance(&ui, probe)
    });
    let mut row_order = |hovered: Option<usize>| {
        let map = ui.widget_mut::<navmap::NeuroNetNavMap>(id);
        map.expect("the map").hovered_objective = hovered;
        let mut host = MeshHost::default();
        ui.draw_node(id, &mut host);
        let drawn = host.meshes.iter().map(|&(i, _)| i);
        let mut drawn: Vec<u32> = drawn.filter(|i| rows.contains(i)).collect();
        drawn.dedup();
        drawn
    };
    assert_eq!(row_order(None), rows);
    assert_eq!(row_order(Some(0)), [rows[1], rows[2], rows[0]]);
}

/// The sheet's make asks the client for the constructor's visit flags of
/// "he_p_grp", and its draw for the statistics once a second.
#[test]
fn the_player_information_asks_for_its_flags_and_statistics() {
    use crate::client::ClientRequest;
    let (mut ui, button) = ui();
    let asked = |ui: &mut Ui| {
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<ClientRequest>() {
                asked.push(*r);
            }
        });
        asked
    };
    let id = player_info::make(&mut ui, button, player_info::PlayerInfoInput::default())
        .expect("the player information");
    assert_eq!(
        asked(&mut ui),
        [ClientRequest::SetPlayerVisitFlags(
            game_sim::data::reputation::group_id(b"he_p_grp"),
            player_info::HE_P_GRP_VISIT_FLAGS
        )]
    );
    let mut host = MeshHost::default();
    ui.frame_time = 0.25;
    ui.draw_node(id, &mut host);
    assert_eq!(asked(&mut ui), [ClientRequest::RequestPlayerStats]);
    ui.draw_node(id, &mut host);
    assert!(asked(&mut ui).is_empty(), "not again within the second");
}

/// The forced mission log (the player died): the game paused under it with
/// the cursor drawn, the reload and main menu buttons in place of the close
/// button and the toggles, each choice asked of the client; the window's
/// deletion resumes the game and puts the cursor flag back.
#[test]
fn the_forced_mission_log_pauses_and_offers_the_reloads() {
    use crate::client::ClientRequest;
    let (mut ui, button) = ui();
    let asked = |ui: &mut Ui| {
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<ClientRequest>() {
                asked.push(*r);
            }
        });
        asked
    };
    ui.cursor_drawn = false;
    let input = story_star::StoryStarInput {
        single_player: true,
        force_mission_log: true,
        ..story_star::StoryStarInput::default()
    };
    let id = story_star::make(&mut ui, button, input).expect("the mission log");
    assert!(ui.cursor_drawn);
    assert_eq!(
        asked(&mut ui),
        [ClientRequest::NnScreenUp, ClientRequest::ModalTick(true)]
    );
    let w = ui.widget::<story_star::NeuroNetStoryStar>(id).unwrap();
    assert!(w.close_button.is_none() && w.mission_button.is_none());
    let buttons = [
        w.load_autosave_button.expect("load autosave"),
        w.load_savegame_button.expect("load savegame"),
        w.main_menu_button.expect("main menu"),
    ];
    assert!(w.main_menu_text.is_some());
    let click = |ui: &mut Ui, from| {
        let _ = ui.property(
            id,
            neuron_client::ui::tree::Property::FromChild {
                msg: 0x26,
                from,
                value: 0,
            },
        );
    };
    click(&mut ui, buttons[0]);
    assert_eq!(asked(&mut ui), [ClientRequest::LoadAutosave]);
    click(&mut ui, buttons[1]);
    assert_eq!(
        asked(&mut ui),
        [ClientRequest::OpenLoadSave(load_save::MODE_STORY_STAR)]
    );
    click(&mut ui, buttons[2]);
    assert_eq!(asked(&mut ui), [ClientRequest::QuitRequested]);
    ui.reparent(id, None);
    ui.delete_tree(id);
    assert!(!ui.cursor_drawn, "the flag it found put back");
    assert_eq!(
        asked(&mut ui),
        [ClientRequest::ModalTick(false), ClientRequest::NnScreenDown]
    );
}

/// Docked with the base's infocard and an infocard map entry that lists
/// the commodities, the help window asks the client for the base's goods
/// (whose market the client draws); in space it asks for none.
#[test]
fn the_help_asks_for_the_bases_goods_when_its_entry_lists_them() {
    use crate::client::ClientRequest;
    let (mut ui, button) = ui();
    let asked = |ui: &mut Ui| {
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<ClientRequest>() {
                asked.push(*r);
            }
        });
        asked
    };
    let input = help::HelpInput {
        docked: true,
        base_id: 0x1234,
        system_name_ids: 1,
        base_name_ids: 2,
        base_ids_info: 3,
        visit_flags: 0x04 | 0x08,
        infocard: Some(help::InfocardMapEntry {
            extra_ids: 0,
            equipment: 0,
            commodities: 1,
            ships: 1,
        }),
        ..help::HelpInput::default()
    };
    let id = help::make(&mut ui, button, input.clone()).expect("the help");
    assert_eq!(
        asked(&mut ui),
        [ClientRequest::HelpGoods {
            window: id,
            base_id: 0x1234,
            wanted: help::GoodsWanted {
                commodities: true,
                equipment: false,
                ships: false,
            },
        }]
    );
    help::set_goods(
        &mut ui,
        id,
        vec![help::GoodsSection {
            title: 0x668,
            lines: vec![help::GoodsLine::Priced(5, 120)],
        }],
    );
    assert!(ui.widget::<help::NnHelp>(id).unwrap().goods.is_some());

    let (mut ui, button) = self::ui();
    let space = help::HelpInput {
        docked: false,
        ..input
    };
    let _ = help::make(&mut ui, button, space).expect("the help");
    assert!(asked(&mut ui).is_empty(), "no goods in space");
}

/// In space with a target the help window shows the target
/// (`ShowObjectInfo`): a station with its own infocard in the infocard map
/// and a docking base asks for that base's goods by the visit bits alone;
/// a target the client's objects lost leaves the card empty; the HUD
/// panel's refill shows another object.
#[test]
fn in_space_the_help_shows_the_ships_target() {
    use crate::client::ClientRequest;
    let card = |ui: &Ui, id: NodeId| {
        let text = ui.widget::<help::NnHelp>(id).unwrap().text.unwrap();
        ui.widget::<neuron_client::ui::controls::rich_text_win::RichTextWin>(text)
            .unwrap()
            .content
            .nodes
            .len()
    };
    let station = help::ObjectInfo {
        type_bits: 0x40,
        visit: 0x1 | 0x10,
        ids_name: 20,
        vibe_infocard: 25,
        docking_base: 0x99,
        ..help::ObjectInfo::default()
    };
    let map = std::rc::Rc::new(std::collections::BTreeMap::from([(
        25,
        help::InfocardMapEntry {
            extra_ids: 0,
            equipment: 0,
            commodities: 0,
            ships: 0,
        },
    )]));
    let (mut ui, button) = ui();
    let input = help::HelpInput {
        system_name_ids: 1,
        target: Some(Some(station.clone())),
        infocard_map: Some(map),
        ..help::HelpInput::default()
    };
    let id = help::make(&mut ui, button, input.clone()).expect("the help");
    let mut asked = Vec::new();
    ui.drain_requests(&mut |_, r| {
        if let Ok(r) = r.downcast::<ClientRequest>() {
            asked.push(*r);
        }
    });
    assert_eq!(
        asked,
        [ClientRequest::HelpGoods {
            window: id,
            base_id: 0x99,
            wanted: help::GoodsWanted {
                commodities: false,
                equipment: false,
                ships: true,
            },
        }]
    );
    assert_eq!(
        ui.widget::<help::NnHelp>(id).unwrap().object.as_ref(),
        Some(&station)
    );
    assert!(card(&ui, id) > 1, "the style and the station's lines");

    let (mut ui, button) = self::ui();
    let lost = help::HelpInput {
        target: Some(None),
        ..input
    };
    let id = help::make(&mut ui, button, lost).expect("the help");
    assert!(ui.widget::<help::NnHelp>(id).unwrap().object.is_none());
    assert_eq!(card(&ui, id), 0, "nothing shown");
    let ship = help::ObjectInfo {
        type_bits: 0x1_0000,
        visit: 1,
        hull: Some(50),
        ..help::ObjectInfo::default()
    };
    help::show_object(&mut ui, id, ship.clone());
    assert_eq!(ui.widget::<help::NnHelp>(id).unwrap().object, Some(ship));
    assert!(card(&ui, id) > 1);
}

/// A loader whose one material `MV_vidmaterial` has the diffuse texture
/// `screen`; it logs the material group's load and deletion and the
/// swap's calls.
struct SwapLoader {
    dt_name: Vec<u8>,
    log: Rc<RefCell<Vec<String>>>,
}

impl MeshLoader for SwapLoader {
    fn load(&mut self, _: &[u8], _: &[u8]) -> Option<Box<dyn ControlMesh>> {
        Some(Box::new(CountedMesh {
            instance: 0,
            transform: Transform::IDENTITY,
        }))
    }
    fn load_material_group(&mut self, path: &[u8]) -> i32 {
        self.log
            .borrow_mut()
            .push(format!("group {}", String::from_utf8_lossy(path)));
        9
    }
    fn delete_material_group(&mut self, group: i32) {
        self.log.borrow_mut().push(format!("delete {group}"));
    }
    fn material_texture_name(
        &mut self,
        prefix: &[u8],
    ) -> Option<neuron_client::ui::control::DtName> {
        (prefix == b"MV_vidmaterial")
            .then(|| neuron_client::ui::control::DtName::Text(Some(self.dt_name.clone())))
    }
    fn set_material_texture_name(&mut self, _: &[u8], name: Option<&[u8]>) -> Option<bool> {
        self.dt_name = name.unwrap_or_default().to_vec();
        self.log
            .borrow_mut()
            .push(format!("set {}", String::from_utf8_lossy(&self.dt_name)));
        Some(true)
    }
    fn find_texture_record(&mut self, _: &[u8]) -> Option<usize> {
        Some(1)
    }
    fn release_texture_record(&mut self, record: usize) {
        self.log.borrow_mut().push(format!("release {record}"));
    }
    fn load_swap_texture(&mut self, name: &[u8], utf: &[u8]) -> Option<usize> {
        self.log.borrow_mut().push(format!(
            "load {} {}",
            String::from_utf8_lossy(name),
            String::from_utf8_lossy(utf)
        ));
        Some(2)
    }
}

fn swap_ui() -> (Ui, Rc<RefCell<Vec<String>>>) {
    let mut ui = Ui::new(Surface::new(1024, 768));
    let log = Rc::new(RefCell::new(Vec::new()));
    ui.mesh_loader = Some(Box::new(SwapLoader {
        dt_name: b"screen".to_vec(),
        log: Rc::clone(&log),
    }));
    (ui, log)
}

/// The news vendor's `Create` loads the video screen's material group and
/// `ShowSelected` swaps the selected item's logo into `MV_vidmaterial`;
/// the window's deletion puts the screen back and deletes the group.
#[test]
fn the_news_swaps_its_logo_into_the_video_screen() {
    use game_sim::protocol::base_props::NewsBroadcastProperties;
    let (mut ui, log) = swap_ui();
    let input = news::NewsInput {
        news: vec![NewsBroadcastProperties {
            key: 1,
            logo_texture: Some(b"news_logo".to_vec()),
            ..NewsBroadcastProperties::default()
        }],
        ticker_goods: Vec::new(),
    };
    let id = news::open(&mut ui, input).expect("the window");
    assert_eq!(
        *log.borrow(),
        [
            "group Interface\\NeuroNet\\MissionVendor\\MV_videoscreen.3db",
            "load news_logo Interface\\NeuroNet\\NewsVendor\\NewsVendor.txm",
            "set news_logo",
        ]
    );
    log.borrow_mut().clear();
    ui.delete_tree(id);
    assert_eq!(
        *log.borrow(),
        ["set screen", "release 1", "release 2", "delete 9"]
    );
}

/// The mission vendor's `UpdateVideo` swaps the selected offer's class's
/// texture into `MV_vidmaterial`; without offers no group is loaded and
/// none is deleted.
#[test]
fn the_mission_vendor_swaps_its_offers_texture_into_the_video_screen() {
    use game_sim::protocol::base_props::MissionVendorProperties;
    let (mut ui, log) = swap_ui();
    let input = mission_vendor::MissionVendorInput {
        offers: vec![MissionVendorProperties {
            key: 1,
            mission_class: 3,
            ..MissionVendorProperties::default()
        }],
        ship_arch_id: 7,
        no_missions_reason: 0,
    };
    let id = mission_vendor::open(&mut ui, input).expect("the window");
    assert_eq!(
        *log.borrow(),
        [
            "group Interface\\NeuroNet\\MissionVendor\\MV_videoscreen.3db",
            "load MIS_assassinate Interface\\NeuroNet\\MissionVendor\\MissionVendor.txm",
            "set MIS_assassinate",
        ]
    );
    log.borrow_mut().clear();
    ui.delete_tree(id);
    assert_eq!(
        *log.borrow(),
        ["set screen", "release 1", "release 2", "delete 9"]
    );

    let (mut ui, log) = swap_ui();
    let id = mission_vendor::open(&mut ui, mission_vendor::MissionVendorInput::default())
        .expect("the window");
    ui.delete_tree(id);
    assert!(log.borrow().is_empty());
}

/// `NavMapPostPendingOpen` at the bar's draw: with the map's focus pending
/// it posts 0x63 (the map's open), without it nothing.
#[test]
fn a_pending_map_focus_posts_the_maps_open() {
    for requested in [false, true] {
        let mut ui = Ui::new(Surface::new(1024, 768));
        register(&mut ui.factory);
        let mut bar = None;
        main_button::system_init(&mut ui, &mut bar, true, true);
        ui.cursor_drawn = true;
        let bar = bar.expect("the bar");
        main_button::set_gates(
            &mut ui,
            Some(bar),
            main_button::BarGates {
                navmap_requested: requested,
                docked: true,
                ..main_button::BarGates::default()
            },
        );
        ui.draw_node(bar, &mut neuron_client::ui::tree::QuadHost::default());
        let mut posted = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(p) = r.downcast::<neuron_client::ui::tree::PostedCommand>() {
                posted.push(p.command);
            }
        });
        assert_eq!(posted.contains(&0x63), requested, "requested: {requested}");
    }
}

/// The mission log's best path (D1260): with a route it opens on the
/// objectives page, the first entry that reads as one of the route's
/// markers highlighted and only that one; without a route on the log. The
/// open window reads the route anew as a new entry rebuilds its text.
#[test]
fn the_mission_log_highlights_the_current_objective() {
    use game_sim::protocol::fmtstr::FmtStr;
    use neuron_client::text::rdl::RdlNode;
    let wide = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    let mut catalog = neuron_core::catalog::TextCatalog::new();
    for (ids, text) in [
        (0x50_u16, "Objective: fly to %B0"),
        (0x51, "Objective: dock"),
        (0x52, "Freeport 7"),
        (0x53, "Pittsburgh"),
        (0x54, "*A log line:"),
    ] {
        catalog.add_string(ids, wide(text)).unwrap();
    }
    let mut catalogs = neuron_core::catalog::TextCatalogs::new();
    catalogs.register(Some(catalog));
    let catalogs = std::rc::Rc::new(catalogs);
    let fly = |base: u32| {
        let mut text = FmtStr::new(0x50);
        text.append_base(base);
        text
    };
    // Each text of the page with the style it is shown in.
    let shown = |ui: &mut Ui, id: NodeId| -> Vec<(u16, String)> {
        let text = ui
            .widget::<story_star::NeuroNetStoryStar>(id)
            .and_then(|w| w.history_text)
            .expect("the text");
        let win = ui
            .widget::<neuron_client::ui::controls::rich_text_win::RichTextWin>(text)
            .expect("the rich text");
        let mut style = 0;
        let mut out = Vec::new();
        for node in &win.content.nodes {
            match node {
                RdlNode::Style(s) => style = *s,
                RdlNode::Text(t) => {
                    let t = String::from_utf16_lossy(t);
                    if !t.trim().is_empty() {
                        out.push((style, t));
                    }
                }
                _ => {}
            }
        }
        out
    };
    let (plain, highlight) = (0x9ca4, 0x3d0a);
    let mut input = story_star::StoryStarInput {
        single_player: true,
        history: vec![fly(0x52), FmtStr::new(0x54), fly(0x53), fly(0x52)],
        has_best_path: true,
        best_path: vec![FmtStr::new(0x51), fly(0x52)],
        ..story_star::StoryStarInput::default()
    };
    let (mut ui, button) = ui();
    ui.catalogs = Some(catalogs.clone());
    let id = story_star::make(&mut ui, button, input.clone()).expect("the mission log");
    let freeport = "Objective: fly to Freeport 7".to_owned();
    let pittsburgh = "Objective: fly to Pittsburgh".to_owned();
    assert_eq!(
        shown(&mut ui, id),
        [
            (highlight, freeport.clone()),
            (plain, pittsburgh.clone()),
            (plain, freeport.clone())
        ]
    );

    // The route moved on with a new entry: the open window's text follows.
    input.best_path = vec![fly(0x53)];
    input.history.insert(0, FmtStr::new(0x51));
    story_star::refresh_input(&mut ui, &input);
    ui.update_node(id);
    assert_eq!(
        shown(&mut ui, id),
        [
            (plain, "Objective: dock".to_owned()),
            (plain, freeport.clone()),
            (highlight, pittsburgh),
            (plain, freeport)
        ]
    );

    // No route: the log page.
    let (mut ui, button) = self::ui();
    ui.catalogs = Some(catalogs);
    input.has_best_path = false;
    input.best_path.clear();
    let id = story_star::make(&mut ui, button, input).expect("the mission log");
    let w = ui.widget::<story_star::NeuroNetStoryStar>(id).unwrap();
    assert!(!w.mission_mode);
    assert_eq!(shown(&mut ui, id), [(plain, "A log line:".to_owned())]);
}

/// The player's own inventory with a gun mount and a mine mount empty and
/// 12 of the 50 units of the hold taken (PT148). An empty mount has no
/// picture, not the placeholder the row's control was made with. The
/// hold's bar is full up to 12 / 50: after the children a mask in front of
/// that part, then the empty bar's mesh over the rest; an item of 5 units
/// under the mouse shows as the selected bar between the two.
#[test]
fn the_inventory_shows_its_empty_mounts_and_its_hold() {
    use super::market::{ArchGoodView, EquipmentView, StockedGood};
    use neuron_client::ui::immediate::Call;
    let (mut ui, button) = ui();
    let cargo = |id: u16, count: i32, volume: f32| inventory::LoadoutRow {
        id,
        view: StockedGood {
            arch_id: 100 + u32::from(id),
            filter_mode: 4,
            equipment: Some(EquipmentView {
                volume,
                ..EquipmentView::default()
            }),
            arch_good: Some(ArchGoodView {
                id: 200 + u32::from(id),
                ..ArchGoodView::default()
            }),
            ..StockedGood::default()
        },
        count,
        health: 1.0,
        equipped: false,
        mission: false,
        has_launcher: false,
        ammo: None,
        hardpoint: None,
        owner: inventory::RowOwner::None,
    };
    let input = inventory::InventoryInput {
        ship_arch_id: 5,
        hold_size: 50.0,
        loadout: vec![cargo(1, 5, 1.0), cargo(2, 7, 1.0)],
        ship_model: Rc::new(super::ship_hardpoints::ShipModel {
            ship_arch_id: 5,
            legal: vec![(0x0f, vec![b"HpWeapon01".to_vec()])],
            names: vec![b"HpWeapon01".to_vec()],
            ..Default::default()
        }),
        ..inventory::InventoryInput::default()
    };
    let id = inventory::open_own(&mut ui, button, &input).expect("the inventory");
    inventory::open_window(&mut ui, id);
    ui.with_widget(id, (), |w, ui| w.update(ui, id));
    let window = |ui: &Ui| {
        let w = ui.widget::<inventory::NnInventory>(id).expect("the window");
        (w.rows[0], w.cargo_bars, w.row_count)
    };
    let (row, bars, count) = window(&ui);
    assert_eq!(count, 1, "the empty mount");
    let picture = |ui: &Ui, node: Option<NodeId>| {
        ui.win_control(node.expect("the control"))
            .and_then(|c| c.mesh.as_ref())
            .and_then(|m| m.engine_instance())
    };
    assert_eq!(picture(&ui, row.mesh), None, "no picture in it");

    let [empty, full, selected] = bars.map(|b| picture(&ui, b).expect("its mesh"));
    let half = ui.win_control(bars[1].unwrap()).unwrap().half_extents.x;
    // What a draw makes of the three bars, and each mask's right end.
    let draw = |ui: &mut Ui| {
        let mut host = MeshHost::default();
        ui.draw_node(id, &mut host);
        let ours = [empty, full, selected];
        let at = host.meshes.iter().position(|m| m.0 == full).unwrap();
        let after = &host.log.calls[host.calls_before[at]..];
        let masks: Vec<f32> = after
            .windows(2)
            .filter_map(|c| match c {
                [Call::Begin(_), Call::Vertex(x, _, z)] if *z == 0.001 => Some(*x),
                _ => None,
            })
            .collect();
        let bars: Vec<_> = host.meshes.iter().map(|m| m.0).collect();
        let bars: Vec<_> = bars.into_iter().filter(|m| ours.contains(m)).collect();
        (bars, masks)
    };
    let close = |a: &[f32], b: &[f32]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0e-6)
    };
    let used = |units: f32| -half + 2.0 * half * units / 50.0;
    let (order, masks) = draw(&mut ui);
    assert_eq!(order, [full, empty]);
    assert!(close(&masks, &[used(12.0)]), "{masks:?} {half}");

    // Under the commodity filter, the mouse on the first item.
    ui.with_widget(id, (), |w, ui| {
        let w = w.as_any_mut().downcast_mut::<inventory::NnInventory>();
        w.unwrap().set_mode(ui, id, 4, false);
    });
    ui.with_widget(id, (), |w, ui| w.update(ui, id));
    ui.widget_mut::<inventory::NnInventory>(id)
        .unwrap()
        .hover_index = 0;
    ui.with_widget(id, (), |w, ui| w.update(ui, id));
    let (order, masks) = draw(&mut ui);
    assert_eq!(order, [full, selected, empty]);
    assert!(close(&masks, &[used(7.0), used(12.0)]), "{masks:?} {half}");

    // The bar's tool tip is the hold's.
    let asked = neuron_client::ui::tree::Property::ChildToolTip(bars[1].unwrap());
    assert_eq!(ui.property(id, asked), 1);
}

/// A string of a fixed number of lines, laid out only by a draw.
struct Lines(usize, Vec<u16>);

impl neuron_client::ui::controls::text_control::ControlText for Lines {
    fn set_scale(&mut self, _: &mut Ui, _: f32, _: f32) {}
    fn set_text(&mut self, _: &mut Ui, text: Option<&[u16]>) {
        self.1 = text.unwrap_or_default().to_vec();
    }
    fn text(&self) -> Option<&[u16]> {
        Some(&self.1)
    }
    fn set_number_text(&mut self, _: &mut Ui, _: &[u8]) {}
    fn font(&self) -> Option<neuron_client::text::font::FontId> {
        None
    }
    fn set_font(&mut self, _: &mut Ui, _: Option<neuron_client::text::font::FontId>) {}
    fn find_font(&self, _: &Ui, _: &[u8]) -> Option<neuron_client::text::font::FontId> {
        None
    }
    fn has_child_slots(&self) -> bool {
        false
    }
    fn child_count(&mut self, _: &mut Ui, _: &mut dyn DrawHost) -> usize {
        self.0
    }
    fn extent(&mut self, _: &mut Ui, _: Option<&mut dyn DrawHost>) -> (i32, i32) {
        (0, 0)
    }
    fn draw_children(
        &mut self,
        _: &mut Ui,
        _: &mut dyn DrawHost,
        _: neuron_client::text::font::string::DrawOrigin,
        _: f32,
        _: f32,
    ) {
    }
    fn clear_contents(&mut self, _: &mut Ui) {}
    fn set_draw_color(&mut self, _: &mut Ui, _: u32) {}
    fn set_multi_line(&mut self, _: bool) {}
    fn set_max_lines(&mut self, _: i32) {}
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// The news window of `count` items.
fn news_window(ui: &mut Ui, count: i32) -> NodeId {
    use game_sim::protocol::base_props::NewsBroadcastProperties;
    let input = news::NewsInput {
        news: (1..=count)
            .map(|key| NewsBroadcastProperties {
                key,
                ..NewsBroadcastProperties::default()
            })
            .collect(),
        ticker_goods: Vec::new(),
    };
    news::open(ui, input).expect("the news")
}

/// A headline of two lines keeps its row's place from the window's first
/// draw on, one of a single line stands 0.016 lower (PT199).
#[test]
fn a_headline_stands_by_its_lines_at_the_first_draw() {
    use neuron_client::ui::controls::text_control::TextControlWidget;
    let (mut ui, _) = ui();
    let id = news_window(&mut ui, 2);
    let headlines = ui.widget::<news::NnNews>(id).unwrap().headlines;
    for (row, lines) in [(0, 2), (1, 1)] {
        let text = ui
            .widget_mut::<TextControlWidget>(headlines[row].unwrap())
            .unwrap();
        text.text.text = Box::new(Lines(lines, Vec::new()));
    }
    ui.draw_node(id, &mut MeshHost::default());
    let places = ui.widget::<news::NnNews>(id).unwrap().headline_positions;
    let y = |row: usize| ui.win_control(headlines[row].unwrap()).unwrap().offset.y;
    assert_eq!(y(0), places[0].y);
    assert_eq!(y(1), (f64::from(places[1].y) - 0.016) as f32);
}

/// The clicked headline's box lights as it is clicked, by the window's
/// answer to its own click, and the box lit before goes dark (PT193).
#[test]
fn a_clicked_headline_lights() {
    use neuron_client::ui::controls::wire::WireWidget;
    let (mut ui, _) = ui();
    let id = news_window(&mut ui, 3);
    let boxes = ui.widget::<news::NnNews>(id).unwrap().headline_boxes;
    let lit = |ui: &Ui| -> Vec<bool> {
        boxes[..3]
            .iter()
            .map(|b| ui.widget::<WireWidget>(b.unwrap()).unwrap().wire.wire_state & 0x10 != 0)
            .collect()
    };
    assert_eq!(lit(&ui), [true, false, false]);
    let clicked = boxes[1].unwrap();
    ui.with_widget(clicked, (), |w, ui| {
        let w = w.as_any_mut().downcast_mut::<WireWidget>().unwrap();
        w.wire.activate(ui, clicked);
    });
    assert_eq!(lit(&ui), [false, true, false]);
}

/// A client in a base, with or without the server's tick held.
struct Docked(bool);
impl neuron_client::ui::services::UiServices for Docked {
    fn docked(&mut self) -> bool {
        true
    }
    fn server_tick_paused(&mut self) -> bool {
        self.0
    }
}

/// The repair window draws nothing while the HUD blocks the mouse, as
/// under the pause menu (PT199).
#[test]
fn the_repair_window_hides_while_the_mouse_is_blocked() {
    let (mut ui, _) = ui();
    ui.cursor_drawn = true;
    let id = repair::open(&mut ui).expect("the repair window");
    for (paused, drawn) in [(true, false), (false, true)] {
        ui.services = Box::new(Docked(paused));
        let mut host = MeshHost::default();
        ui.draw_node(id, &mut host);
        assert_eq!(!host.meshes.is_empty(), drawn, "paused: {paused}");
    }
}
