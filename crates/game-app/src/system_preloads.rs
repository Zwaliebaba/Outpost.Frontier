//! The star system's sound and voice preloads (`star_sys.cpp`'s
//! `G_PreloadSounds` and `G_PreloadVoices`; work package P5.5): the
//! `[Archetype]` section's `snd` and `voice` entries the system file names,
//! acquired when the client enters the system (`StarSysLoadIni`) and
//! released when it leaves (`StarSysLeave`), and the NeuroNet's voice lines
//! added while the player has a ship (`NnVoicePlay`'s
//! `StarSysHasVoiceMessage` and `StarSysPreloadVoiceMessage`).
//!
//! A sound preload is `PreloadClientSoundArch` (an unknown archetype is
//! skipped, kept in the list all the same) and its release
//! `UnloadClientSoundArch`. A voice line is `PreloadVoiceLine`: an unknown
//! profile or message is warned about and not kept; a kept one is acquired
//! (`FVoiceMsg::Acquire`), which loads its wave; the leave warns again for
//! a line whose profile or message has gone, and releases the others.

use neuron_core::diag::{self, DumpFlags};

use crate::audio::SoundCalls;
use crate::star_system::{Preload, STAR_SYS_CPP};

/// What the preloads ask of the client's sounds.
pub trait PreloadSounds {
    /// `LookupClientVoice(voice)` found a profile.
    fn has_voice(&self, voice: u32) -> bool;
    /// The profile's `FindMessage(msg)` found a line.
    fn has_voice_message(&self, voice: u32, msg: u32) -> bool;
    /// `PreloadClientSoundArch`: a known `[Sound]` archetype acquired.
    fn preload_sound(&mut self, id: u32);
    /// `UnloadClientSoundArch`: a known `[Sound]` archetype released.
    fn unload_sound(&mut self, id: u32);
    /// `FVoiceMsg::Acquire` of a voice line.
    fn acquire_voice(&mut self, voice: u32, msg: u32);
    /// `FVoiceMsg::Release` of a voice line.
    fn release_voice(&mut self, voice: u32, msg: u32);
}

/// The client's sounds as the preloads use them.
pub struct SoundPreloads<'a>(pub &'a mut dyn SoundCalls);

impl PreloadSounds for SoundPreloads<'_> {
    fn has_voice(&self, voice: u32) -> bool {
        self.0.has_voice(voice)
    }
    fn has_voice_message(&self, voice: u32, msg: u32) -> bool {
        self.0.voice_priority(voice, msg).is_some()
    }
    fn preload_sound(&mut self, id: u32) {
        if id != 0
            && let Some(s) = self.0.script_sounds()
        {
            s.acquire_arch(Some(id), None);
        }
    }
    fn unload_sound(&mut self, id: u32) {
        if id != 0
            && let Some(s) = self.0.script_sounds()
        {
            s.release_arch(Some(id), None);
        }
    }
    fn acquire_voice(&mut self, voice: u32, msg: u32) {
        if let Some(s) = self.0.script_sounds() {
            s.acquire_arch(None, Some((voice, msg)));
        }
    }
    fn release_voice(&mut self, voice: u32, msg: u32) {
        if let Some(s) = self.0.script_sounds() {
            s.release_arch(None, Some((voice, msg)));
        }
    }
}

/// `G_PreloadSounds` and `G_PreloadVoices`, in the order they were added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemPreloads {
    /// The `snd` entries' ids.
    pub sounds: Vec<u32>,
    /// The voice lines kept: the profile and the message.
    pub voices: Vec<(u32, u32)>,
}

impl SystemPreloads {
    /// `StarSysLoadIni`'s `snd` and `voice` entries, in the file's order
    /// (the archetype entries are the archetypes', not the sounds').
    pub fn load(&mut self, preloads: &[Preload], sounds: &mut dyn PreloadSounds) {
        for p in preloads {
            match *p {
                Preload::Sound(id) => {
                    sounds.preload_sound(id);
                    self.sounds.push(id);
                }
                Preload::Voice { voice, message } => self.preload_voice(voice, message, sounds),
                Preload::Archetype { .. } | Preload::Unknown(_) => {}
            }
        }
    }

    /// `StarSysHasVoiceMessage`.
    #[must_use]
    pub fn has_voice_message(&self, voice: u32, msg: u32) -> bool {
        self.voices.iter().any(|&(v, m)| m == msg && v == voice)
    }

    /// `PreloadVoiceLine` (`StarSysPreloadVoiceMessage`): the line
    /// acquired and kept, or a warning for an unknown profile or message.
    pub fn preload_voice(&mut self, voice: u32, msg: u32, sounds: &mut dyn PreloadSounds) {
        if !sounds.has_voice(voice) {
            diag::dump(
                DumpFlags::WARNING,
                &format!("{STAR_SYS_CPP}(721) : *** WARNING: Voice {voice} is invalid\n"),
            );
            return;
        }
        if !sounds.has_voice_message(voice, msg) {
            diag::dump(
                DumpFlags::WARNING,
                &format!(
                    "{STAR_SYS_CPP}(716) : *** WARNING: Voice message {msg} is invalid for voice {voice}\n"
                ),
            );
            return;
        }
        sounds.acquire_voice(voice, msg);
        self.voices.push((voice, msg));
    }

    /// `StarSysLeave`'s sound part: every `snd` entry unloaded, every kept
    /// voice line released (a warning for one whose profile or message is
    /// gone), both lists emptied.
    pub fn leave(&mut self, sounds: &mut dyn PreloadSounds) {
        for id in self.sounds.drain(..) {
            sounds.unload_sound(id);
        }
        for (voice, msg) in self.voices.drain(..) {
            if !sounds.has_voice(voice) {
                diag::dump(
                    DumpFlags::WARNING,
                    &format!("{STAR_SYS_CPP}(852) : *** WARNING: Voice {voice} is invalid\n"),
                );
                continue;
            }
            if sounds.has_voice_message(voice, msg) {
                sounds.release_voice(voice, msg);
            } else {
                diag::dump(
                    DumpFlags::WARNING,
                    &format!(
                        "{STAR_SYS_CPP}(847) : *** WARNING: Voice message {msg} is invalid for voice {voice}\n"
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Sounds {
        log: Vec<String>,
    }

    impl PreloadSounds for Sounds {
        fn has_voice(&self, voice: u32) -> bool {
            voice != 9
        }
        fn has_voice_message(&self, _voice: u32, msg: u32) -> bool {
            msg != 99
        }
        fn preload_sound(&mut self, id: u32) {
            self.log.push(format!("preload {id}"));
        }
        fn unload_sound(&mut self, id: u32) {
            self.log.push(format!("unload {id}"));
        }
        fn acquire_voice(&mut self, voice: u32, msg: u32) {
            self.log.push(format!("acquire {voice} {msg}"));
        }
        fn release_voice(&mut self, voice: u32, msg: u32) {
            self.log.push(format!("release {voice} {msg}"));
        }
    }

    #[test]
    fn the_system_preloads_its_sounds_and_valid_voice_lines_and_releases_them() {
        let mut s = Sounds::default();
        let mut p = SystemPreloads::default();
        p.load(
            &[
                Preload::Sound(5),
                Preload::Voice {
                    voice: 1,
                    message: 2,
                },
                Preload::Voice {
                    voice: 9,
                    message: 2,
                },
                Preload::Voice {
                    voice: 1,
                    message: 99,
                },
                Preload::Sound(6),
            ],
            &mut s,
        );
        assert_eq!(p.sounds, [5, 6]);
        assert_eq!(p.voices, [(1, 2)]);
        assert!(p.has_voice_message(1, 2) && !p.has_voice_message(2, 1));
        // `NnVoicePlay`'s line, then the leave.
        p.preload_voice(1, 3, &mut s);
        p.leave(&mut s);
        assert_eq!(
            s.log,
            [
                "preload 5",
                "acquire 1 2",
                "preload 6",
                "acquire 1 3",
                "unload 5",
                "unload 6",
                "release 1 2",
                "release 1 3"
            ]
        );
        assert_eq!(p, SystemPreloads::default());
    }
}
