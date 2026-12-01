//! The intro configuration (`dataconfig_progress.cpp`, decision F18 "Copy
//! the C++"): `LoadClientIniData`'s `[Data] intro` key and
//! `LoadIntroConfigFromIni`, which reads `intro.ini`'s `[Images]` into
//! [`IntroConfigState`] (`FIntroConfigState`, `GetIntroConfigState`).
//!
//! The key's value is resolved against the data root
//! (`GetFileSysPath(path, value, NeuronRuntime::Data)`), and
//! `LoadIntroConfigFromIni` resolves its argument against the data root a
//! second time before it opens the file. With the shipped relative
//! `data path= .\data` the opened path is `.\data\.\data\interface\intro.ini`,
//! which does not exist: the open fails and the state keeps its start-up
//! values (scripts drawn, no logo, pick 0: `Intro1_Base`) and no `rand` is
//! drawn. This is CI's configuration and the judged reference. With an
//! absolute data path the second resolution keeps the first's path, the
//! file is read, the logo name is set and one `rand()` picks the intro
//! base, from the client thread's CRT state after `OracleSeedRandom`.

use neuron_core::hash::c_str;
use neuron_core::ini::IniReader;
use neuron_core::rng::CrtRand;
use neuron_core::vfs::path::{JOIN_CHARS, get_file_sys_path};
use neuron_core::vfs::{DosFileSystem, FileSystem, FsDesc, Host};

/// The capacity `CopyBoundedString` is given for each string field: at
/// most 0x3f characters are kept.
pub const FIELD_CHARS: usize = 0x40;

/// The logo name a successful parse stores.
pub const LOGO: &[u8] = b"FRONT_OutpostFrontierlogo.tga";

/// The intro bases `IntroFocus::Init` enters by pick (0, 1, 2).
pub const INTRO_BASES: [&str; 3] = ["Intro1_Base", "Intro2_Base", "Intro3_Base"];

/// `FIntroPathString`: one string field; its length is the text's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IntroPathString(pub Vec<u8>);

impl IntroPathString {
    /// `CopyBoundedString(text, 0x40, value)`: the value up to its first
    /// NUL, cut to 0x3f bytes.
    fn store(&mut self, value: &[u8]) {
        let value = c_str(value);
        self.0 = value[..value.len().min(FIELD_CHARS - 1)].to_vec();
    }

    /// The text.
    #[must_use]
    pub fn text(&self) -> &[u8] {
        &self.0
    }
}

/// `FIntroConfigState` (`dataconfig_progress.h`): `intro.ini`'s `[Images]`
/// keys, the logo and the intro base's pick. `ScreenType`, `ScreenExit`,
/// `ScreenReset` and `Screen1`..`Screen4` are stored and never read in the
/// reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntroConfigState {
    /// `TgaPath`.
    pub tga_path: IntroPathString,
    /// `ScreenType`.
    pub screen_type: IntroPathString,
    /// `ScreenExit`.
    pub screen_exit: IntroPathString,
    /// `ScreenReset`.
    pub screen_reset: IntroPathString,
    /// `Screen1`..`Screen4`.
    pub screen: [IntroPathString; 4],
    /// The logo (`Nav.LogoImage.Load`): set by a successful parse.
    pub logo: IntroPathString,
    /// `IntroBasePick`: `(rand() * 3) / 0x8000` after a successful parse.
    pub intro_base_pick: i32,
    /// `bDrawScripts`: 1 in the PE image; only the key rewrites it.
    pub draw_scripts: bool,
}

impl Default for IntroConfigState {
    /// The static initializers: every string empty, pick 0, scripts drawn.
    fn default() -> Self {
        Self {
            tga_path: IntroPathString::default(),
            screen_type: IntroPathString::default(),
            screen_exit: IntroPathString::default(),
            screen_reset: IntroPathString::default(),
            screen: Default::default(),
            logo: IntroPathString::default(),
            intro_base_pick: 0,
            draw_scripts: true,
        }
    }
}

impl IntroConfigState {
    /// `IntroFocus::Init`'s base nickname: pick 1 is `Intro2_Base`, 2 is
    /// `Intro3_Base`, anything else `Intro1_Base`.
    #[must_use]
    pub fn intro_base(&self) -> &'static str {
        match self.intro_base_pick {
            1 => INTRO_BASES[1],
            2 => INTRO_BASES[2],
            _ => INTRO_BASES[0],
        }
    }
}

/// The open `LoadIntroConfigFromIni` made: the path after its second
/// resolution and whether the file opened (the oracle's `introcfg`
/// record).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntroConfigOpen {
    /// The path opened.
    pub path: Vec<u8>,
    /// Whether `INI_Reader::open` succeeded.
    pub opened: bool,
}

/// `NeuronRuntime::OpenData(data_path)` and the root its `GetFileSysPath`
/// gives through 0x104 characters (`CallIfsGetRootPath`): `.\data` for the
/// shipped data path. `None` when the DOS file system was not made
/// (`NeuronRuntime::Data` null), as for a missing folder.
#[must_use]
pub fn data_root(host: &Host, data_path: &[u8]) -> Option<Vec<u8>> {
    DosFileSystem::open(host, &FsDesc::read(data_path))
        .ok()
        .map(|fs| fs.file_sys_path(JOIN_CHARS))
}

/// `LoadIntroConfigFromIni(intro_ini_path)`: the path resolved against the
/// data root once more and opened (`open` gives the file's bytes, `None`
/// when it does not open; an empty file does not open either). A failed
/// open returns at once. Otherwise every `[Images]` section's keys are
/// stored (a key the file does not carry keeps its value: no reset), the
/// logo name is set and one `rand()` picks the intro base.
pub fn load_intro_config_from_ini(
    state: &mut IntroConfigState,
    intro_ini_path: &[u8],
    data_root: Option<&[u8]>,
    open: &mut dyn FnMut(&[u8]) -> Option<Vec<u8>>,
    rand: &mut CrtRand,
) -> IntroConfigOpen {
    let path = get_file_sys_path(Some(intro_ini_path), data_root);
    let mut reader = IniReader::new();
    let opened = open(&path).is_some_and(|contents| reader.open(&path, contents));
    if !opened {
        return IntroConfigOpen { path, opened };
    }
    while reader.read_header() {
        if !reader.is_header(b"Images") {
            continue;
        }
        while reader.read_value() {
            let field = if reader.is_value(b"TgaPath") {
                &mut state.tga_path
            } else if reader.is_value(b"ScreenType") {
                &mut state.screen_type
            } else if reader.is_value(b"ScreenExit") {
                &mut state.screen_exit
            } else if reader.is_value(b"ScreenReset") {
                &mut state.screen_reset
            } else if reader.is_value(b"Screen1") {
                &mut state.screen[0]
            } else if reader.is_value(b"Screen2") {
                &mut state.screen[1]
            } else if reader.is_value(b"Screen3") {
                &mut state.screen[2]
            } else if reader.is_value(b"Screen4") {
                &mut state.screen[3]
            } else {
                if reader.is_value(b"bDrawScripts") {
                    state.draw_scripts = reader.value_bool(0);
                }
                // Any other key: `log_link("unknown ini parameter")`, which
                // the reference compiled out.
                continue;
            };
            field.store(&reader.value_string());
        }
    }
    state.logo.store(LOGO);
    // `(rand() * 3) >> 15`: 0, 1 or 2.
    state.intro_base_pick = (rand.rand() * 3) / 0x8000;
    IntroConfigOpen { path, opened }
}

/// `LoadClientIniData`'s `intro` keys: every `[Data]` section's `intro`
/// values of the client INI, in file order.
#[must_use]
pub fn intro_values(client_ini: &[u8]) -> Vec<Vec<u8>> {
    let mut reader = IniReader::new();
    let mut out = Vec::new();
    if !reader.open_memory(client_ini) {
        return out;
    }
    while reader.read_header() {
        if !reader.is_header(b"Data") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"intro") {
                out.push(c_str(&reader.value_string()).to_vec());
            }
        }
    }
    out
}

/// `LoadClientIniData`'s `intro` keys loaded in order: each value resolved
/// against the data root (`GetFileSysPath(path, value,
/// NeuronRuntime::Data)`) and handed to [`load_intro_config_from_ini`];
/// `note` hears each open (the oracle's `introcfg` record).
pub fn load_client_intro_config(
    state: &mut IntroConfigState,
    client_ini: Option<&[u8]>,
    data_root: Option<&[u8]>,
    open: &mut dyn FnMut(&[u8]) -> Option<Vec<u8>>,
    rand: &mut CrtRand,
    note: &mut dyn FnMut(&IntroConfigOpen),
) {
    let Some(client_ini) = client_ini else {
        return;
    };
    for value in intro_values(client_ini) {
        let intro_path = get_file_sys_path(Some(&value), data_root);
        let done = load_intro_config_from_ini(state, &intro_path, data_root, open, rand);
        note(&done);
    }
}

/// `INI_Reader::open`'s file read for a path the C++ opens with
/// `CreateFileA` from the working directory: `host` stands for that
/// directory.
#[must_use]
pub fn host_open(host: &Host) -> impl FnMut(&[u8]) -> Option<Vec<u8>> + '_ {
    move |path| host.read_file(path).ok().map(|file| file.data)
}

#[cfg(test)]
mod tests;
