//! The character animations' database (`FCharacterInfoDb`,
//! `character_info.cpp`; P5.9): the animations of the costumes'
//! `[Animations] anim` files, by name, which the scripts' characters play
//! (`FSceneScriptDeformable::StartMotion`).
//!
//! The reference opens every file at `LoadCharacterInfo` to list its
//! animations' names, keeps one empty animation script and adds a name's
//! animation to it on its first acquire (`AddScriptNames`), removing it
//! when the last reference goes. The port loads each file's animations
//! whole when the database first loads, on the first character motion of
//! a run, and counts the references; an animation plays from its file's
//! script by name. The reference has one database; the port's
//! bases and its comm keep one each, over the same scripts
//! ([`neuron_client::engine::Engine::load_animations`] reads a file once).

use std::collections::BTreeMap;

use neuron_client::engine::AnimationsId;
use neuron_core::id::create_id;

/// `kCharacterInfoCpp`.
const CHARACTER_INFO: &str = "Client\\gf\\CharacterInfo.cpp";

/// One animation of the database (`FCharacterScript`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct CharacterScript {
    /// `Name`.
    name: Vec<u8>,
    /// The loaded script of its file.
    animations: AnimationsId,
    /// `RefCount`.
    refs: u32,
}

/// `OpenScript`'s answer: the script and its animations' names.
pub type OpenedAnimations = (AnimationsId, Vec<Vec<u8>>);

/// `FCharacterInfoDb`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharacterInfoDb {
    /// `Load` has run.
    loaded: bool,
    /// `Scripts`: by `CreateID(name)`, the first file's animation of a name.
    scripts: BTreeMap<u32, CharacterScript>,
}

impl CharacterInfoDb {
    /// Whether `Load` has run.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// `Load`: every file of `files` (the costumes' `[Animations] anim`)
    /// once, its animations added by name (`AddScript`: a name already
    /// known keeps its first file); a file that does not open is reported.
    /// `open` is `OpenScript`: a file's script and its animations' names.
    pub fn load(
        &mut self,
        files: &[Vec<u8>],
        open: &mut dyn FnMut(&[u8]) -> Option<OpenedAnimations>,
    ) {
        self.loaded = true;
        let mut seen: Vec<&[u8]> = Vec::new();
        for file in files {
            if seen.contains(&file.as_slice()) {
                continue;
            }
            seen.push(file);
            let Some((animations, names)) = open(file) else {
                neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::WARNING,
                    &format!(
                        "{CHARACTER_INFO}(329) : *** WARNING: Failed to open {}\n",
                        String::from_utf8_lossy(file)
                    ),
                );
                continue;
            };
            for name in names {
                self.scripts
                    .entry(create_id(&name))
                    .or_insert(CharacterScript {
                        name,
                        animations,
                        refs: 0,
                    });
            }
        }
    }

    /// `AcquireScript(id)`: the animation's script and name, counted;
    /// `None` for an unknown id.
    pub fn acquire(&mut self, id: u32) -> Option<(AnimationsId, Vec<u8>)> {
        let script = self.scripts.get_mut(&id)?;
        script.refs += 1;
        Some((script.animations, script.name.clone()))
    }

    /// `ReleaseScript(id)`: one reference less.
    pub fn release(&mut self, id: u32) {
        if let Some(script) = self.scripts.get_mut(&id) {
            script.refs = script.refs.saturating_sub(1);
        }
    }

    /// The references an animation holds.
    #[must_use]
    pub fn refs(&self, id: u32) -> u32 {
        self.scripts.get(&id).map_or(0, |s| s.refs)
    }
}
