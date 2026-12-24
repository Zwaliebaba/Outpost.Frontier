//! The fourteen story missions over `outdir/` for the tests that read
//! their scripts (`mission_graph.rs`, `mission_names.rs`): a multiplayer
//! server started as the oracle starts it, and each mission made on a
//! controller id no controller has.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_logic::content::mission::{self, MissionScript};
use game_logic::content::players::PlayerState;
use game_logic::selection;
use game_logic::server::{ControllerKind, CreateParams, Cx, Logic, RecordingSink};
use game_sim::data::DataSource;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, WorldConfig};
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::vfs::Host;
use neuron_server::controller::{self, ControllerId, Priority};

const PLAYER: u32 = 7;
const CONTROLLER_BASE: u32 = 0x00ff_0001;
/// `outdir/`.
pub fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// The server's world, or nothing without `outdir/`.
pub fn started() -> Option<(World, Logic)> {
    let root = outdir();
    let data_dir = root.join("data");
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(&data_dir), &config, None);
    let mut world =
        World::new(Arc::new(data), WorldConfig::default()).with_assets(Assets::new(&data_dir));
    let mut logic = Logic::new(Box::new(RecordingSink::default()), 16, true);
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    for (name, priority) in [
        ("GameSupport", Priority::Highest),
        ("SpaceSupport", Priority::Normal),
        ("BaseSupport", Priority::Normal),
    ] {
        controller::create(
            &mut cx,
            b"Content.dll",
            name.as_bytes(),
            &CreateParams::None,
            priority,
        );
    }
    let text = Host::new(&data_dir)
        .read(b"initialworld.ini")
        .unwrap_or_default();
    let mut reader = IniReader::new();
    reader.open_memory(&text);
    selection::load_world_state(&mut cx, &mut reader);
    Some((world, logic))
}

fn kind(index: usize) -> ControllerKind {
    match index {
        0 => ControllerKind::Mission01a,
        1 => ControllerKind::Mission01b,
        n => ControllerKind::Mission(u8::try_from(n).expect("a chapter index")),
    }
}

/// Player 7 with a state in he01, whom the missions are made for.
pub fn register_player(cx: &mut Cx<'_>) {
    let mut state = PlayerState::new(cx, PLAYER);
    state.system = Some(create_id(b"he01"));
    cx.logic.content.state.players.insert(PLAYER, state);
}

/// The mission at `index` of `CHAPTERS`; the content state's dialogs are
/// its own.
pub fn make(cx: &mut Cx<'_>, index: usize) -> MissionScript {
    cx.logic.content.state.mission_dialogs.clear();
    let id = ControllerId(CONTROLLER_BASE + u32::try_from(index).unwrap());
    mission::construct_script(
        cx,
        id,
        kind(index),
        &CreateParams::StoryMission {
            player: PLAYER,
            story: ControllerId::BROADCAST,
        },
    )
}
