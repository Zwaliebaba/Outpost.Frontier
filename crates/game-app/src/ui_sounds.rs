//! The interface's sound slots (`menu_ui_init.cpp`): the table of the 45
//! UI sound names, the archetype each slot caches on first use, and the
//! calls the windows make on them (`PlayUiSoundSlot` and its kin).
//!
//! The windows call the slots through the client's services while the
//! interface is borrowed, so the services queue each call
//! ([`UiSoundCall`], [`crate::client_services::ClientServiceState`]) and
//! the client plays the queue, in call order with the server tick's sound
//! pauses ([`ClientSoundRequest`]), on its sounds after the update or the
//! dispatch that made it ([`play_requests`]; divergence D1306).

use neuron_client::audio::client::source::ArchRef;
use neuron_client::audio::client::{ClientSound, PlayKey, SoundEnv, key_flags};
use neuron_core::id::create_id;

/// `kUiSoundTableCount`.
pub const UI_SOUND_COUNT: usize = 0x2d;

/// The rollover's slot (`PlayUiRolloverSound`, "ui_rollover").
pub const ROLLOVER_SLOT: u32 = 0x1d;

/// `kUiSoundNames`, by slot.
pub const UI_SOUND_NAMES: [&[u8]; UI_SOUND_COUNT] = [
    b"ui_select_item",
    b"ui_item_select",
    b"ui_window_open",
    b"ui_open_infocard",
    b"ui_filter_select",
    b"ui_nav_map_expand",
    b"hud_zoom_in",
    b"hud_zoom_out",
    b"ui_nav_map_fade",
    b"ui_nav_map_submenu",
    b"hud_waypoint",
    b"ui_typing_characters",
    b"ui_nn_expansioncontraction",
    b"ui_begin_scan",
    b"ui_end_scan",
    b"ui_new_story_star",
    b"ui_load_cargo",
    b"ui_equip_detach",
    b"ui_equip_mount01",
    b"ui_equip_mount02",
    b"ui_equip_mount03",
    b"ui_equip_mount04",
    b"ui_equip_mount05",
    b"hud_weapon_select",
    b"hud_subtarget",
    b"ui_incoming_missile",
    b"ui_execute_transaction",
    b"ui_motion_swish",
    b"ui_toggle_mouse_flight",
    b"ui_rollover",
    b"ui_voice_test",
    b"ui_effects_test",
    b"ui_music_test",
    b"ui_interface_test",
    b"ui_ambiance_test",
    b"ui_target_change",
    b"ui_target_expand_brackets",
    b"ui_buy_commodity",
    b"ui_receive_money",
    b"ui_gain_level",
    b"ui_use_nanobots_success",
    b"ui_use_shield_battery_success",
    b"ui_use_nanobots_failure",
    b"ui_use_shield_battery_failure",
    b"hud_comm_window",
];

/// `FindUiSoundSlot`: the first slot whose name matches `name` without
/// regard to ASCII case (`_stricmp`), -1 when none does.
#[must_use]
pub fn find_ui_sound_slot(name: &[u8]) -> i32 {
    UI_SOUND_NAMES
        .iter()
        .position(|n| n.eq_ignore_ascii_case(name))
        .map_or(-1, |i| i32::try_from(i).unwrap_or(-1))
}

/// A window's call on the UI sounds, as the services queued it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiSoundCall {
    /// `PlayUiSoundSlot`: the slot's archetype played when none of it is
    /// playing (`PlayClientSoundArchIfIdle`).
    Play(u32),
    /// `PlayUiSoundSlotFlag1`: the same with the play key's flags byte 1
    /// (looping).
    PlayFlag1(u32),
    /// `PlayOrRewindUiSoundSlot`.
    PlayOrRewind(u32),
    /// `StopUiSoundSlot`: the slot's cached archetype stopped, with no
    /// lookup.
    Stop(u32),
    /// `PlayUiRolloverSound` past its gate (the intro environment or the
    /// server tick held), which the services test when the window calls:
    /// slot 0x1d played with a plain `PlayClientSoundArch`.
    Rollover,
    /// `LookupClientSoundArch(CreateID(name))` and
    /// `PlayClientSoundArchIfIdle` (a button's or a wire's own sound).
    Arch(Vec<u8>),
    /// `LookupClientSoundArch(CreateID(name))` and a plain
    /// `PlayClientSoundArch` (the news vendor's open sound).
    ArchStart(Vec<u8>),
    /// `LookupClientSoundArch(CreateID(name))` and `StopClientSoundArch`.
    ArchStop(Vec<u8>),
}

/// A call on the client's sounds a window or a request made, queued in
/// call order: the UI sounds and the server tick's pauses interleave as
/// the reference's in-call plays and pauses do (a click after a pause is
/// paused with the rest until the resume).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientSoundRequest {
    /// A UI sound call.
    Ui(UiSoundCall),
    /// `PauseAllClientSounds` or `ResumePausedClientSounds`.
    Pause(crate::timing::SoundPause),
}

/// `requests` played in order on `sounds` through `table`'s slots.
pub fn play_requests(
    sounds: &mut dyn crate::audio::SoundCalls,
    table: &mut UiSoundTable,
    requests: &[ClientSoundRequest],
) {
    for request in requests {
        match request {
            ClientSoundRequest::Ui(call) => sounds.play_ui_sound(table, call),
            ClientSoundRequest::Pause(crate::timing::SoundPause::PauseAll) => sounds.pause_all(),
            ClientSoundRequest::Pause(crate::timing::SoundPause::ResumePaused) => {
                sounds.resume_paused();
            }
        }
    }
}

/// `GUiSoundTable`: the archetype each slot looked up and acquired on its
/// first play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiSoundTable {
    cache: [Option<ArchRef>; UI_SOUND_COUNT],
}

impl Default for UiSoundTable {
    /// `InitUiSoundTable`: every slot empty.
    fn default() -> Self {
        Self {
            cache: [None; UI_SOUND_COUNT],
        }
    }
}

impl UiSoundTable {
    /// The slot's cached archetype.
    #[must_use]
    pub fn cached(&self, slot: u32) -> Option<ArchRef> {
        self.cache.get(slot as usize).copied().flatten()
    }

    /// The slot's archetype, looked up (`LookupClientSoundArch` of
    /// `CreateID(name)`) and acquired when the slot is empty. An unknown
    /// name leaves the slot empty and plays nothing; the reference caches
    /// the null and does not test it (divergence D1306). A slot past the
    /// table, which the reference does not test either, is none.
    fn fill(
        &mut self,
        slot: u32,
        sound: &mut ClientSound,
        env: &mut SoundEnv<'_>,
    ) -> Option<ArchRef> {
        let cell = self.cache.get_mut(slot as usize)?;
        if cell.is_none() {
            let arch = sound.sound_by_id(create_id(UI_SOUND_NAMES[slot as usize]))?;
            sound.acquire(env, arch);
            *cell = Some(arch);
        }
        *cell
    }

    /// `call` on the client's sounds.
    pub fn apply(&mut self, call: &UiSoundCall, sound: &mut ClientSound, env: &mut SoundEnv<'_>) {
        match *call {
            UiSoundCall::Play(slot) => {
                if let Some(arch) = self.fill(slot, sound, env) {
                    let _ = sound.play_if_idle(env, arch, None, false);
                }
            }
            UiSoundCall::PlayFlag1(slot) => {
                if let Some(arch) = self.fill(slot, sound, env) {
                    let key = PlayKey {
                        flags: key_flags::LOOP,
                        ..PlayKey::default()
                    };
                    let _ = sound.play_if_idle(env, arch, Some(&key), false);
                }
            }
            UiSoundCall::PlayOrRewind(slot) => {
                if let Some(arch) = self.fill(slot, sound, env) {
                    let _ = sound.play_or_rewind(env, arch, None, false);
                }
            }
            UiSoundCall::Stop(slot) => {
                if let Some(arch) = self.cached(slot) {
                    sound.stop_arch(env, arch);
                }
            }
            UiSoundCall::Rollover => {
                if let Some(arch) = self.fill(ROLLOVER_SLOT, sound, env) {
                    let _ = sound.play(env, arch, None, false);
                }
            }
            UiSoundCall::Arch(ref name) => {
                if let Some(arch) = sound.sound_by_id(create_id(name)) {
                    let _ = sound.play_if_idle(env, arch, None, false);
                }
            }
            UiSoundCall::ArchStart(ref name) => {
                if let Some(arch) = sound.sound_by_id(create_id(name)) {
                    let _ = sound.play(env, arch, None, false);
                }
            }
            UiSoundCall::ArchStop(ref name) => {
                if let Some(arch) = sound.sound_by_id(create_id(name)) {
                    sound.stop_arch(env, arch);
                }
            }
        }
    }

    /// `IsAnyUiSoundPlaying`: a source of a cached slot's archetype plays.
    #[must_use]
    pub fn any_playing(&self, sound: &ClientSound) -> bool {
        self.cache
            .iter()
            .flatten()
            .any(|&arch| sound.count_playing(arch) != 0)
    }
}

#[cfg(test)]
mod tests;
