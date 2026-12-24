//! The folder the client starts in. `WinMain` makes the program's own folder
//! the current directory before it reads anything (`main.cpp:628-638`), so
//! the INI files and the data are found from a terminal, a launcher or a
//! shortcut without a start folder too (PT268).
//!
//! The port does so only where the current directory is not a game folder
//! itself: its tests and recordings start a program from another folder's
//! data on purpose.

use std::path::Path;

/// The file that makes a folder a game folder: `OutpostFrontier.ini`, which
/// names the data path.
const CLIENT_INI: &str = "OutpostFrontier.ini";

/// The folder to change to, started as `program` in `current`: the program's
/// own, when it holds the client's INI and `current` does not.
#[must_use]
pub fn start_folder<'a>(current: &Path, program: &'a Path) -> Option<&'a Path> {
    let own = program.parent()?;
    let holds = |folder: &Path| folder.join(CLIENT_INI).is_file();
    (!holds(current) && holds(own)).then_some(own)
}

/// Changes to [`start_folder`] at the start of the program.
///
/// # Errors
///
/// The folder cannot be made the current one.
pub fn enter() -> std::io::Result<()> {
    let (Ok(current), Ok(program)) = (std::env::current_dir(), std::env::current_exe()) else {
        return Ok(());
    };
    match start_folder(&current, &program) {
        Some(own) => std::env::set_current_dir(own),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_folder_unless_the_current_one_has_the_game() {
        let root = std::env::temp_dir().join(format!("outpost-start-{}", std::process::id()));
        let (game, other) = (root.join("game"), root.join("other"));
        for folder in [&game, &other] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let program = game.join("OutpostFrontier.exe");
        assert_eq!(start_folder(&other, &program), None, "no game anywhere");
        std::fs::write(game.join(CLIENT_INI), "").unwrap();
        assert_eq!(start_folder(&other, &program), Some(game.as_path()));
        assert_eq!(start_folder(&game, &program), None, "already there");
        std::fs::write(other.join(CLIENT_INI), "").unwrap();
        assert_eq!(start_folder(&other, &program), None, "a game of its own");
        let _ = std::fs::remove_dir_all(root);
    }
}
