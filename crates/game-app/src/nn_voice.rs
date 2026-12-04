//! The NeuroNet's voice queue (`nn_messaging.cpp`): `NnVoiceEnqueue`,
//! `NnVoiceEnqueueByName` and `NnVoiceTick`. Up to four messages wait, a
//! message already queued is not queued twice, and the head's line plays
//! through the "NNVoice" profile (`PlayClientSoundArchIfIdle`) unless the
//! letterbox is up; the head leaves the queue once its line finished (or
//! never started), and the next one plays.
//!
//! With a player ship the line is put on the system's voice preload list
//! first (`StarSysHasVoiceMessage`, `StarSysPreloadVoiceMessage`,
//! [`crate::system_preloads`]), and the started source takes the voice
//! category 5 (`SetClientSoundSourceType`).

use std::collections::VecDeque;

use neuron_client::audio::client::SourceKey;

/// `kNnVoiceQueueCapacity`.
pub const CAPACITY: usize = 4;

/// `CreateID("NNVoice")`.
#[must_use]
pub fn profile() -> u32 {
    neuron_core::id::create_id(b"NNVoice")
}

/// What the queue reads of the client and asks of its sounds.
pub trait NnVoiceHost {
    /// `IsLetterboxVisible`.
    fn letterbox(&self) -> bool;
    /// `PlayClientSoundArchIfIdle` of the profile's message with the play
    /// key's flag bit 2: the source when one started.
    fn play_if_idle(&mut self, profile: u32, msg: u32, key_bit2: bool) -> Option<SourceKey>;
    /// The source's `IsFinished`.
    fn finished(&self, source: SourceKey) -> bool;
    /// The source's `Stop` and `Release`.
    fn release(&mut self, source: SourceKey);
    /// With the profile (`G_NnVoiceProfile`) and a player ship
    /// (`GetPlayerObjRW`), the line put on the system's voice preload list
    /// unless it is there.
    fn preload(&mut self, profile: u32, msg: u32) {
        let _ = (profile, msg);
    }
    /// `SetClientSoundSourceType(source, category)`.
    fn set_category(&mut self, source: SourceKey, category: i32) {
        let _ = (source, category);
    }
}

/// `SetClientSoundSourceType`'s voice category.
pub const VOICE_CATEGORY: i32 = 5;

/// One `FNnVoiceMessage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    msg: u32,
    key_bit2: bool,
    source: Option<SourceKey>,
}

/// `G_NnVoiceQueue`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NnVoice {
    queue: VecDeque<Entry>,
    /// The "NN Message inbox overflow!" warnings so far.
    pub overflows: u32,
}

impl NnVoice {
    /// The queued messages, head first.
    #[must_use]
    pub fn queued(&self) -> Vec<u32> {
        self.queue.iter().map(|e| e.msg).collect()
    }

    /// `NnVoiceQueuePush`: refused (with the overflow warning) at four;
    /// a message already queued is not queued again; into an empty queue
    /// the new head plays at once.
    pub fn enqueue(&mut self, host: &mut dyn NnVoiceHost, msg: u32, key_bit2: bool) {
        if self.queue.len() >= CAPACITY {
            self.overflows += 1;
            return;
        }
        if self.queue.iter().any(|e| e.msg == msg) {
            return;
        }
        let was_empty = self.queue.is_empty();
        self.queue.push_back(Entry {
            msg,
            key_bit2,
            source: None,
        });
        if was_empty {
            Self::play(host, self.queue.front_mut().expect("pushed"));
        }
    }

    /// `NnVoiceTick`: a head still playing stays; otherwise it leaves (its
    /// source released) and the next one plays.
    pub fn tick(&mut self, host: &mut dyn NnVoiceHost) {
        let Some(head) = self.queue.front() else {
            return;
        };
        if head.source.is_some_and(|s| !host.finished(s)) {
            return;
        }
        if let Some(e) = self.queue.pop_front()
            && let Some(s) = e.source
        {
            host.release(s);
        }
        if let Some(next) = self.queue.front_mut() {
            Self::play(host, next);
        }
    }

    /// `NnVoicePlay`: nothing under the letterbox; otherwise the line, when
    /// one started, becomes the entry's source.
    fn play(host: &mut dyn NnVoiceHost, entry: &mut Entry) {
        if host.letterbox() {
            return;
        }
        host.preload(profile(), entry.msg);
        if let Some(s) = host.play_if_idle(profile(), entry.msg, entry.key_bit2) {
            entry.source = Some(s);
        }
        if let Some(s) = entry.source {
            host.set_category(s, VOICE_CATEGORY);
        }
    }
}

#[cfg(test)]
mod tests;
