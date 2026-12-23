//! What the target panel does when the player's ship gets another target,
//! over the original data (`HudTarget::Update`, `Slot16`,
//! `hud_target_panel.cpp`):
//!
//! - `an_open_scanner_follows_the_target` (PT162).
//! - `a_new_target_has_its_names_written_at_once`.
//!
//! Without the data they print a notice.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use game_app::hud::known::Known;
use game_app::hud::target::{self, HudTarget};
use game_app::hud::{PlayerCommandState, target_view};
use game_app::player_target::{SUBOBJ_ID_NONE, set_target_with_guns};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::{EquipKind, types};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::{CommonMessage, ToServer};
use neuron_client::ui::tree::{NodeId, Ui};
use neuron_client::ui::widescreen::Surface;
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

const FRAME: f64 = 1.0 / 30.0;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// The client's answers in flight, and the UI sounds it was asked for.
#[derive(Clone, Default)]
struct InFlight {
    sounds: Rc<RefCell<Vec<u32>>>,
    screen_up: Rc<RefCell<bool>>,
}

impl neuron_client::ui::services::UiServices for InFlight {
    fn player_ship(&mut self) -> bool {
        true
    }
    fn nn_screen_up(&mut self) -> bool {
        *self.screen_up.borrow()
    }
    fn play_or_rewind_ui_sound_slot(&mut self, slot: u32) {
        self.sounds.borrow_mut().push(slot);
    }
}

/// The player's ship 1 among other ships, and its open target panel.
struct Fight {
    world: World,
    system: u32,
    me: ObjHandle,
    ui: Ui,
    panel: NodeId,
    client: InFlight,
}

impl Fight {
    fn new() -> Option<Self> {
        let root = outdir();
        let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
            println!("notice: outdir/ has no data; nothing was run");
            return None;
        };
        let mut data = GameData::new();
        data.load(&Host::new(root.join("data")), &config, None);
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world =
            World::new(Arc::new(data), config).with_assets(Assets::new(root.join("data")));
        let system = create_id(b"he01");
        world.load_system(system);
        let client = InFlight::default();
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(client.clone());
        ui.cursor_drawn = true;
        let panel = target::create(&mut IniReader::new(), &mut ui).expect("the panel");
        let panel = panel.window().expect("its window");
        let me = ship(&mut world, system, 1, 0.0, false);
        let mut fight = Self {
            world,
            system,
            me,
            ui,
            panel,
            client,
        };
        // The first updates slide the panel open.
        for _ in 0..40 {
            fight.frame();
        }
        Some(fight)
    }

    /// Another ship `ahead` of the player's, in its scanner's list.
    fn ship(&mut self, id: u32, ahead: f32, hostile: bool) -> ObjHandle {
        let other = ship(&mut self.world, self.system, id, ahead, hostile);
        let me = self.world.get_mut(self.me).expect("the player's ship");
        let equipment = &mut me.as_equipped_mut().expect("equipment").equipment;
        let scanner = equipment.traverse(types::SCANNER, false)[0];
        match &mut equipment.get_mut(scanner).expect("the scanner").kind {
            EquipKind::Scanner(s) => s.scans.push(other),
            _ => unreachable!("a scanner"),
        }
        other
    }

    fn aim_at(&mut self, other: Option<ObjHandle>) {
        let _ = set_target_with_guns(&mut self.world, self.me, other, SUBOBJ_ID_NONE);
    }

    /// The id of the player's ship's target.
    fn target(&self) -> Option<u32> {
        let target = self.world.inspect(self.me)?.ship?.target?;
        Some(self.world.get(target)?.simple.id)
    }

    /// A ship leaves the world, as one that was destroyed.
    fn gone(&mut self, other: ObjHandle) {
        let me = self.world.get_mut(self.me).expect("the player's ship");
        let equipment = &mut me.as_equipped_mut().expect("equipment").equipment;
        let scanner = equipment.traverse(types::SCANNER, false)[0];
        if let EquipKind::Scanner(s) = &mut equipment.get_mut(scanner).expect("it").kind {
            s.scans.retain(|&h| h != other);
        }
        self.world.retire_client_object(other);
        self.world.reap();
    }

    /// The panel's view read, the interface's update and the commands it
    /// left, as the client's frame has them; the targets told the server,
    /// the ship's own.
    fn frame(&mut self) -> Vec<u32> {
        let view = target_view::read(&mut self.world, self.me, self.system, Known::default());
        target::set_player_target(&mut self.ui, self.panel, Some(view));
        self.ui.update_all(FRAME);
        let out = game_app::hud::apply_commands(
            &mut self.ui,
            &mut self.world,
            Some(self.me),
            PlayerCommandState {
                groups: &mut Default::default(),
                equipment: &[],
                ship_arch: 0,
                single_player: true,
                credits: 0,
                objects: None,
                fires: &mut Vec::new(),
                voices: &mut Vec::new(),
                toggles: &mut Default::default(),
                hud_request: &mut Default::default(),
                panel_inputs: None,
            },
        );
        out.iter()
            .filter_map(|m| match m {
                ToServer::Common(CommonMessage::SetTarget(p)) if p.sub_obj_id == 0 => {
                    Some(p.target_id)
                }
                _ => None,
            })
            .collect()
    }

    fn panel(&mut self) -> &mut HudTarget {
        self.ui.widget_mut::<HudTarget>(self.panel).expect("it")
    }

    fn sounds(&self) -> Vec<u32> {
        self.client.sounds.take()
    }
}

fn ship(world: &mut World, system: u32, id: u32, ahead: f32, hostile: bool) -> ObjHandle {
    let mut spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(0.0, 6000.0, -ahead),
        Matrix::IDENTITY,
    );
    spawn.id = Some(id);
    let h = world.spawn_ship(system, &spawn).expect("the ship");
    let vibe = id.cast_signed();
    let equipped = world.get_mut(h).and_then(|o| o.as_equipped_mut());
    equipped.expect("equipment").vibe = vibe;
    let (vibes, reputation) = world.vibes();
    vibes.ensure_exists(vibe);
    if hostile {
        let _ = vibes.adjust_attitude(vibe, 1, -1.0, reputation);
    }
    h
}

#[test]
fn an_open_scanner_follows_the_target() {
    let Some(mut fight) = Fight::new() else {
        return;
    };
    let first = fight.ship(2, 300.0, false);
    let second = fight.ship(3, 400.0, false);
    // No scanner open: a new target is not scanned.
    fight.aim_at(Some(first));
    let _ = fight.frame();
    assert!(!fight.panel().pending_scan);
    let scanner = fight
        .ui
        .create(
            Box::new(neuron_client::ui::control::PlainControl::default()),
            None,
            None,
            &mut neuron_client::ui::tree::Payload::None,
        )
        .expect("a window");
    let node = fight.ui.node_mut(scanner).expect("it");
    node.set_name(Some(game_app::neuronet::scanner::CLASS));
    let view = |f: &mut Fight| {
        let view = target_view::read(&mut f.world, f.me, f.system, Known::default());
        target::set_player_target(&mut f.ui, f.panel, Some(view));
        f.ui.update_all(FRAME);
        std::mem::take(&mut f.panel().pending_scan)
    };
    assert!(!view(&mut fight), "the same target");
    fight.aim_at(Some(second));
    assert!(view(&mut fight), "the new target is scanned");
    fight.aim_at(None);
    assert!(!view(&mut fight), "nothing to scan");
    fight.ui.delete_tree(scanner);
}

#[test]
fn a_new_target_has_its_names_written_at_once() {
    let Some(mut fight) = Fight::new() else {
        return;
    };
    let first = fight.ship(2, 300.0, true);
    let _ = fight.ship(3, 400.0, true);
    fight.aim_at(Some(first));
    // The names are written once a second; just after one of those times
    // the next is a second off.
    while fight.panel().label_refresh_timer > 0.1 {
        let _ = fight.frame();
    }
    fight.panel().pending_enemy = Some(target::EnemyCommand::Closest);
    assert!(fight.frame().is_empty(), "the target it has");
    assert_eq!(fight.panel().label_refresh_timer, 1.0);
    let _ = fight.frame();
    assert!(
        fight.panel().label_refresh_timer < 0.1,
        "written by the next update"
    );
}
