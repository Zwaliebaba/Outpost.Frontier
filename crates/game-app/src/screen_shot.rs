//! `TakeClientScreenShot` (`main_command_handler.cpp`): `USER_SCREEN_SHOT`
//! saves the scene as the next free `screen<n>.BMP` of the screenshot
//! folder (`GetScreenShotPath`: `OutpostFrontierShots` under the user's
//! Pictures folder, made when missing). The main command handler counts
//! the command ([`crate::hud_events::MainCommandState::screen_shots`]); the
//! client takes the shots after the input's dispatch, where the
//! reference's handler takes it inside the dispatch, from the frame last
//! presented in both.

use std::path::{Path, PathBuf};

/// The screenshot folder's name under the Pictures folder.
pub const FOLDER: &str = "OutpostFrontierShots";

/// `G_ScreenShotCounter`: the last number used, counting from 0 at the
/// client's start.
#[derive(Debug, Default)]
pub struct ScreenShots {
    counter: u32,
}

impl ScreenShots {
    /// The next free file of `dir`: the counter stepped until
    /// `screen<n>.BMP` does not exist (`_makepath(out, 0, dir, name,
    /// "BMP")`, `_access`).
    pub fn next_path(&mut self, dir: &Path) -> PathBuf {
        loop {
            self.counter += 1;
            let path = dir.join(format!("screen{}.BMP", self.counter));
            if !path.exists() {
                return path;
            }
        }
    }

    /// `TakeClientScreenShot`: under `pictures` (none: -1, nothing saved)
    /// the folder made, the next free file chosen and the scene `shoot`
    /// encodes for its name written there. The counter, or `None`; a
    /// failed shot or write saves nothing but keeps the counter, as the
    /// reference's `PrintScreen` result is not tested.
    pub fn take<E>(
        &mut self,
        pictures: Option<&Path>,
        shoot: &mut dyn FnMut(&str) -> Result<Vec<u8>, E>,
    ) -> Option<u32> {
        let dir = pictures?.join(FOLDER);
        std::fs::create_dir_all(&dir).ok()?;
        let path = self.next_path(&dir);
        if let Ok(bytes) = shoot(&path.to_string_lossy()) {
            let _ = std::fs::write(&path, bytes);
        }
        Some(self.counter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_free_number_is_taken_and_the_scene_written() {
        let root = std::env::temp_dir().join(format!("outpost-shots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join(FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("screen1.BMP"), b"old").unwrap();
        let mut shots = ScreenShots::default();
        let names = std::cell::RefCell::new(Vec::new());
        let mut shoot = |name: &str| -> Result<Vec<u8>, ()> {
            names.borrow_mut().push(name.to_owned());
            Ok(b"BM".to_vec())
        };
        assert_eq!(shots.take(Some(&root), &mut shoot), Some(2));
        assert_eq!(shots.take(Some(&root), &mut shoot), Some(3));
        assert_eq!(std::fs::read(dir.join("screen2.BMP")).unwrap(), b"BM");
        assert!(
            names.borrow()[1].ends_with("screen3.BMP"),
            "{:?}",
            names.borrow()
        );
        // No Pictures folder: nothing is taken and the counter stays.
        assert_eq!(shots.take(None, &mut shoot), None);
        assert_eq!(shots.next_path(&dir), dir.join("screen4.BMP"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
