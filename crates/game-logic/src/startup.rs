//! The server's start-up: a dedicated server's ([`startup`], work package
//! P3.9) and an in-process single-player server's ([`startup_single_player`],
//! P5.1, record 0009). The dedicated server's is
//! `COutpostServerApp::ReadOutpostFrontierIni` (`OutpostServer.cpp:681-735`)
//! for the data path, then `IServerImpl::Startup` (`Server/IServerImpl.cpp:298-357`)
//! in its multiplayer form: `PlayerDB::init` (the slots, the server's own
//! account, the account scan, the cheat message), `DataConfig::startup`,
//! `Server_ReadWorldIni`, `Server_LoadInitialDlls` (`[Initial MP DLLs]`),
//! `Server_LoadWorldState`, `Server_SubsystemInit` and
//! `Server_PlayerSubsystemInit` (PvP and the system database). The base
//! and fuse databases are made on first use. The transport's start
//! (`IClient::Startup`) is the caller's.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, WorldConfig};
use neuron_core::account::MachineIdentity;
use neuron_core::ini::IniReader;
use neuron_core::physics::StepMode;
use neuron_core::vfs::Host;
use neuron_server::account::{AccountsRoot, ServerAccount, ServerAccountSeed, init_server_account};

use crate::login::ServerFiles;
use crate::server::{Cx, Logic, RecordingSink};

/// The engine INI's name (`FServerControl::IniFileName`).
pub const INI_FILE: &str = "OutpostFrontier.ini";

/// The local server INI read after it (`"SrvLocal-" + IniFileName`).
pub const LOCAL_INI_FILE: &str = "SrvLocal-OutpostFrontier.ini";

/// What the server starts with (`SStartupInfo` and the settings the
/// configuration dialog gave `FServerControl`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupInfo {
    /// The folder of `OutpostFrontier.ini` and the character templates
    /// (the executable's folder in the C++).
    pub install_dir: PathBuf,
    /// The user-data folder (`Documents\My Games\OutpostFrontier`); the
    /// accounts are in its `Accts\MultiPlayer` (decision O41).
    pub user_data: PathBuf,
    /// The player limit (`MaxPlayers`).
    pub max_players: usize,
    /// New accounts may be made (`bAllowNewPlayers`).
    pub allow_new_players: bool,
    /// Players may fight each other (`bAllowPvp`).
    pub allow_pvp: bool,
    /// The CRT generator's seed (`srand(timeGetTime())`).
    pub seed: u32,
}

/// Why the server did not start.
#[derive(Debug)]
pub enum StartupError {
    /// `OutpostFrontier.ini` cannot be read.
    NoIni(PathBuf),
    /// No `[OutpostFrontier] data path` names a folder.
    NoDataPath,
    /// The accounts folder cannot be made.
    Accounts(std::io::Error),
    /// `InitServerAccount` found no valid account and signature (string
    /// 0xf010 of the C++, "Unable to find valid account name and
    /// signature").
    NoServerAccount,
}

impl fmt::Display for StartupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoIni(path) => write!(f, "cannot read {}", path.display()),
            Self::NoDataPath => write!(f, "{INI_FILE} names no data path"),
            Self::Accounts(error) => write!(f, "cannot make the accounts folder: {error}"),
            Self::NoServerAccount => {
                write!(
                    f,
                    "Unable to find valid account name and signature.  Aborting..."
                )
            }
        }
    }
}

impl std::error::Error for StartupError {}

/// A started server.
pub struct Started {
    /// The world over the loaded data.
    pub world: World,
    /// The server's state; its client sink records until a transport is
    /// given ([`crate::host::ServerHost::new`]).
    pub logic: Logic,
    /// The files outside the data tree.
    pub files: ServerFiles,
    /// The server's own account (`GetServerID`, `GetServerSig`).
    pub account: ServerAccount,
}

/// `[OutpostFrontier] data path` of an INI's text: the last one found
/// (`ReadOutpostFrontierIni` opens the data path for each it meets).
#[must_use]
pub fn read_data_path(ini: &[u8]) -> Option<Vec<u8>> {
    let mut reader = IniReader::new();
    if !reader.open_memory(ini) {
        return None;
    }
    let mut found = None;
    while reader.read_header() {
        if reader.is_header(b"OutpostFrontier") {
            while reader.read_value() {
                if reader.is_value(b"Data path") {
                    found = Some(reader.value_string());
                }
            }
        }
    }
    found
}

/// A path the INI names, with Windows separators: relative to `base`, or
/// as it is when absolute (a drive and a separator, a leading separator or
/// this host's absolute form), as `NeuronRuntime::OpenData` opens it (PT74).
fn ini_path(base: &Path, value: &[u8]) -> PathBuf {
    let text = String::from_utf8_lossy(value).replace('\\', "/");
    let bytes = text.as_bytes();
    let drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/';
    if drive || bytes.first() == Some(&b'/') || Path::new(&text).is_absolute() {
        // Windows takes the path as written (a `\\?\` verbatim path has
        // no `/` separators); elsewhere with `/` for its separators.
        return if cfg!(windows) {
            PathBuf::from(String::from_utf8_lossy(value).into_owned())
        } else {
            PathBuf::from(text)
        };
    }
    let mut path = base.to_path_buf();
    for part in text.split('/').filter(|p| !p.is_empty() && *p != ".") {
        path.push(part);
    }
    path
}

/// The file `name` in `dir`, found case-insensitively as on Windows.
fn locate(dir: &Path, name: &str) -> PathBuf {
    Host::new(dir)
        .locate(name.as_bytes())
        .ok()
        .flatten()
        .map_or_else(|| dir.join(name), |e| e.path)
}

/// `IServerImpl::Startup` for a dedicated server.
///
/// # Errors
///
/// [`StartupError`] when the INI, the data path or the server's account
/// is missing, or the accounts folder cannot be made.
pub fn startup(
    info: &StartupInfo,
    machine: &mut dyn MachineIdentity,
    seed: &mut dyn ServerAccountSeed,
) -> Result<Started, StartupError> {
    let (ini, data_dir) = read_ini(&info.install_dir)?;

    // PlayerDB::init.
    let accounts = AccountsRoot::new(&info.user_data, true);
    let account = init_server_account(&accounts, seed, machine)
        .map_err(StartupError::Accounts)?
        .ok_or(StartupError::NoServerAccount)?;
    let files = ServerFiles {
        exe_dir: info.install_dir.clone(),
        data_dir: data_dir.clone(),
        initial_world: ServerFiles::read_initial_world(&ini),
        accounts: accounts.clone(),
    };
    let mut logic = Logic::new(Box::new(RecordingSink::default()), info.max_players, true);
    logic.allow_new_players = info.allow_new_players;
    logic.accounts = crate::login::scan_registry(&files);
    logic.cheat_message = crate::cheats::load_cheat_message(&info.install_dir, false);
    logic.saves.accounts = Some(accounts);

    let world = start_world(
        &mut logic,
        &files,
        &ini,
        &info.install_dir,
        &data_dir,
        info.seed,
        info.allow_pvp,
        false,
    );
    Ok(Started {
        world,
        logic,
        files,
        account,
    })
}

/// What an in-process single-player server starts with: the client's
/// `StartServer` (`OutpostFrontier/Client/server_connect.cpp`) fills
/// `SStartupInfo` with one player, PvP and new players allowed, and the
/// client's INI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalStartupInfo {
    /// The folder of `OutpostFrontier.ini` and the character templates
    /// (the client's folder).
    pub install_dir: PathBuf,
    /// The user-data folder (`Documents\My Games\OutpostFrontier`); the
    /// single-player saves are in its `Accts` (`InitServerAccount`).
    pub user_data: PathBuf,
    /// The CRT generator's seed (`srand(timeGetTime())`, or the oracle's
    /// seed under its fixed clock, decision O53 (3)).
    pub seed: u32,
}

/// A started single-player server: no server account (`InitServerAccount`
/// returns before making one when `!IsMPServer()`).
pub struct LocalStarted {
    /// The world over the loaded data, the one the client shares (record
    /// 0002).
    pub world: World,
    /// The server's state; its client sink records until a transport is
    /// given ([`crate::host::ServerHost::new`]).
    pub logic: Logic,
    /// The files outside the data tree.
    pub files: ServerFiles,
}

/// `IServerImpl::Startup` in its single-player form (`Server/IServerImpl.cpp:298-357`,
/// work package P5.1, record 0009): as [`startup`], but `PlayerDB::init`
/// makes no server account and scans no accounts (both only on a
/// multiplayer server, `server_classes.cpp` `InitServerAccount` and
/// `PlayerDB::init`), the accounts folder is `Accts` itself, the cheat
/// message is the default, `Server_LoadInitialDlls` reads
/// `[Initial SP DLLs]`, `Server_LoadWorldState` does not run, and the world
/// steps as single player. `StartServer`'s `SStartupInfo` gives one player
/// and allows PvP and new players.
///
/// # Errors
///
/// [`StartupError::NoIni`] or [`StartupError::NoDataPath`] when the INI or
/// its data path is missing.
pub fn startup_single_player(info: &LocalStartupInfo) -> Result<LocalStarted, StartupError> {
    let (ini, data_dir) = read_ini(&info.install_dir)?;
    let accounts = AccountsRoot::new(&info.user_data, false);
    let files = ServerFiles {
        exe_dir: info.install_dir.clone(),
        data_dir: data_dir.clone(),
        initial_world: ServerFiles::read_initial_world(&ini),
        accounts: accounts.clone(),
    };
    let mut logic = Logic::new(Box::new(RecordingSink::default()), 1, false);
    logic.allow_new_players = true;
    logic.cheat_message = crate::cheats::load_cheat_message(&info.install_dir, true);
    logic.saves.accounts = Some(accounts);

    let world = start_world(
        &mut logic,
        &files,
        &ini,
        &info.install_dir,
        &data_dir,
        info.seed,
        true,
        true,
    );
    Ok(LocalStarted {
        world,
        logic,
        files,
    })
}

/// `ReadOutpostFrontierIni`: the INI's text and the data folder its local
/// INI or itself names.
fn read_ini(install_dir: &Path) -> Result<(Vec<u8>, PathBuf), StartupError> {
    let ini_file = locate(install_dir, INI_FILE);
    let ini = std::fs::read(&ini_file).map_err(|_| StartupError::NoIni(ini_file.clone()))?;
    let local = std::fs::read(locate(install_dir, LOCAL_INI_FILE)).unwrap_or_default();
    let data_path = read_data_path(&local)
        .or_else(|| read_data_path(&ini))
        .ok_or(StartupError::NoDataPath)?;
    Ok((ini, ini_path(install_dir, &data_path)))
}

/// How the server's world steps. Single player's client takes over the
/// objects the server announces as destroyed (decision O64), so its death
/// explodes them, and its physics takes one step per frame
/// (`PhysicalSystem::Update`'s `SinglePlayer()` branch, PT100).
fn world_config(seed: u32, single_player: bool) -> WorldConfig {
    WorldConfig {
        seed,
        single_player,
        step_mode: if single_player {
            StepMode::SinglePlayer
        } else {
            StepMode::Multiplayer
        },
        client_hand_over: single_player,
        ..WorldConfig::default()
    }
}

/// `DataConfig::startup`, `Server_LoadInitialDlls`, `Server_LoadWorldState`
/// (multiplayer only) and `Server_PlayerSubsystemInit`, shared by both
/// forms of `IServerImpl::Startup`.
#[allow(clippy::too_many_arguments)]
fn start_world(
    logic: &mut Logic,
    files: &ServerFiles,
    ini: &[u8],
    install_dir: &Path,
    data_dir: &Path,
    seed: u32,
    allow_pvp: bool,
    single_player: bool,
) -> World {
    // DataConfig::startup.
    let mut data = GameData::new();
    // Single player's prices as the C++ client's 24-bit load makes them,
    // which its in-process server shares (D1150).
    data.x87_single_precision = single_player;
    if let Some(config) = DataConfig::read(&Host::new(install_dir), INI_FILE.as_bytes()) {
        data.load(&Host::new(data_dir), &config, None);
    }
    logic.reports.0.append(&mut data.reports.0);
    let config = world_config(seed, single_player);
    let mut world = World::new(Arc::new(data), config).with_assets(Assets::new(data_dir));

    {
        let mut cx = Cx {
            world: &mut world,
            logic,
        };
        // Server_LoadInitialDlls.
        let mut reader = IniReader::new();
        if reader.open_memory(ini) {
            cx.load_initial_controllers(&mut reader, single_player);
        }
        // Server_LoadWorldState, on a multiplayer server only: a file that
        // does not open reads as empty.
        if !single_player {
            let text = std::fs::read(files.initial_world_path()).unwrap_or_default();
            let mut reader = IniReader::new();
            reader.open_memory(&text);
            crate::selection::load_world_state(&mut cx, &mut reader);
        }
        // Server_PlayerSubsystemInit.
        cx.logic.server_world.forbid_pvp = !allow_pvp;
        crate::world::initialize(&mut cx);
    }
    world
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PT100: `PhysicalSystem::Update` (`common_physicalsystem.cpp:356`). In
    /// single player every frame is one step of 5 ms at least and 99.9 ms at
    /// most; the multiplayer server gathers the time, steps only over
    /// 5.1 ms and then takes all of it. A ship at 100 m/s, how far it goes
    /// in one frame.
    #[test]
    fn single_player_steps_its_physics_once_a_frame() {
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::object::world::ShipSpawn;
        use neuron_core::math::{Matrix, Vector};

        const SYSTEM: u32 = 7;
        let distance = |single_player: bool, frame: f32| {
            let mut data = GameData::default();
            let mut ship = Ship::new(&mut data.strings);
            ship.linear_drag = 0.0;
            data.archetypes.ships.insert(0x1234, ship);
            data.constants.phy_sys.default_linear_damping = 0.0;
            let config = world_config(5, single_player);
            assert_eq!(config.client_hand_over, single_player);
            let mut world = World::new(Arc::new(data), config);
            world.load_system(SYSTEM);
            let mut spawn = ShipSpawn::new(0x1234, 0, Vector::ZERO, Matrix::IDENTITY);
            spawn.velocity = Vector::new(100.0, 0.0, 0.0);
            let ship = world.spawn_ship(SYSTEM, &spawn).expect("the ship");
            let x = |world: &World| f64::from(world.get(ship).expect("the ship").engine.position.x);
            for _ in 0..3 {
                world.step_physics(SYSTEM, 0.01);
            }
            let before = x(&world);
            world.step_physics(SYSTEM, frame);
            x(&world) - before
        };
        for (frame, single, server) in [
            (0.002, 0.5, 0.0),
            (1.0 / 30.0, 10.0 / 3.0, 10.0 / 3.0),
            (0.15, 9.99, 15.0),
        ] {
            let (s, m) = (distance(true, frame), distance(false, frame));
            assert!((s - single).abs() < 0.02, "single player, {frame}: {s}");
            assert!((m - server).abs() < 0.02, "multiplayer, {frame}: {m}");
        }
    }

    #[test]
    fn the_data_path_is_the_last_one() {
        let ini = b"[OutpostFrontier]\ndata path = .\\data\n[Other]\nData path = x\n[OutpostFrontier]\nDATA PATH = ..\\DATA\n";
        assert_eq!(read_data_path(ini), Some(b"..\\DATA".to_vec()));
        assert_eq!(read_data_path(b"[OutpostFrontier]\n"), None);
    }

    #[test]
    fn ini_paths_take_windows_separators() {
        let base = Path::new("/srv/outpost");
        assert_eq!(ini_path(base, b".\\data"), base.join("data"));
        assert_eq!(
            ini_path(base, b"a\\b/c"),
            base.join("a").join("b").join("c")
        );
    }

    /// PT74: the INI's absolute data path names the data folder itself, as
    /// the client oracle job's `data path= D:\\a\\_temp\\run\\data` does.
    #[test]
    fn an_ini_with_an_absolute_data_path_reads_that_folder() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data");
        let Ok(data) = data.canonicalize() else {
            println!("outdir/ has no data: nothing to read");
            return;
        };
        let install = std::env::temp_dir().join(format!("pt74-{}", std::process::id()));
        std::fs::create_dir_all(&install).unwrap_or_else(|e| panic!("{e}"));
        let ini = format!("[OutpostFrontier]\ndata path= {}\n", data.display());
        std::fs::write(install.join(INI_FILE), ini).unwrap_or_else(|e| panic!("{e}"));
        let read = read_ini(&install);
        let _ = std::fs::remove_dir_all(&install);
        let (_, dir) = read.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(dir, data);
        assert!(dir.join("universe").exists() || dir.join("UNIVERSE").exists());
    }

    /// PT74: an absolute data path is used as it is, not joined to the
    /// install folder.
    #[test]
    fn absolute_ini_paths_are_kept() {
        let base = Path::new("/srv/outpost");
        assert_eq!(
            ini_path(base, b"D:\\a\\_temp\\run\\data"),
            PathBuf::from("D:/a/_temp/run/data")
        );
        assert_eq!(
            ini_path(base, b"\\games\\data"),
            PathBuf::from("/games/data")
        );
        assert_eq!(ini_path(base, b"/srv/data"), PathBuf::from("/srv/data"));
        // A drive with no separator is relative to that drive's folder,
        // which is not this; it stays under the install folder.
        assert_eq!(ini_path(base, b"data"), base.join("data"));
    }
}
