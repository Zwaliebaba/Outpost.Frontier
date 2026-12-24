//! The game's calls into the client's sounds (P5.5): the background music
//! and ambience, their fades, the ducking, stop-all and the master fade
//! (`menu_sound_arch.cpp`, `sound_config.cpp`), behind [`SoundCalls`] so
//! the game's code runs over the client's sound layer ([`SoundLayer`]) and
//! the oracle can log each call ([`Logged`], `audio.jsonl`).

use neuron_client::audio::client::source::ArchRef;
use neuron_client::audio::client::streamed::Background;
use neuron_client::audio::client::{
    ClientSound, InstanceFrame, PlayKey, SoundEnv, SourceKey, SourceStart,
};
use neuron_core::scene::InstanceId;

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
    /// `PreloadClientSoundArchesByCategory(mask)`: the `[Sound]`s whose
    /// `persistent` category is in `mask` (1 space, 2 the bases) loaded,
    /// each that is not. Not logged: the reference's `audio.jsonl` has no
    /// hook in it. Nothing by default.
    fn preload_category(&mut self, _mask: u32) {}
    /// `UnloadClientSoundArchesByCategory(mask)`: the same walk's release,
    /// of those that are not loaded, as the reference tests it, so that a
    /// loaded one stays for the run. Not logged. Nothing by default.
    fn unload_category(&mut self, _mask: u32) {}
    /// `PauseAllClientSounds`: every playing source paused (the local
    /// server tick's first pause in single player).
    fn pause_all(&mut self) {}
    /// A window's UI sound call (`menu_ui_init.cpp`) through `table`'s
    /// slots. Not logged: the reference's `audio.jsonl` has no hook in
    /// these calls. Nothing by default.
    fn play_ui_sound(
        &mut self,
        table: &mut crate::ui_sounds::UiSoundTable,
        call: &crate::ui_sounds::UiSoundCall,
    ) {
        let _ = (table, call);
    }
    /// `IsAnyUiSoundPlaying`: a source of a UI sound slot's cached
    /// archetype plays. Not logged. False by default.
    fn any_ui_sound_playing(&mut self, table: &crate::ui_sounds::UiSoundTable) -> bool {
        let _ = table;
        false
    }
    /// `ResumePausedClientSounds`: every paused source resumed (the tick's
    /// last resume in single player).
    fn resume_paused(&mut self) {}
    /// `SnapClientAudioFade`.
    fn snap_audio_fade(&mut self, value: f32);
    /// `SetClientAudioFade`.
    fn set_audio_fade(&mut self, target: f32, seconds: f32);
    /// `GetClientDuckingConfig`'s `music_fade_time`.
    fn music_fade_time(&self) -> f32;
    /// `BindClientBackgroundMusic` and its source's `IsFinished`: false
    /// without a background music source.
    fn background_music_finished(&mut self) -> bool;
    /// `BindClientBackgroundMusic` finds a background music source.
    fn background_music_bound(&mut self) -> bool {
        false
    }
    /// `LookupClientVoice(voice)` found a profile (the HUD's comm).
    fn has_voice(&self, _voice: u32) -> bool {
        false
    }
    /// The profile's `script =` names (`VoiceProfile::GetScripts`), empty
    /// without the profile.
    fn voice_scripts(&self, _voice: u32) -> Vec<Vec<u8>> {
        Vec::new()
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
    /// `PlayClientSoundArchIfIdle` of a voice line (the NeuroNet's voice
    /// queue): nothing while a source plays the line; the play key's flag
    /// bit 2 when asked; the source's handle, `None` when it did not start.
    fn play_voice_line_if_idle(
        &mut self,
        _voice: u32,
        _msg: u32,
        _key_bit2: bool,
    ) -> Option<SourceKey> {
        None
    }
    /// The source's `IsFinished` (a released source is finished).
    fn source_finished(&self, _key: SourceKey) -> bool {
        true
    }
    /// The source's length in milliseconds (`SourceDurationMs`), 0 without
    /// one: for the play-test trace.
    fn source_duration_ms(&self, _key: SourceKey) -> u32 {
        0
    }
    /// The source's `SetAttenuation` (dB).
    fn set_source_attenuation(&mut self, _key: SourceKey, _db: f32) {}
    /// The source's `SetPan`.
    fn set_source_pan(&mut self, _key: SourceKey, _pan: f32) {}
    /// The sound configuration (`[Ducking]`, the dialogue's pan).
    fn sound_config(&self) -> neuron_client::audio::client::config::SoundConfig {
        neuron_client::audio::client::config::SoundConfig::default()
    }
    /// The sources' starts since the last call, for the oracle's
    /// `sources.jsonl` ([`neuron_client::audio::client::ClientSound::
    /// take_source_starts`]).
    fn take_source_starts(&mut self) -> Vec<SourceStart> {
        Vec::new()
    }
    /// The source's `Stop` and `Release`.
    fn release_source(&mut self, _key: SourceKey) {}
    /// `SetClientSoundSourceType(source, category)`: the source's mix
    /// category.
    fn set_source_category(&mut self, _key: SourceKey, _category: i32) {}
    /// The calls a scene script's sounds make, when the client has sounds.
    fn script_sounds(&mut self) -> Option<&mut dyn ScriptSoundCalls> {
        None
    }
    /// `SetClientAudioFadeTargetRate`.
    fn set_audio_fade_target_rate(&mut self, _target: f32, _rate: f32) {}
    /// The sounds' `rand` draws from `shared` from now on (the
    /// single-player process's one CRT state).
    fn link_rand(&mut self, _shared: &neuron_core::rng::SharedCrtState) {}
    /// `TickClientAudioFade`: whether the master fade moved or was snapped
    /// since the last tick.
    fn tick_audio_fade(&mut self, _dt: f32) -> bool {
        false
    }
    /// `GetClientDuckingConfig`'s down-by and down-time for the audio
    /// mode.
    fn ducking(&self) -> (f32, f32) {
        (0.0, 0.0)
    }
    /// The oracle mode's `locaudio` record (`OracleOnLocationAudio`);
    /// nothing outside it.
    fn oracle_location_audio(&mut self, _location: u32, _keep_audio: bool) {}
    /// `SetClientAudioMode`: the mode the sources' category terms and the
    /// ducking pair (`GetClientDuckingConfig`: 3 is the RTC pair) read.
    fn set_audio_mode(&mut self, _mode: i32) {}
}

/// The calls where nothing plays (a client without its sound layer, as in
/// the tests): the backgrounds are not set, the rest does nothing, and the
/// music's fade time is the given one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Silent {
    /// What `music_fade_time` answers.
    pub music_fade_time: f32,
    /// The last `SetClientAudioMode`.
    pub audio_mode: i32,
    /// The `persistent` categories preloaded and not unloaded since.
    pub categories: u32,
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
    fn preload_category(&mut self, mask: u32) {
        self.categories |= mask;
    }
    fn unload_category(&mut self, mask: u32) {
        self.categories &= !mask;
    }
    fn snap_audio_fade(&mut self, _: f32) {}
    fn set_audio_fade(&mut self, _: f32, _: f32) {}
    fn music_fade_time(&self) -> f32 {
        self.music_fade_time
    }
    fn background_music_finished(&mut self) -> bool {
        false
    }
    fn set_audio_mode(&mut self, mode: i32) {
        self.audio_mode = mode;
    }
}

/// The client's sound sources an object owns (`CreateClientSoundSource3D`
/// and the `ISoundSource` calls on it): an effect's or an equipment
/// item's 3D sound, posed on an engine instance or placed in the world.
pub trait SoundSources {
    /// `CreateClientSoundSource3D`: a positioned source with one
    /// reference; none when the client has no sounds.
    fn create_source_3d(&mut self) -> Option<SourceKey>;
    /// `CreateClientSoundSource`: a source without a place, with one
    /// reference; none when the client has no sounds.
    fn create_source_2d(&mut self) -> Option<SourceKey>;
    /// `SetPose(engine_index, local)`: attached to `attach` (-1 for none)
    /// at the local transform's position (words 9 to 11, as the reference
    /// reads it; the orientation is not kept).
    fn set_pose(&mut self, source: SourceKey, attach: Option<InstanceId>, local: &[f32; 12]);
    /// Slot 35: the world position (in the attached instance's frame when
    /// attached).
    fn set_world_position(&mut self, source: SourceKey, world: [f32; 3]);
    /// `SetVelocity`.
    fn set_velocity(&mut self, source: SourceKey, velocity: [f32; 3]);
    /// `SetLooping`.
    fn set_looping(&mut self, source: SourceKey, looping: bool);
    /// `Start(arch, extra)` with the `[Sound]` archetype of `sound_id`
    /// (`CreateID` of its nickname): false for an unknown one or one that
    /// does not start.
    fn start(&mut self, source: SourceKey, sound_id: u32, extra: i32) -> bool;
    /// Slot 5: the source is in the playing list.
    fn is_active(&self, source: SourceKey) -> bool;
    /// `Stop`.
    fn stop(&mut self, source: SourceKey);
    /// `AddRef`.
    fn add_ref(&mut self, source: SourceKey);
    /// The frame of `instance` this frame, which the sources attached to
    /// it follow: its world transform (the 3x3 row by row, then the
    /// translation) and its game object's velocity. `None` forgets it,
    /// and the engine's own instance answers again; clear it when the
    /// instance goes.
    fn set_instance_frame(&mut self, instance: InstanceId, frame: Option<([f32; 12], [f32; 3])>);
    /// `Release`: the references left (at 0 the source is gone).
    fn release(&mut self, source: SourceKey) -> i32;
    /// Slot 39 (`GetAttachHandle`): the instance `SetPose` attached the
    /// source to, -1 for none (a source that is gone answers -1).
    fn attach_handle(&self, source: SourceKey) -> i32;
    /// `SetAttenuation` (vtable +0x80): the source's own attenuation in
    /// decibels.
    fn set_attenuation(&mut self, source: SourceKey, db: f32);
    /// `SetPitch` (vtable +0x98).
    fn set_pitch(&mut self, source: SourceKey, pitch: f32);
    /// `SetStartOffset` (vtable +0x64): a playing source rewound to
    /// `offset` milliseconds.
    fn set_start_offset(&mut self, source: SourceKey, offset: i32);
    /// `SetClientSoundSourceCone(inner, outer)` and
    /// `SetClientSoundSourceConeOutsideVolume(outside)`. Nothing by
    /// default.
    fn set_cone(&mut self, source: SourceKey, inner: f32, outer: f32, outside: f32) {
        let _ = (source, inner, outer, outside);
    }
    /// The cone's direction, in the attached instance's frame when attached:
    /// the answer of a source class with its own `GetConeOrientation`.
    /// Nothing by default.
    fn set_cone_direction(&mut self, source: SourceKey, direction: [f32; 3]) {
        let _ = (source, direction);
    }
}

/// The client's sound archetypes the game asks about and plays without a
/// source of its own (`menu_sound_arch.cpp`'s archetype calls), by the
/// `[Sound]` nickname id.
pub trait SoundArchetypes {
    /// Slot 6 (`GetAttenuation`); 0 for an unknown archetype.
    fn arch_attenuation(&self, sound_id: u32) -> i32;
    /// Slot 11 (`GetRandomPitch`), from the client's sound generator; 0
    /// for an unknown archetype.
    fn random_pitch(&mut self, sound_id: u32) -> f32;
    /// Slot 12 (`GetClientSoundArchLinked`): the level-of-detail link's id;
    /// none for an unknown archetype or no link.
    fn linked_id(&mut self, sound_id: u32) -> Option<u32>;
    /// `LookupClientSoundArch` then, when found, `AcquireClientSoundArch`
    /// (`PreloadClientSoundArch`): whether the archetype is known.
    fn preload(&mut self, sound_id: u32) -> bool;
    /// `ReleaseClientSoundArch` (slot 4) of a known archetype.
    fn release_arch(&mut self, sound_id: u32);
    /// `PlayClientSoundArch(arch, no key, no handle, 0)`: a plain source
    /// started on the archetype; false for an unknown one or one that does
    /// not start.
    fn play_2d(&mut self, sound_id: u32) -> bool;
    /// `PlayClientSoundArch(arch, key, no handle, 0)` with a key whose
    /// flags are 2 (positioned) and whose position is `position`: the
    /// source started there (its random pitch drawn); false for an
    /// unknown archetype or one that does not play.
    fn play_positioned(&mut self, sound_id: u32, position: [f32; 3]) -> bool;
    /// `LookupClientSoundArch`: the archetype is known (nothing acquired).
    fn is_known(&self, sound_id: u32) -> bool;
}

impl SoundSources for Silent {
    fn create_source_3d(&mut self) -> Option<SourceKey> {
        None
    }
    fn create_source_2d(&mut self) -> Option<SourceKey> {
        None
    }
    fn set_pose(&mut self, _: SourceKey, _: Option<InstanceId>, _: &[f32; 12]) {}
    fn add_ref(&mut self, _: SourceKey) {}
    fn set_instance_frame(&mut self, _: InstanceId, _: Option<([f32; 12], [f32; 3])>) {}
    fn set_world_position(&mut self, _: SourceKey, _: [f32; 3]) {}
    fn set_velocity(&mut self, _: SourceKey, _: [f32; 3]) {}
    fn set_looping(&mut self, _: SourceKey, _: bool) {}
    fn start(&mut self, _: SourceKey, _: u32, _: i32) -> bool {
        false
    }
    fn is_active(&self, _: SourceKey) -> bool {
        false
    }
    fn stop(&mut self, _: SourceKey) {}
    fn release(&mut self, _: SourceKey) -> i32 {
        0
    }
    fn attach_handle(&self, _: SourceKey) -> i32 {
        -1
    }
    fn set_attenuation(&mut self, _: SourceKey, _: f32) {}
    fn set_pitch(&mut self, _: SourceKey, _: f32) {}
    fn set_start_offset(&mut self, _: SourceKey, _: i32) {}
}

impl SoundArchetypes for Silent {
    fn arch_attenuation(&self, _: u32) -> i32 {
        0
    }
    fn random_pitch(&mut self, _: u32) -> f32 {
        0.0
    }
    fn linked_id(&mut self, _: u32) -> Option<u32> {
        None
    }
    fn preload(&mut self, _: u32) -> bool {
        false
    }
    fn release_arch(&mut self, _: u32) {}
    fn play_2d(&mut self, _: u32) -> bool {
        false
    }
    fn play_positioned(&mut self, _: u32, _: [f32; 3]) -> bool {
        false
    }
    fn is_known(&self, _: u32) -> bool {
        false
    }
}

impl SoundSources for SoundLayer<'_, '_> {
    fn create_source_3d(&mut self) -> Option<SourceKey> {
        Some(self.sound.create_source(true))
    }
    fn create_source_2d(&mut self) -> Option<SourceKey> {
        Some(self.sound.create_source(false))
    }
    fn set_pose(&mut self, source: SourceKey, attach: Option<InstanceId>, local: &[f32; 12]) {
        let attach = attach.map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
        if let Some(s) = self.sound.source_mut(source) {
            s.set_pose(attach, [local[9], local[10], local[11]]);
        }
    }
    fn add_ref(&mut self, source: SourceKey) {
        if self.sound.source(source).is_some() {
            self.sound.add_ref(source);
        }
    }
    fn set_instance_frame(&mut self, instance: InstanceId, frame: Option<([f32; 12], [f32; 3])>) {
        if let Ok(i) = i32::try_from(instance.index()) {
            let frame = frame.map(|(transform, velocity)| InstanceFrame {
                transform,
                velocity,
            });
            self.sound.set_instance_frame(i, frame);
        }
    }
    fn set_world_position(&mut self, source: SourceKey, world: [f32; 3]) {
        if self.sound.source(source).is_some() {
            self.sound.set_world_position(&self.env, source, world);
        }
    }
    fn set_velocity(&mut self, source: SourceKey, velocity: [f32; 3]) {
        if let Some(s) = self.sound.source_mut(source) {
            s.set_velocity(velocity);
        }
    }
    fn set_looping(&mut self, source: SourceKey, looping: bool) {
        if let Some(s) = self.sound.source_mut(source) {
            s.set_looping(looping);
        }
    }
    fn start(&mut self, source: SourceKey, sound_id: u32, extra: i32) -> bool {
        let Some(arch) = self.sound.sound_by_id(sound_id) else {
            return false;
        };
        self.sound.source(source).is_some() && self.sound.start(&mut self.env, source, arch, extra)
    }
    fn is_active(&self, source: SourceKey) -> bool {
        source_active(self.sound, source)
    }
    fn stop(&mut self, source: SourceKey) {
        if self.sound.source(source).is_some() {
            self.sound.stop(&mut self.env, source);
        }
    }
    fn release(&mut self, source: SourceKey) -> i32 {
        if self.sound.source(source).is_none() {
            return 0;
        }
        self.sound.release(&mut self.env, source)
    }
    fn attach_handle(&self, source: SourceKey) -> i32 {
        source_attach(self.sound, source)
    }
    fn set_attenuation(&mut self, source: SourceKey, db: f32) {
        self.sound.set_attenuation(&mut self.env, source, db);
    }
    fn set_pitch(&mut self, source: SourceKey, pitch: f32) {
        if let Some(s) = self.sound.source_mut(source) {
            s.set_pitch(pitch);
        }
    }
    fn set_cone(&mut self, source: SourceKey, inner: f32, outer: f32, outside: f32) {
        if let Some(s) = self.sound.source_mut(source) {
            s.set_cone(inner, outer);
            s.set_cone_outside_volume(outside);
        }
    }
    fn set_cone_direction(&mut self, source: SourceKey, direction: [f32; 3]) {
        if let Some(s) = self.sound.source_mut(source) {
            s.set_cone_direction(direction);
        }
    }
    fn set_start_offset(&mut self, source: SourceKey, offset: i32) {
        if self.sound.source(source).is_some() {
            self.sound.set_start_offset(&self.env, source, offset);
        }
    }
}

impl SoundArchetypes for SoundLayer<'_, '_> {
    fn arch_attenuation(&self, sound_id: u32) -> i32 {
        self.sound.sound_attenuation(sound_id)
    }
    fn random_pitch(&mut self, sound_id: u32) -> f32 {
        self.sound.sound_random_pitch(&mut self.env, sound_id)
    }
    fn linked_id(&mut self, sound_id: u32) -> Option<u32> {
        self.sound.sound_linked(&mut self.env, sound_id)
    }
    fn preload(&mut self, sound_id: u32) -> bool {
        let Some(arch) = self.sound.sound_by_id(sound_id) else {
            return false;
        };
        self.sound.acquire(&mut self.env, arch);
        true
    }
    fn release_arch(&mut self, sound_id: u32) {
        if let Some(arch) = self.sound.sound_by_id(sound_id) {
            self.sound.release_arch(&mut self.env, arch);
        }
    }
    fn play_2d(&mut self, sound_id: u32) -> bool {
        let Some(arch) = self.sound.sound_by_id(sound_id) else {
            return false;
        };
        self.sound.play(&mut self.env, arch, None, false).0
    }
    fn play_positioned(&mut self, sound_id: u32, position: [f32; 3]) -> bool {
        let Some(arch) = self.sound.sound_by_id(sound_id) else {
            return false;
        };
        let key = neuron_client::audio::client::PlayKey {
            start: 0,
            flags: 2,
            position,
            attenuation: 0.0,
        };
        self.sound.play(&mut self.env, arch, Some(&key), false).0
    }
    fn is_known(&self, sound_id: u32) -> bool {
        self.sound.sound_by_id(sound_id).is_some()
    }
}

/// Slot 5 of `source`: in the playing list (false for a source that is
/// gone).
#[must_use]
pub fn source_active(sound: &ClientSound, source: SourceKey) -> bool {
    sound.source(source).is_some_and(|s| s.is_playing())
}

/// Slot 39 of `source`: its attached instance, -1 for none or a source
/// that is gone.
#[must_use]
pub fn source_attach(sound: &ClientSound, source: SourceKey) -> i32 {
    sound
        .source(source)
        .and_then(|s| s.spatial)
        .map_or(-1, |s| s.attach)
}

/// The client's sound layer for one call.
pub struct SoundLayer<'a, 'b> {
    /// The client's sounds.
    pub sound: &'a mut ClientSound,
    /// The mixer, device, data and clock.
    pub env: SoundEnv<'b>,
}

/// The calls a scene script's sounds make (`SceneScript_Sound`).
pub trait ScriptSoundCalls {
    /// `PlayClientSoundArch(arch, key, &handle, 0)` with the `[Sound]`
    /// archetype of `sound_id`, the key's start offset and flags (bit 0
    /// looping, bit 1 positioned, bit 2 streamed): its source, none for
    /// an unknown archetype or one that does not play.
    fn play_keyed(&mut self, sound_id: u32, flags: u8, offset: u32) -> Option<SourceKey>;
    /// `PlayClientSoundArch(arch, key, &handle, 0)` with the key's flags
    /// and position (`FEngineSoundKey`): the source, none for an unknown
    /// archetype or one that does not play.
    fn play_at(&mut self, sound_id: u32, flags: u8, position: [f32; 3]) -> Option<SourceKey>;
    /// The source's `SetLooping` (slot 34).
    fn set_source_looping(&mut self, source: SourceKey, looping: bool);
    /// The source's `SetAttenuation` (slot 32).
    fn set_source_db(&mut self, source: SourceKey, db: f32);
    /// The source's world position (slot 35).
    fn set_source_position(&mut self, source: SourceKey, position: [f32; 3]);
    /// `Archetype::ISound::IsStreamer`.
    fn is_streamer(&self, sound_id: u32) -> bool;
    /// The handle stopped (slot 24) and released.
    fn stop_release(&mut self, source: SourceKey);
    /// `RefreshSound`'s slots 32, 33 and 35: the attenuation, the pan and
    /// the world position.
    fn refresh(&mut self, source: SourceKey, attenuation: f32, pan: f32, position: [f32; 3]);
    /// `LookupClientVoice(profile)` and its `FindMessage(msg)`:
    /// `Err(None)` without the profile, `Err(Some(name))` (the profile's
    /// name) without the line.
    ///
    /// # Errors
    ///
    /// As above.
    fn voice_check(&self, profile: u32, msg: u32) -> Result<(), Option<Vec<u8>>>;
    /// `BindClientBackgroundMusic` (`music`) or `BindClientBackgroundAmbient`:
    /// the room's background source, none without one.
    fn background_source(&self, music: bool) -> Option<SourceKey>;
    /// `BindClientBackgroundMusic` / `BindClientBackgroundAmbient`
    /// (`BindSource`): the room's background source as it is now, with a
    /// reference the caller owns (`AddRef`); none without one.
    fn bind_background(&mut self, music: bool) -> Option<SourceKey>;
    /// `Release` of a reference the caller owns, the source not stopped
    /// (it is torn down at its last reference).
    fn release_source(&mut self, source: SourceKey);
    /// `GetClientAudioFade`: the master fade's current value.
    fn audio_fade(&self) -> f32;
    /// A voice line's `PlayClientSoundArch` with the key's start offset
    /// and flags: its source (none when it does not play); `Err(None)` for
    /// a profile that does not exist, `Err(Some(name))` for one (of that
    /// nickname) without the message (`ResolveVoice`'s reports).
    ///
    /// # Errors
    ///
    /// As above.
    fn play_voice(
        &mut self,
        profile: u32,
        msg: u32,
        flags: u8,
        offset: u32,
    ) -> Result<Option<SourceKey>, Option<Vec<u8>>>;
    /// `PlayClientSoundArch(arch, key, &handle, 1)`: a streamed sound's
    /// source with its stream opened (`AltStart`), not playing.
    fn prestart(&mut self, sound_id: u32, flags: u8) -> Option<SourceKey>;
    /// `RestartClientStreamedSound(source, arch, offset)`.
    fn restart_streamed(&mut self, source: SourceKey, sound_id: u32, offset: u32);
    /// `Archetype::ISound::Acquire` of a `[Sound]` archetype or a voice
    /// line (true for a voice line).
    fn acquire_arch(&mut self, sound_id: Option<u32>, voice: Option<(u32, u32)>);
    /// `Archetype::ISound::Release`.
    fn release_arch(&mut self, sound_id: Option<u32>, voice: Option<(u32, u32)>);
    /// Slot 29 (`IsFinished`) of a source.
    fn is_finished(&self, source: SourceKey) -> bool;
}

impl ScriptSoundCalls for SoundLayer<'_, '_> {
    fn play_at(&mut self, sound_id: u32, flags: u8, position: [f32; 3]) -> Option<SourceKey> {
        let arch = self.sound.sound_by_id(sound_id)?;
        let key = neuron_client::audio::client::PlayKey {
            start: 0,
            flags,
            position,
            attenuation: 0.0,
        };
        self.sound.play(&mut self.env, arch, Some(&key), true).1
    }
    fn set_source_looping(&mut self, source: SourceKey, looping: bool) {
        if let Some(s) = self.sound.source_mut(source) {
            s.set_looping(looping);
        }
    }
    fn set_source_db(&mut self, source: SourceKey, db: f32) {
        self.sound.set_attenuation(&mut self.env, source, db);
    }
    fn play_keyed(&mut self, sound_id: u32, flags: u8, offset: u32) -> Option<SourceKey> {
        let arch = self.sound.sound_by_id(sound_id)?;
        let key = neuron_client::audio::client::PlayKey {
            start: offset,
            flags,
            position: [0.0; 3],
            attenuation: 0.0,
        };
        self.sound.play(&mut self.env, arch, Some(&key), true).1
    }
    fn prestart(&mut self, sound_id: u32, flags: u8) -> Option<SourceKey> {
        let arch = self.sound.sound_by_id(sound_id)?;
        let key = neuron_client::audio::client::PlayKey {
            start: 0,
            flags,
            position: [0.0; 3],
            attenuation: 0.0,
        };
        self.sound.play_alt(&mut self.env, arch, Some(&key)).1
    }
    fn restart_streamed(&mut self, source: SourceKey, sound_id: u32, offset: u32) {
        if let Some(arch) = self.sound.sound_by_id(sound_id) {
            let _ = self
                .sound
                .restart_streamed(&mut self.env, source, arch, offset.cast_signed());
        }
    }
    fn acquire_arch(&mut self, sound_id: Option<u32>, voice: Option<(u32, u32)>) {
        let arch = match (sound_id, voice) {
            (_, Some((profile, msg))) => self.sound.voice_line(profile, msg),
            (Some(id), None) => self.sound.sound_by_id(id),
            _ => None,
        };
        if let Some(arch) = arch {
            let _ = self.sound.acquire(&mut self.env, arch);
        }
    }
    fn is_finished(&self, source: SourceKey) -> bool {
        self.sound.source(source).is_some_and(|s| s.is_finished())
    }
    fn release_arch(&mut self, sound_id: Option<u32>, voice: Option<(u32, u32)>) {
        let arch = match (sound_id, voice) {
            (_, Some((profile, msg))) => self.sound.voice_line(profile, msg),
            (Some(id), None) => self.sound.sound_by_id(id),
            _ => None,
        };
        if let Some(arch) = arch {
            let _ = self.sound.release_arch(&mut self.env, arch);
        }
    }
    fn voice_check(&self, profile: u32, msg: u32) -> Result<(), Option<Vec<u8>>> {
        let Some(p) = self.sound.voices.get(profile) else {
            return Err(None);
        };
        if self.sound.voice_line(profile, msg).is_none() {
            return Err(Some(p.name.clone()));
        }
        Ok(())
    }
    fn play_voice(
        &mut self,
        profile: u32,
        msg: u32,
        flags: u8,
        offset: u32,
    ) -> Result<Option<SourceKey>, Option<Vec<u8>>> {
        let Some(p) = self.sound.voices.get(profile) else {
            return Err(None);
        };
        let Some(arch) = self.sound.voice_line(profile, msg) else {
            return Err(Some(p.name.clone()));
        };
        let key = neuron_client::audio::client::PlayKey {
            start: offset,
            flags,
            position: [0.0; 3],
            attenuation: 0.0,
        };
        Ok(self.sound.play(&mut self.env, arch, Some(&key), true).1)
    }
    fn is_streamer(&self, sound_id: u32) -> bool {
        matches!(self.sound.sound_by_id(sound_id), Some(ArchRef::Sound(id))
            if self.sound.sounds.get(id).is_some_and(|a| a.is_streamer()))
    }
    fn stop_release(&mut self, source: SourceKey) {
        if self.sound.source(source).is_some() {
            self.sound.stop(&mut self.env, source);
            self.sound.release(&mut self.env, source);
        }
    }
    fn background_source(&self, music: bool) -> Option<SourceKey> {
        self.sound.background(if music {
            neuron_client::audio::client::streamed::Background::Music
        } else {
            neuron_client::audio::client::streamed::Background::Ambient
        })
    }
    fn bind_background(&mut self, music: bool) -> Option<SourceKey> {
        let key = self.background_source(music)?;
        self.sound.add_ref(key);
        Some(key)
    }
    fn release_source(&mut self, source: SourceKey) {
        if self.sound.source(source).is_some() {
            self.sound.release(&mut self.env, source);
        }
    }
    fn refresh(&mut self, source: SourceKey, attenuation: f32, pan: f32, position: [f32; 3]) {
        self.sound
            .set_attenuation(&mut self.env, source, attenuation);
        self.sound.set_pan(&mut self.env, source, pan);
        self.set_source_position(source, position);
    }
    fn set_source_position(&mut self, source: SourceKey, position: [f32; 3]) {
        if self.sound.source(source).is_some() {
            self.sound.set_world_position(&self.env, source, position);
        }
    }
    fn audio_fade(&self) -> f32 {
        self.sound.fade.current
    }
}

impl SoundCalls for SoundLayer<'_, '_> {
    fn script_sounds(&mut self) -> Option<&mut dyn ScriptSoundCalls> {
        Some(self)
    }
    fn link_rand(&mut self, shared: &neuron_core::rng::SharedCrtState) {
        self.sound.rand.link(shared);
    }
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
    fn preload_category(&mut self, mask: u32) {
        self.sound.preload_category(&mut self.env, mask);
    }
    fn unload_category(&mut self, mask: u32) {
        self.sound.unload_category(&mut self.env, mask);
    }
    fn stop_all_except(&mut self, keep: u32) {
        let keep = (keep != 0).then_some(ArchRef::Sound(keep));
        self.sound.stop_all_except(&mut self.env, keep);
    }
    fn pause_all(&mut self) {
        self.sound.pause_all(&mut self.env);
    }
    fn play_ui_sound(
        &mut self,
        table: &mut crate::ui_sounds::UiSoundTable,
        call: &crate::ui_sounds::UiSoundCall,
    ) {
        table.apply(call, self.sound, &mut self.env);
    }
    fn any_ui_sound_playing(&mut self, table: &crate::ui_sounds::UiSoundTable) -> bool {
        table.any_playing(self.sound)
    }
    fn resume_paused(&mut self) {
        self.sound.resume_paused(&mut self.env);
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
    fn background_music_bound(&mut self) -> bool {
        self.sound.background(Background::Music).is_some()
    }
    fn has_voice(&self, voice: u32) -> bool {
        self.sound.voices.get(voice).is_some()
    }
    fn voice_scripts(&self, voice: u32) -> Vec<Vec<u8>> {
        self.sound
            .voices
            .get(voice)
            .map_or_else(Vec::new, |p| p.scripts.clone())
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
    fn play_voice_line_if_idle(
        &mut self,
        voice: u32,
        msg: u32,
        key_bit2: bool,
    ) -> Option<SourceKey> {
        let arch = self.sound.voice_line(voice, msg)?;
        let key = PlayKey {
            flags: if key_bit2 { 4 } else { 0 },
            ..PlayKey::default()
        };
        let (started, handle) = self
            .sound
            .play_if_idle(&mut self.env, arch, Some(&key), true);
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
    fn source_duration_ms(&self, key: SourceKey) -> u32 {
        self.sound.source(key).map_or(0, |s| s.duration_ms())
    }
    fn set_source_attenuation(&mut self, key: SourceKey, db: f32) {
        self.sound.set_attenuation(&mut self.env, key, db);
    }
    fn set_source_pan(&mut self, key: SourceKey, pan: f32) {
        self.sound.set_pan(&mut self.env, key, pan);
    }
    fn take_source_starts(&mut self) -> Vec<SourceStart> {
        self.sound.take_source_starts()
    }
    fn sound_config(&self) -> neuron_client::audio::client::config::SoundConfig {
        self.sound.config
    }
    fn release_source(&mut self, key: SourceKey) {
        if self.sound.source(key).is_some() {
            self.sound.stop(&mut self.env, key);
            self.sound.release(&mut self.env, key);
        }
    }
    fn set_source_category(&mut self, key: SourceKey, category: i32) {
        if let Some(source) = self.sound.source_mut(key) {
            source.category = category;
        }
    }
    fn set_audio_fade_target_rate(&mut self, target: f32, rate: f32) {
        self.sound.fade.set_target_rate(target, rate);
    }
    fn tick_audio_fade(&mut self, dt: f32) -> bool {
        self.sound.fade.tick(dt)
    }
    fn ducking(&self) -> (f32, f32) {
        self.sound.config.ducking()
    }
    fn set_audio_mode(&mut self, mode: i32) {
        self.sound.config.audio_mode = mode;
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
    fn link_rand(&mut self, shared: &neuron_core::rng::SharedCrtState) {
        self.inner.link_rand(shared);
    }
    fn set_source_pan(&mut self, key: SourceKey, pan: f32) {
        self.inner.set_source_pan(key, pan);
    }
    fn take_source_starts(&mut self) -> Vec<SourceStart> {
        self.inner.take_source_starts()
    }
    fn sound_config(&self) -> neuron_client::audio::client::config::SoundConfig {
        self.inner.sound_config()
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
    fn preload_category(&mut self, mask: u32) {
        self.inner.preload_category(mask);
    }
    fn unload_category(&mut self, mask: u32) {
        self.inner.unload_category(mask);
    }
    fn stop_all_except(&mut self, keep: u32) {
        self.inner.stop_all_except(keep);
        let m = "StopAllClientSoundsExceptArch";
        self.log.call(self.frame, m, &[keep], &[], None);
    }
    fn play_ui_sound(
        &mut self,
        table: &mut crate::ui_sounds::UiSoundTable,
        call: &crate::ui_sounds::UiSoundCall,
    ) {
        self.inner.play_ui_sound(table, call);
    }
    fn any_ui_sound_playing(&mut self, table: &crate::ui_sounds::UiSoundTable) -> bool {
        self.inner.any_ui_sound_playing(table)
    }
    fn pause_all(&mut self) {
        self.inner.pause_all();
        let m = "PauseAllClientSounds";
        self.log.call(self.frame, m, &[], &[], None);
    }
    fn resume_paused(&mut self) {
        self.inner.resume_paused();
        let m = "ResumePausedClientSounds";
        self.log.call(self.frame, m, &[], &[], None);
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
    fn background_music_bound(&mut self) -> bool {
        self.inner.background_music_bound()
    }
    // `PlayClientSoundArch` and the source calls are not logged by the
    // reference's oracle.
    fn has_voice(&self, voice: u32) -> bool {
        self.inner.has_voice(voice)
    }
    fn voice_scripts(&self, voice: u32) -> Vec<Vec<u8>> {
        self.inner.voice_scripts(voice)
    }
    fn voice_priority(&self, voice: u32, msg: u32) -> Option<i32> {
        self.inner.voice_priority(voice, msg)
    }
    fn play_voice_line(&mut self, voice: u32, msg: u32, attenuation: f32) -> Option<SourceKey> {
        self.inner.play_voice_line(voice, msg, attenuation)
    }
    fn play_voice_line_if_idle(
        &mut self,
        voice: u32,
        msg: u32,
        key_bit2: bool,
    ) -> Option<SourceKey> {
        self.inner.play_voice_line_if_idle(voice, msg, key_bit2)
    }
    fn source_finished(&self, key: SourceKey) -> bool {
        self.inner.source_finished(key)
    }
    fn source_duration_ms(&self, key: SourceKey) -> u32 {
        self.inner.source_duration_ms(key)
    }
    fn set_source_attenuation(&mut self, key: SourceKey, db: f32) {
        self.inner.set_source_attenuation(key, db);
    }
    fn release_source(&mut self, key: SourceKey) {
        self.inner.release_source(key);
    }
    fn set_source_category(&mut self, key: SourceKey, category: i32) {
        self.inner.set_source_category(key, category);
    }
    fn script_sounds(&mut self) -> Option<&mut dyn ScriptSoundCalls> {
        self.inner.script_sounds()
    }
    fn set_audio_fade_target_rate(&mut self, target: f32, rate: f32) {
        self.inner.set_audio_fade_target_rate(target, rate);
        let m = "SetClientAudioFadeTargetRate";
        self.log.call(self.frame, m, &[], &[target, rate], None);
    }
    fn tick_audio_fade(&mut self, dt: f32) -> bool {
        self.inner.tick_audio_fade(dt)
    }
    fn ducking(&self) -> (f32, f32) {
        self.inner.ducking()
    }
    fn oracle_location_audio(&mut self, location: u32, keep_audio: bool) {
        self.log.location(self.frame, location, keep_audio);
    }
    /// Not a logged call: the reference's oracle has no hook in
    /// `SetClientAudioMode`.
    fn set_audio_mode(&mut self, mode: i32) {
        self.inner.set_audio_mode(mode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::audio::client::config::SoundOptions;
    use neuron_client::audio::client::{Attachments, WavFiles};
    use neuron_client::audio::mixer::Mixer;
    use neuron_client::engine::sound::SilentDevice;

    struct NoWavs;

    impl WavFiles for NoWavs {
        fn read(&self, _: &[u8], _: Option<&[u8]>) -> Option<Vec<u8>> {
            None
        }
    }

    /// Every instance sits 10 units along x.
    struct Shifted;

    impl Attachments for Shifted {
        fn to_world(&self, _: i32, l: [f32; 3]) -> [f32; 3] {
            [l[0] + 10.0, l[1], l[2]]
        }
        fn to_local(&self, _: i32, w: [f32; 3]) -> [f32; 3] {
            [w[0] - 10.0, w[1], w[2]]
        }
        fn direction_to_world(&self, _: i32, l: [f32; 3]) -> [f32; 3] {
            l
        }
        fn velocity(&self, _: i32) -> [f32; 3] {
            [0.0; 3]
        }
    }

    #[test]
    fn a_source_is_posed_placed_and_released() {
        let mut mixer = Mixer::new();
        let mut device = SilentDevice;
        let mut sound = ClientSound::new();
        let mut layer = SoundLayer {
            sound: &mut sound,
            env: SoundEnv {
                mixer: &mut mixer,
                device: &mut device,
                files: &NoWavs,
                options: SoundOptions::default(),
                now: 0,
                attachments: &Shifted,
            },
        };
        let s = layer.create_source_3d().expect("a source");
        let mut pose = [0.0; 12];
        pose[9..].copy_from_slice(&[1.0, 2.0, 3.0]);
        layer.set_pose(s, Some(InstanceId::from_index(3)), &pose);
        let spatial = layer.sound.source(s).and_then(|x| x.spatial).expect("3D");
        assert_eq!((spatial.attach, spatial.block[0]), (3, 1.0));
        // Attached, the world position is kept in the instance's frame.
        layer.set_world_position(s, [15.0, 0.0, 0.0]);
        let spatial = layer.sound.source(s).and_then(|x| x.spatial).expect("3D");
        assert_eq!(spatial.block[0], 5.0);
        layer.set_pose(
            s,
            None,
            &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        );
        layer.set_world_position(s, [15.0, 0.0, 0.0]);
        let spatial = layer.sound.source(s).and_then(|x| x.spatial).expect("3D");
        assert_eq!((spatial.attach, spatial.block[0]), (-1, 15.0));
        layer.set_looping(s, true);
        assert!(!layer.start(s, 0x1234, 0), "no such sound");
        assert!(!layer.is_active(s));
        layer.stop(s);
        layer.add_ref(s);
        assert_eq!(layer.release(s), 1, "the copy's reference");
        assert_eq!(layer.release(s), 0, "gone");
        assert_eq!(layer.release(s), 0, "a released source is ignored");

        // The game's frame of an instance comes before the attachments,
        // until it is forgotten.
        let s = layer.create_source_3d().expect("a source");
        let mut pose = [0.0; 12];
        pose[9..].copy_from_slice(&[1.0, 0.0, 0.0]);
        layer.set_pose(s, Some(InstanceId::from_index(4)), &pose);
        let mut moved = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        moved[9] = 100.0;
        layer.set_instance_frame(InstanceId::from_index(4), Some((moved, [0.0; 3])));
        layer.set_world_position(s, [150.0, 0.0, 0.0]);
        let spatial = layer.sound.source(s).and_then(|x| x.spatial).expect("3D");
        assert_eq!(spatial.block[0], 50.0, "in the game's frame");
        layer.set_instance_frame(InstanceId::from_index(4), None);
        layer.set_world_position(s, [150.0, 0.0, 0.0]);
        let spatial = layer.sound.source(s).and_then(|x| x.spatial).expect("3D");
        assert_eq!(spatial.block[0], 140.0, "the attachments again");
        assert_eq!(layer.release(s), 0);

        let mut silent = Silent::default();
        assert_eq!(silent.create_source_3d(), None);
    }

    /// `SetClientAudioMode(3)` selects the RTC ducking pair
    /// (`GetClientDuckingConfig`) and writes no `audio.jsonl` record: the
    /// reference's oracle has no hook in it.
    #[test]
    fn the_audio_mode_selects_the_rtc_ducking_and_is_not_logged() {
        let mut mixer = Mixer::new();
        let mut device = SilentDevice;
        let mut sound = ClientSound::new();
        let mut layer = SoundLayer {
            sound: &mut sound,
            env: SoundEnv {
                mixer: &mut mixer,
                device: &mut device,
                files: &NoWavs,
                options: SoundOptions::default(),
                now: 0,
                attachments: &Shifted,
            },
        };
        let space = layer.ducking();
        let mut log = AudioLog::new();
        let mut logged = Logged {
            inner: &mut layer,
            log: &mut log,
            frame: 0,
        };
        logged.set_audio_mode(3);
        let rtc = logged.ducking();
        assert!(log.lines.is_empty());
        let config = layer.sound.config;
        assert_eq!(config.audio_mode, 3);
        assert_eq!(rtc, (config.rtc_down_by, config.rtc_down_time));
        assert_ne!(rtc, space);
        // The space state's camera modes take the spaceflight pair again.
        for mode in [0, 1, 2] {
            layer.set_audio_mode(mode);
            let c = layer.sound.config;
            assert_eq!(layer.ducking(), (c.space_down_by, c.space_down_time));
        }
        layer.set_audio_mode(3);
        assert_eq!(layer.ducking(), rtc);
    }
}
