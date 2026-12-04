use std::collections::BTreeMap;
use std::sync::Arc;

use neuron_client::audio::client::config::SoundOptions;
use neuron_client::audio::client::{NoAttachments, SoundDevice, WavFiles};
use neuron_client::audio::listener::Listener;
use neuron_client::audio::mixer::{Archetype, ArchetypeId, Emitter, Mixer, VoiceBackend, VoiceId};

use neuron_client::audio::client::source::source_flags;

use super::*;

/// A started device whose voices play until stopped.
#[derive(Default)]
struct Device {
    playing: BTreeMap<VoiceId, bool>,
}

impl VoiceBackend for Device {
    fn create(&mut self, voice: VoiceId, _: ArchetypeId, _: &Archetype) -> bool {
        self.playing.insert(voice, false);
        true
    }
    fn release(&mut self, voice: VoiceId) {
        self.playing.remove(&voice);
    }
    fn set_pan(&mut self, _: VoiceId, _: i32) {}
    fn set_volume(&mut self, _: VoiceId, _: i32) {}
    fn set_frequency(&mut self, _: VoiceId, _: u32) {}
    fn set_position(&mut self, _: VoiceId, _: u32) {}
    fn is_playing(&mut self, voice: VoiceId) -> bool {
        self.playing.get(&voice).copied().unwrap_or(false)
    }
    fn play(&mut self, voice: VoiceId, _: bool) -> bool {
        self.playing.insert(voice, true);
        true
    }
    fn stop(&mut self, voice: VoiceId) {
        self.playing.insert(voice, false);
    }
    fn set_emitter(&mut self, _: VoiceId, _: &Listener, _: &Emitter) {}
}

impl SoundDevice for Device {
    fn set_samples(&mut self, _: ArchetypeId, _: Arc<[u8]>) {}
    fn remove_samples(&mut self, _: ArchetypeId) {}
}

/// A second of 16-bit mono silence at 22050 Hz for any name.
struct Wavs;

impl WavFiles for Wavs {
    fn read(&self, _: &[u8], _: Option<&[u8]>) -> Option<Vec<u8>> {
        let data: u32 = 44100;
        let mut out = Vec::new();
        for w in [0x4646_4952, 36 + data, 0x4556_4157, 0x2074_6D66, 16] {
            out.extend_from_slice(&u32::to_le_bytes(w));
        }
        out.extend_from_slice(&[1, 0, 1, 0]);
        out.extend_from_slice(&22050u32.to_le_bytes());
        out.extend_from_slice(&44100u32.to_le_bytes());
        out.extend_from_slice(&[2, 0, 16, 0]);
        out.extend_from_slice(&0x6174_6164u32.to_le_bytes());
        out.extend_from_slice(&data.to_le_bytes());
        out.resize(out.len() + data as usize, 0);
        Some(out)
    }
}

const SOUNDS: &[u8] =
    b"[Sound]\nnickname = ui_typing_characters\ntype = interface\nfile = a.wav\nis_2d = true\n\
    [Sound]\nnickname = ui_rollover\ntype = interface\nfile = b.wav\nis_2d = true\n\
    [Sound]\nnickname = ui_motion_swish\ntype = interface\nfile = c.wav\nis_2d = true\n\
    [Sound]\nnickname = button_click\ntype = interface\nfile = d.wav\nis_2d = true\n";

/// The names match `kUiSoundNames` slot for slot, without regard to case;
/// another name has no slot.
#[test]
fn the_slots_are_found_by_name_without_case() {
    assert_eq!(UI_SOUND_NAMES.len(), 0x2d);
    assert_eq!(find_ui_sound_slot(b"ui_select_item"), 0);
    assert_eq!(find_ui_sound_slot(b"UI_Typing_Characters"), 0xb);
    assert_eq!(find_ui_sound_slot(b"ui_motion_swish"), 0x1b);
    assert_eq!(
        find_ui_sound_slot(b"ui_rollover"),
        ROLLOVER_SLOT.cast_signed()
    );
    assert_eq!(find_ui_sound_slot(b"hud_comm_window"), 0x2c);
    assert_eq!(find_ui_sound_slot(b"no_such_sound"), -1);
    assert_eq!(find_ui_sound_slot(b""), -1);
}

/// A slot plays only when idle, loops with its flag, rewinds instead of
/// starting twice, and stops only once looked up; the rollover plays
/// whatever plays; an unknown archetype plays nothing.
#[test]
fn the_slot_calls_play_on_the_client_sounds() {
    let mut mixer = Mixer::new();
    mixer.max_channels = 8;
    let mut device = Device::default();
    let mut sound = ClientSound::new();
    let mut env = SoundEnv {
        mixer: &mut mixer,
        device: &mut device,
        files: &Wavs,
        options: SoundOptions::default(),
        now: 1000,
        attachments: &NoAttachments,
    };
    sound.load_sounds(&mut env, SOUNDS, false);
    let typing = sound.sound(b"ui_typing_characters").unwrap();
    let rollover = sound.sound(b"ui_rollover").unwrap();
    let swish = sound.sound(b"ui_motion_swish").unwrap();
    let click = sound.sound(b"button_click").unwrap();
    let mut table = UiSoundTable::default();

    // Stop before a play: the slot is empty, so nothing is looked up.
    table.apply(&UiSoundCall::Stop(0xb), &mut sound, &mut env);
    assert_eq!(table.cached(0xb), None);

    // The typewriter loops, and plays once however often it is asked.
    table.apply(&UiSoundCall::PlayFlag1(0xb), &mut sound, &mut env);
    table.apply(&UiSoundCall::PlayFlag1(0xb), &mut sound, &mut env);
    assert_eq!(table.cached(0xb), Some(typing));
    assert_eq!(sound.count_playing(typing), 1);
    let source = sound.playing().next().unwrap();
    let flags = sound.source(source).unwrap().flags;
    assert_eq!(flags & source_flags::LOOP, source_flags::LOOP, "looping");
    assert!(table.any_playing(&sound));
    table.apply(&UiSoundCall::Stop(0xb), &mut sound, &mut env);
    assert_eq!(sound.count_playing(typing), 0);
    assert!(!table.any_playing(&sound));

    // Play-if-idle and play-or-rewind keep one source.
    table.apply(&UiSoundCall::Play(0x1b), &mut sound, &mut env);
    table.apply(&UiSoundCall::Play(0x1b), &mut sound, &mut env);
    table.apply(&UiSoundCall::PlayOrRewind(0x1b), &mut sound, &mut env);
    assert_eq!(sound.count_playing(swish), 1);

    // The rollover starts a source each time.
    table.apply(&UiSoundCall::Rollover, &mut sound, &mut env);
    table.apply(&UiSoundCall::Rollover, &mut sound, &mut env);
    assert_eq!(sound.count_playing(rollover), 2);
    assert_eq!(table.cached(ROLLOVER_SLOT), Some(rollover));

    // A button's own sound, by name, plays when idle.
    table.apply(
        &UiSoundCall::Arch(b"button_click".to_vec()),
        &mut sound,
        &mut env,
    );
    table.apply(
        &UiSoundCall::Arch(b"button_click".to_vec()),
        &mut sound,
        &mut env,
    );
    assert_eq!(sound.count_playing(click), 1);

    // A slot whose archetype the data lacks, and a slot past the table,
    // play nothing and cache nothing.
    table.apply(&UiSoundCall::Play(0), &mut sound, &mut env);
    assert_eq!(table.cached(0), None);
    table.apply(&UiSoundCall::Play(0x2d), &mut sound, &mut env);
    table.apply(&UiSoundCall::Stop(0x2d), &mut sound, &mut env);
    table.apply(
        &UiSoundCall::Arch(b"nothing".to_vec()),
        &mut sound,
        &mut env,
    );
    assert_eq!(sound.playing().count(), 4);

    // A plain start by name starts a source each time; the stop by name
    // ends every source of it.
    table.apply(
        &UiSoundCall::ArchStart(b"button_click".to_vec()),
        &mut sound,
        &mut env,
    );
    table.apply(
        &UiSoundCall::ArchStart(b"button_click".to_vec()),
        &mut sound,
        &mut env,
    );
    assert_eq!(sound.count_playing(click), 3);
    table.apply(
        &UiSoundCall::ArchStop(b"button_click".to_vec()),
        &mut sound,
        &mut env,
    );
    assert_eq!(sound.count_playing(click), 0);
    table.apply(
        &UiSoundCall::ArchStop(b"nothing".to_vec()),
        &mut sound,
        &mut env,
    );
}

/// The queue plays in call order: a click after the server tick's pause
/// starts and plays (the pause has passed), and a click before it is
/// paused with the rest until the resume.
#[test]
fn the_requests_interleave_the_pauses_in_call_order() {
    use crate::audio::SoundLayer;
    use crate::timing::SoundPause;

    let mut mixer = Mixer::new();
    mixer.max_channels = 8;
    let mut device = Device::default();
    let mut sound = ClientSound::new();
    let mut layer = SoundLayer {
        sound: &mut sound,
        env: SoundEnv {
            mixer: &mut mixer,
            device: &mut device,
            files: &Wavs,
            options: SoundOptions::default(),
            now: 1000,
            attachments: &NoAttachments,
        },
    };
    layer.sound.load_sounds(&mut layer.env, SOUNDS, false);
    let swish = layer.sound.sound(b"ui_motion_swish").unwrap();
    let typing = layer.sound.sound(b"ui_typing_characters").unwrap();
    let mut table = UiSoundTable::default();
    play_requests(
        &mut layer,
        &mut table,
        &[
            ClientSoundRequest::Ui(UiSoundCall::Play(0xb)),
            ClientSoundRequest::Pause(SoundPause::PauseAll),
            ClientSoundRequest::Ui(UiSoundCall::Play(0x1b)),
        ],
    );
    let state = |layer: &SoundLayer<'_, '_>, arch| {
        let key = layer
            .sound
            .playing()
            .find(|&k| layer.sound.source(k).and_then(|s| s.arch) == Some(arch))
            .expect("a source");
        layer.sound.source(key).unwrap().is_paused()
    };
    assert!(state(&layer, typing), "played before the pause: paused");
    assert!(!state(&layer, swish), "played after the pause: playing");
    play_requests(
        &mut layer,
        &mut table,
        &[ClientSoundRequest::Pause(SoundPause::ResumePaused)],
    );
    assert!(!state(&layer, typing), "resumed");
}
