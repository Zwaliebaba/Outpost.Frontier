//! `cargo xtask check-imports <exe>...`: the legacy scan of the built
//! executables (P6.7, so that Gate G7's P7.2 only confirms it).
//!
//! Each file's import table and delay-load import table are read, and every
//! imported library and function is checked against the platform APIs the
//! port replaced. The list is `AGENTS.md`'s banned set ("Direct3D 8/9,
//! D3DX, DirectDraw, DirectPlay, DirectSound, DirectInput, DirectShow, ACM,
//! winmm timers, GDI text") and `design/migration-plan.md`'s P7.2, as the
//! conductor set it on 2026-12-18:
//!
//! - any import of `d3d8`, `d3d9`, `d3dx*`, `ddraw`, `dplayx`, `dpnet`,
//!   `dpnhpast`, `dsound`, `dinput`, `dinput8`, `quartz`, `msacm32`,
//!   `msvfw32` or `mfc*` fails, by name or by ordinal;
//! - from `winmm`, only the timer functions fail; its other imports are
//!   printed;
//! - from `gdi32` and `user32`, only the GDI text functions fail;
//! - `imm32` (IME input) is allowed and printed.
//!
//! `OutpostFrontier` must also be a window program (the header's subsystem),
//! as the original is: a console program gets a console window beside the
//! game, which can take the keyboard and the mouse from it.
//!
//! Library names compare without case and without the `.dll` suffix. The
//! reader is a small PE parser over the file's bytes (PE32 and PE32+), with
//! no unsafe code and no dependency.

use std::fmt;
use std::path::Path;
use std::process::ExitCode;

pub const USAGE: &str = "  check-imports <exe>...
                 read each executable's import and delay-load import tables
                 and fail on the legacy libraries and functions of P7.2
";

/// Libraries that may not be imported at all (exact names).
const BANNED_LIBRARIES: &[(&str, &str)] = &[
    ("d3d8", "Direct3D 8 is replaced by Direct3D 12"),
    ("d3d9", "Direct3D 9 is replaced by Direct3D 12"),
    ("ddraw", "DirectDraw is removed"),
    ("dplayx", "DirectPlay is replaced by QUIC"),
    ("dpnet", "DirectPlay is replaced by QUIC"),
    ("dpnhpast", "DirectPlay is replaced by QUIC"),
    ("dsound", "DirectSound is replaced by XAudio2"),
    ("dinput", "DirectInput is replaced by Raw Input"),
    ("dinput8", "DirectInput is replaced by Raw Input"),
    ("quartz", "DirectShow is removed"),
    (
        "msacm32",
        "the Audio Compression Manager is replaced by symphonia",
    ),
    ("msvfw32", "Video for Windows is removed"),
];

/// Library name prefixes that may not be imported (`d3dx8`, `d3dx9_43`,
/// `mfc42`, ...).
const BANNED_PREFIXES: &[(&str, &str)] = &[
    (
        "d3dx",
        "D3DX is replaced by the port's own math and loaders",
    ),
    ("mfc", "MFC is removed"),
];

/// Functions that may not be imported from an otherwise allowed library.
const BANNED_FUNCTIONS: &[(&str, &[&str], &str)] = &[
    (
        "winmm",
        &[
            "timeSetEvent",
            "timeKillEvent",
            "timeBeginPeriod",
            "timeEndPeriod",
            "timeGetTime",
            "timeGetSystemTime",
            "timeGetDevCaps",
        ],
        "winmm timers are replaced by std::time::Instant",
    ),
    (
        "gdi32",
        &[
            "TextOutA",
            "TextOutW",
            "ExtTextOutA",
            "ExtTextOutW",
            "CreateFontA",
            "CreateFontW",
            "CreateFontIndirectA",
            "CreateFontIndirectW",
            "GetTextExtentPoint32A",
            "GetTextExtentPoint32W",
        ],
        "GDI text is replaced by DirectWrite",
    ),
    (
        "user32",
        &["DrawTextA", "DrawTextW", "DrawTextExA", "DrawTextExW"],
        "GDI text is replaced by DirectWrite",
    ),
];

/// Libraries whose every import is printed as evidence.
const PRINTED_LIBRARIES: &[&str] = &["winmm", "gdi32", "imm32"];

/// One imported function: by name, or by ordinal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Symbol {
    Name(String),
    Ordinal(u16),
}

impl fmt::Display for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(name) => f.write_str(name),
            Self::Ordinal(ordinal) => write!(f, "#{ordinal}"),
        }
    }
}

/// One imported library with its functions; `delay` for the delay-load
/// table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    pub name: String,
    pub delay: bool,
    pub symbols: Vec<Symbol>,
}

/// A library's name as the rules compare it: lower case, no `.dll`.
fn stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    lower.strip_suffix(".dll").unwrap_or(&lower).to_string()
}

/// The rule findings of `libraries`: each banned library once, each banned
/// function once.
#[must_use]
pub fn findings(libraries: &[Library]) -> Vec<String> {
    let mut out = Vec::new();
    for library in libraries {
        let stem = stem(&library.name);
        let banned = BANNED_LIBRARIES
            .iter()
            .find(|(name, _)| *name == stem)
            .or_else(|| BANNED_PREFIXES.iter().find(|(p, _)| stem.starts_with(p)));
        if let Some((_, reason)) = banned {
            out.push(format!("imports {}: {reason}", library.name));
            continue;
        }
        for (name, functions, reason) in BANNED_FUNCTIONS {
            if *name != stem {
                continue;
            }
            for symbol in &library.symbols {
                if let Symbol::Name(function) = symbol
                    && functions.contains(&function.as_str())
                {
                    out.push(format!("imports {}!{function}: {reason}", library.name));
                }
            }
        }
    }
    out
}

/// The import and delay-load import tables of the PE image `bytes`, in
/// table order (the regular table first).
///
/// # Errors
/// When `bytes` is not a PE image this reader can follow.
pub fn read_imports(bytes: &[u8]) -> Result<Vec<Library>, String> {
    let image = Image::parse(bytes)?;
    let mut libraries = image.import_table()?;
    libraries.extend(image.delay_import_table()?);
    Ok(libraries)
}

/// The game's executable, by its name without `.exe`, and the subsystem it
/// must have.
const WINDOW_PROGRAM: &str = "outpostfrontier";
/// `IMAGE_SUBSYSTEM_WINDOWS_GUI`.
const SUBSYSTEM_WINDOWS: u16 = 2;

/// The finding of the PE image `bytes` of the file `path` when it is the
/// game's executable and no window program.
///
/// # Errors
/// When `bytes` is not a PE image this reader can follow.
pub fn subsystem_finding(path: &Path, bytes: &[u8]) -> Result<Option<String>, String> {
    let subsystem = Image::parse(bytes)?.subsystem;
    let game = path
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case(WINDOW_PROGRAM));
    Ok((game && subsystem != SUBSYSTEM_WINDOWS)
        .then(|| format!("subsystem {subsystem}: the game must be a window program (2)")))
}

struct Section {
    virtual_address: u32,
    virtual_size: u32,
    raw_offset: u32,
    raw_size: u32,
}

struct Image<'a> {
    bytes: &'a [u8],
    pe32_plus: bool,
    image_base: u64,
    subsystem: u16,
    directories: Vec<(u32, u32)>,
    sections: Vec<Section>,
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes
        .get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| format!("truncated at {at:#x}"))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| format!("truncated at {at:#x}"))
}

fn u64_at(bytes: &[u8], at: usize) -> Result<u64, String> {
    let low = u64::from(u32_at(bytes, at)?);
    let high = u64::from(u32_at(bytes, at + 4)?);
    Ok(low | (high << 32))
}

/// The directory index of the import table and the delay-load import
/// table.
const IMPORT_DIRECTORY: usize = 1;
const DELAY_IMPORT_DIRECTORY: usize = 13;

impl<'a> Image<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.get(..2) != Some(b"MZ") {
            return Err("no MZ header".into());
        }
        let pe = u32_at(bytes, 0x3c)? as usize;
        if bytes.get(pe..pe + 4) != Some(b"PE\0\0") {
            return Err("no PE signature".into());
        }
        let coff = pe + 4;
        let section_count = usize::from(u16_at(bytes, coff + 2)?);
        let optional_size = usize::from(u16_at(bytes, coff + 16)?);
        let optional = coff + 20;
        let pe32_plus = match u16_at(bytes, optional)? {
            0x10b => false,
            0x20b => true,
            magic => return Err(format!("unknown optional header magic {magic:#x}")),
        };
        let (image_base, count_at, directories_at) = if pe32_plus {
            (
                u64_at(bytes, optional + 24)?,
                optional + 108,
                optional + 112,
            )
        } else {
            (
                u64::from(u32_at(bytes, optional + 28)?),
                optional + 92,
                optional + 96,
            )
        };
        let count = u32_at(bytes, count_at)? as usize;
        let directories = (0..count.min(16))
            .map(|i| {
                let at = directories_at + i * 8;
                Ok((u32_at(bytes, at)?, u32_at(bytes, at + 4)?))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let sections_at = optional + optional_size;
        let sections = (0..section_count)
            .map(|i| {
                let at = sections_at + i * 40;
                Ok(Section {
                    virtual_size: u32_at(bytes, at + 8)?,
                    virtual_address: u32_at(bytes, at + 12)?,
                    raw_size: u32_at(bytes, at + 16)?,
                    raw_offset: u32_at(bytes, at + 20)?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            bytes,
            pe32_plus,
            image_base,
            // At the same place in both formats.
            subsystem: u16_at(bytes, optional + 68)?,
            directories,
            sections,
        })
    }

    /// The file offset of `rva`, through the section that maps it.
    fn offset(&self, rva: u32) -> Result<usize, String> {
        self.sections
            .iter()
            .find(|s| {
                let size = s.virtual_size.max(s.raw_size);
                rva >= s.virtual_address && rva - s.virtual_address < size
            })
            .map(|s| (rva - s.virtual_address + s.raw_offset) as usize)
            .ok_or_else(|| format!("RVA {rva:#x} is in no section"))
    }

    fn c_string(&self, rva: u32) -> Result<String, String> {
        let at = self.offset(rva)?;
        let tail = self.bytes.get(at..).ok_or("string past the file")?;
        let end = tail
            .iter()
            .position(|&b| b == 0)
            .ok_or("unterminated string")?;
        Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
    }

    fn directory(&self, index: usize) -> Option<(u32, u32)> {
        self.directories
            .get(index)
            .copied()
            .filter(|&(rva, size)| rva != 0 && size != 0)
    }

    /// The names or ordinals of a thunk array at `rva` (an import name
    /// table), up to its zero entry.
    fn thunks(&self, rva: u32) -> Result<Vec<Symbol>, String> {
        let mut symbols = Vec::new();
        let mut at = self.offset(rva)?;
        loop {
            let (value, ordinal_flag, width) = if self.pe32_plus {
                (u64_at(self.bytes, at)?, 1u64 << 63, 8)
            } else {
                (u64::from(u32_at(self.bytes, at)?), 1u64 << 31, 4)
            };
            if value == 0 {
                return Ok(symbols);
            }
            if value & ordinal_flag != 0 {
                symbols.push(Symbol::Ordinal((value & 0xffff) as u16));
            } else {
                let hint_name = u32::try_from(value & 0x7fff_ffff)
                    .map_err(|_| "a name RVA past 31 bits".to_string())?;
                symbols.push(Symbol::Name(self.c_string(hint_name + 2)?));
            }
            at += width;
        }
    }

    fn import_table(&self) -> Result<Vec<Library>, String> {
        let Some((rva, _)) = self.directory(IMPORT_DIRECTORY) else {
            return Ok(Vec::new());
        };
        let mut libraries = Vec::new();
        let mut at = self.offset(rva)?;
        loop {
            let names = u32_at(self.bytes, at)?;
            let name = u32_at(self.bytes, at + 12)?;
            let addresses = u32_at(self.bytes, at + 16)?;
            if names == 0 && name == 0 && addresses == 0 {
                return Ok(libraries);
            }
            let table = if names != 0 { names } else { addresses };
            libraries.push(Library {
                name: self.c_string(name)?,
                delay: false,
                symbols: self.thunks(table)?,
            });
            at += 20;
        }
    }

    fn delay_import_table(&self) -> Result<Vec<Library>, String> {
        let Some((rva, _)) = self.directory(DELAY_IMPORT_DIRECTORY) else {
            return Ok(Vec::new());
        };
        let mut libraries = Vec::new();
        let mut at = self.offset(rva)?;
        loop {
            let attributes = u32_at(self.bytes, at)?;
            let name = u32_at(self.bytes, at + 4)?;
            let names = u32_at(self.bytes, at + 16)?;
            if name == 0 {
                return Ok(libraries);
            }
            // Attribute bit 0 clear: the old form, whose fields are
            // virtual addresses.
            let to_rva = |value: u32| -> Result<u32, String> {
                if attributes & 1 != 0 {
                    Ok(value)
                } else {
                    u32::try_from(u64::from(value).wrapping_sub(self.image_base))
                        .map_err(|_| format!("delay-load VA {value:#x} below the image base"))
                }
            };
            libraries.push(Library {
                name: self.c_string(to_rva(name)?)?,
                delay: true,
                symbols: if names == 0 {
                    Vec::new()
                } else {
                    self.thunks(to_rva(names)?)?
                },
            });
            at += 32;
        }
    }
}

pub fn run(args: &[String]) -> ExitCode {
    if args.is_empty() {
        eprintln!("usage: cargo xtask check-imports <exe>...");
        return ExitCode::from(2);
    }
    let mut problems = 0;
    for arg in args {
        let path = Path::new(arg);
        let read = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Ok((read_imports(&bytes)?, subsystem_finding(path, &bytes)?)));
        let (libraries, subsystem) = match read {
            Ok(read) => read,
            Err(error) => {
                eprintln!("check-imports: {}: {error}", path.display());
                problems += 1;
                continue;
            }
        };
        println!("{}: {} libraries", path.display(), libraries.len());
        for library in &libraries {
            let delay = if library.delay { " (delay-load)" } else { "" };
            if PRINTED_LIBRARIES.contains(&stem(&library.name).as_str()) {
                let symbols: Vec<String> =
                    library.symbols.iter().map(ToString::to_string).collect();
                println!("  {}{delay}: {}", library.name, symbols.join(", "));
            } else {
                println!(
                    "  {}{delay}: {} functions",
                    library.name,
                    library.symbols.len()
                );
            }
        }
        for finding in findings(&libraries).into_iter().chain(subsystem) {
            eprintln!("check-imports: {}: {finding}", path.display());
            problems += 1;
        }
    }
    if problems == 0 {
        println!("check-imports: ok ({} files)", args.len());
        ExitCode::SUCCESS
    } else {
        eprintln!("check-imports: {problems} problem(s)");
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal PE image with one section at RVA 0x1000 (file offset
    /// 0x200) holding the import descriptors, the delay-load descriptors,
    /// their thunks and names. `pe32_plus` picks the format; `old_delay`
    /// writes the delay-load fields as virtual addresses (attributes 0).
    struct Builder {
        pe32_plus: bool,
        old_delay: bool,
        imports: Vec<(&'static str, Vec<Symbol>)>,
        delay: Vec<(&'static str, Vec<Symbol>)>,
    }

    /// The image bases a linker gives each format.
    const IMAGE_BASE_64: u64 = 0x1_4000_0000;
    const IMAGE_BASE_32: u64 = 0x40_0000;
    const SECTION_RVA: u32 = 0x1000;
    const SECTION_FILE: usize = 0x200;

    impl Builder {
        fn build(&self) -> Vec<u8> {
            let image_base = if self.pe32_plus {
                IMAGE_BASE_64
            } else {
                IMAGE_BASE_32
            };
            // The section's content, laid out as: import descriptors, delay
            // descriptors, then thunk arrays and strings appended.
            let width = if self.pe32_plus { 8 } else { 4 };
            let import_size = (self.imports.len() + 1) * 20;
            let delay_size = (self.delay.len() + 1) * 32;
            let mut section = vec![0u8; import_size + delay_size];
            let rva = |offset: usize| SECTION_RVA + offset as u32;
            let put_string = |section: &mut Vec<u8>, s: &str, hint: bool| -> u32 {
                let at = section.len();
                if hint {
                    section.extend_from_slice(&[0, 0]);
                }
                section.extend_from_slice(s.as_bytes());
                section.push(0);
                if !section.len().is_multiple_of(2) {
                    section.push(0);
                }
                rva(at)
            };
            let put_thunks = |section: &mut Vec<u8>, symbols: &[Symbol]| -> u32 {
                let names: Vec<u64> = symbols
                    .iter()
                    .map(|s| match s {
                        Symbol::Name(n) => u64::from(put_string(section, n, true)),
                        Symbol::Ordinal(o) => {
                            let flag = if self.pe32_plus {
                                1u64 << 63
                            } else {
                                1u64 << 31
                            };
                            flag | u64::from(*o)
                        }
                    })
                    .collect();
                while !section.len().is_multiple_of(8) {
                    section.push(0);
                }
                let at = section.len();
                for value in names.iter().copied().chain([0]) {
                    section.extend_from_slice(&value.to_le_bytes()[..width]);
                }
                rva(at)
            };
            for (i, (name, symbols)) in self.imports.iter().enumerate() {
                let table = put_thunks(&mut section, symbols);
                let name = put_string(&mut section, name, false);
                let d = i * 20;
                section[d..d + 4].copy_from_slice(&table.to_le_bytes());
                section[d + 12..d + 16].copy_from_slice(&name.to_le_bytes());
                section[d + 16..d + 20].copy_from_slice(&table.to_le_bytes());
            }
            for (i, (name, symbols)) in self.delay.iter().enumerate() {
                let table = put_thunks(&mut section, symbols);
                let name = put_string(&mut section, name, false);
                let field = |value: u32| -> u32 {
                    if self.old_delay {
                        (image_base + u64::from(value)) as u32
                    } else {
                        value
                    }
                };
                let d = import_size + i * 32;
                let attributes: u32 = u32::from(!self.old_delay);
                section[d..d + 4].copy_from_slice(&attributes.to_le_bytes());
                section[d + 4..d + 8].copy_from_slice(&field(name).to_le_bytes());
                section[d + 16..d + 20].copy_from_slice(&field(table).to_le_bytes());
            }
            let section_size = section.len() as u32;

            let mut image = vec![0u8; SECTION_FILE];
            image[..2].copy_from_slice(b"MZ");
            let pe = 0x80usize;
            image[0x3c..0x40].copy_from_slice(&(pe as u32).to_le_bytes());
            image[pe..pe + 4].copy_from_slice(b"PE\0\0");
            let coff = pe + 4;
            image[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
            let optional_size: u16 = if self.pe32_plus { 240 } else { 224 };
            image[coff + 16..coff + 18].copy_from_slice(&optional_size.to_le_bytes());
            let optional = coff + 20;
            let (magic, count_at, dirs_at): (u16, usize, usize) = if self.pe32_plus {
                image[optional + 24..optional + 32].copy_from_slice(&image_base.to_le_bytes());
                (0x20b, optional + 108, optional + 112)
            } else {
                let base = image_base as u32;
                image[optional + 28..optional + 32].copy_from_slice(&base.to_le_bytes());
                (0x10b, optional + 92, optional + 96)
            };
            image[optional..optional + 2].copy_from_slice(&magic.to_le_bytes());
            image[count_at..count_at + 4].copy_from_slice(&16u32.to_le_bytes());
            let dir = |image: &mut Vec<u8>, index: usize, rva: u32, size: u32| {
                let at = dirs_at + index * 8;
                image[at..at + 4].copy_from_slice(&rva.to_le_bytes());
                image[at + 4..at + 8].copy_from_slice(&size.to_le_bytes());
            };
            if !self.imports.is_empty() {
                dir(
                    &mut image,
                    IMPORT_DIRECTORY,
                    SECTION_RVA,
                    import_size as u32,
                );
            }
            if !self.delay.is_empty() {
                dir(
                    &mut image,
                    DELAY_IMPORT_DIRECTORY,
                    rva(import_size),
                    delay_size as u32,
                );
            }
            let s = optional + usize::from(optional_size);
            image[s..s + 6].copy_from_slice(b".idata");
            image[s + 8..s + 12].copy_from_slice(&section_size.to_le_bytes());
            image[s + 12..s + 16].copy_from_slice(&SECTION_RVA.to_le_bytes());
            image[s + 16..s + 20].copy_from_slice(&section_size.to_le_bytes());
            image[s + 20..s + 24].copy_from_slice(&(SECTION_FILE as u32).to_le_bytes());
            image.extend_from_slice(&section);
            image
        }
    }

    fn name(s: &str) -> Symbol {
        Symbol::Name(s.to_string())
    }

    fn sample(pe32_plus: bool, old_delay: bool) -> Builder {
        Builder {
            pe32_plus,
            old_delay,
            imports: vec![
                ("KERNEL32.dll", vec![name("ExitProcess"), name("Sleep")]),
                ("WINMM.dll", vec![name("PlaySoundW"), name("timeGetTime")]),
                ("IMM32.dll", vec![name("ImmGetContext")]),
                ("d3d9.dll", vec![Symbol::Ordinal(5)]),
            ],
            delay: vec![("DSOUND.dll", vec![Symbol::Ordinal(11)])],
        }
    }

    #[test]
    fn both_tables_are_read_in_both_formats() {
        // The old delay-load form (virtual addresses) is a 32-bit image's.
        for (plus, old) in [(true, false), (false, false), (false, true)] {
            let libraries = read_imports(&sample(plus, old).build()).expect("a PE image");
            let got: Vec<(&str, bool, Vec<Symbol>)> = libraries
                .iter()
                .map(|l| (l.name.as_str(), l.delay, l.symbols.clone()))
                .collect();
            assert_eq!(
                got,
                [
                    (
                        "KERNEL32.dll",
                        false,
                        vec![name("ExitProcess"), name("Sleep")]
                    ),
                    (
                        "WINMM.dll",
                        false,
                        vec![name("PlaySoundW"), name("timeGetTime")]
                    ),
                    ("IMM32.dll", false, vec![name("ImmGetContext")]),
                    ("d3d9.dll", false, vec![Symbol::Ordinal(5)]),
                    ("DSOUND.dll", true, vec![Symbol::Ordinal(11)]),
                ],
                "pe32+ {plus}, old delay {old}"
            );
        }
    }

    #[test]
    fn banned_libraries_fail_by_ordinal_and_banned_functions_by_name() {
        let libraries = read_imports(&sample(true, false).build()).expect("a PE image");
        assert_eq!(
            findings(&libraries),
            [
                "imports WINMM.dll!timeGetTime: winmm timers are replaced by std::time::Instant",
                "imports d3d9.dll: Direct3D 9 is replaced by Direct3D 12",
                "imports DSOUND.dll: DirectSound is replaced by XAudio2",
            ]
        );
    }

    #[test]
    fn prefixes_and_text_functions_are_caught_and_the_rest_allowed() {
        let library = |name: &str, symbols: Vec<Symbol>| Library {
            name: name.to_string(),
            delay: false,
            symbols,
        };
        let libraries = [
            library("d3dx9_43.dll", vec![name("D3DXCreateFontW")]),
            library("MFC42.DLL", vec![Symbol::Ordinal(1)]),
            library("GDI32.dll", vec![name("BitBlt"), name("ExtTextOutW")]),
            library(
                "USER32.dll",
                vec![name("DrawTextW"), name("CreateWindowExW")],
            ),
            library("imm32.dll", vec![name("ImmSetCompositionWindow")]),
            library("d3d12.dll", vec![name("D3D12CreateDevice")]),
            library("winmm.dll", vec![Symbol::Ordinal(2), name("waveOutOpen")]),
        ];
        assert_eq!(
            findings(&libraries),
            [
                "imports d3dx9_43.dll: D3DX is replaced by the port's own math and loaders",
                "imports MFC42.DLL: MFC is removed",
                "imports GDI32.dll!ExtTextOutW: GDI text is replaced by DirectWrite",
                "imports USER32.dll!DrawTextW: GDI text is replaced by DirectWrite",
            ]
        );
    }

    #[test]
    fn the_game_must_be_a_window_program() {
        for pe32_plus in [true, false] {
            let mut image = sample(pe32_plus, false).build();
            // The builder's PE signature is at 0x80.
            let subsystem = 0x80 + 24 + 68;
            let of = |path: &str, image: &[u8]| subsystem_finding(Path::new(path), image).unwrap();
            image[subsystem] = 3;
            assert!(of("release/OutpostFrontier.exe", &image).is_some());
            assert!(of("release/OutpostServer.exe", &image).is_none());
            image[subsystem] = 2;
            assert!(of("release/OutpostFrontier.exe", &image).is_none());
        }
    }

    #[test]
    fn not_a_pe_image_is_an_error() {
        assert!(read_imports(b"not an image").is_err());
        let mut image = sample(true, false).build();
        image[0x80] = b'X';
        assert!(read_imports(&image).is_err());
    }
}
