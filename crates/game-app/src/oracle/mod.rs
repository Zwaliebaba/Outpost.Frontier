//! The port's `+oracle` mode (decision O53 (2), record 0009 point 6): the
//! C++ client's script language and JSON Lines files
//! ([reference-build.md](../../../design/reference-build.md) section 8),
//! written at the same hooks so that CI compares the two clients' files.

pub mod ai;
pub mod audio;
pub mod compare;
pub mod effects;
pub mod engine;
pub mod environment;
pub mod iclient;
pub mod json;
pub mod keymap;
pub mod layout;
pub mod memory;
pub mod port_runs;
pub mod room;
pub mod script;
pub mod tick_log;
pub mod timing;
pub mod trace;
pub mod tree;

use std::cell::RefCell;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use neuron_client::ui::services::HudRecord;
use neuron_client::ui::tree::Ui;

use crate::hud_events::{self, HudEvents};
use crate::keymap as key_map;
use crate::startup_config::DisplayMode;

/// `kOracleWidth`, `kOracleHeight`, `kOracleColorBits`.
pub const DISPLAY: (u32, u32, i32) = (0x400, 0x300, 0x20);

/// The files of one run (`kStreamFiles`), in stream order, without the
/// C++'s `server.jsonl`.
pub const FILES: [&str; 11] = [
    "session.jsonl",
    "tree.jsonl",
    "keymap.jsonl",
    "layout.jsonl",
    "iclient.jsonl",
    "audio.jsonl",
    "effects.jsonl",
    "rand.jsonl",
    "mission.jsonl",
    "ai.jsonl",
    "sources.jsonl",
];

/// One oracle run of the port's client: the script, the output folder and
/// the files' lines (`session.jsonl` and `tree.jsonl` are the script's own;
/// `iclient.jsonl` is the receiver's log).
#[derive(Debug)]
pub struct OracleRun {
    /// The script, `session.jsonl` and `tree.jsonl`.
    pub script: script::OracleScript,
    /// The output folder.
    pub out: PathBuf,
    /// `keymap.jsonl`.
    pub keymap: Vec<String>,
    /// `layout.jsonl`.
    pub layout: Vec<String>,
    /// `audio.jsonl`.
    pub audio: audio::AudioLog,
    /// `sources.jsonl` ([`audio::source_start`]'s lines).
    pub sources: Vec<String>,
    /// `effects.jsonl` (`oracle::effects`' lines).
    pub effects: Vec<String>,
    /// `rand.jsonl`: the thread's `rand` draws ([`Self::take_draws`]).
    pub rand: Vec<String>,
    /// `mission.jsonl`: the in-process server's live mission trace, taken
    /// after each local-server tick ([`crate::session::Session::take_mission_trace`]).
    pub mission: Vec<String>,
    /// Port only (P6.6): the files [`Self::spill`] writes as the run goes;
    /// `None` until its first call, and in runs that never call it.
    pub spill: Option<Spill>,
}

/// The streams [`OracleRun::spill`] writes as the run goes, by their index
/// in [`FILES`]: all but `session.jsonl` and `tree.jsonl`, which stay with
/// the script.
const SPILLED: [usize; 9] = [2, 3, 4, 5, 6, 7, 8, 9, 10];

/// The open files of the spilled streams, in [`SPILLED`] order.
#[derive(Debug)]
pub struct Spill {
    files: Vec<std::io::BufWriter<std::fs::File>>,
    /// The `rand` records already written: the next record's `i` counts on
    /// from them.
    rand_written: usize,
}

impl OracleRun {
    /// `Start(script, out)`: the script read and the output folder made (its
    /// parent must exist); `Err` with the C++'s message otherwise (it then
    /// ends with exit code 3).
    ///
    /// # Errors
    ///
    /// The message `Fail` prints.
    pub fn open(script_path: &str, out: &str) -> Result<Self, String> {
        let text = std::fs::read(script_path).map_err(|_| {
            format!("OutpostFrontier +oracle: cannot read the script: {script_path}")
        })?;
        match std::fs::create_dir(out) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => {
                return Err(format!(
                    "OutpostFrontier +oracle: cannot create the output folder: {out}"
                ));
            }
        }
        let text = String::from_utf8_lossy(&text);
        Ok(Self {
            script: script::OracleScript::start(&text, script_path, out),
            out: PathBuf::from(out.trim_end_matches(['\\', '/'])),
            keymap: Vec::new(),
            layout: Vec::new(),
            audio: audio::AudioLog::new(),
            sources: Vec::new(),
            effects: Vec::new(),
            rand: Vec::new(),
            mission: Vec::new(),
            spill: None,
        })
    }

    /// `OracleForceDisplayMode`: windowed 1024 by 768 at 32 bits, or the
    /// size of the script's `display` line, and the `display` record.
    pub fn force_display(&mut self, mode: &mut DisplayMode) {
        mode.fullscreen = false;
        (mode.width, mode.height) = self.script.display().unwrap_or((DISPLAY.0, DISPLAY.1));
        mode.color_bpp = DISPLAY.2;
        self.script.note_display(
            mode.width.cast_signed(),
            mode.height.cast_signed(),
            mode.color_bpp,
            i32::from(mode.fullscreen),
        );
    }

    /// The thread's `rand` draws since the last call, as `rand.jsonl`'s
    /// `rand` records (frame, rec, i, v, at: the call site, linked: the
    /// generator draws from the shared state). The C++'s records carry
    /// the caller's module, RVA and function instead of `at` and `linked`.
    pub fn take_draws(&mut self) {
        for d in neuron_core::rng::take_draws() {
            let mut j = json::OracleJson::new();
            let written = self.spill.as_ref().map_or(0, |s| s.rand_written);
            let i = u32::try_from(written + self.rand.len() + 1).unwrap_or(u32::MAX);
            j.uint("frame", d.frame)
                .str("rec", "rand")
                .uint("i", i)
                .int("v", d.value)
                .str("at", &format!("{}:{}", d.at.file(), d.at.line()))
                .bool("linked", d.linked);
            self.rand.push(j.finish());
        }
    }

    /// The bytes of the lines the run holds until [`Self::write`] at the
    /// end: the `mem` record's share of the private bytes that is the
    /// oracle's own (P6.6). The IClient log's are the client's
    /// ([`crate::client::ClientCore::iclient_held_bytes`]).
    #[must_use]
    pub fn held_bytes(&self) -> u64 {
        let streams: [&[String]; 11] = [
            self.script.session(),
            self.script.tree(),
            self.script.ai(),
            self.script.scene_dumps(),
            &self.keymap,
            &self.layout,
            &self.audio.lines,
            &self.effects,
            &self.rand,
            &self.mission,
            &self.sources,
        ];
        let bytes: usize = streams.iter().flat_map(|s| s.iter()).map(String::len).sum();
        u64::try_from(bytes).unwrap_or(u64::MAX)
    }

    /// Port only (P6.6): the lines of every stream but the script's own
    /// (`session.jsonl`, `tree.jsonl`) appended to their files and flushed,
    /// then let go, so that a long run holds no more than a frame of them
    /// and a run killed at its limit leaves whole lines; `iclient` is the
    /// IClient log's lines taken since the last call. The first call makes
    /// the files. [`Self::write`] at the end appends what came after the
    /// last call, so each file ends with the same bytes as without spills.
    ///
    /// # Errors
    ///
    /// When a file cannot be made or written.
    pub fn spill(&mut self, iclient: Vec<String>) -> std::io::Result<()> {
        if self.spill.is_none() {
            let files = SPILLED
                .iter()
                .map(|&k| {
                    std::fs::File::create(self.out.join(FILES[k])).map(std::io::BufWriter::new)
                })
                .collect::<std::io::Result<Vec<_>>>()?;
            self.spill = Some(Spill {
                files,
                rand_written: 0,
            });
        }
        let streams: [Vec<String>; SPILLED.len()] = [
            std::mem::take(&mut self.keymap),
            std::mem::take(&mut self.layout),
            iclient,
            std::mem::take(&mut self.audio.lines),
            std::mem::take(&mut self.effects),
            std::mem::take(&mut self.rand),
            std::mem::take(&mut self.mission),
            self.script.take_ai(),
            std::mem::take(&mut self.sources),
        ];
        let spill = self.spill.as_mut().expect("made above");
        spill.rand_written += streams[5].len();
        for (file, lines) in spill.files.iter_mut().zip(&streams) {
            for line in lines {
                file.write_all(line.as_bytes())?;
                file.write_all(b"\n")?;
            }
            file.flush()?;
        }
        Ok(())
    }

    /// The eleven files written, each line ended by `\n`; after
    /// [`Self::spill`], its streams' remaining lines appended to the lines
    /// it wrote.
    ///
    /// # Errors
    ///
    /// When a file cannot be written.
    pub fn write(&self, iclient: &[String]) -> std::io::Result<()> {
        let layout: Vec<String> = self
            .layout
            .iter()
            .chain(self.script.scene_dumps())
            .cloned()
            .collect();
        let streams: [&[String]; 11] = [
            self.script.session(),
            self.script.tree(),
            &self.keymap,
            &layout,
            iclient,
            &self.audio.lines,
            &self.effects,
            &self.rand,
            &self.mission,
            self.script.ai(),
            &self.sources,
        ];
        for (k, (name, lines)) in FILES.iter().zip(streams).enumerate() {
            let path = self.out.join(name);
            let file = if self.spill.is_some() && SPILLED.contains(&k) {
                std::fs::OpenOptions::new().append(true).open(path)?
            } else {
                std::fs::File::create(path)?
            };
            let mut file = std::io::BufWriter::new(file);
            for line in lines {
                file.write_all(line.as_bytes())?;
                file.write_all(b"\n")?;
            }
            file.flush()?;
        }
        Ok(())
    }
}

pub use neuron_client::window::KeyHalf;

/// What the oracle mode needs of the engine beside the interface: the
/// renderer's screenshot and the window's posted keys.
pub trait OracleDevice {
    /// `IRPTexture::PrintScreen(nullptr, name)`: the file's bytes of the
    /// scene the last frame presented; none when the renderer has no scene
    /// or `name` names no format it writes.
    fn screenshot(&mut self, name: &str) -> Option<Vec<u8>>;
    /// `DoKey`'s `PostMessageA(g_client.window, WM_KEYDOWN / WM_KEYUP, vk,
    /// ...)`, those of `half`: false when a post failed (or there is no
    /// window).
    fn post_key(&mut self, vk: u32, half: KeyHalf) -> bool;
    /// `SetClientSoftwareCursor(x, y)` on the window's mouse (`DoClickAt`):
    /// the software cursor the frame draws and later motion starts from.
    /// False when there is no window to reach (the default).
    fn set_software_cursor(&mut self, _x: i32, _y: i32) -> bool {
        false
    }
    /// `GetClientSoftwareCursor`'s x and y on the window's mouse; none when
    /// there is no window to read (the default).
    fn software_cursor(&mut self) -> Option<(i32, i32)> {
        None
    }
    /// `f` on the engine's particle system and sounds, for what a script
    /// line makes the client serve (the HUD's fire); none without an
    /// engine.
    fn with_fx(&mut self, f: &mut dyn FnMut(&mut dyn crate::fx_host::FxHost)) {
        f(&mut crate::fx_host::no_fx());
    }
    /// The engine's `GetInstancePosition` and `GetInstanceOrientation` of
    /// `instance` (row-major); none without an engine (the default).
    fn instance_pose(
        &mut self,
        _instance: neuron_core::scene::InstanceId,
    ) -> Option<([f32; 3], [f32; 9])> {
        None
    }
}

/// The device of a client without an engine or a window: no scene to
/// read, no window to post to.
pub struct NoDevice;

impl OracleDevice for NoDevice {
    fn screenshot(&mut self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn post_key(&mut self, _: u32, _: KeyHalf) -> bool {
        false
    }
}

/// The variable that gives an `+oracle` run a user folder of its own, so
/// that two clients play on one machine as two players (Gate G6.2; the
/// port's only).
pub const USER_DIR_VARIABLE: &str = "OUTPOST_ORACLE_USER_DIR";

/// The `+oracle` run's own user folder; `None` without the oracle mode or
/// the variable.
#[must_use]
pub fn user_dir() -> Option<std::path::PathBuf> {
    std::env::args_os()
        .any(|a| a.eq_ignore_ascii_case("+oracle"))
        .then(|| std::env::var_os(USER_DIR_VARIABLE))
        .flatten()
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from)
}

/// The variable that names the folder where two `+oracle` clients meet
/// (the script's `meet` line; Gate G6.2, the port's only).
pub const MEET_DIR_VARIABLE: &str = "OUTPOST_ORACLE_MEET_DIR";

/// This client's mark at `label` in the folder `dir`, and how many clients
/// have left theirs there.
fn meet_in(dir: &Path, label: &str) -> std::io::Result<usize> {
    let mark = dir.join(format!("{label}@{}", std::process::id()));
    if !mark.exists() {
        std::fs::write(&mark, b"")?;
    }
    let start = format!("{label}@");
    let names = std::fs::read_dir(dir)?.filter_map(Result::ok);
    Ok(names
        .filter(|e| e.file_name().to_string_lossy().starts_with(&start))
        .count())
}

/// The client's answers to the script for one frame: the tree of its
/// interface, its screenshot, clicks on it, the key map's commands and the
/// posted keys; the pending state it takes.
pub struct ClientHost<'a> {
    /// The renderer's screenshot and the window's keys.
    pub device: &'a mut dyn OracleDevice,
    /// The output folder the screenshots go to.
    pub out: &'a Path,
    /// The engine's interface (the `Win3D` registry), when it has one.
    pub ui: Option<&'a mut Ui>,
    /// The state the script asked for (`state`, or 1 at its end).
    pub pending_state: &'a mut Option<u32>,
    /// `G_KeyMap`.
    pub keymap: &'a key_map::KeyMap,
    /// The HUD command dispatcher's registry.
    pub events: &'a RefCell<HudEvents>,
    /// The `fire` command's distance, for the space state's next update.
    pub fire: &'a mut Option<crate::weapons_fx::FireAim>,
    /// The `rock` command's distance, for the same update.
    pub rock: &'a mut Option<u32>,
    /// `G_bNnScreenUp`, for the `cmdgates` record.
    pub nn_screen_up: bool,
    /// `IsClientLocationInTransition()`, for the `cmdgates` record.
    pub in_transition: bool,
    /// `IsClientServerTickPaused()` (the pause depth above zero, in any
    /// mode), for the `cmdgates` record.
    /// Kept by the client as the requests a line's handlers make are
    /// served: a command's gates read it after its dispatch.
    pub server_tick_paused: std::rc::Rc<std::cell::Cell<bool>>,
    /// The gates the last `command` left.
    pub gates: Option<script::CmdGates>,
    /// The Gf ship's instance on its pad (`GfObjectShip`), for the
    /// `roomview` record.
    pub room_ship: Option<neuron_core::scene::InstanceId>,
    /// The client's server of the windows' requests (decision O70): what a
    /// line's click or row made a window ask is served before the next
    /// line, and a command's after each handler, as the reference's window
    /// made the call inside the line's.
    pub serve: Option<&'a mut crate::client::ServeFx<'a>>,
    /// The `roomview` command's state, taken before the frame's lines.
    pub room_view: Option<script::RoomView>,
    /// The `objview` command's objects, taken before the frame's lines
    /// when one is upcoming.
    pub obj_views: Vec<script::ObjView>,
    /// The `contactview` command's ships, taken before the frame's lines
    /// when one is upcoming.
    pub contact_views: Vec<script::ContactView>,
    /// The `contactview` command's contact list entries, taken with the
    /// ships.
    pub contact_entries: Vec<script::ContactEntryView>,
    /// `layout.jsonl`, for the `charpos` records, and the frame they carry.
    pub layout: Option<&'a mut Vec<String>>,
    pub frame: u32,
    /// `GetPlayerShipId()`, for `shipview player` (PT81).
    pub player_ship: Option<u32>,
    /// The first other player's ship, for `select player`.
    pub other_player: Option<u32>,
    /// How far the player's ship is from a `waitnear` line's object, taken
    /// before the frame's lines.
    pub distance: Option<f64>,
    /// The client has the player's ship (`GetPlayerObjRW`): not once it is
    /// destroyed.
    pub player_flies: bool,
    /// The frame's seconds as the client's clock measured them.
    pub frame_seconds: f64,
    /// Set by a `realtime` line, for the client's clock.
    pub realtime: &'a mut bool,
}

impl ClientHost<'_> {
    /// The windows' requests served (none without a server or interface),
    /// then the line's answer.
    fn served<T>(&mut self, answer: T) -> T {
        if let (Some(ui), Some(serve)) = (self.ui.as_deref_mut(), self.serve.as_deref_mut()) {
            self.device.with_fx(&mut |fx| {
                ui.drain_requests(&mut |ui, request| serve(ui, Some(&mut *fx), request));
            });
        }
        answer
    }

    /// `DoCommand(nickname)`: the command's id from its nickname; the event
    /// record filled from its first active binding, else its first
    /// binding; `HudDispatchCommand(id, 1)` on key down if its state has
    /// `keydown` (a command the key map lacks has only that) and again on
    /// key up if it has `keyup`. The note gives the id, whether the binding
    /// was active, the key, its modifiers and each dispatch's answer (-1
    /// for none).
    fn do_command(&mut self, line: &str) -> Result<String, String> {
        // PT81: `down` or `up` after the nickname keeps only that half, so a
        // held key (the throttle's 0x43) can span frames.
        let (nickname, half) = script::first_word(line);
        let (only_down, only_up) = (half == "down", half == "up");
        if !half.is_empty() && !only_down && !only_up {
            return Err("usage: command <USER_NICKNAME> [down|up]".into());
        }
        let id = key_map::nickname_id(nickname.as_bytes());
        if id == 0 {
            return Err("unknown nickname".into());
        }
        let mask = self
            .keymap
            .find_by_id(id)
            .map_or(key_map::STATE_KEY_DOWN, |i| self.keymap.commands[i].state);
        let active = self.keymap.active_binding(id);
        let binding = active
            .or_else(|| self.keymap.binding(id, 0))
            .unwrap_or_default();
        let events = self.events;
        let mut ui = self.ui.as_deref_mut();
        let mut serve = self.serve.as_deref_mut();
        let device = &mut *self.device;
        let mut dispatch = |message: u32, down: bool| -> i32 {
            events.borrow_mut().record = HudRecord {
                key: binding.virtual_key.cast_unsigned(),
                modifiers: binding.modifiers,
                message,
                wparam: binding.virtual_key.cast_unsigned(),
                down,
                ..HudRecord::default()
            };
            let taken = ui
                .as_deref_mut()
                .is_some_and(|ui| match serve.as_deref_mut() {
                    None => hud_events::dispatch(ui, events, id, 1),
                    Some(serve) => {
                        let mut taken = false;
                        device.with_fx(&mut |fx| {
                            let mut each = |ui: &mut Ui, request: Box<dyn std::any::Any>| {
                                serve(ui, Some(&mut *fx), request);
                            };
                            taken =
                                hud_events::dispatch_serving(ui, events, id, 1, Some(&mut each));
                        });
                        taken
                    }
                });
            i32::from(taken)
        };
        let down = if mask & key_map::STATE_KEY_DOWN != 0 && !only_up {
            dispatch(hud_events::WM_KEYDOWN, true)
        } else {
            -1
        };
        let up = if mask & key_map::STATE_KEY_UP != 0 && !only_down {
            dispatch(hud_events::WM_KEYUP, false)
        } else {
            -1
        };
        self.gates = Some(self.cmd_gates(id));
        Ok(format!(
            "id={id} active={} vk={} mods={} down={down} up={up}",
            i32::from(active.is_some()),
            binding.virtual_key,
            binding.modifiers,
        ))
    }
}

impl ClientHost<'_> {
    /// `DoCommand`'s gates after its dispatches. The pause is
    /// `IsClientServerTickPaused` (the depth above zero, in any mode) as
    /// the requests the dispatches made leave it (a window the command
    /// opened, as `NN_Exit`'s `NnModalPauseGame`), and the pick blocking is
    /// `HudIsMousePickBlocked` over the NeuroNet bar's gates, which the
    /// client sets before the script (blocked without a bar). Without an
    /// interface: no cursor, no pause, blocked, no focus.
    fn cmd_gates(&mut self, id: u32) -> script::CmdGates {
        let focus = self.events.borrow().input_focus().is_some();
        let (cursor, paused, pick_blocked, navmap_requested) = match self.ui.as_deref_mut() {
            Some(ui) => {
                let bar = ui.find_by_name(crate::neuronet::main_button::CLASS);
                (
                    i32::from(ui.cursor_drawn),
                    self.server_tick_paused.get(),
                    crate::neuronet::main_button::mouse_pick_blocked(ui, bar),
                    crate::neuronet::main_button::gates(ui, bar).navmap_requested,
                )
            }
            None => (0, false, true, false),
        };
        script::CmdGates {
            id,
            nn_screen: self.nn_screen_up,
            cursor,
            paused,
            transition: self.in_transition,
            pick_blocked,
            focus,
            navmap_requested,
        }
    }
}

impl script::OracleHost for ClientHost<'_> {
    /// The record's state; without a script's `PlayerShip` compound the
    /// ship's pose is the Gf ship's instance on its pad (`WriteRoomView`
    /// reads `GfObjectShip()`'s engine instance whenever there is one).
    fn room_view(&mut self) -> Option<script::RoomView> {
        let mut view = self.room_view.clone()?;
        if view.ship.is_none()
            && let Some(instance) = self.room_ship
        {
            view.ship = self.device.instance_pose(instance);
        }
        Some(view)
    }
    fn obj_views(&mut self) -> Vec<script::ObjView> {
        self.obj_views.clone()
    }
    fn contact_views(&mut self) -> Vec<script::ContactView> {
        self.contact_views.clone()
    }
    fn contact_entries(&mut self) -> Vec<script::ContactEntryView> {
        self.contact_entries.clone()
    }
    /// `TakeShot`: `PrintScreen` into `<out>\\<name>`; false when the
    /// renderer made no file or it could not be written.
    fn take_shot(&mut self, name: &str) -> bool {
        self.device
            .screenshot(name)
            .is_some_and(|bytes| std::fs::write(self.out.join(name), bytes).is_ok())
    }
    fn tree(&mut self, dump: u32) -> tree::TreeDump {
        self.ui
            .as_deref()
            .map(|ui| tree::dump_nodes(ui, dump))
            .unwrap_or_default()
    }
    fn cursor(&mut self) -> Option<(i32, i32)> {
        self.device.software_cursor()
    }
    /// The interface's cursor and the window's software cursor, as
    /// `clickat` sets them: the interface's is the one mouse flight reads
    /// (`FlightFrame::cursor`), which only a move event would otherwise
    /// update.
    fn set_cursor(&mut self, x: i32, y: i32) -> Result<String, String> {
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.cursor = (x, y);
        }
        if self.device.set_software_cursor(x, y) {
            Ok(format!("cursor={x},{y}"))
        } else {
            Err("no window".into())
        }
    }
    fn player_ship_id(&mut self) -> Option<u32> {
        self.player_ship
    }
    fn command(&mut self, nickname: &str) -> Result<String, String> {
        self.do_command(nickname)
    }
    /// `DoKey(line)`: a virtual key from 1 to 0xff, its key down and key up,
    /// or only the half named after it, posted to the window ("posted",
    /// else "post failed").
    fn key(&mut self, line: &str) -> Result<String, String> {
        let (arg, half) = line.split_once(' ').unwrap_or((line, ""));
        let half = match half.trim() {
            "" => KeyHalf::Both,
            "down" => KeyHalf::Down,
            "up" => KeyHalf::Up,
            _ => return Err("usage: key <virtual key> [down|up]".into()),
        };
        let vk = script::parse_unsigned(arg)
            .filter(|vk| (1..=0xff).contains(vk))
            .ok_or("bad virtual key")?;
        if self.device.post_key(vk, half) {
            Ok("posted".into())
        } else {
            Err("post failed".into())
        }
    }
    fn prompt_modal(&mut self) -> bool {
        self.ui
            .as_deref()
            .is_some_and(crate::neuronet::prompt::modal_running)
    }
    fn after_line(&mut self) {
        if let Some(ui) = self.ui.as_deref_mut() {
            crate::neuronet::prompt::close_answered(ui);
        }
    }
    fn click(&mut self, spec: &str) -> Result<String, String> {
        let answer = match self.ui.as_deref_mut() {
            Some(ui) => tree::click(ui, spec),
            None => Err("not found".into()),
        };
        self.served(answer)
    }
    /// `DoClickAt(spec)`: the cursor reaches both the interface and the
    /// window's software cursor, so the drawn cursor stays where it was put.
    fn click_at(&mut self, spec: &str) -> Result<String, String> {
        let device = &mut *self.device;
        let answer = match self.ui.as_deref_mut() {
            Some(ui) => tree::click_at(ui, spec, &mut |(x, y)| {
                device.set_software_cursor(x, y);
            }),
            None => Err("not found".into()),
        };
        self.served(answer)
    }
    /// `DoClickChar(key)`: the software cursor put on the hotspot's
    /// centre, then the button-down; the note gives whether a hotspot took
    /// it.
    /// `clickchar script:<text>` finds the room's first character whose
    /// idle script contains the text and adds the key it found to the note.
    fn click_char(&mut self, rest: &str) -> Result<String, String> {
        const USAGE: &str = "usage: clickchar <key> | clickchar script:<text>";
        let rest = rest.trim();
        let hotspots = std::rc::Rc::clone(&self.events.borrow().hotspots);
        if let Some(text) = rest.strip_prefix("script:") {
            let text = text.trim();
            if text.is_empty() {
                return Err(USAGE.into());
            }
            let ((x, y), hit, key) = hotspots
                .borrow_mut()
                .click_character_by_script(text.as_bytes())
                .ok_or("not found")?;
            self.device.set_software_cursor(x, y);
            return Ok(format!("hit={} key={key}", u8::from(hit)));
        }
        let key = script::parse_unsigned(rest).ok_or(USAGE)?;
        let ((x, y), hit) = hotspots
            .borrow_mut()
            .click_character(key)
            .ok_or("not found")?;
        self.device.set_software_cursor(x, y);
        Ok(format!("hit={}", u8::from(hit)))
    }
    fn char_pos(&mut self) -> Result<String, String> {
        let hotspots = std::rc::Rc::clone(&self.events.borrow().hotspots);
        let tracker = hotspots.borrow();
        let room = tracker.current_room;
        let mut count = 0;
        for h in tracker.hotspots.iter().filter(|h| h.room == room) {
            count += 1;
            if let Some(layout) = self.layout.as_deref_mut() {
                layout.push(room::char_pos_line(self.frame, room, h));
            }
        }
        Ok(format!("chars={count}"))
    }
    fn row(&mut self, rest: &str) -> Result<String, String> {
        let answer = match self.ui.as_deref_mut() {
            Some(ui) => tree::row(ui, rest),
            None => Err("not found".into()),
        };
        self.served(answer)
    }
    fn set_pending_state(&mut self, id: u32) {
        *self.pending_state = Some(id);
    }
    fn realtime(&mut self) {
        *self.realtime = true;
    }
    fn frame_seconds(&mut self) -> f64 {
        self.frame_seconds
    }
    fn shown(&mut self, target: &str) -> bool {
        self.ui.as_deref().is_some_and(|ui| tree::shown(ui, target))
    }
    fn distance(&mut self) -> Option<f64> {
        self.distance
    }
    fn meet(&mut self, label: &str) -> Option<usize> {
        let dir = std::env::var_os(MEET_DIR_VARIABLE)?;
        meet_in(Path::new(&dir), label).ok()
    }
    fn take_cmd_gates(&mut self) -> Option<script::CmdGates> {
        self.gates.take()
    }
    /// `#<id>` names the object by its id (a mission's spawned ship has
    /// no nickname id), as `ParseUnsigned` reads it.
    /// The id goes to the contact list's pending selection, which the
    /// HUD's `apply_commands` turns into `SetTargetWithGuns` after the
    /// frame's dispatch, as it does a clicked row's. Without the contact
    /// list (no flight HUD) the command is not sent, as `SpaceSendCommand`
    /// without the camera controller.
    fn select(&mut self, nickname: &str) -> Result<String, String> {
        let id = match nickname.strip_prefix('#') {
            Some(digits) => script::parse_unsigned(digits).ok_or("bad id")?,
            // The port's only (Gate G6.2).
            None if nickname == "player" => self.other_player.ok_or("no other player")?,
            None => neuron_core::id::create_id(nickname.as_bytes()),
        };
        let list = self.ui.as_deref_mut().and_then(|ui| {
            let node = ui.find_by_name(crate::hud::contact_list::NAME)?;
            ui.widget_mut::<crate::hud::contact_list::HudContactList>(node)
        });
        let Some(list) = list else {
            return Err("no controller".into());
        };
        list.pending_select = Some(id);
        Ok(format!("id={id}"))
    }
    /// The distance (1000 when none is given) handed to the space state,
    /// which fires at the start of its update in this frame, before the
    /// frame's simulation (the C++ fires at once, from the script). Without
    /// the player's ship (it is destroyed) the line is refused. `target`,
    /// the port's only, is the player's target.
    fn fire(&mut self, arg: &str) -> Result<String, String> {
        use crate::weapons_fx::FireAim;
        let aim = match arg {
            "" => FireAim::Ahead(1000),
            "target" => FireAim::Target,
            _ => FireAim::Ahead(script::parse_unsigned(arg).ok_or("bad distance")?),
        };
        if !self.player_flies {
            return Err("no player ship".into());
        }
        *self.fire = Some(aim);
        Ok(String::new())
    }
    /// The distance (80 when none is given) handed to the space state,
    /// which moves the rock where it fires, before the shot. Refused as
    /// [`Self::fire`] is.
    fn rock(&mut self, arg: &str) -> Result<String, String> {
        let distance = if arg.is_empty() {
            80
        } else {
            script::parse_unsigned(arg).ok_or("bad distance")?
        };
        if !self.player_flies {
            return Err("no player ship".into());
        }
        *self.rock = Some(distance);
        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use script::OracleHost as _;

    /// A run in a fresh folder under the system's temporary one.
    fn run_in(name: &str) -> OracleRun {
        let dir = std::env::temp_dir().join(format!("outpost-spill-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the folder");
        let script = dir.join("script.txt");
        std::fs::write(&script, "quit\n").expect("the script");
        let out = dir.join("out");
        OracleRun::open(
            script.to_str().expect("a path"),
            out.to_str().expect("a path"),
        )
        .expect("the run")
    }

    /// One frame's lines in every spilled stream, and two `rand` draws.
    fn frame_lines(run: &mut OracleRun, frame: u32, rng: &mut neuron_core::rng::CrtRand) {
        neuron_core::rng::set_draw_frame(frame);
        let _ = (rng.rand(), rng.rand());
        run.take_draws();
        run.keymap
            .push(format!("{{\"frame\":{frame},\"rec\":\"key\"}}"));
        run.layout
            .push(format!("{{\"frame\":{frame},\"rec\":\"playerpose\"}}"));
        run.layout.push(format!(
            "{{\"frame\":{frame},\"rec\":\"playerpose\",\"n\":2}}"
        ));
        run.audio
            .lines
            .push(format!("{{\"frame\":{frame},\"rec\":\"snd\"}}"));
        run.sources
            .push(format!("{{\"frame\":{frame},\"rec\":\"srcstart\"}}"));
        run.effects
            .push(format!("{{\"frame\":{frame},\"rec\":\"fx\"}}"));
        run.mission
            .push(format!("{{\"frame\":{frame},\"rec\":\"mission\"}}"));
    }

    /// The files' text but `session.jsonl`'s, whose start record names
    /// the run's own folder.
    fn files(run: &OracleRun) -> Vec<(String, String)> {
        FILES[1..]
            .iter()
            .map(|name| {
                let text = std::fs::read_to_string(run.out.join(name)).expect("the file");
                ((*name).to_owned(), text)
            })
            .collect()
    }

    #[test]
    fn spilled_streams_end_as_the_unspilled_write_them() {
        neuron_core::rng::log_draws(true);
        let (mut whole, mut spilled) = (run_in("whole"), run_in("spilled"));
        let (mut a, mut b) = (
            neuron_core::rng::CrtRand::default(),
            neuron_core::rng::CrtRand::default(),
        );
        let mut iclient = Vec::new();
        for frame in 1..=5 {
            frame_lines(&mut whole, frame, &mut a);
            frame_lines(&mut spilled, frame, &mut b);
            let line = format!("{{\"frame\":{frame},\"seq\":{frame}}}");
            iclient.push(line.clone());
            // Spilled after frames 1 to 3: the last two frames' lines are
            // still held when the run writes.
            if frame <= 3 {
                spilled.spill(vec![line]).expect("spilled");
                let own: usize = [spilled.script.session(), spilled.script.tree()]
                    .iter()
                    .flat_map(|s| s.iter())
                    .map(String::len)
                    .sum();
                assert_eq!(
                    spilled.held_bytes(),
                    own as u64,
                    "only the script's own lines held after a spill"
                );
            }
        }
        neuron_core::rng::log_draws(false);
        assert_eq!(spilled.rand.len(), 4, "frames 4 and 5's draws");
        assert!(spilled.rand[0].contains("\"i\":7,"), "{}", spilled.rand[0]);
        whole.write(&iclient).expect("written");
        spilled.write(&iclient[3..]).expect("written");
        assert_eq!(files(&spilled), files(&whole));
        let rand = files(&whole)[6].1.clone();
        assert_eq!(rand.lines().count(), 10);
        assert!(
            rand.lines().last().is_some_and(|l| l.contains("\"i\":10,")),
            "{rand}"
        );
    }

    /// A device that gives `bytes` as every screenshot (none without) and
    /// answers `posted` to every key, recording the keys.
    struct FakeDevice {
        bytes: Option<Vec<u8>>,
        posted: bool,
        keys: Vec<(u32, KeyHalf)>,
    }

    impl OracleDevice for FakeDevice {
        fn screenshot(&mut self, _: &str) -> Option<Vec<u8>> {
            self.bytes.clone()
        }
        fn post_key(&mut self, vk: u32, half: KeyHalf) -> bool {
            self.keys.push((vk, half));
            self.posted
        }
    }

    fn with_host<R>(
        device: &mut dyn OracleDevice,
        out: &Path,
        f: impl FnOnce(&mut ClientHost<'_>) -> R,
    ) -> R {
        with_ui_host(device, out, None, f)
    }

    fn with_ui_host<R>(
        device: &mut dyn OracleDevice,
        out: &Path,
        ui: Option<&mut Ui>,
        f: impl FnOnce(&mut ClientHost<'_>) -> R,
    ) -> R {
        let keymap = key_map::KeyMap::default();
        let events = RefCell::new(HudEvents::default());
        let (mut pending, mut fire, mut rock) = (None, None, None);
        f(&mut ClientHost {
            device,
            out,
            ui,
            pending_state: &mut pending,
            keymap: &keymap,
            events: &events,
            fire: &mut fire,
            rock: &mut rock,
            nn_screen_up: false,
            in_transition: false,
            server_tick_paused: std::rc::Rc::default(),
            gates: None,
            room_ship: None,
            serve: None,
            room_view: None,
            obj_views: Vec::new(),
            contact_views: Vec::new(),
            contact_entries: Vec::new(),
            layout: None,
            frame: 0,
            player_ship: None,
            other_player: None,
            distance: None,
            player_flies: false,
            frame_seconds: script::FRAME_SECONDS,
            realtime: &mut false,
        })
    }

    /// `DoRock` and `DoFire` refuse without the player's ship, after a bad
    /// distance.
    #[test]
    fn a_rock_and_a_shot_need_the_players_ship() {
        let out = std::env::temp_dir();
        with_host(&mut NoDevice, &out, |h| {
            assert_eq!(h.rock("80"), Err("no player ship".into()));
            assert_eq!(h.fire("80"), Err("no player ship".into()));
            assert_eq!(h.fire("near"), Err("bad distance".into()));
            assert_eq!((*h.rock, *h.fire), (None, None));
            h.player_flies = true;
            assert_eq!(h.rock(""), Ok(String::new()));
            assert_eq!(h.fire("90"), Ok(String::new()));
            assert_eq!(
                (*h.rock, *h.fire),
                (Some(80), Some(crate::weapons_fx::FireAim::Ahead(90)))
            );
        });
    }

    /// A device whose engine holds one instance with a known pose.
    struct PoseDevice;

    impl OracleDevice for PoseDevice {
        fn screenshot(&mut self, _: &str) -> Option<Vec<u8>> {
            None
        }
        fn post_key(&mut self, _: u32, _: KeyHalf) -> bool {
            false
        }
        fn instance_pose(
            &mut self,
            instance: neuron_core::scene::InstanceId,
        ) -> Option<([f32; 3], [f32; 9])> {
            (instance.index() == 7)
                .then_some(([57.44, 4.24, -62.57], [1., 0., 0., 0., 1., 0., 0., 0., 1.]))
        }
    }

    #[test]
    fn the_fire_line_names_a_distance_or_the_target() {
        use crate::weapons_fx::FireAim;
        with_host(&mut PoseDevice, &std::env::temp_dir(), |host| {
            host.player_flies = true;
            for (arg, aim) in [
                ("", FireAim::Ahead(1000)),
                ("110", FireAim::Ahead(110)),
                ("target", FireAim::Target),
            ] {
                assert_eq!(script::OracleHost::fire(host, arg), Ok(String::new()));
                assert_eq!(host.fire.take(), Some(aim));
            }
            assert!(script::OracleHost::fire(host, "far").is_err());
            assert_eq!(*host.fire, None);
        });
    }

    #[test]
    fn the_room_view_takes_the_pad_ships_pose_without_a_script_compound() {
        let out = std::env::temp_dir();
        let mut device = PoseDevice;
        let pad = neuron_core::scene::InstanceId::from_index(7);
        with_host(&mut device, &out, |host| {
            // Outside a base: no record state, the pad ship is not read.
            host.room_ship = Some(pad);
            assert_eq!(script::OracleHost::room_view(host), None);
            // In a base with no script compound: the pad ship's pose.
            host.room_view = Some(script::RoomView {
                slot: -1,
                ..script::RoomView::default()
            });
            let view = script::OracleHost::room_view(host).unwrap();
            assert_eq!(view.slot, -1);
            assert_eq!(view.ship.unwrap().0, [57.44, 4.24, -62.57]);
            // A script's compound pose is kept.
            let compound = ([1.0, 2.0, 3.0], [0.0; 9]);
            host.room_view = Some(script::RoomView {
                slot: 0,
                camera: None,
                ship: Some(compound),
                clocks: Vec::new(),
            });
            assert_eq!(
                script::OracleHost::room_view(host).unwrap().ship,
                Some(compound)
            );
        });
    }

    /// `DoSelect`: the nickname's id becomes the contact list's pending
    /// selection, which the HUD applies as a clicked row's; without the
    /// contact list the command is not sent.
    #[test]
    fn select_hands_the_nicknames_id_to_the_contact_list() {
        use crate::hud::contact_list;
        let out = std::env::temp_dir();
        let answer = with_host(&mut NoDevice, &out, |h| h.select("he01_Trade_Lane_Ring_34"));
        assert_eq!(answer, Err("no controller".to_string()));
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let item = contact_list::create(&mut neuron_core::ini::IniReader::new(), &mut ui)
            .expect("the contact list");
        let window = item.window().unwrap();
        let id = neuron_core::id::create_id(b"he01_Trade_Lane_Ring_34");
        let answer = with_ui_host(&mut NoDevice, &out, Some(&mut ui), |h| {
            h.select("he01_Trade_Lane_Ring_34")
        });
        assert_eq!(answer, Ok(format!("id={id}")));
        assert_eq!(contact_list::take_selection(&mut ui, window), Some(id));
        // `player` is another player's ship, when there is one.
        let answer = with_ui_host(&mut NoDevice, &out, Some(&mut ui), |h| {
            let nobody = h.select("player");
            h.other_player = Some(8);
            (nobody, h.select("player"))
        });
        assert_eq!(answer.0, Err("no other player".to_string()));
        assert_eq!(answer.1, Ok("id=8".to_string()));
        assert_eq!(contact_list::take_selection(&mut ui, window), Some(8));
        // `#<id>` names an id directly; a bad one is refused.
        let answer = with_ui_host(&mut NoDevice, &out, Some(&mut ui), |h| h.select("#13"));
        assert_eq!(answer, Ok("id=13".to_string()));
        assert_eq!(contact_list::take_selection(&mut ui, window), Some(13));
        let answer = with_ui_host(&mut NoDevice, &out, Some(&mut ui), |h| h.select("#x"));
        assert_eq!(answer, Err("bad id".to_string()));
    }

    /// PT81: `cursor` moves the interface's cursor, which mouse flight
    /// reads, even when no window takes the software cursor.
    #[test]
    fn the_cursor_command_moves_the_interfaces_cursor() {
        let out = std::env::temp_dir();
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let answer = with_ui_host(&mut NoDevice, &out, Some(&mut ui), |h| {
            h.set_cursor(358, 307)
        });
        assert_eq!(answer, Err("no window".to_string()));
        assert_eq!(ui.cursor, (358, 307));
    }

    #[test]
    fn a_shot_is_the_devices_file_in_the_output_folder() {
        let out = std::env::temp_dir().join(format!("oracle-shot-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let name = "shot_0001_menu-1.bmp";
        let mut device = FakeDevice {
            bytes: Some(b"BM-scene".to_vec()),
            posted: true,
            keys: Vec::new(),
        };
        assert!(with_host(&mut device, &out, |h| h.take_shot(name)));
        assert_eq!(std::fs::read(out.join(name)).unwrap(), b"BM-scene");
        // No scene (a recording backend, no engine): no file, and the
        // script records the shot's name as "".
        assert!(!with_host(&mut NoDevice, &out, |h| h.take_shot("shot_0002_x.bmp")));
        assert!(!out.join("shot_0002_x.bmp").exists());
        // An output folder that cannot take the file.
        let missing = out.join("missing");
        assert!(!with_host(&mut device, &missing, |h| h.take_shot(name)));
        std::fs::remove_dir_all(&out).unwrap();
    }

    #[test]
    fn key_posts_a_virtual_key_and_notes_as_the_cpp_does() {
        let out = std::env::temp_dir();
        let mut device = FakeDevice {
            bytes: None,
            posted: true,
            keys: Vec::new(),
        };
        assert_eq!(
            with_host(&mut device, &out, |h| h.key("27")),
            Ok("posted".into())
        );
        assert_eq!(
            with_host(&mut device, &out, |h| h.key("0x70")),
            Ok("posted".into())
        );
        // A half alone (P6.3), for a key held over frames.
        for line in ["0x57 down", "87 up"] {
            assert_eq!(
                with_host(&mut device, &out, |h| h.key(line)),
                Ok("posted".into())
            );
        }
        assert_eq!(
            with_host(&mut device, &out, |h| h.key("87 held")),
            Err("usage: key <virtual key> [down|up]".into())
        );
        assert_eq!(
            device.keys,
            [
                (27, KeyHalf::Both),
                (0x70, KeyHalf::Both),
                (0x57, KeyHalf::Down),
                (0x57, KeyHalf::Up)
            ]
        );
        for bad in ["", "0", "256", "x", "-1"] {
            assert_eq!(
                with_host(&mut device, &out, |h| h.key(bad)),
                Err("bad virtual key".into()),
                "{bad:?}"
            );
        }
        assert_eq!(device.keys.len(), 4, "a bad key posts nothing");
        device.posted = false;
        assert_eq!(
            with_host(&mut device, &out, |h| h.key("13")),
            Err("post failed".into())
        );
        assert_eq!(
            with_host(&mut NoDevice, &out, |h| h.key("13")),
            Err("post failed".into())
        );
    }
}
