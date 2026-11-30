//! The game's calls into the client's sounds (P5.5): the background music
//! and ambience, their fades, the ducking, stop-all and the master fade
//! (`menu_sound_arch.cpp`, `sound_config.cpp`), behind [`SoundCalls`] so
//! the game's code runs over the client's sound layer ([`SoundLayer`]) and
//! the oracle can log each call ([`Logged`], `audio.jsonl`).

use neuron_client::audio::client::source::ArchRef;
use neuron_client::audio::client::streamed::Background;
use neuron_client::audio::client::{ClientSound, PlayKey, SoundEnv, SourceKey};

use crate::oracle::audio::AudioLog;

/// The client's sound calls the game makes.
pub trait SoundCalls {
    /// `SetClientBackgroundMusic`.
    fn set_background_music(&mut self, nickname_id: u32, flags: u32, fade: f32) -> bool;
    /// `SetClientBackgroundAmbient`.
    fn set_background_ambient(&mut self, nickname_id: u32, flags: u32, fade: f32) -> bool;
    /// `FadeClientBackgroundMusic`.
    fn fade_background_music(&mut self, target_db: f32, rate: f32);
    /// `FadeClientBackgroundAmbient`.
    fn fade_background_ambient(&mut self, target_db: f32, rate: f32);
    /// `PushClientSoundDucking`.
    fn push_ducking(&mut self);
    /// `PopClientSoundDucking`.
    fn pop_ducking(&mut self);
    /// `StopAllClientSoundsExceptArch` with the `[Sound]` of `keep` (0:
    /// none, `StopAllClientSounds`).
    fn stop_all_except(&mut self, keep: u32);
    /// `SnapClientAudioFade`.
    fn snap_audio_fade(&mut self, value: f32);
    /// `SetClientAudioFade`.
    fn set_audio_fade(&mut self, target: f32, seconds: f32);
    /// `GetClientDuckingConfig`'s `music_fade_time`.
    fn music_fade_time(&self) -> f32;
    /// `BindClientBackgroundMusic` and its source's `IsFinished`: false
    /// without a background music source.
    fn background_music_finished(&mut self) -> bool;
    /// `LookupClientVoice(voice)` found a profile (the HUD's comm).
    fn has_voice(&self, _voice: u32) -> bool {
        false
    }
    /// The profile's message (`FindMessage`) and its priority
    /// (`GetPriority`), `None` without one.
    fn voice_priority(&self, _voice: u32, _msg: u32) -> Option<i32> {
        None
    }
    /// `PlayClientSoundArch` of a voice line with a play key carrying the
    /// attenuation (dB), and the source's handle; `None` when it did not
    /// start.
    fn play_voice_line(&mut self, _voice: u32, _msg: u32, _attenuation: f32) -> Option<SourceKey> {
        None
    }
    /// The source's `IsFinished` (a released source is finished).
    fn source_finished(&self, _key: SourceKey) -> bool {
        true
    }
    /// The source's `SetAttenuation` (dB).
    fn set_source_attenuation(&mut self, _key: SourceKey, _db: f32) {}
    /// The source's `Stop` and `Release`.
    fn release_source(&mut self, _key: SourceKey) {}
}

/// The calls where nothing plays (a client without its sound layer, as in
/// the tests): the backgrounds are not set, the rest does nothing, and the
/// music's fade time is the given one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Silent {
    /// What `music_fade_time` answers.
    pub music_fade_time: f32,
}

impl SoundCalls for Silent {
    fn set_background_music(&mut self, _: u32, _: u32, _: f32) -> bool {
        false
    }
    fn set_background_ambient(&mut self, _: u32, _: u32, _: f32) -> bool {
        false
    }
    fn fade_background_music(&mut self, _: f32, _: f32) {}
    fn fade_background_ambient(&mut self, _: f32, _: f32) {}
    fn push_ducking(&mut self) {}
    fn pop_ducking(&mut self) {}
    fn stop_all_except(&mut self, _: u32) {}
    fn snap_audio_fade(&mut self, _: f32) {}
    fn set_audio_fade(&mut self, _: f32, _: f32) {}
    fn music_fade_time(&self) -> f32 {
        self.music_fade_time
    }
    fn background_music_finished(&mut self) -> bool {
        false
    }
}

/// The client's sound layer for one call.
pub struct SoundLayer<'a, 'b> {
    /// The client's sounds.
    pub sound: &'a mut ClientSound,
    /// The mixer, device, data and clock.
    pub env: SoundEnv<'b>,
}

impl SoundCalls for SoundLayer<'_, '_> {
    fn set_background_music(&mut self, nickname_id: u32, flags: u32, fade: f32) -> bool {
        self.sound
            .set_background(&mut self.env, Background::Music, nickname_id, flags, fade)
    }
    fn set_background_ambient(&mut self, nickname_id: u32, flags: u32, fade: f32) -> bool {
        self.sound
            .set_background(&mut self.env, Background::Ambient, nickname_id, flags, fade)
    }
    fn fade_background_music(&mut self, target_db: f32, rate: f32) {
        self.sound
            .fade_background(Background::Music, target_db, rate);
    }
    fn fade_background_ambient(&mut self, target_db: f32, rate: f32) {
        self.sound
            .fade_background(Background::Ambient, target_db, rate);
    }
    fn push_ducking(&mut self) {
        self.sound.push_ducking();
    }
    fn pop_ducking(&mut self) {
        self.sound.pop_ducking();
    }
    fn stop_all_except(&mut self, keep: u32) {
        let keep = (keep != 0).then_some(ArchRef::Sound(keep));
        self.sound.stop_all_except(&mut self.env, keep);
    }
    fn snap_audio_fade(&mut self, value: f32) {
        self.sound.fade.snap(value);
    }
    fn set_audio_fade(&mut self, target: f32, seconds: f32) {
        let (_, down_time) = self.sound.config.ducking();
        self.sound.fade.set(target, seconds, down_time);
    }
    fn music_fade_time(&self) -> f32 {
        self.sound.config.music_fade_time
    }
    fn background_music_finished(&mut self) -> bool {
        self.sound
            .background_finished(&mut self.env, Background::Music)
    }
    fn has_voice(&self, voice: u32) -> bool {
        self.sound.voices.get(voice).is_some()
    }
    fn voice_priority(&self, voice: u32, msg: u32) -> Option<i32> {
        self.sound
            .voices
            .message(voice, msg)
            .map(|m| i32::from(m.priority))
    }
    fn play_voice_line(&mut self, voice: u32, msg: u32, attenuation: f32) -> Option<SourceKey> {
        let arch = self.sound.voice_line(voice, msg)?;
        let key = PlayKey {
            attenuation,
            ..PlayKey::default()
        };
        let (started, handle) = self.sound.play(&mut self.env, arch, Some(&key), true);
        if started {
            handle
        } else {
            if let Some(h) = handle {
                self.sound.release(&mut self.env, h);
            }
            None
        }
    }
    fn source_finished(&self, key: SourceKey) -> bool {
        self.sound.source(key).is_none_or(|s| s.is_finished())
    }
    fn set_source_attenuation(&mut self, key: SourceKey, db: f32) {
        if let Some(s) = self.sound.source_mut(key) {
            s.set_attenuation(db);
        }
    }
    fn release_source(&mut self, key: SourceKey) {
        if self.sound.source(key).is_some() {
            self.sound.stop(&mut self.env, key);
            self.sound.release(&mut self.env, key);
        }
    }
}

/// The calls of `inner`, each logged as it returns.
pub struct Logged<'a> {
    /// The calls' target.
    pub inner: &'a mut dyn SoundCalls,
    /// `audio.jsonl`.
    pub log: &'a mut AudioLog,
    /// The frame of the records.
    pub frame: u32,
}

impl SoundCalls for Logged<'_> {
    fn set_background_music(&mut self, nickname_id: u32, flags: u32, fade: f32) -> bool {
        let r = self.inner.set_background_music(nickname_id, flags, fade);
        self.log.call(
            self.frame,
            "SetClientBackgroundMusic",
            &[nickname_id, flags],
            &[fade],
            Some(r),
        );
        r
    }
    fn set_background_ambient(&mut self, nickname_id: u32, flags: u32, fade: f32) -> bool {
        let r = self.inner.set_background_ambient(nickname_id, flags, fade);
        self.log.call(
            self.frame,
            "SetClientBackgroundAmbient",
            &[nickname_id, flags],
            &[fade],
            Some(r),
        );
        r
    }
    fn fade_background_music(&mut self, target_db: f32, rate: f32) {
        self.inner.fade_background_music(target_db, rate);
        let m = "FadeClientBackgroundMusic";
        self.log.call(self.frame, m, &[], &[target_db, rate], None);
    }
    fn fade_background_ambient(&mut self, target_db: f32, rate: f32) {
        self.inner.fade_background_ambient(target_db, rate);
        let m = "FadeClientBackgroundAmbient";
        self.log.call(self.frame, m, &[], &[target_db, rate], None);
    }
    fn push_ducking(&mut self) {
        self.inner.push_ducking();
        let m = "PushClientSoundDucking";
        self.log.call(self.frame, m, &[], &[], None);
    }
    fn pop_ducking(&mut self) {
        self.inner.pop_ducking();
        let m = "PopClientSoundDucking";
        self.log.call(self.frame, m, &[], &[], None);
    }
    fn stop_all_except(&mut self, keep: u32) {
        self.inner.stop_all_except(keep);
        let m = "StopAllClientSoundsExceptArch";
        self.log.call(self.frame, m, &[keep], &[], None);
    }
    fn snap_audio_fade(&mut self, value: f32) {
        self.inner.snap_audio_fade(value);
        let m = "SnapClientAudioFade";
        self.log.call(self.frame, m, &[], &[value], None);
    }
    fn set_audio_fade(&mut self, target: f32, seconds: f32) {
        // The reference writes the record first: the arguments as given.
        let m = "SetClientAudioFade";
        self.log.call(self.frame, m, &[], &[target, seconds], None);
        self.inner.set_audio_fade(target, seconds);
    }
    fn music_fade_time(&self) -> f32 {
        self.inner.music_fade_time()
    }
    /// Not a logged call: the C++ hook logs the calls that change the sound.
    fn background_music_finished(&mut self) -> bool {
        self.inner.background_music_finished()
    }
    // `PlayClientSoundArch` and the source calls are not logged by the
    // reference's oracle.
    fn has_voice(&self, voice: u32) -> bool {
        self.inner.has_voice(voice)
    }
    fn voice_priority(&self, voice: u32, msg: u32) -> Option<i32> {
        self.inner.voice_priority(voice, msg)
    }
    fn play_voice_line(&mut self, voice: u32, msg: u32, attenuation: f32) -> Option<SourceKey> {
        self.inner.play_voice_line(voice, msg, attenuation)
    }
    fn source_finished(&self, key: SourceKey) -> bool {
        self.inner.source_finished(key)
    }
    fn set_source_attenuation(&mut self, key: SourceKey, db: f32) {
        self.inner.set_source_attenuation(key, db);
    }
    fn release_source(&mut self, key: SourceKey) {
        self.inner.release_source(key);
    }
}
