use std::collections::BTreeMap;

use super::*;

/// A host whose voice 1 has message 10 (priority 5), 11 (priority 6) and
/// 12 (priority -10); a source finishes after `frames` ticks.
#[derive(Default)]
struct Host {
    next: SourceId,
    /// The source, its message and its ticks left.
    playing: BTreeMap<SourceId, (u32, u32)>,
    played: Vec<u32>,
    stopped: Vec<SourceId>,
    frames: u32,
    objects: BTreeMap<u32, (Vector, f32)>,
    player: Option<(u32, Vector)>,
    sounds: Vec<u32>,
    ducks: i32,
}

impl Host {
    fn new() -> Self {
        let mut h = Self {
            frames: 3,
            player: Some((1, Vector::ZERO)),
            ..Self::default()
        };
        h.objects.insert(1, (Vector::ZERO, 10.0));
        h.objects.insert(50, (Vector::new(1000.0, 0.0, 0.0), 100.0));
        h
    }

    /// One frame of the sources.
    fn advance(&mut self) {
        for v in self.playing.values_mut() {
            v.1 = v.1.saturating_sub(1);
        }
    }
}

impl CommHost for Host {
    fn has_voice(&self, voice: u32) -> bool {
        voice == 1
    }
    fn message_priority(&self, voice: u32, msg: u32) -> Option<i32> {
        match (voice, msg) {
            (1, 10) => Some(5),
            (1, 11) => Some(6),
            (1, 12) => Some(-10),
            _ => None,
        }
    }
    fn play_line(&mut self, _voice: u32, msg: u32, _attenuation: f32) -> Option<SourceId> {
        self.next += 1;
        self.playing.insert(self.next, (msg, self.frames));
        self.played.push(msg);
        Some(self.next)
    }
    fn is_finished(&self, source: SourceId) -> bool {
        self.playing.get(&source).is_none_or(|v| v.1 == 0)
    }
    fn set_attenuation(&mut self, _source: SourceId, _attenuation: f32) {}
    fn stop(&mut self, source: SourceId) {
        self.playing.remove(&source);
        self.stopped.push(source);
    }
    fn push_ducking(&mut self) {
        self.ducks += 1;
    }
    fn pop_ducking(&mut self) {
        self.ducks -= 1;
    }
    fn ids_string(&self, ids: u32) -> Option<Vec<u16>> {
        (ids == 7).then(|| "1, 0".encode_utf16().collect())
    }
    fn object(&self, id: u32) -> Option<(Vector, f32)> {
        self.objects.get(&id).copied()
    }
    fn player(&self) -> Option<(u32, Vector)> {
        self.player
    }
    fn play_ui_sound(&mut self, slot: u32) {
        self.sounds.push(slot);
    }
    fn constants(&self) -> CommConstants {
        CommConstants {
            conflict_priority_cutoff: 0,
            walla_priority_cutoff: 0,
            player_far_dist: 5000.0,
            player_far_dist_atten: -10.0,
            chatter_max_dist: 4000.0,
            chatter_start_atten: 0.0,
            chatter_max_dist_atten: -20.0,
            walla_max_dist: 1000.0,
            walla_start_atten: 0.0,
            walla_max_dist_atten: -30.0,
        }
    }
}

fn msg(sender: u32, receiver: u32, texts: &[u32]) -> CommMessage {
    CommMessage {
        sender,
        receiver,
        voice: 1,
        text_ids: texts.to_vec(),
        costume: CommCostume {
            parts: [1, 2, 3, 4],
            accessories: Vec::new(),
        },
        ..CommMessage::default()
    }
}

#[test]
fn the_inboxes_split_by_the_player_and_overflow_at_sixteen() {
    let mut inboxes = CommInboxes::default();
    assert!(inboxes.send(Some(1), msg(50, 1, &[10])));
    assert!(inboxes.send(Some(1), msg(50, 60, &[10])));
    assert_eq!(inboxes.player.records.len(), 1);
    assert_eq!(inboxes.other.records.len(), 1);
    for _ in 1..INBOX_CAPACITY {
        assert!(inboxes.send(None, msg(50, 60, &[10])));
    }
    assert!(!inboxes.send(None, msg(50, 60, &[10])));
    inboxes.clear();
    assert!(inboxes.other.records.is_empty());
}

#[test]
fn a_talking_head_plays_its_lines_then_tells_the_server() {
    let mut host = Host::new();
    let mut inboxes = CommInboxes::default();
    let mut slots = CommSlots::default();
    assert!(inboxes.send(Some(1), msg(50, 1, &[10, 11])));
    // The first frame dispatches: the chirp, the window, the first line.
    let done = slots.update(&mut host, &mut inboxes, 1.0 / 30.0, true);
    assert!(done.is_empty());
    assert_eq!(host.sounds, [TALKING_HEAD_SOUND]);
    assert_eq!(host.played, [10]);
    assert!(slots.a.channel.window_open);
    assert_eq!(host.ducks, 1);
    let mut completed = Vec::new();
    for _ in 0..20 {
        host.advance();
        completed.extend(slots.update(&mut host, &mut inboxes, 1.0 / 30.0, true));
        if !completed.is_empty() {
            break;
        }
    }
    assert_eq!(host.played, [10, 11]);
    assert_eq!(host.ducks, 0);
    assert_eq!(
        completed,
        [CommCompleted {
            sender: 50,
            receiver: 1,
            msg: 11,
            result: CommResult::Success,
        }]
    );
    assert!(!slots.a.channel.window_open);
    // Not again.
    host.advance();
    assert!(
        slots
            .update(&mut host, &mut inboxes, 1.0 / 30.0, true)
            .is_empty()
    );
}

#[test]
fn the_permutation_orders_the_lines() {
    let mut host = Host::new();
    let mut channel = CommChannel::default();
    let mut m = msg(50, 60, &[10, 11]);
    m.permutation_ids = 7;
    channel.play(&mut host, &m, false, true);
    assert_eq!(host.played, [11]);
    assert_eq!(channel.complete, (50, 60, 10));
}

#[test]
fn far_chatter_is_dropped_and_low_priority_heads_yield() {
    let mut host = Host::new();
    host.objects
        .insert(70, (Vector::new(9000.0, 0.0, 0.0), 0.0));
    let mut inboxes = CommInboxes::default();
    let mut slots = CommSlots::default();
    // Someone else's chatter beyond the chatter range: cancelled.
    assert!(inboxes.send(Some(1), msg(70, 60, &[10])));
    let done = slots.update(&mut host, &mut inboxes, 0.0, true);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].msg, 10);
    assert!(host.played.is_empty());
    // Chatter in range plays; a negative-priority message waiting behind it
    // drops itself.
    assert!(inboxes.send(Some(1), msg(50, 60, &[11])));
    let _ = slots.update(&mut host, &mut inboxes, 0.0, true);
    assert_eq!(host.played, [11]);
    assert!(inboxes.send(Some(1), msg(50, 60, &[12])));
    let done = slots.update(&mut host, &mut inboxes, 0.0, true);
    assert_eq!(
        done,
        [CommCompleted {
            sender: 50,
            receiver: 60,
            msg: 12,
            result: CommResult::Cancelled,
        }]
    );
    assert!(inboxes.other.records.is_empty());
}

#[test]
fn a_gone_speaker_stops_the_voice() {
    let mut host = Host::new();
    let mut inboxes = CommInboxes::default();
    let mut slots = CommSlots::default();
    assert!(inboxes.send(Some(1), msg(50, 60, &[10, 11])));
    let _ = slots.update(&mut host, &mut inboxes, 0.0, true);
    // The next frame finds the slot busy (`bWasBusy`), as the reference's
    // does only from the first tick after the dispatch.
    assert!(slots.update(&mut host, &mut inboxes, 0.0, true).is_empty());
    host.objects.remove(&50);
    let done = slots.update(&mut host, &mut inboxes, 0.0, true);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].result, CommResult::Success);
    assert_eq!(host.played, [10]);
    assert_eq!(host.stopped, [1]);
}
