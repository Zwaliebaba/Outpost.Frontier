//! Outpost:Frontier client startup and game-specific presentation.
#![forbid(unsafe_code)]

use std::io::{self, Write};

pub mod account_keys;
pub mod account_store;
pub mod address_book;
pub mod arch_lod;
pub mod atmosphere;
pub mod audio;
pub mod base;
pub mod best_path;
pub mod boot_interface;
pub mod camera_particles;
pub mod cameras;
pub mod chat;
pub mod cinema;
pub mod cli_arch;
pub mod client;
pub mod client_fuse;
pub mod client_services;
pub mod client_state;
pub mod cockpit_load;
pub mod cockpit_pass;
pub mod debris;
pub mod debris_arch;
pub mod destruction;
pub mod doors;
pub mod effect_arch;
pub mod effect_refs;
pub mod effect_spawn;
pub mod engine_instance;
pub mod engine_sound;
pub mod entry_wait;
pub mod environment;
pub mod equip_fx;
pub mod equip_light;
pub mod explosion;
pub mod flash_light;
pub mod frame;
pub mod fx_host;
pub mod game_light;
pub mod gf_fog;
pub mod gf_light;
pub mod hit_effects;
pub mod hud;
pub mod hud_camera;
pub mod hud_events;
pub mod input_router;
pub mod intro;
pub mod jump;
pub mod jump_effects;
pub mod keymap;
pub mod lane_effects;
pub mod loading_screen;
pub mod login;
pub mod login_history;
pub mod machine_warning;
#[cfg(windows)]
pub mod movies;
pub mod neuronet;
pub mod nn_preferences;
pub mod nn_voice;
pub mod objects;
pub mod oracle;
pub mod own_updates;
pub mod perf_options;
pub mod player_behavior;
pub mod player_target;
pub mod player_tractor;
pub mod preferences;
pub mod profile;
pub mod receiver;
pub mod remote;
pub mod render_mode;
pub mod scene_lights;
pub mod screen_shot;
pub mod session;
pub mod session_flags;
pub mod ship_damage;
pub mod space_camera;
pub mod space_camera_death;
pub mod space_camera_docking;
pub mod space_camera_first;
pub mod space_camera_rear;
pub mod space_camera_script;
pub mod space_camera_third;
pub mod space_camera_turret;
pub mod space_effects;
pub mod space_frame;
pub mod space_scene;
pub mod space_state;
pub mod star_sphere;
pub mod star_system;
pub mod start_folder;
pub mod startup_config;
pub mod story_star_model;
pub mod sun_effect;
pub mod swapped_material;
pub mod system_preloads;
pub mod table_layouts;
#[cfg(test)]
mod test_fonts;
pub mod thruster_sound;
pub mod timing;
pub mod tractor_beam;
pub mod tradelane;
pub mod ui_sounds;
pub mod weapons_fx;
pub mod window_gate;

/// `OpenSpewLog`: the dump log `FLSpew.txt` in the user's folder, every
/// log id up to severity 7, installed as the process's `tracing`
/// subscriber, so the client's dumps ([`neuron_core::diag::dump`]: the
/// receiver's errors, the space scene's missing models) reach the file the
/// C++ client writes them to. Nothing when the file cannot be made.
pub fn open_spew_log(user_root: &std::path::Path) {
    use neuron_core::diag::channels::{LogChannels, file_opener};
    use neuron_core::diag::subscriber::ChannelSubscriber;
    let path = user_root.join("FLSpew.txt");
    let mut channels = LogChannels::new(file_opener());
    if !channels.new_log(path.to_string_lossy().as_bytes(), -1, 7, false, false) {
        return;
    }
    if ChannelSubscriber::new(channels).install_global() {
        // Port only (PT9/PT45): a panic's reason, where the owner can find it.
        neuron_core::diag::panics::log_panics();
    }
}

/// Start the client application: off Windows, only the banner.
#[cfg(not(windows))]
pub fn run(_start_server: session::StartLocalServer<'_>, _icon: &[u8]) -> io::Result<()> {
    writeln!(
        io::stdout().lock(),
        "Outpost:Frontier client (Neuron {})",
        neuron_client::ENGINE_VERSION
    )
}

/// Start the client application: the profile (imported from the C++
/// client's registry on the first run), `PerfOptions.ini` with its display
/// mode and the low-machine warning, the window in the mode
/// `SelectInitialRenderMode` picks, the engine (`neuron_client::engine`,
/// work package P4.16: the renderer on the first hardware adapter or WARP,
/// the audio device, the fonts and the UI manager, built from
/// `NeuronComponents.ini` and `OutpostFrontier.ini` in the working
/// directory ([`start_folder`]) and the data path), `PerfOptions.ini` saved with the mode the
/// device took, the startup movies, and the engine's frame on the client
/// clock until the window closes. Then, as `WinMain` ends its start-up,
/// the client's context ([`client::ClientContext`]) is built over the
/// engine, client state 6 is entered (the intro, whose `Init` starts the
/// in-process server and logs in) and the `IDR_ALWAYS_PRESENT` group's key
/// map is registered. Each frame pumps the messages through GameApp's input
/// router, runs `TickClientFrame` ([`frame::tick_client_frame`]: the
/// oracle's tick, the interface update, the local server, the state's
/// update) and then the engine's frame with the window's mouse, which draws
/// and presents. The close command quits at once until the exit dialog
/// exists (P5).
///
/// With `+oracle <script> <out>` the oracle mode runs (decision O53 (2)):
/// the display is forced, the in-process server starts on the oracle's
/// clock, and the script runs at the start of each frame on the fixed step
/// until it ends; its files are written then. Key-map commands go to the
/// screens' event handlers; dumps take the renderer's screenshot and `key`
/// posts to the window.
///
/// `icon` is the program's `.ico` file, for the window.
///
/// An error that ends it goes to `FLSpew.txt` and into a box, as
/// `ShowEngineFatalError` shows one: the game has no console (PT139). An
/// oracle run shows no box, which would hold it.
#[cfg(windows)]
pub fn run(start_server: session::StartLocalServer<'_>, icon: &[u8]) -> io::Result<()> {
    let ended = start_folder::enter().and_then(|()| run_client(start_server, icon));
    if let Err(e) = &ended {
        neuron_core::diag::dump(
            neuron_core::diag::DumpFlags::ERROR,
            &format!("*** ERROR: the game ended: {e}\n"),
        );
        if !std::env::args_os().any(|a| a.eq_ignore_ascii_case("+oracle")) {
            neuron_client::platform::window::tell_fatal_error(
                "OutpostFrontier Fatal Error",
                &format!(
                    "OutpostFrontier has encountered a fatal error and will now terminate.\n\n{e}"
                ),
            );
        }
    }
    ended
}

/// [`run`] without its end.
#[cfg(windows)]
fn run_client(start_server: session::StartLocalServer<'_>, icon: &[u8]) -> io::Result<()> {
    use neuron_client::engine::{EngineConfig, FrameInput, windows::create_engine};
    use neuron_client::platform::window::{Pump, Window, pump};
    use neuron_client::platform::{dpapi::Dpapi, known_folder, machine, registry};
    use neuron_client::render::ff::device::Backend as _;
    use neuron_client::user_state::{LEGACY_REGISTRY_KEY, UserPaths};
    use neuron_client::window::DisplayMode;
    use neuron_core::diag::tick_profile::{self, ClientTickSection};
    use neuron_core::time::InstantClock;

    // `-mousetrace`: the mouse chain's diagnostics on stdout, as with
    // OUTPOST_MOUSE_TRACE=1 (a port addition; the C++ has no such switch).
    if std::env::args_os().any(|a| a.eq_ignore_ascii_case("-mousetrace")) {
        neuron_client::input::mouse::force_trace();
    }
    let failure = |what: String| io::Error::other(what);
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "Outpost:Frontier client (Neuron {})",
        neuron_client::ENGINE_VERSION
    )?;

    let paths = if let Some(dir) = oracle::user_dir() {
        UserPaths::at(dir)
    } else {
        let documents = known_folder::documents()
            .ok_or_else(|| failure("the Documents folder could not be found".into()))?;
        UserPaths::from_documents(&documents)
    };
    open_spew_log(paths.root());
    let (profile, origin) = profile::Profile::load_or_import(
        &paths,
        || registry::read_current_user(LEGACY_REGISTRY_KEY),
        &Dpapi,
    )
    .map_err(|e| failure(e.to_string()))?;
    writeln!(
        out,
        "profile: {origin:?} from {} ({} saved logins)",
        paths.root().display(),
        profile.logins.records.len()
    )?;

    // `LoadStartupConfig` and the command line.
    let args: Vec<Vec<u8>> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned().into_bytes())
        .collect();
    let args: Vec<&[u8]> = args.iter().map(Vec::as_slice).collect();
    // OracleParseCommandLine: a missing path or an unreadable script ends the
    // process with exit code 3.
    let tokens: Vec<String> = args
        .iter()
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    let mut oracle = match oracle::script::parse_command_line(&tokens) {
        None => None,
        Some(Err(())) => {
            eprintln!("OutpostFrontier +oracle: usage: +oracle <script> <output folder>");
            std::process::exit(3);
        }
        Some(Ok((script, out_dir))) => match oracle::OracleRun::open(&script, &out_dir) {
            Ok(run) => Some(run),
            Err(message) => {
                eprintln!("{message}");
                std::process::exit(3);
            }
        },
    };
    let ini = std::fs::read(String::from_utf8_lossy(startup_config::INI_NAME).as_ref()).ok();
    let config = startup_config::StartupConfig::load(ini.clone(), &args);
    // `SetHudIniPath` from `[Data]` (`LoadClientDataValue`'s HUD key).
    let hud_ini = ini
        .as_deref()
        .and_then(|ini| hud::hud_ini(ini, &config.data_path));
    // `LoadClientIniData` reads the same file for its `intro` key.
    let client_ini = ini.clone();

    // InitializeEngine's render mode: PerfOptions.ini's [Display], the
    // low-machine warning, the display switches, SelectInitialRenderMode.
    let perf_path = paths.file(perf_options::FILE_NAME);
    let mut perf = perf_options::PerfOptions::default();
    let mut block = render_mode::initial_mode();
    let mut display = render_mode::perf_display(&block);
    let applied = perf.load(std::fs::read(&perf_path).ok(), Some(&mut display));
    render_mode::set_perf_display(&mut block, &display);
    if !low_machine_warning(&mut perf) {
        writeln!(out, "the low-machine warning was declined")?;
        return Ok(());
    }
    startup_config::apply_display_overrides(&mut block, &args);
    if let Some(run) = oracle.as_mut() {
        run.force_display(&mut block);
    }
    let desktop = machine::desktop_size();
    let mut taken =
        render_mode::select_initial(&block, &render_mode::AdapterFacts::direct3d12(desktop))
            .ok_or_else(|| failure("no display mode could be made".into()))?;
    let mode = DisplayMode {
        width: taken.width,
        height: taken.height,
        fullscreen: taken.fullscreen,
    };
    let mut window = Window::with_icon("Outpost:Frontier", mode, Some(icon))
        .map_err(|e| failure(e.to_string()))?;
    // The callbacks the port has: the mouse speed (P4.11). The rest of the
    // options are the game's (P5).
    if let Some(applied) = &applied
        && let Some(index) = perf_options::PerfOptions::find(b"mouse_speed")
        && applied.contains(&index)
    {
        let speed = perf.options[index].applied;
        window.with_mouse(|m, _| m.apply_speed_option(speed));
    }

    // InitializeEngine: NeuronRuntime::Startup with NEURONCOMPONENTS.INI
    // from the working directory, then the data path.
    let mut engine_config = EngineConfig::new(
        std::path::PathBuf::from(String::from_utf8_lossy(&config.data_path).replace('\\', "/")),
        mode,
    );
    engine_config.engine_ini = std::fs::read("NeuronComponents.ini").ok();
    engine_config.client_ini = ini;
    engine_config.audio_device = true;
    let mut engine = create_engine(engine_config, None, Some(window.hwnd()))
        .map_err(|e| failure(e.to_string()))?;
    for notice in &engine.notices {
        writeln!(out, "engine: {notice}")?;
    }
    // `LoadPerfOptions` runs after the material library and the pipeline
    // start (`InitializeEngine`): the options the renderer takes, as the
    // load applied them. The others are applied where the game reads them.
    if let Some(applied) = &applied
        && let Some(index) = perf_options::PerfOptions::find(b"high_detail_textures")
        && applied.contains(&index)
    {
        engine.apply_high_detail_textures(perf.options[index].applied);
    }
    for (name, record) in perf_options::MATERIAL_RECORD_OPTIONS {
        if let Some(applied) = &applied
            && let Some(index) = perf_options::PerfOptions::find(name)
            && applied.contains(&index)
        {
            engine.apply_material_record_option(record, perf.options[index].applied);
        }
    }
    if let Some(applied) = &applied
        && let Some(index) = perf_options::PerfOptions::find(b"gamma_ramp")
        && applied.contains(&index)
        && let Some(gamma) = perf_options::gamma_of_option(perf.options[index].applied)
    {
        engine.apply_gamma(gamma);
    }
    // `LoadClientDataValue`'s `sounds` and `voices` keys
    // (`LoadClientSoundArchIni`, `LoadClientVoicesIni`) and
    // `audio\SoundCFG.ini`: the client's sound archetypes and voice profiles.
    let notices = engine.notices.len();
    let tables = engine.load_sound_tables();
    writeln!(
        out,
        "sounds: {} archetypes, {} voice profiles",
        tables.sounds, tables.voices
    )?;
    for notice in &engine.notices[notices..] {
        writeln!(out, "engine: {notice}")?;
    }
    match engine.audio_device() {
        Some(device) => writeln!(
            out,
            "audio: device with {} output channels (mask 0x{:x}) at {} Hz, X3DAudio {}, reverb {}",
            device.output_channels(),
            device.channel_mask(),
            device.sample_rate(),
            device.has_x3daudio(),
            device.has_reverb()
        )?,
        None => writeln!(out, "audio: no device")?,
    }
    // InitializeEngine's interface windows: the briefing's parent, the
    // group-request window, the tool tip and the rollover.
    if let Some(ui) = engine.ui_mut() {
        // The interface's strings: the text catalogs beside the executable
        // (decision T21), as the low-machine warning reads them.
        let dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
            .unwrap_or_default();
        let (catalogs, missing) = neuron_core::catalog::TextCatalogs::load_client(&dir);
        if !missing.is_empty() {
            writeln!(out, "text catalogs: {} modules not loaded", missing.len())?;
        }
        ui.catalogs = Some(std::rc::Rc::new(catalogs));
        // The data files the screens read (their page files and INI files),
        // over the engine's services.
        let inner = std::mem::replace(
            &mut ui.services,
            Box::new(neuron_client::ui::services::NoServices),
        );
        ui.services = Box::new(DataServices {
            inner,
            data: std::path::PathBuf::from(
                String::from_utf8_lossy(&config.data_path).replace('\\', "/"),
            ),
        });
        boot_interface::register(&mut ui.factory);
        neuronet::register(&mut ui.factory);
        // `WINFACTORY<NavBar>`: the base's navigation bar (`NavBarEnsure`
        // makes it on entering a room).
        base::nav_bar::register(&mut ui.factory);
        // Walk mode's panel (`base_walk.cpp`, `FBaseWalkPanel`; O7).
        base::base_walk::register(&mut ui.factory);
        boot_interface::create(ui);
    }
    // InitializeEngine's first run (no current PerfOptions.ini):
    // `SeedGraphicsDefaults` and `ApplyChangedPerfOptions`, so the options
    // take optlist.ini's defaults under the machine's graphics score (the
    // RtcSlider's rtc_performance among them). The port's renderer answers
    // the score's and the rows' device questions as a Direct3D 12 device
    // does: hardware transform and lighting, a gamma ramp (the final blit,
    // T1) and environment maps; the machine's speed is taken as above
    // 1000 MHz, unmeasured (D533).
    if applied.is_none()
        && let Some(ui) = engine.ui_mut()
    {
        let before = perf.clone();
        let list = ui.services.data_file(b"interface/optlist.ini");
        let ctx = nn_preferences::PreferencesContext {
            perf: perf.clone(),
            transform_ability: 1,
            gamma_ability: 1,
            environment_map_ability: 1,
            ..nn_preferences::PreferencesContext::default()
        };
        let score =
            perf_options::machine_graphics_level(1, 0, perf_options::SEED_MACHINE_SPEED_MHZ);
        perf = nn_preferences::PreferencesState::seed_graphics_defaults(
            ui,
            ctx,
            list.as_deref(),
            score,
        );
        let _ = perf.apply_changed();
        let changed = |name: &[u8]| {
            perf_options::PerfOptions::find(name).filter(|&i| {
                before.options[i].applied.to_bits() != perf.options[i].applied.to_bits()
            })
        };
        // The options the start-up applies, as the seed changed them.
        if let Some(index) = changed(b"mouse_speed") {
            let speed = perf.options[index].applied;
            window.with_mouse(|m, _| m.apply_speed_option(speed));
        }
        if let Some(index) = changed(b"high_detail_textures") {
            engine.apply_high_detail_textures(perf.options[index].applied);
        }
        for (name, record) in perf_options::MATERIAL_RECORD_OPTIONS {
            if let Some(index) = changed(name) {
                engine.apply_material_record_option(record, perf.options[index].applied);
            }
        }
        if let Some(index) = changed(b"gamma_ramp")
            && let Some(gamma) = perf_options::gamma_of_option(perf.options[index].applied)
        {
            engine.apply_gamma(gamma);
        }
    }
    // SavePerfOptions with the mode the device took.
    if let Err(e) = paths
        .create()
        .and_then(|()| std::fs::write(&perf_path, perf.save(&render_mode::perf_display(&taken))))
    {
        writeln!(out, "{}: {e}", perf_path.display())?;
    }

    if movies::play(
        &config,
        &mut window,
        &mut engine.device(),
        engine.audio_device(),
    ) == movies::MoviesEnd::Quit
    {
        writeln!(out, "quit during the startup movies")?;
        return Ok(());
    }

    // InitializeEngine's startup picture: the loading screen registered and
    // given the picture (`LoadingScreenSetImage`) and started
    // (`LoadingScreenStart`, its frame drawn at once), then the picture's
    // own two frames, then the start-up's progress refreshes up to
    // `LoadingScreenReset`. With the shipped data path the picture does not
    // load (`loading_screen::startup_picture_path`), and the screen's
    // frames draw no clear while it holds the image object.
    let started = std::time::Instant::now();
    let now = || started.elapsed().as_secs_f64();
    let picture = loading_screen::startup_picture_path(taken.width, taken.color_bpp);
    let mut loading = loading_screen::LoadingScreen {
        hold_materials: oracle.is_some(),
        ..loading_screen::LoadingScreen::default()
    };
    loading.set_image(&mut engine, b"", picture);
    loading.start_screen(&mut engine, now());
    engine.present_startup_picture(b"", picture, 2);
    // The two refreshes around `PumpInitMessages`.
    loading.refresh(&mut engine, now());
    loading.refresh(&mut engine, now());

    // OracleSeedRandom: the client's seed and the server's clock (O53 (3)).
    if let Some(run) = oracle.as_mut() {
        run.script.note_seed(oracle::script::RAND_SEED, 1000.0);
        // `rand.jsonl`: the thread's draws from here on (D1421).
        neuron_core::rng::log_draws(true);
    }
    // `srand(timeGetTime())`, then `OracleSeedRandom`'s
    // `srand(kOracleRandSeed)`: the client thread's CRT state until the
    // single-player server's start seeds it again (D1421).
    let mut thread_rand = neuron_core::rng::CrtRand::with_seed(if oracle.is_some() {
        oracle::script::RAND_SEED
    } else {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| {
                u32::try_from(d.as_millis() & 0xFFFF_FFFF).unwrap_or(0)
            })
    });
    // The refreshes after `CreateID` and after `DataConfig::startup`, whose
    // loads the engine's constructor made (D450).
    loading.refresh(&mut engine, now());
    loading.refresh(&mut engine, now());
    // `LoadClientIniData`'s `intro` key (`LoadIntroConfigFromIni`, decision
    // F18): the path resolved against the data root twice, so the shipped
    // relative data path leaves `intro.ini` unread; an absolute one reads
    // it and draws the intro base's pick (D1107, D1108).
    let mut intro_config = intro::config::IntroConfigState::default();
    if let Ok(host) = neuron_core::vfs::Host::current() {
        let root = intro::config::data_root(&host, &config.data_path);
        let cwd = std::env::current_dir()
            .ok()
            .map(|d| d.to_string_lossy().into_owned().into_bytes());
        intro::config::load_client_intro_config(
            &mut intro_config,
            client_ini.as_deref(),
            root.as_deref(),
            &mut intro::config::host_open(&host),
            &mut thread_rand,
            &mut |o| {
                if let Some(run) = oracle.as_mut() {
                    run.script
                        .note_intro_config(&o.path, o.opened, cwd.as_deref());
                }
            },
        );
    }

    // The refresh after `LoadClientIniData`, then those after the tool tip
    // and after `WarmUpEffectShapes` (the engine made the windows of the
    // one, the beams' first use runs the other, D1413), then
    // `LoadingScreenReset`.
    for _ in 0..3 {
        loading.refresh(&mut engine, now());
    }
    loading.reset(engine.ui_mut(), now());

    // The client's state (record 0009 point 1). The single-player server
    // starts when the intro connects (`StartServer`).
    let request = session::LocalServerRequest {
        install_dir: std::env::current_dir().unwrap_or_default(),
        user_data: paths.root().to_path_buf(),
        seed: oracle::script::RAND_SEED,
        oracle: oracle.is_some(),
    };
    // The oracle paces at 1/30 s and steps exactly 1/30 s (`TickFrameTimer`).
    let mut client_clock = timing::ClientTiming::new(InstantClock::new());
    if oracle.is_some() {
        client_clock.set_oracle_frame(Some(oracle::script::FRAME_SECONDS));
    }
    let mut cx = client::ClientContext::new(
        engine,
        client_clock,
        oracle,
        start_server,
        request,
        Box::new(move || started.elapsed().as_secs_f64()),
    );
    cx.core.set_thread_rand(thread_rand);
    // Walk mode in the base rooms: its look around with the mouse.
    cx.interface.look = Some(Box::new(base::walk_mode::WalkLook(std::rc::Rc::clone(
        &cx.core.events,
    ))));
    cx.core.loading_screen = loading;
    cx.core.hud_ini = hud_ini;
    cx.core.data_path.clone_from(&config.data_path);
    cx.core.intro_config = intro_config;
    cx.core.gate_tunnels.path.clone_from(&config.gate_tunnels);
    cx.core
        .gate_tunnels
        .jump_effect_path
        .clone_from(&config.jump_effect);
    // What the preferences window reads that the start-up knows: the
    // keyboard layout's key names, the primary display's modes, the
    // adapter's video memory and the renderer's abilities (a Direct3D 12
    // device: hardware transform and lighting, a gamma ramp, environment
    // maps, as the start-up's seed takes them).
    cx.set_perf_options(perf.clone());
    cx.core.preferences.key_names = keymap::names::KeyNames::from_layout(
        neuron_client::platform::input::scan_code,
        neuron_client::platform::input::key_name_text,
    );
    cx.core.preferences.device_modes = neuron_client::platform::machine::display_modes()
        .into_iter()
        .map(|(width, height, bpp)| nn_preferences::DeviceMode {
            width: width.cast_signed(),
            height: height.cast_signed(),
            bpp: bpp.cast_signed(),
            unknown_format: !matches!(bpp, 16 | 32),
        })
        .collect();
    cx.core.preferences.video_memory = neuron_client::platform::d3d12::adapter_video_memory()
        .map_or(0, |bytes| u32::try_from(bytes).unwrap_or(u32::MAX));
    cx.core.preferences.gamma_ability = 1;
    cx.core.preferences.transform_ability = 1;
    cx.core.preferences.environment_map_ability = 1;
    cx.core.user_dir = Some(paths.root().to_path_buf());
    // The multiplayer account of the account page and the logins.
    let account = account_store::ClientAccount::new(profile.account.clone(), paths.clone());
    cx.core.account = Some(std::rc::Rc::new(std::cell::RefCell::new(account)));
    // The address book behind the server page.
    let (servers, notices) = address_book::client_list::ClientServers::open(
        paths.clone(),
        &tokens,
        (profile.logins.clone(), Box::new(Dpapi)),
        profile.tables.clone(),
        address_book::query::NetStatusSource::new(
            game_sim::protocol::GAME_BUILD,
            neuron_client::net::ClientTiming::default(),
        ),
    );
    for notice in notices {
        writeln!(out, "servers: {notice}")?;
    }
    cx.core.servers = Some(std::rc::Rc::new(std::cell::RefCell::new(servers)));
    cx.core.perf_display = Some(render_mode::perf_display(&taken));
    cx.core.preferences.display = nn_preferences::DisplayMode {
        width: taken.width.cast_signed(),
        height: taken.height.cast_signed(),
        color_bpp: taken.color_bpp,
    };
    if let Some((w, h)) = desktop {
        cx.core.preferences.desktop = (w.cast_signed(), h.cast_signed());
    }

    // EnterClientState(ComputeInitialEnvironment()): the intro, whose Init
    // starts the single-player server and logs in (MenuNavStartSinglePlayer).
    let mut states = client::client_states();
    states.enter(&mut cx, client_state::ClientStateId::Intro.raw());
    if let Some(l) = cx.core.link.as_ref() {
        writeln!(
            out,
            "single player: logged in (status {})",
            l.receiver.login.login_status
        )?;
    } else {
        writeln!(out, "the single-player login failed")?;
    }

    // RegisterAcceleratorGroup("IDR_ALWAYS_PRESENT"), which loads the key map.
    {
        struct Files<'a> {
            data: &'a std::path::Path,
            user: std::path::PathBuf,
        }
        impl keymap::KeyMapFiles for Files<'_> {
            fn base(&mut self) -> (Option<Vec<u8>>, String) {
                let path = neuron_core::vfs::Host::new(self.data)
                    .locate(keymap::KEY_MAP_PATH.as_bytes())
                    .ok()
                    .flatten()
                    .map(|e| e.path);
                let shown = path.as_ref().map_or_else(
                    || keymap::KEY_MAP_PATH.to_string(),
                    |p| p.display().to_string(),
                );
                (path.and_then(|p| std::fs::read(p).ok()), shown)
            }
            fn user(&mut self) -> Option<Vec<u8>> {
                std::fs::read(&self.user).ok()
            }
        }
        let data =
            std::path::PathBuf::from(String::from_utf8_lossy(&config.data_path).replace('\\', "/"));
        let mut files = Files {
            data: &data,
            user: paths.file(keymap::USER_KEY_MAP_FILE),
        };
        let core = &mut cx.core;
        let frame = core.oracle.as_ref().map_or(0, |r| r.script.frame());
        let lines = &mut core.oracle.as_mut().map(|r| &mut r.keymap);
        let mut note = |m: &keymap::KeyMap, phase: &str, result: i32| {
            if let Some(lines) = lines.as_mut() {
                lines.extend(oracle::keymap::phase_lines(m, frame, phase, result));
            }
        };
        if core
            .keymap
            .register_group(b"IDR_ALWAYS_PRESENT", &mut files, &mut note)
            == keymap::GroupResult::Invalid
        {
            writeln!(out, "Invalid accelerator: IDR_ALWAYS_PRESENT")?;
        }
    }

    let mut camera = cameras::StillCamera::new(mode.back_buffer());
    let mut window = Some(window);
    cx.core.entry_wait.pump = Some(entry_wait::window_pump());
    let mut frame_state = frame::FrameState::default();
    // The previous frame's engine-made effects in a space frame (D1405).
    let mut warned_unowned = 0;
    let mut warned_lost = 0;
    // `G_ScreenShotCounter` and the screenshots' folder.
    let mut screen_shots = screen_shot::ScreenShots::default();
    // The phase timer (`OUTPOST_ORACLE_TIMING`, a measurement only).
    let mut timer = oracle::timing::PhaseTimer::from_env();
    // The particles' random numbers drawn at the last `pfxrand` record.
    let mut particle_draws = 0;
    let mark = |timer: &mut Option<oracle::timing::PhaseTimer>, phase: usize| {
        if let Some(t) = timer.as_mut() {
            t.mark(phase);
        }
    };
    // The summary on the console, and in an oracle run the slow frames'
    // lines in the port-only `frames.jsonl`.
    let report_timing = |timer: &Option<oracle::timing::PhaseTimer>,
                         out: &mut dyn Write,
                         dir: Option<&std::path::Path>| {
        for line in timer.iter().flat_map(oracle::timing::PhaseTimer::summary) {
            let _ = writeln!(out, "{line}");
        }
        if let (Some(t), Some(dir)) = (timer, dir) {
            let mut text = t.slow_lines().join("\n");
            if !text.is_empty() {
                text.push('\n');
            }
            let _ = std::fs::write(dir.join(oracle::timing::FILE), text);
        }
    };
    // P6.5: in a build with the feature `tick-profile`, a line per frame
    // with its sections' times, in the run's port-only file, or without an
    // oracle run in the user's directory.
    let mut profile_log = match (cx.core.oracle.as_ref(), cx.core.user_dir.as_ref()) {
        (Some(run), _) => Some(&run.out),
        (None, dir) => dir,
    }
    .and_then(|dir| oracle::tick_log::TickLog::open(dir));
    let log_profile = |log: &mut Option<oracle::tick_log::TickLog>,
                       core: &mut client::ClientCore<'_, _>,
                       state: Option<client_state::EnvironmentKind>,
                       loading: u32,
                       drawn: bool| {
        if let (Some(log), Some(profile)) = (log.as_mut(), tick_profile::current()) {
            let frame = oracle::tick_log::Frame {
                frame: core.frame,
                state,
                scene: core.oracle.as_mut().and_then(|r| r.script.take_label()),
                loading,
                drawn,
            };
            let _ = log.end_frame(&frame, profile);
        }
    };
    // P6.6 (decision O65 (4)): in an oracle run, the process's memory every
    // `oracle::memory::EVERY` frames, in the run's port-only `memory.jsonl`
    // (no comparison reads it).
    let mut memory = cx
        .core
        .oracle
        .as_ref()
        .and_then(|run| std::fs::File::create(run.out.join(oracle::memory::FILE)).ok())
        .map(|file| {
            oracle::memory::MemoryProbe::new(
                oracle::memory::EVERY,
                Box::new(|| {
                    let heap = neuron_client::platform::process::heap_counters();
                    let (heap_used, heap_committed) = heap.unwrap_or_default();
                    neuron_client::platform::process::memory_counters().map(
                        |(working_set, private_bytes)| oracle::memory::MemSample {
                            working_set,
                            private_bytes,
                            heap_used,
                            heap_committed,
                        },
                    )
                }),
                Box::new(std::io::BufWriter::new(file)),
            )
        });
    // P6.6: in an oracle run, the renderer model's live textures, a line
    // in the run's port-only `textures.jsonl` whenever their count changes.
    let mut texture_probe = cx
        .core
        .oracle
        .as_ref()
        .and_then(|run| std::fs::File::create(run.out.join(oracle::memory::TEXTURE_FILE)).ok())
        .map(|file| oracle::memory::TextureProbe::new(Box::new(std::io::BufWriter::new(file))));
    // The end of a frame for the timer: its line, printed when slow.
    // The loading screen's frames presented up to the last frame's end.
    let mut loading_frames_seen = 0_u32;
    let end_frame = |timer: &mut Option<oracle::timing::PhaseTimer>,
                     memory: &mut Option<oracle::memory::MemoryProbe>,
                     out: &mut dyn Write,
                     frame: u32,
                     counters: neuron_client::render::ff::device::BackendCounters,
                     kept: &dyn Fn() -> oracle::memory::MemExtra,
                     rasterized: bool,
                     loading_frames: u32| {
        if let Some(m) = memory.as_mut() {
            m.end_frame(frame, || oracle::memory::MemExtra {
                pipelines: counters.pipelines,
                textures: counters.textures,
                texture_bytes: counters.texture_bytes,
                live_textures: counters.live_textures,
                live_buffers: counters.live_buffers,
                live_buffer_bytes: counters.live_buffer_bytes,
                ..kept()
            });
        }
        if let Some(line) = timer
            .as_mut()
            .and_then(|t| t.end_frame(frame, counters, rasterized, loading_frames))
        {
            let _ = writeln!(out, "timing: {line}");
        }
    };
    let mut gate = window_gate::WindowGate::default();
    let looped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> io::Result<()> {
        loop {
            // The last frame posted the quit (`PostQuitMessage`, by the state
            // machine): this pump would see WM_QUIT.
            if cx.core.quit_posted {
                report_timing(
                    &timer,
                    &mut out,
                    cx.core.oracle.as_ref().map(|r| r.out.as_path()),
                );
                if let Some(line) = cx
                    .interface
                    .audio_device()
                    .and_then(neuron_client::platform::audio::AudioDevice::failure_summary)
                {
                    writeln!(out, "{line}")?;
                }
                return finish(&mut states, &mut cx, &mut out);
            }
            // UpdateClientTiming.
            cx.core.clock.update(true, 0, || {
                std::thread::sleep(std::time::Duration::from_millis(1))
            });
            // The oracle's step: at least 1/30 s, reported exactly (the clock's
            // oracle frame).
            let dt = cx.core.clock.frame_time_capped();
            let frame_ms = cx.core.clock.frame_timestamp_ms();
            mark(&mut timer, 0);
            // PumpMessages through GameApp's router.
            if let Some(w) = window.as_mut() {
                let (cursor, wheel, buttons) = w
                    .with_mouse(|m, _| {
                        let (x, y, _) = m.cursor();
                        ((x, y), m.wheel(), m.buttons())
                    })
                    .unwrap_or_default();
                cx.core.mouse_buttons = buttons;
                let mut ime = w.ime();
                // What the window said during an entry's waits (D1312).
                let waited = cx.core.entry_wait.take_events();
                cx.core.publish_script_events();
                let pumped = {
                    let route = input_router::KeyRoute {
                        events: &cx.core.events,
                        keymap: &cx.core.keymap,
                        held: &mut cx.core.held_keys,
                    };
                    // The windows' requests, served as each dispatch returns
                    // (decision O70), from the client's other fields.
                    let mut parts = client::RequestParts {
                        link: &mut cx.core.link,
                        knowledge_map: cx.core.knowledge_map.as_ref(),
                        session: &mut cx.core.session,
                        now: &mut *cx.core.now,
                        nn_screen_up: &mut cx.core.nn_screen_up,
                        cursor_drawn: &mut cx.core.cursor_drawn,
                        clock: &mut cx.core.clock,
                        multiplayer: cx.core.multiplayer,
                        scan_notice: &mut cx.core.scan_notice,
                        scan_notice_good: cx.core.scan_notice_good,
                        story_star: &mut cx.core.story_star,
                        nn_main_button: cx.core.nn_main_button,
                        nn_arrival_text: cx.core.nn_arrival_text,
                        space: states.space_app(),
                        hud_fires: &mut cx.core.hud_fires,
                        status_toggles: &mut cx.core.status_toggles,
                        services: &cx.core.services,
                        events: &cx.core.events,
                        location: (cx.core.location.current_base, cx.core.location.current_room),
                        nn_voice_requests: &mut cx.core.nn_voice_requests,
                        rand: &mut cx.core.location_parts.rand,
                        ship_packages: &mut cx.core.ship_packages,
                        ship_trader_views: &mut cx.core.ship_trader_views,
                        panel_inputs: &cx.core.panel_inputs,
                        panel_sources: &mut cx.core.panel_sources,
                    };
                    let mut serve =
                        |ui: &mut neuron_client::ui::tree::Ui,
                         fx: Option<&mut dyn fx_host::FxHost>,
                         request: Box<dyn std::any::Any>| {
                            parts.serve(ui, fx, request);
                        };
                    let mut router = input_router::GameRouter::new(
                        &mut cx.interface,
                        &mut ime,
                        route,
                        cursor,
                        wheel,
                    )
                    .serving(&mut serve);
                    for event in &waited {
                        router.window_event(event);
                    }
                    let pumped = w.pump_routed(&mut entry_wait::AfterWait {
                        wait: &mut cx.core.entry_wait,
                        router: &mut router,
                    });
                    let events = match &pumped {
                        Pump::Events(events) | Pump::Quit(_, events) => events,
                    };
                    for event in events {
                        router.window_event(event);
                    }
                    pumped
                };
                if let Some(run) = cx.core.oracle.as_mut() {
                    let (Pump::Events(events) | Pump::Quit(_, events)) = &pumped;
                    for event in waited.iter().chain(events) {
                        run.script.note_window(event);
                    }
                }
                // The sounds' pause or resume the dispatches' requests asked for.
                client::apply_sound_pauses(&mut cx);
                cx.core.apply_script_events();
                // `TakeClientScreenShot` for each `USER_SCREEN_SHOT` the
                // dispatches took: the frame last presented.
                let shots = std::mem::take(&mut cx.core.events.borrow_mut().main.screen_shots);
                if shots > 0 {
                    let pictures = known_folder::pictures();
                    let mut shoot = cx.interface.screenshotter();
                    for _ in 0..shots {
                        let _ = screen_shots.take(pictures.as_deref(), &mut shoot);
                    }
                }
                match pumped {
                    Pump::Quit(code, _) => {
                        writeln!(out, "quit ({code})")?;
                        report_timing(
                            &timer,
                            &mut out,
                            cx.core.oracle.as_ref().map(|r| r.out.as_path()),
                        );
                        if let Some(line) = cx
                            .interface
                            .audio_device()
                            .and_then(neuron_client::platform::audio::AudioDevice::failure_summary)
                        {
                            writeln!(out, "{line}")?;
                        }
                        return finish(&mut states, &mut cx, &mut out);
                    }
                    Pump::Events(events) => {
                        let single_player = !cx.core.multiplayer;
                        let was_active = gate.active();
                        gate.events(&waited, single_player, None);
                        if gate.events(&events, single_player, cx.interface.ui_mut())
                            && let Some(w) = window.take()
                        {
                            w.destroy();
                        }
                        // The C++'s DirectSound buffers have no global focus:
                        // they are silent behind another application. An
                        // oracle run is not.
                        if gate.active() != was_active
                            && cx.core.oracle.is_none()
                            && let Some(audio) = cx.interface.audio_device()
                        {
                            audio.set_muted(!gate.active());
                        }
                    }
                }
            } else if let Pump::Quit(code, _) = pump() {
                // The window is gone: the queue still has to see WM_QUIT.
                writeln!(out, "quit ({code})")?;
                report_timing(
                    &timer,
                    &mut out,
                    cx.core.oracle.as_ref().map(|r| r.out.as_path()),
                );
                if let Some(line) = cx
                    .interface
                    .audio_device()
                    .and_then(neuron_client::platform::audio::AudioDevice::failure_summary)
                {
                    writeln!(out, "{line}")?;
                }
                return finish(&mut states, &mut cx, &mut out);
            }

            // `ClientPresentAllowed`: in single player no frame runs while
            // another application is in front. An oracle run goes on.
            if !gate.frame_runs() && cx.core.oracle.is_none() {
                if let Some(t) = timer.as_mut() {
                    t.drop_turn();
                }
                continue;
            }

            // TickClientFrame: the oracle's tick, the interface update, the
            // local server and the state's update; the state's draw is the
            // engine's frame after it (its interface update already ran),
            // and the next state is entered after the draw.
            mark(&mut timer, 1);
            let profile_frame = tick_profile::frame();
            frame::update_client_frame(&mut frame_state, &mut states, &mut cx, dt);
            mark(&mut timer, 2);
            // `DestroyWindow(g_client.window)` from the frame (`NN_Exit`'s
            // quit): the window goes as on a close request, and the next pump
            // sees WM_QUIT.
            // The engine's and the window's applies of the options the
            // preferences' `SetPerfOptionValue` moved.
            let applies = std::mem::take(&mut cx.core.services.borrow_mut().perf_applies);
            for (index, value) in applies {
                apply_engine_option(&mut cx.interface, window.as_mut(), index, value);
            }
            // `SetRenderModeWithFallback(g_client.window, &Mode)` for each mode
            // the preferences window set (`TryApplyVideoMode`): `g_display`
            // with the mode's size and depth through `RenderMgrCreateBuffers`
            // (the current mode again when the device cannot make it), the
            // window's layout (before the buffers in full screen, after them
            // windowed), the engine's new buffers, gamma, viewport, fonts and
            // interface surface, `g_display`, and the current state's `Resize`.
            for asked in std::mem::take(&mut cx.core.video_modes) {
                let wanted = startup_config::DisplayMode {
                    width: asked.width.cast_unsigned(),
                    height: asked.height.cast_unsigned(),
                    color_bpp: asked.color_bpp,
                    ..taken
                };
                let Some(made) = render_mode::create_buffers(&wanted, desktop)
                    .or_else(|| render_mode::create_buffers(&taken, desktop))
                else {
                    continue;
                };
                let mode = DisplayMode {
                    width: made.width,
                    height: made.height,
                    fullscreen: made.fullscreen,
                };
                let layout = |window: &mut Option<Window>| {
                    if let Some(w) = window.as_mut()
                        && let Err(e) = w.apply(mode)
                    {
                        eprintln!("the window's layout for the new mode failed: {e}");
                    }
                };
                if made.fullscreen {
                    layout(&mut window);
                }
                cx.interface.set_display_mode(mode);
                if !made.fullscreen {
                    layout(&mut window);
                }
                taken = made;
                cx.core.perf_display = Some(render_mode::perf_display(&taken));
                cx.core.preferences.display = nn_preferences::DisplayMode {
                    width: taken.width.cast_signed(),
                    height: taken.height.cast_signed(),
                    color_bpp: taken.color_bpp,
                };
                states.resize_current(
                    &mut cx,
                    taken.width.cast_signed(),
                    taken.height.cast_signed(),
                );
                if let Some(w) = window.as_ref() {
                    w.mouse_after_reset();
                }
            }
            if std::mem::take(&mut cx.core.services.borrow_mut().destroy_window)
                && let Some(w) = window.take()
            {
                w.destroy();
            }
            // The intro menu entered a state this frame: the C++ returns before
            // `BeginClientRenderFrame`, so the frame is neither drawn nor
            // presented and the screen keeps the frame before it. The same
            // for a frame without a state's update.
            let sounds_ticked = std::mem::take(&mut cx.core.sounds_ticked);
            let skipped = std::mem::take(&mut cx.core.skip_frame_draw);
            if skipped || !frame_state.drawn() {
                frame::enter_next_state(&mut frame_state, &mut states, &mut cx);
                profile_frame.stop();
                note_particle_rand(&mut cx, &mut particle_draws);
                let counters = cx.interface.device().backend.counters();
                let presented = cx.core.loading_screen.presented;
                let loading_frames = presented.wrapping_sub(loading_frames_seen);
                loading_frames_seen = presented;
                log_profile(
                    &mut profile_log,
                    &mut cx.core,
                    states.current(),
                    loading_frames,
                    false,
                );
                end_frame(
                    &mut timer,
                    &mut memory,
                    &mut out,
                    cx.core.frame,
                    counters,
                    &|| kept(&cx, states.current()),
                    false,
                    loading_frames,
                );
                if let Some(probe) = texture_probe.as_mut() {
                    let device = cx.interface.device();
                    probe.end_frame(cx.core.frame, device.textures.iter().count(), || {
                        oracle_texture_list(&device.textures)
                    });
                }
                spill_oracle(&mut cx.core)?;
                continue;
            }
            // The draw is the state's update's in the C++.
            let game_profile = tick_profile::scope(ClientTickSection::Game);
            let mut input = FrameInput {
                delta_seconds: dt,
                frame_ms,
                mouse: None,
                ui_input: Vec::new(),
                ui_updated: true,
                sounds_ticked,
                // The states tick the material animations where the C++'s do.
                materials_ticked_by_states: true,
                fade: None,
                clear: None,
            };
            // The current state's effects (the space state's
            // `SpaceEffectsDrawFrame`) in the frame's draw phase; the other
            // states' frames are the plain ones.
            // The space state's active camera, else the still one.
            let mut scene_camera = states.scene_camera();
            // `GameCameraClear`: the space camera's colour, with the letterbox
            // showing the bars black.
            input.clear =
                states
                    .scene_clear_color()
                    .map(|colour| neuron_client::engine::CameraClear {
                        colour,
                        letterbox: cx.core.cinema.letterbox.visible(),
                    });
            // `DrawFade(camera)` after the interface: the space state's (with the
            // space camera) and the base's (with the room camera), the two
            // states that step the fade, while the server's tick runs.
            input.fade = scene_camera
                .as_mut()
                .filter(|_| !cx.core.clock.server_tick_paused())
                .map(|camera| neuron_client::engine::FadeOverlay {
                    colour: cx.core.cinema.fade.colour,
                    level: cx.core.cinema.fade.level,
                    rect: Some(camera.viewport()),
                });
            // With the client's objects the effects follow (the session's
            // world, read only, beside the borrowed engine).
            let client_objects = cx.core.link.as_ref().map(|l| &l.receiver.objects);
            let tunnel = cx.core.link.as_ref().and_then(|l| {
                l.receiver
                    .jumps
                    .player_tunnel(l.receiver.player.character_id)
            });
            let in_tunnel = cx.core.link.as_ref().is_some_and(|l| {
                l.receiver
                    .jumps
                    .player_in_tunnel(l.receiver.player.character_id)
                    .is_some()
            });
            let view = cx
                .core
                .session
                .as_deref()
                .map(|s| s.world_ref() as &dyn crate::objects::ObjectView);
            let mut space = states
                .scene_effects()
                .map(|effects| match (client_objects, view) {
                    (Some(objects), Some(view)) => {
                        space_effects::Frame::Objects(space_effects::SpaceScene {
                            effects,
                            objects,
                            view,
                            tunnel,
                            in_tunnel,
                        })
                    }
                    _ => space_effects::Frame::Free(effects),
                });
            let scene = space.as_mut();
            let mouse = window
                .as_mut()
                .map(|w| w as &mut dyn neuron_client::engine::FrameMouse);
            let frame_camera: &mut dyn neuron_client::render::appearance::Camera =
                match scene_camera.as_mut() {
                    Some(c) => c,
                    None => &mut camera,
                };
            // The oracle mode rasterizes only a frame a screenshot may read
            // (D1295): one whose next two ticks may take one (two, for a next
            // frame that is not drawn). The rest of the frame runs as ever, so
            // its records and `rand` draws stay.
            // A measuring build draws them all, as the game does.
            let rasterize = tick_profile::ENABLED
                || cx
                    .core
                    .oracle
                    .as_ref()
                    .is_none_or(|r| r.script.shot_within(2));
            cx.interface.device().rasterize = rasterize;
            // PT47: the particle module's draws are noted in an oracle run
            // (`pfxdraw`, the C++'s `ParticleFxOracleSetDrawHook`).
            if cx.core.oracle.is_some() && cx.interface.particles.draw.oracle.is_none() {
                cx.interface.particles.draw.oracle = Some(Vec::new());
            }
            let report = cx.interface.frame_scene(input, frame_camera, mouse, scene);
            cx.interface.device().rasterize = true;
            // `OracleOnEffectWalk`: the walk's particle effects join the
            // scene's records the next dump writes (D2036).
            let draws = cx
                .interface
                .particles
                .draw
                .oracle
                .as_mut()
                .map(std::mem::take)
                .unwrap_or_default();
            if let Some(effects) = states.scene_effects() {
                let notes = effects.particles.notes.take();
                let exteriors = effects.exterior_notes.take();
                let billboards = effects.billboard_notes.take();
                let bands = effects.band_notes.take();
                let clouds = effects.cloud_notes.take();
                let flares = effects.flare_notes.take();
                if let Some(run) = cx.core.oracle.as_mut() {
                    let at = run.script.frame();
                    for note in notes.iter().flatten() {
                        run.script
                            .scene_record(oracle::environment::effect_walk_line(at, note));
                    }
                    // `eqflare` (PT48): the equipment lights' flares.
                    for note in flares.iter().flatten() {
                        run.script
                            .scene_record(oracle::environment::equip_flare_line(at, note));
                    }
                    effects.particles.notes = Some(Vec::new());
                    effects.flare_notes = Some(Vec::new());
                    // PT47: a space scene's particle draws (`pfxdraw`).
                    for note in &draws {
                        run.script
                            .scene_record(oracle::environment::particle_draw_line(at, note));
                    }
                    // D1724: the nebulae's exteriors (`nebext`).
                    for note in exteriors.iter().flatten() {
                        run.script
                            .scene_record(oracle::environment::nebula_exterior_line(at, note));
                    }
                    effects.exterior_notes = Some(Vec::new());
                    // D1724, PT42: the asteroid billboards (`bbdraw`, the
                    // port's own record).
                    for note in billboards.iter().flatten() {
                        run.script
                            .scene_record(oracle::environment::billboard_draw_line(at, note));
                        // `OracleWriteBillboardLight` (`bblight`).
                        if let Some(line) = oracle::environment::billboard_light_line(at, note) {
                            run.script.scene_record(line);
                        }
                    }
                    effects.billboard_notes = Some(Vec::new());
                    // D1724, PT42: the fields' bands (`band`).
                    for note in bands.iter().flatten() {
                        run.script
                            .scene_record(oracle::environment::band_line(at, note));
                    }
                    effects.band_notes = Some(Vec::new());
                    // D1724: the field controller's clouds (`clouds`).
                    for note in clouds.iter().flatten() {
                        run.script
                            .scene_record(oracle::environment::clouds_line(at, note));
                    }
                    effects.cloud_notes = Some(Vec::new());
                }
            } else if let Some(run) = cx.core.oracle.as_mut()
                && run.script.room_drawn()
            {
                // D1716: the effects pass' particle draws of a room.
                let at = run.script.frame();
                for note in &draws {
                    run.script
                        .room_record(oracle::environment::particle_draw_line(at, note));
                }
            }
            // `UpdateSpaceState`'s end: the objects done go after the draw.
            states.after_draw_current(&mut cx);
            game_profile.stop();
            // The rest of `TickClientFrame`: the state the frame asked for,
            // entered after the last frame of the one before it.
            frame::enter_next_state(&mut frame_state, &mut states, &mut cx);
            profile_frame.stop();
            note_particle_rand(&mut cx, &mut particle_draws);
            // The audio device's failed calls, the first of each (the console
            // is the only place they show).
            if let Some(device) = cx.interface.audio_device_mut() {
                for line in device.take_failure_reports() {
                    writeln!(out, "{line}")?;
                }
            }
            mark(&mut timer, 3);
            let counters = cx.interface.device().backend.counters();
            let presented = cx.core.loading_screen.presented;
            let loading_frames = presented.wrapping_sub(loading_frames_seen);
            loading_frames_seen = presented;
            log_profile(
                &mut profile_log,
                &mut cx.core,
                states.current(),
                loading_frames,
                true,
            );
            end_frame(
                &mut timer,
                &mut memory,
                &mut out,
                cx.core.frame,
                counters,
                &|| kept(&cx, states.current()),
                rasterize,
                loading_frames,
            );
            if let Some(probe) = texture_probe.as_mut() {
                let device = cx.interface.device();
                probe.end_frame(cx.core.frame, device.textures.iter().count(), || {
                    oracle_texture_list(&device.textures)
                });
            }
            spill_oracle(&mut cx.core)?;
            // Every space effect goes through the walk: an engine-made effect
            // in a space frame is neither stepped nor drawn (D1405). Warned
            // whenever the count rises from the frame before; an oracle run
            // fails on it, and a debug build stops.
            let rose = report.unowned_effects > warned_unowned;
            warned_unowned = report.unowned_effects;
            if rose {
                let text = format!(
                    "WARNING: {} engine-made effect(s) in a space frame are neither stepped nor drawn (D1405)",
                    report.unowned_effects
                );
                writeln!(out, "{text}")?;
                if cx.core.oracle.is_some() {
                    return Err(failure(text));
                }
            }
            // An effect that lost its object stays where it was; the
            // reference's process ends there (D1404). An oracle run fails.
            let lost = neuron_client::render::effects::set::lost_objects();
            let warning = space_effects::lost_objects_warning(lost, warned_lost);
            warned_lost = lost;
            if let Some(text) = warning {
                writeln!(out, "{text}")?;
                if cx.core.oracle.is_some() {
                    return Err(failure(text));
                }
            }
            debug_assert_eq!(
                report.unowned_effects, 0,
                "engine-made effects in a space frame (D1405)"
            );
            if let Some(e) = cx.interface.device().backend.errors.first() {
                return Err(failure(format!("renderer: {e}")));
            }
        }
    }));
    match looped {
        Ok(result) => result,
        // Port only: an oracle run that panics writes its files with what
        // it recorded so far, so the crash's frames can be compared, then
        // unwinds as before.
        Err(panic) => {
            let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(run) = cx.core.oracle.as_mut() {
                    run.take_draws();
                }
                let iclient = cx.core.iclient_lines();
                cx.core
                    .oracle
                    .as_ref()
                    .map(|run| (run.write(&iclient), run.out.clone()))
            }));
            if let Ok(Some((result, dir))) = written {
                let _ = writeln!(
                    out,
                    "oracle: {} written after a panic ({result:?})",
                    dir.display()
                );
            }
            std::panic::resume_unwind(panic)
        }
    }
}

/// The renderer model's live textures for the texture probe, keyed by
/// handle: `WxH/format/levels` (the format its D3D code), with `/cube`
/// for a cube map (P6.6).
#[cfg(windows)]
fn oracle_texture_list(
    textures: &neuron_client::render::ff::textures::Textures,
) -> Vec<(u64, String)> {
    textures
        .iter()
        .map(|(h, t)| {
            let key = (u64::from(h.index()) << 32) | u64::from(h.generation());
            let cube = if t.cube { "/cube" } else { "" };
            (
                key,
                format!(
                    "{}x{}/{}/{}{cube}",
                    t.width,
                    t.height,
                    t.format.0,
                    t.level_count()
                ),
            )
        })
        .collect()
}

/// The bytes of the lines an oracle run holds until it writes its files
/// at the end: its own streams and the IClient log (the `mem` record's
/// `held`, P6.6).
#[cfg(windows)]
fn oracle_held_bytes<C: neuron_core::time::Clock>(core: &client::ClientCore<'_, C>) -> u64 {
    core.oracle
        .as_ref()
        .map_or(0, oracle::OracleRun::held_bytes)
        + core.iclient_held_bytes()
}

/// What the client itself holds, for the `mem` line (P6.6); the backend's
/// counters are left at 0.
#[cfg(windows)]
fn kept<B, C>(
    cx: &client::ClientContext<'_, neuron_client::engine::Engine<B>, C>,
    state: Option<client_state::EnvironmentKind>,
) -> oracle::memory::MemExtra
where
    B: neuron_client::render::ff::device::Backend + 'static,
    C: neuron_core::time::Clock,
{
    let (model_textures, model_texture_bytes) = cx.interface.device().textures.live();
    let fonts = cx.interface.ui().and_then(|ui| ui.fonts.as_ref());
    let pages = fonts.map_or((0, 0), |f| f.atlas.page_counts());
    let engine = cx.interface.kept();
    let session = cx.core.session.as_ref();
    let names = session.map_or(0, |s| s.world_ref().vibe_store().0.count());
    oracle::memory::MemExtra {
        held: oracle_held_bytes(&cx.core),
        model_textures: model_textures as u64,
        model_texture_bytes: model_texture_bytes as u64,
        font_pages: pages.0 as u64,
        font_pages_used: pages.1 as u64,
        state: state.map_or(-1, |kind| kind as i32),
        names: names as u64,
        instances: engine.instances as u64,
        numbered_buffers: engine.numbered_buffers as u64,
        animations: engine.animations as u64,
        sounds: engine.sounds as u64,
        effects: engine.effects as u64,
        ..Default::default()
    }
}

/// `OracleParticleRand`: the particles' random generator as the next frame
/// begins (`pfxrand`), when it drew since `noted`. Not after the last frame.
#[cfg(windows)]
fn note_particle_rand<B, C>(
    cx: &mut client::ClientContext<'_, neuron_client::engine::Engine<B>, C>,
    noted: &mut u32,
) where
    B: neuron_client::render::ff::device::Backend + 'static,
    C: neuron_core::time::Clock,
{
    let rand = cx.interface.particles.rand;
    if !cx.core.quit_posted
        && rand.counter != *noted
        && let Some(run) = cx.core.oracle.as_mut()
    {
        *noted = rand.counter;
        run.effects.push(oracle::environment::particle_rand_line(
            run.script.frame() + 1,
            &rand,
        ));
    }
}

/// Port only (P6.6): an oracle run's lines of the frame appended to their
/// files ([`oracle::OracleRun::spill`]), so that the run holds no more
/// than a frame of them.
#[cfg(windows)]
fn spill_oracle<C: neuron_core::time::Clock>(
    core: &mut client::ClientCore<'_, C>,
) -> io::Result<()> {
    if core.oracle.is_none() {
        return Ok(());
    }
    let iclient = core.take_iclient_lines();
    core.oracle
        .as_mut()
        .map_or(Ok(()), |run| run.spill(iclient))
}

/// The apply of the performance option `index` at `value` on the engine
/// or the window, for an option whose apply is theirs:
/// `ApplyGammaRampOption` (the display gamma, `RenderMgrApplyGamma`),
/// `ApplyHighDetailTextures`, `ApplyMaterialRecordOption` and
/// `ApplyMouseSpeedOption`; any other option is the game's.
#[cfg(windows)]
fn apply_engine_option<B: neuron_client::render::ff::device::Backend + 'static>(
    engine: &mut neuron_client::engine::Engine<B>,
    window: Option<&mut neuron_client::platform::window::Window>,
    index: usize,
    value: f32,
) {
    let is = |name: &[u8]| perf_options::PerfOptions::find(name) == Some(index);
    if is(b"gamma_ramp") {
        if let Some(gamma) = perf_options::gamma_of_option(value) {
            engine.apply_gamma(gamma);
        }
    } else if is(b"high_detail_textures") {
        engine.apply_high_detail_textures(value);
    } else if is(b"mouse_speed") {
        if let Some(w) = window {
            w.with_mouse(|m, _| m.apply_speed_option(value));
        }
    } else if let Some(&(_, record)) = perf_options::MATERIAL_RECORD_OPTIONS
        .iter()
        .find(|(name, _)| is(name))
    {
        engine.apply_material_record_option(record, value);
    }
}

/// The engine's services with the data files of the data root
/// (`GetFileSysPath` and `INI_Reader::open`). The engine's own services
/// answer only the IME's two calls, which go to them.
#[cfg(windows)]
struct DataServices {
    inner: Box<dyn neuron_client::ui::services::UiServices>,
    data: std::path::PathBuf,
}

#[cfg(windows)]
impl neuron_client::ui::services::UiServices for DataServices {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let rel: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = neuron_core::vfs::Host::new(self.data.clone())
            .locate(&rel)
            .ok()
            .flatten()?;
        std::fs::read(found.path).ok()
    }
    fn create_ime_box(
        &mut self,
        owner: neuron_client::ui::tree::NodeId,
    ) -> Option<Box<dyn neuron_client::ui::services::ImeBox>> {
        self.inner.create_ime_box(owner)
    }
    fn clear_ime_focus(&mut self) {
        self.inner.clear_ime_focus();
    }
}

/// The client's end: `ClientAtExitTeardown`'s game side (the current
/// state destroyed, the server shut down, whose `Shutdown` calls the
/// client's, the states' shutdowns and the sounds stopped), then the
/// oracle's files written, with the teardown's records; the engine's
/// teardown follows when it drops.
#[cfg(windows)]
fn finish<'a, I: client::Interface + 'a, C: neuron_core::time::Clock + 'a>(
    states: &mut client_state::ClientStates<client::ClientContext<'a, I, C>>,
    cx: &mut client::ClientContext<'a, I, C>,
    out: &mut impl Write,
) -> io::Result<()> {
    client::client_at_exit_teardown(states, cx);
    let core = &mut cx.core;
    if let Some(run) = core.oracle.as_mut() {
        run.take_draws();
    }
    let iclient = core.iclient_lines();
    let unported = core.unported_lines();
    if let Some(run) = core.oracle.as_ref() {
        run.write(&iclient)?;
        // Port only: the receiver's unported messages and effects.
        let mut text = unported.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        std::fs::write(run.out.join("unported.jsonl"), text)?;
        writeln!(out, "oracle: {} written", run.out.display())?;
    }
    Ok(())
}

/// `BuildLowMachineWarning` and its dialog over this machine's memory (the
/// renderer has no verdict on the card, D534), with the strings of the text
/// catalogs beside the executable (decision T21). Whether the start-up
/// goes on.
#[cfg(windows)]
fn low_machine_warning(perf: &mut perf_options::PerfOptions) -> bool {
    use neuron_client::platform::{machine, window};
    use neuron_core::catalog::TextCatalogs;

    let memory = machine::memory_mib().map(|(total_physical, available_virtual)| {
        machine_warning::MemoryMib {
            total_physical,
            available_virtual,
        }
    });
    let lines = machine_warning::warning_lines(memory, perf.skip_machine_warnings, 0);
    if lines.is_empty() {
        return true;
    }
    let dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default();
    let (catalogs, _) = TextCatalogs::load_client(&dir);
    let mut text = machine_warning::warning_text(&lines, &catalogs);
    if text.is_empty() {
        return true;
    }
    text.extend(machine_warning::text(
        &catalogs,
        machine_warning::IDS_QUESTION,
    ));
    let caption = machine_warning::text(&catalogs, machine_warning::IDS_CAPTION);
    let yes = window::ask_yes_no(None, &caption, &text);
    // The message box has no check box: the flag stays as it was (D534).
    let checked = !perf.skip_machine_warnings;
    machine_warning::answer(yes, checked, &mut perf.skip_machine_warnings)
}
