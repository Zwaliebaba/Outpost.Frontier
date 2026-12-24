//! The client's performance options (`Client/perf_options.cpp`; work
//! package P4.1): the 36 named float options of `PerfOptions.ini` in the
//! per-user folder, the file's `[Display]` mode, and the low-machine
//! warning's skip flag.
//!
//! `LoadPerfOptions` trusts a file only when its `[PerfVersion]` is 5 or
//! more, every known option it lists is not negative, and it lists exactly
//! as many known options as its `[PerfCount]` claims; then the options
//! whose value changed are applied. The `[Display]` block fills the
//! caller's mode whatever the verdict. `SavePerfOptions` writes the version,
//! the skip flag, the count, every option applied at least once and the
//! display mode the device took.
//!
//! The C++ applies an option through a callback per option, most of them
//! into the game's objects and the renderer's settings (P5). Here
//! [`PerfOptions::apply_changed`] records each option's applied value and
//! returns the options it applied, for the caller to act on: the mouse
//! speed and `high_detail_textures` (the renderer's material records,
//! texture slot and pipeline state) at startup, the scene's options at
//! space entry.
//!
//! Where each option of the C++'s table takes effect in the port (the audit
//! of 2026-12-04; "start-up" is `game-app`'s engine start, "entry" the space
//! state's entry):
//!
//! | option | C++ apply | port |
//! |---|---|---|
//! | `mouse_speed` | the mouse's speed | applied at start-up and on change |
//! | `gamma_ramp` | `G_RenderGamma`, `RenderMgrApplyGamma` | applied at start-up and on change |
//! | `DitherControl` | `G_bRenderDither`, read for a 16-bit back buffer only | not applicable: the port's back buffer is 32-bit (dithering off, D455) |
//! | `MipFilterControlCallback` | `G_RenderMipFilter = 1` whatever the value | equivalent: the frame sets stage 0's mip filter to 1 |
//! | `TurnSensitivity` | the player's ship's manager (`set_turn_sensitivity`), when there is one | applied on change, to the player's ship's manager; a saved value also at each launch (PT81, D1442) |
//! | `generic_effect_perf` | `G_GenericEffectPerf = 1 - value` | applied at entry and on change (the effects' walk) |
//! | `Nebula`, `Asteroids` | the fields' detail | applied at entry and on change (the fields' next build) |
//! | `SunEffect` | the suns' effect quality | applied at entry and on change |
//! | `space_dust_detail` | `G_SpaceDustDetail` | applied at entry and on change |
//! | `star_sphere` | the star sphere's detail | applied at entry and on change |
//! | `AtmosphereMaterialConfig`, `HUDAnimConfig` | material global records 1 and 4 | applied at start-up and on change |
//! | `level_of_detail` | the archetypes' LOD ranges | applied at entry and on change |
//! | `use_environment_maps` | `G_Slots[0]`, the environment maps of the ships' and rooms' objects | read at each draw ([`PerfOptions::envmap_slot`]) |
//! | `high_detail_textures` | material records 0 and 2, texture slot 4, pipeline state 4 | applied at start-up and on change |
//! | `sound_max_dist_scale`, `sound_level_of_detail`, `USE_3D_SOUNDS`, `audio_*`, `max_submitted_sounds` | the sound code | applied through [`PerfOptions::sound`] |
//! | `rtc_performance` | `RtcSlider::set_slider` | applied |
//! | `general_graphics`, `advanced_graphics`, `default_graphics` | the preferences' graphics rows | read by `nn_preferences` |
//! | `skip_transition_scripts` | the scene sequences' skip latch | applied ([`PerfOptions::skip_transition_latch`]) |
//! | `enable_tooltips`, `enable_rollover` | the tooltips | read by the client's services |
//! | `cockpit`, `USE_DYNAMIC_COMM_HEAD` | the cockpit view, the comm portrait | read by the client |
//! | `DIFFICULTY_SCALE` | `G_Slots[6]`, the login's `ReqDifficultyScale` and the preferences' | read by the preferences and the single-player login ([`PerfOptions::difficulty_slot`]) |
//! | `autohide_maneuver_bar` | `G_bAutohideManeuverBar`; the bar's `Draw` reads the option itself | read by the maneuver bar (`hud::maneuvers`) |
//!
//! The single-player login asks the server for the applied
//! `DIFFICULTY_SCALE`, as the C++ does (its 0 under `+G` has no port): 1
//! ("Normal") from a new install's first session on, and 0 with a current
//! file that lacks the option.
//!
//! "On change" is the options screen's `SetPerfOptionValue`: the client
//! queues each option whose applied value moved, which the main loop
//! applies on the engine and the window and the space state's next update
//! on its scene (`ClientServiceState::perf_applies`).
//! `InitializeEngine`'s first-run seed (`NnPreferences::SeedGraphicsDefaults`:
//! `optlist.ini`'s defaults and the machine's graphics score,
//! [`machine_graphics_level`]) runs when the file is not current
//! (`crate::nn_preferences::PreferencesState::seed_graphics_defaults`).

use neuron_core::ini::IniReader;
use neuron_core::msvcrt::format_g;
use neuron_core::num::trunc_to_i32;

/// The file's name in the per-user folder.
pub const FILE_NAME: &str = "PerfOptions.ini";

/// The version `SavePerfOptions` writes and `LoadPerfOptions` requires.
pub const VERSION: f64 = 5.0;

/// The number of options.
pub const OPTION_COUNT: usize = 36;

/// `ApplyGammaRampOption(value)`: below 0 (or NaN) nothing; else the
/// display gamma `G_RenderGamma` = `value + 1`, which `RenderMgrApplyGamma`
/// hands the renderer.
#[must_use]
pub fn gamma_of_option(value: f32) -> Option<f32> {
    (value >= 0.0).then(|| (f64::from(value) + 1.0) as f32)
}

/// The options' names and the text IDs of their menu names, in the C++'s
/// registration order (the order of applying and saving).
pub const OPTIONS: [(&[u8], u32); OPTION_COUNT] = [
    (b"mouse_speed", 0x5dd),
    (b"gamma_ramp", 0x534),
    (b"DitherControl", 0x67f),
    (b"MipFilterControlCallback", 0),
    (b"TurnSensitivity", 0x614),
    (b"generic_effect_perf", 0x5cb),
    (b"Nebula", 0x57d),
    (b"SunEffect", 0x5ca),
    (b"Asteroids", 0x57c),
    (b"space_dust_detail", 0x57a),
    (b"star_sphere", 0x57b),
    (b"AtmosphereMaterialConfig", 0x5c9),
    (b"HUDAnimConfig", 0x65e),
    (b"level_of_detail", 0x5d5),
    (b"use_environment_maps", 0x657),
    (b"high_detail_textures", 0x658),
    (b"sound_max_dist_scale", 0x77a),
    (b"sound_level_of_detail", 0x77b),
    (b"USE_3D_SOUNDS", 0x77e),
    (b"audio_music", 0x539),
    (b"audio_ambient", 0x584),
    (b"audio_sfx", 0x538),
    (b"audio_interface", 0x583),
    (b"audio_voice", 0x581),
    (b"rtc_performance", 0x656),
    (b"general_graphics", 0),
    (b"advanced_graphics", 0),
    (b"default_graphics", 0),
    (b"skip_transition_scripts", 0x5d7),
    (b"enable_tooltips", 0x578),
    (b"enable_rollover", 0x579),
    (b"cockpit", 0x5da),
    (b"USE_DYNAMIC_COMM_HEAD", 0x631),
    (b"DIFFICULTY_SCALE", 0x57f),
    (b"autohide_maneuver_bar", 0x613),
    (b"max_submitted_sounds", 0x687),
];

/// One option's state: the value last read or set, and the value last
/// applied (-1 until it is applied, as the C++ marks "never").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerfOption {
    pub value: f32,
    pub applied: f32,
    /// The value is the player's: read from a current PerfOptions.ini, or
    /// set since (the port's own field, for PT81's Turn Sensitivity).
    pub saved: bool,
}

impl Default for PerfOption {
    fn default() -> Self {
        PerfOption {
            value: 0.0,
            applied: -1.0,
            saved: false,
        }
    }
}

/// The `[Display]` block: the part of the display mode the file keeps
/// (`FPerfDisplaySettings`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerfDisplay {
    pub width: i32,
    pub height: i32,
    pub color_bpp: i32,
    pub depth_bpp: i32,
}

/// The options' registry and the low-machine warning's flag.
#[derive(Clone, Debug, PartialEq)]
pub struct PerfOptions {
    pub options: [PerfOption; OPTION_COUNT],
    /// `SkipMachineWarnings`.
    pub skip_machine_warnings: bool,
}

impl Default for PerfOptions {
    fn default() -> Self {
        PerfOptions {
            options: [PerfOption::default(); OPTION_COUNT],
            skip_machine_warnings: false,
        }
    }
}

/// `ftol` of a `float`: the double the INI reader returns is stored to a
/// float, then truncated.
#[allow(clippy::cast_possible_truncation)]
fn ftol_float(value: f64) -> i32 {
    trunc_to_i32(f64::from(value as f32))
}

/// What the perf options' sound applies left (`ApplyAudioSfx` and the
/// other volumes, `ApplySoundMaxDistScale`, `ApplySoundLevelOfDetail`,
/// `ApplyUse3dSounds`, `ApplyMaxSubmittedSounds`): `None` for an option
/// never applied, whose reader keeps its first-run value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerfSound {
    /// The `audio_*` volumes (0..1) in `set_category_volume`'s order:
    /// sfx, interface, music, ambient, voice.
    pub volumes: [Option<f32>; 5],
    /// Perf slot 2.
    pub max_distance_scale: Option<f32>,
    /// `SetClientSoundLod(floor(2 * (1 - v)))`.
    pub lod: Option<i32>,
    /// Perf slot 4.
    pub use_3d_sounds: Option<f32>,
    /// `G_MaxSubmittedSounds`: `v * 100 + 0.5` truncated, the product and
    /// sum at extended precision.
    pub max_submitted_sounds: Option<i32>,
}

impl PerfOptions {
    /// `FindPerfOption`: the first option named exactly `name`.
    #[must_use]
    pub fn find(name: &[u8]) -> Option<usize> {
        OPTIONS.iter().position(|(n, _)| *n == name)
    }

    /// `FindPerfOptionByIds`: the first option with the menu text `ids`
    /// (0 finds the first option without one).
    #[must_use]
    pub fn find_by_ids(ids: u32) -> Option<usize> {
        OPTIONS.iter().position(|&(_, i)| i == ids)
    }

    /// The applied value of the option `name`.
    #[must_use]
    pub fn applied(&self, name: &[u8]) -> Option<f32> {
        Self::find(name).map(|i| self.options[i].applied)
    }

    /// The applied value of `name`, `None` while it was never applied
    /// (the registry's -1).
    fn applied_set(&self, name: &[u8]) -> Option<f32> {
        self.applied(name)
            .filter(|v| v.to_bits() != (-1.0f32).to_bits())
    }

    /// The sound code's values as the options' applies set them.
    #[must_use]
    pub fn sound(&self) -> PerfSound {
        let volume = |name: &[u8]| self.applied_set(name);
        PerfSound {
            volumes: [
                volume(b"audio_sfx"),
                volume(b"audio_interface"),
                volume(b"audio_music"),
                volume(b"audio_ambient"),
                volume(b"audio_voice"),
            ],
            max_distance_scale: self.applied_set(b"sound_max_dist_scale"),
            lod: self
                .applied_set(b"sound_level_of_detail")
                .map(|v| trunc_to_i32((2.0 * (1.0 - f64::from(v))).floor())),
            use_3d_sounds: self.applied_set(b"USE_3D_SOUNDS"),
            max_submitted_sounds: self
                .applied_set(b"max_submitted_sounds")
                .map(|v| trunc_to_i32(f64::from(v) * 100.0 + 0.5)),
        }
    }

    /// `GfScriptSequenceSkipLatch` (`gf_script_object.cpp:45-62`): set
    /// when `skip_transition_scripts` was applied with a value not at
    /// least 0.5 (NaN included); clear before it is applied.
    #[must_use]
    pub fn skip_transition_latch(&self) -> bool {
        self.applied(b"skip_transition_scripts")
            .is_some_and(|v| v.to_bits() != (-1.0f32).to_bits() && !(v >= 0.5 && !v.is_nan()))
    }

    /// The setters' inlined write (`SetPerfOptionValue`): option `index`
    /// takes `value`, and is applied when its applied value differs (an
    /// unordered comparison applies); whether it was applied.
    pub fn set_value(&mut self, index: usize, value: f32) -> bool {
        let option = &mut self.options[index];
        option.value = value;
        option.saved = true;
        #[allow(clippy::float_cmp)]
        if option.applied == option.value {
            return false;
        }
        option.applied = option.value;
        true
    }

    /// `GetPerfOptionSlot(0)`: what `ApplyUseEnvironmentMaps` last stored,
    /// the applied `use_environment_maps` when above 0 and the device
    /// answers its environment-map ability (8) — the port's renderer
    /// does, as a Direct3D 12 device — else 0; 0 before it was ever
    /// applied.
    #[must_use]
    pub fn envmap_slot(&self) -> f32 {
        let applied = Self::find(b"use_environment_maps").map_or(-1.0, |i| self.options[i].applied);
        if applied > 0.0 { applied } else { 0.0 }
    }

    /// `GetPerfOptionSlot(6)`: the difficulty scale `DIFFICULTY_SCALE`'s
    /// apply last stored, 0 before it was ever applied.
    #[must_use]
    pub fn difficulty_slot(&self) -> f32 {
        let applied = Self::find(b"DIFFICULTY_SCALE").map_or(-1.0, |i| self.options[i].applied);
        #[allow(clippy::float_cmp)]
        if applied == -1.0 { 0.0 } else { applied }
    }

    /// `ApplyChangedPerfOptions`: every option whose value differs from
    /// its applied value is applied, in registry order; returns them.
    pub fn apply_changed(&mut self) -> Vec<usize> {
        let mut applied = Vec::new();
        for (index, option) in self.options.iter_mut().enumerate() {
            #[allow(clippy::float_cmp)]
            if option.applied == option.value {
                continue;
            }
            option.applied = option.value;
            applied.push(index);
        }
        applied
    }

    /// `LoadPerfOptions` over the file's contents (`None` when it cannot
    /// be read). `display` takes the `[Display]` block when given. Returns
    /// the options applied when the file is current, `None` otherwise.
    pub fn load(
        &mut self,
        contents: Option<Vec<u8>>,
        mut display: Option<&mut PerfDisplay>,
    ) -> Option<Vec<usize>> {
        let mut reader = IniReader::new();
        if !contents.is_some_and(|c| reader.open(FILE_NAME.as_bytes(), c)) {
            return None;
        }
        let mut ok = false;
        let mut version_ok = false;
        let mut expected = 0;
        let mut parsed = 0;
        let mut read: Vec<usize> = Vec::new();
        if reader.read_header() {
            loop {
                if reader.is_header(b"PerfVersion") {
                    if reader.read_value() {
                        loop {
                            if reader.is_value(b"version") {
                                ok = reader.value_float(0) >= VERSION;
                            } else if reader.is_value(b"SkipMachineWarnings") {
                                self.skip_machine_warnings = reader.value_bool(0);
                            }
                            if !reader.read_value() {
                                break;
                            }
                        }
                        // The verdict is kept and restored after every
                        // accepted option.
                        version_ok = ok;
                    }
                } else if reader.is_header(b"PerfCount") {
                    if reader.read_value() {
                        loop {
                            if reader.is_value(b"count") {
                                expected = ftol_float(reader.value_float(0));
                            }
                            if !reader.read_value() {
                                break;
                            }
                        }
                    }
                } else if reader.is_header(b"PerfOptions") {
                    // "perfoptions out of date -- reverting to defaults".
                    if !ok {
                        break;
                    }
                    if reader.read_value() {
                        loop {
                            if !ok {
                                break;
                            }
                            if let Some(index) = Self::find(&reader.name()) {
                                #[allow(clippy::cast_possible_truncation)]
                                let value = reader.value_float(0) as f32;
                                parsed += 1;
                                if value >= 0.0 {
                                    self.options[index].value = value;
                                    read.push(index);
                                    ok = version_ok;
                                } else {
                                    ok = false;
                                    version_ok = false;
                                }
                            }
                            if !reader.read_value() {
                                break;
                            }
                        }
                    }
                } else if reader.is_header(b"Display")
                    && let Some(display) = display.as_deref_mut()
                    && reader.read_value()
                {
                    loop {
                        if reader.is_value(b"size") {
                            display.width = reader.value_int(0);
                            display.height = reader.value_int(1);
                        } else if reader.is_value(b"color_bpp") {
                            display.color_bpp = reader.value_int(0);
                        } else if reader.is_value(b"depth_bpp") {
                            display.depth_bpp = reader.value_int(0);
                        }
                        if !reader.read_value() {
                            break;
                        }
                    }
                }
                if !reader.read_header() {
                    break;
                }
            }
            // Trusted only when it lists exactly as many known options as
            // it claims.
            if parsed != expected {
                ok = false;
            }
        }
        reader.close();
        if ok {
            for index in read {
                self.options[index].saved = true;
            }
        }
        ok.then(|| self.apply_changed())
    }

    /// PT81 (owner, 2026-12-16; a deliberate divergence): the player's
    /// saved Turn Sensitivity, which the port applies to the player's ship
    /// at its launch; none when the option is not the player's (a
    /// PerfOptions.ini without it, as the oracle's stub, keeps the
    /// reference's default factor).
    #[must_use]
    pub fn saved_turn_sensitivity(&self) -> Option<f32> {
        let option = &self.options[Self::find(b"TurnSensitivity")?];
        (option.saved && option.applied >= 0.0).then_some(option.applied)
    }

    /// `SavePerfOptions`: the file's text, with the C++'s text-mode line
    /// ends (`\r\n`).
    #[must_use]
    pub fn save(&self, display: &PerfDisplay) -> Vec<u8> {
        let mut text = String::new();
        text.push_str(&format!(
            "[PerfVersion]\nversion={}\n",
            format_g(VERSION, 6)
        ));
        text.push_str(&format!(
            "SkipMachineWarnings={}\n\n",
            if self.skip_machine_warnings {
                "TRUE"
            } else {
                "FALSE"
            }
        ));
        #[allow(clippy::cast_precision_loss)]
        let count = OPTION_COUNT as f64;
        text.push_str(&format!("[PerfCount]\ncount={}\n\n", format_g(count, 6)));
        text.push_str("[PerfOptions]\n");
        let mut bytes = text.into_bytes();
        for ((name, _), option) in OPTIONS.iter().zip(&self.options) {
            // Only options applied at least once.
            if option.applied >= 0.0 {
                bytes.extend_from_slice(name);
                bytes
                    .extend_from_slice(format!(" = {:.2}\n", f64::from(option.applied)).as_bytes());
            }
        }
        bytes.extend_from_slice(
            format!(
                "\n[Display]\nsize= {}, {}\ncolor_bpp= {}\ndepth_bpp= {}\n",
                display.width, display.height, display.color_bpp, display.depth_bpp
            )
            .as_bytes(),
        );
        let mut out = Vec::with_capacity(bytes.len() + 32);
        for b in bytes {
            if b == b'\n' {
                out.push(b'\r');
            }
            out.push(b);
        }
        out
    }
}

/// `ApplyGenericEffectPerf`: `1 - value`, evaluated in `f64` and stored
/// to a float (`G_GenericEffectPerf`).
#[must_use]
pub fn generic_effect_perf(value: f32) -> f32 {
    (1.0 - f64::from(value)) as f32
}

/// The options whose apply is `ApplyMaterialRecordOption(record, value)`
/// (the material library's global record set to whether the option is
/// above 0.999): `AtmosphereMaterialConfig` (record 1, the atmospheres)
/// and `HUDAnimConfig` (record 4).
pub const MATERIAL_RECORD_OPTIONS: [(&[u8], u32); 2] =
    [(b"AtmosphereMaterialConfig", 1), (b"HUDAnimConfig", 4)];

/// The machine speed the first-run seed scores with (`Timing::GetMachineSpeed`):
/// above the score's 1000 MHz threshold, unmeasured (`TestClockSpeed`
/// samples the CPU's time-stamp counter; D533).
pub const SEED_MACHINE_SPEED_MHZ: i32 = 1001;

/// `ProbeMachineGraphicsLevel`: the machine's graphics score in
/// `[0.25, 1]`, the lesser of the device's and the CPU's. A device without
/// hardware transform and lighting (`transform`, `QueryDeviceAbility(4)`,
/// 0) scores 0.75, or 0.5 under about 17 MiB of video memory
/// (`video_memory`, `QueryDeviceAbility(3)`); the CPU scores 1 above
/// 1000 MHz (`machine_speed`, `Timing::GetMachineSpeed`), else 0.75 (0.6
/// without hardware transform and lighting), 0.6 under 800 MHz and 0.25
/// under 700.
#[must_use]
pub fn machine_graphics_level(transform: u32, video_memory: u32, machine_speed: i32) -> f32 {
    let mut gfx = 1.0_f32;
    if transform == 0 {
        gfx = 0.75;
        if video_memory & 0xfff0_0000 < 0x0110_0000 {
            gfx = 0.5;
        }
    }
    let cpu = if machine_speed > 1000 {
        1.0
    } else if machine_speed < 700 {
        0.25
    } else if machine_speed < 800 || transform == 0 {
        0.6
    } else {
        0.75
    };
    if gfx < cpu { gfx } else { cpu }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PT43: the client-oracle job's file (version 5, no options) is
    /// current, and its load applies every option at 0, `high_detail_textures`
    /// among them, which the start-up hands the renderer (the 128-texel cap).
    #[test]
    fn the_oracle_jobs_file_applies_high_detail_textures_at_0() {
        let mut perf = PerfOptions::default();
        let applied = perf
            .load(
                Some(b"[PerfVersion]\nversion=5\nSkipMachineWarnings=TRUE\n".to_vec()),
                None,
            )
            .expect("the file is current");
        let index = PerfOptions::find(b"high_detail_textures").expect("the option");
        assert!(applied.contains(&index));
        assert_eq!(perf.options[index].applied, 0.0);
        assert!(perf.skip_machine_warnings);
    }

    /// PT81 (D1442): only a Turn Sensitivity the player saved is applied at
    /// the launch. The oracle's stub has none, so its runs keep the
    /// reference's default; a file that lists it, or an Options change,
    /// makes it the player's.
    #[test]
    fn only_a_saved_turn_sensitivity_is_the_players() {
        let mut stub = PerfOptions::default();
        stub.load(
            Some(b"[PerfVersion]\nversion=5\nSkipMachineWarnings=TRUE\n".to_vec()),
            None,
        )
        .expect("the stub is current");
        assert_eq!(stub.saved_turn_sensitivity(), None);
        let index = PerfOptions::find(b"TurnSensitivity").expect("the option");
        assert!(stub.set_value(index, 0.25));
        assert_eq!(stub.saved_turn_sensitivity(), Some(0.25));

        let mut saved = PerfOptions::default();
        let mut text = format!(
            "[PerfVersion]\nversion={VERSION}\n[PerfCount]\ncount={}\n[PerfOptions]\n",
            OPTIONS.len()
        );
        for (name, _) in OPTIONS {
            text.push_str(&format!("{} = 0.00\n", String::from_utf8_lossy(name)));
        }
        saved.load(Some(text.into_bytes()), None).expect("current");
        assert_eq!(saved.saved_turn_sensitivity(), Some(0.0));
    }

    #[test]
    fn generic_effect_perf_is_one_minus_the_option() {
        assert_eq!(generic_effect_perf(0.0), 1.0);
        assert_eq!(generic_effect_perf(1.0), 0.0);
        assert_eq!(generic_effect_perf(0.3), (1.0 - f64::from(0.3f32)) as f32);
    }

    #[test]
    fn the_machine_score_is_the_lesser_of_the_device_and_the_cpu() {
        // Hardware transform and lighting: the CPU decides.
        assert!((machine_graphics_level(1, 0, 2000) - 1.0).abs() < f32::EPSILON);
        assert!((machine_graphics_level(1, 0, 1000) - 0.75).abs() < f32::EPSILON);
        assert!((machine_graphics_level(1, 0, 799) - 0.6).abs() < f32::EPSILON);
        assert!((machine_graphics_level(1, 0, 699) - 0.25).abs() < f32::EPSILON);
        // Without it: 0.75, or 0.5 under about 17 MiB, against a CPU of 0.6
        // up to 1000 MHz.
        assert!((machine_graphics_level(0, 32 << 20, 2000) - 0.75).abs() < f32::EPSILON);
        assert!((machine_graphics_level(0, 16 << 20, 2000) - 0.5).abs() < f32::EPSILON);
        assert!((machine_graphics_level(0, 32 << 20, 900) - 0.6).abs() < f32::EPSILON);
    }

    /// The owner's file (every sound option at 1.00) gives the C++ values:
    /// the volumes at 1, level of detail 0, 3D sounds on, a distance scale
    /// of 1 and a cap of 100 submitted sounds; lower values map as the
    /// reference's applies do; an option never applied is `None`.
    #[test]
    fn the_sound_options_apply_as_the_reference() {
        let mut options = PerfOptions::default();
        assert_eq!(options.sound(), PerfSound::default(), "never applied");
        let set = |options: &mut PerfOptions, name: &[u8], v: f32| {
            let i = PerfOptions::find(name).expect("an option");
            options.options[i].value = v;
        };
        for name in [
            &b"sound_max_dist_scale"[..],
            b"sound_level_of_detail",
            b"USE_3D_SOUNDS",
            b"audio_music",
            b"audio_ambient",
            b"audio_sfx",
            b"audio_interface",
            b"audio_voice",
            b"max_submitted_sounds",
        ] {
            set(&mut options, name, 1.0);
        }
        options.apply_changed();
        assert_eq!(
            options.sound(),
            PerfSound {
                volumes: [Some(1.0); 5],
                max_distance_scale: Some(1.0),
                lod: Some(0),
                use_3d_sounds: Some(1.0),
                max_submitted_sounds: Some(100),
            }
        );
        set(&mut options, b"sound_level_of_detail", 0.5);
        set(&mut options, b"max_submitted_sounds", 0.32);
        set(&mut options, b"audio_voice", 0.25);
        set(&mut options, b"audio_music", 0.0);
        options.apply_changed();
        let sound = options.sound();
        assert_eq!(sound.lod, Some(1));
        assert_eq!(sound.max_submitted_sounds, Some(32));
        assert_eq!(sound.volumes[4], Some(0.25), "voice is the fifth");
        assert_eq!(sound.volumes[2], Some(0.0), "music is the third");
        set(&mut options, b"sound_level_of_detail", 0.0);
        options.apply_changed();
        assert_eq!(options.sound().lod, Some(2));
    }

    #[test]
    fn the_skip_latch_is_set_by_an_applied_value_below_a_half() {
        let mut options = PerfOptions::default();
        assert!(!options.skip_transition_latch(), "never applied");
        // The defaults applied at the start: 0 sets the latch.
        options.apply_changed();
        assert!(options.skip_transition_latch());
        let at = PerfOptions::find(b"skip_transition_scripts").unwrap();
        options.options[at].value = 1.0;
        options.apply_changed();
        assert!(!options.skip_transition_latch());
        options.options[at].value = f32::NAN;
        options.apply_changed();
        assert!(options.skip_transition_latch());
    }

    /// `ApplyUseEnvironmentMaps`: the applied value in slot 0 when above
    /// 0, else 0 (never applied: 0).
    #[test]
    fn the_envmap_slot_holds_the_option_above_0() {
        let mut options = PerfOptions::default();
        assert_eq!(options.envmap_slot(), 0.0);
        let at = PerfOptions::find(b"use_environment_maps").unwrap();
        for (value, slot) in [(1.0, 1.0), (0.5, 0.5), (0.0, 0.0)] {
            options.options[at].value = value;
            options.apply_changed();
            assert_eq!(options.envmap_slot(), slot, "{value}");
        }
    }

    #[test]
    fn a_saved_file_loads_back() {
        let mut options = PerfOptions::default();
        for (i, o) in options.options.iter_mut().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            {
                o.value = i as f32 / 8.0;
            }
        }
        options.skip_machine_warnings = true;
        assert_eq!(options.apply_changed().len(), OPTION_COUNT);
        let display = PerfDisplay {
            width: 1280,
            height: 960,
            color_bpp: 32,
            depth_bpp: 24,
        };
        let text = options.save(&display);
        let mut back = PerfOptions::default();
        let mut mode = PerfDisplay {
            width: 0,
            height: 0,
            color_bpp: -1,
            depth_bpp: -1,
        };
        let applied = back.load(Some(text), Some(&mut mode)).unwrap();
        // Index 0 holds 0.0 and was applied (from -1); all others too.
        assert_eq!(applied.len(), OPTION_COUNT);
        assert_eq!(mode, display);
        assert!(back.skip_machine_warnings);
        // Two decimals: 0.125 is written as 0.12.
        assert_eq!(back.applied(b"TurnSensitivity"), Some(0.5));
        assert_eq!(back.applied(b"DitherControl"), Some(0.25));
        assert_eq!(back.applied(b"MipFilterControlCallback"), Some(0.38));
        assert_eq!(PerfOptions::find_by_ids(0), Some(3));
    }

    /// A current `PerfOptions.ini` applies its `DIFFICULTY_SCALE` at load
    /// (`LoadPerfOptions`' `ApplyChangedPerfOptions`), so the login asks
    /// the server for the saved value (`GetPerfOptionSlot(6)`); the
    /// first-run seed runs only without a current file.
    #[test]
    fn a_saved_difficulty_scale_is_applied_at_load() {
        let mut saved = PerfOptions::default();
        let at = PerfOptions::find(b"DIFFICULTY_SCALE").unwrap();
        for o in &mut saved.options {
            o.value = 0.0;
        }
        saved.options[at].value = 1.0;
        saved.apply_changed();
        let display = PerfDisplay {
            width: 1024,
            height: 768,
            color_bpp: 32,
            depth_bpp: 24,
        };
        let mut back = PerfOptions::default();
        assert_eq!(back.difficulty_slot(), 0.0);
        let applied = back.load(Some(saved.save(&display)), None).unwrap();
        assert!(applied.contains(&at));
        assert_eq!(back.difficulty_slot(), 1.0);
    }

    #[test]
    fn a_file_without_the_options_is_not_current_but_keeps_its_mode() {
        let options = PerfOptions::default();
        let display = PerfDisplay {
            width: 1024,
            height: 768,
            color_bpp: 32,
            depth_bpp: 24,
        };
        let text = options.save(&display);
        assert!(
            String::from_utf8_lossy(&text)
                .contains("[PerfOptions]\r\n\r\n[Display]\r\nsize= 1024, 768\r\n")
        );
        let mut back = PerfOptions::default();
        let mut mode = PerfDisplay {
            width: 0,
            height: 0,
            color_bpp: -1,
            depth_bpp: -1,
        };
        assert!(back.load(Some(text), Some(&mut mode)).is_none());
        assert_eq!(mode, display);
        assert!(back.load(None, Some(&mut mode)).is_none());
    }
}
