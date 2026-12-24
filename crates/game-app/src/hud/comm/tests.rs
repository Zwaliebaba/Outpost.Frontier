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
    pans: Vec<(SourceId, f32)>,
    listener: Option<[f32; 12]>,
    script_camera: bool,
    /// The body `portrait_body` answers, and the poses and advances made.
    body: Option<(neuron_client::engine::DeformableId, i32)>,
    poses: Vec<([f32; 3], [f32; 9], f32)>,
    advances: Vec<f32>,
    animated: Vec<u32>,
    /// The costumes a body was asked for.
    costumes: Vec<CommCostume>,
    /// The objects the client has let go of and the world has not.
    left: Vec<u32>,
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
    fn dynamic_comm_head(&self) -> bool {
        self.body.is_some()
    }
    fn portrait_body(
        &mut self,
        costume: &CommCostume,
    ) -> Option<(neuron_client::engine::DeformableId, i32)> {
        self.costumes.push(costume.clone());
        self.body
    }
    fn pose_portrait(
        &mut self,
        _body: neuron_client::engine::DeformableId,
        pos: [f32; 3],
        orient: [f32; 9],
        height: f32,
    ) {
        self.poses.push((pos, orient, height));
    }
    fn advance_portrait(&mut self, _body: neuron_client::engine::DeformableId, dt: f32) {
        self.advances.push(dt);
    }
    fn animate_portrait(&mut self, _body: neuron_client::engine::DeformableId, voice: u32) {
        self.animated.push(voice);
    }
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
    fn set_pan(&mut self, source: SourceId, pan: f32) {
        self.pans.push((source, pan));
    }
    fn listener(&self) -> Option<[f32; 12]> {
        self.listener
    }
    fn space_script_camera(&self) -> bool {
        self.script_camera
    }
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
        if self.left.contains(&id) {
            return None;
        }
        self.objects.get(&id).copied()
    }
    fn watch(&self, id: u32) -> Option<ObjHandle> {
        self.object(id).map(|_| ObjHandle::from_key(id.into()))
    }
    fn watched(&self, speaker: ObjHandle) -> Option<Vector> {
        self.objects.get(&speaker.index()).map(|o| o.0)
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

/// PT284: the channel watches the ship, not the client's record of it: one
/// that goes to another system finishes its line.
#[test]
fn a_speaker_who_leaves_the_system_finishes_the_line() {
    let mut host = Host::new();
    let mut inboxes = CommInboxes::default();
    let mut slots = CommSlots::default();
    assert!(inboxes.send(Some(1), msg(50, 60, &[10])));
    let _ = slots.update(&mut host, &mut inboxes, 0.0, true);
    assert!(slots.update(&mut host, &mut inboxes, 0.0, true).is_empty());
    host.left.push(50);
    for _ in 0..2 {
        host.advance();
        assert!(slots.update(&mut host, &mut inboxes, 0.0, true).is_empty());
        assert!(host.stopped.is_empty(), "it speaks on");
    }
    // The ship is gone: so is the voice.
    host.objects.remove(&50);
    assert_eq!(slots.update(&mut host, &mut inboxes, 0.0, true).len(), 1);
    assert_eq!(host.stopped, [1]);
}

#[test]
fn the_fade_moves_in_power_ratio_and_ends_on_its_target() {
    // No fade.
    let (mut remaining, mut out) = (-1.0, 5.0);
    assert!(!fade_db(0.0, -6.0, 0.1, &mut remaining, &mut out));
    assert_eq!(out, 5.0);
    // Half the time left: half way in power ratio.
    let (mut remaining, mut out) = (0.2, 0.0);
    assert!(fade_db(0.0, -6.0, 0.1, &mut remaining, &mut out));
    let half = 10.0 * ((1.0 + 10f64.powf(-0.6)) / 2.0).log10();
    assert!((f64::from(out) - half).abs() < 1e-4, "{out} against {half}");
    assert!((remaining - 0.1).abs() < 1e-6);
    // The last step lands on the target.
    assert!(fade_db(out, -6.0, 0.1, &mut remaining, &mut out));
    assert_eq!((out, remaining), (-6.0, -1.0));
    // Toward silence: -96.
    let (mut remaining, mut out) = (0.2, 0.0);
    assert!(fade_db(-300.0, -300.0, 0.1, &mut remaining, &mut out));
    assert_eq!(out, -96.0);
}

#[test]
fn the_pan_follows_the_bearing_and_skips_steep_or_near_speakers() {
    let sound = CommSound::default();
    // Straight ahead (along y): no pan.
    assert_eq!(pan(0.0, 100.0, 0.0, &sound), 0.0);
    // Within 0.1 of the axis, or steeply above: none.
    assert_eq!(pan(0.05, 0.0, 0.0, &sound), 0.0);
    assert_eq!(pan(1.0, 0.0, 100.0, &sound), 0.0);
    // To the left (x < 0) pans negative, to the right positive, the same
    // size: 45 degrees over the range of 90 is 22.5 degrees.
    let right = pan(100.0, 100.0, 0.0, &sound);
    let left = pan(-100.0, 100.0, 0.0, &sound);
    let a = 45f64.to_radians() * 0.5;
    let expected = 20.0 * (-a.sin()) * 100.0 / a.cos();
    assert!(
        (f64::from(left) - expected).abs() < 1e-3,
        "{left} against {expected}"
    );
    assert_eq!(right, -left);
    // Behind counts as in front (|y|).
    assert_eq!(pan(100.0, -100.0, 0.0, &sound), right);
}

#[test]
fn a_ducking_head_fades_channel_b_down_then_back_up() {
    let mut host = Host::new();
    let mut inboxes = CommInboxes::default();
    let mut slots = CommSlots::default();
    assert!(inboxes.send(Some(1), msg(50, 1, &[10, 11])));
    let dt = 1.0 / 30.0;
    slots.update(&mut host, &mut inboxes, dt, true);
    // The talking head ducks: the first push fades down over 0.25 s.
    assert_eq!(slots.duck.ref_count, 1);
    assert_eq!(slots.duck.target_db, -6.0);
    assert!(slots.duck.current_db < 0.0 && slots.duck.current_db > -6.0);
    assert_eq!(slots.b.channel.duck_db, slots.duck.current_db);
    for _ in 0..20 {
        host.advance();
        slots.update(&mut host, &mut inboxes, dt, true);
        if slots.duck.ref_count == 0 {
            break;
        }
    }
    // Released: back up toward 0 over 0.25 s.
    assert_eq!((slots.duck.ref_count, slots.duck.target_db), (0, 0.0));
    for _ in 0..10 {
        slots.update(&mut host, &mut inboxes, dt, true);
    }
    assert_eq!(slots.duck.current_db, 0.0);
    assert_eq!(slots.duck.fade_remaining, -1.0);
    assert_eq!(slots.b.channel.duck_db, 0.0);
}

#[test]
fn a_positional_line_pans_by_its_speaker_in_the_listeners_frame() {
    let mut host = Host::new();
    // The listener at the origin with the identity orientation; the
    // chatter's speaker 50 at (1000, 0, 0).
    let mut view = [0.0; 12];
    view[0] = 1.0;
    view[4] = 1.0;
    view[8] = 1.0;
    host.listener = Some(view);
    host.objects
        .insert(60, (Vector::new(-200.0, 0.0, 0.0), 10.0));
    let mut inboxes = CommInboxes::default();
    let mut slots = CommSlots::default();
    // Chatter between two others: channel B, positional.
    assert!(inboxes.send(Some(1), msg(50, 60, &[10])));
    let dt = 1.0 / 30.0;
    slots.update(&mut host, &mut inboxes, dt, true);
    slots.update(&mut host, &mut inboxes, dt, true);
    let sound = CommSound::default();
    let expected = pan(1000.0, 0.0, 0.0, &sound);
    assert!(
        host.pans.iter().any(|&(_, p)| p == expected && p != 0.0),
        "{:?} against {expected}",
        host.pans
    );

    // While a scene's camera has the view the line goes to the middle.
    host.pans.clear();
    host.script_camera = true;
    slots.update(&mut host, &mut inboxes, dt, true);
    assert!(!host.pans.is_empty());
    assert!(host.pans.iter().all(|&(_, p)| p == 0.0), "{:?}", host.pans);

    // And back to its speaker's side after the scene.
    host.pans.clear();
    host.script_camera = false;
    slots.update(&mut host, &mut inboxes, dt, true);
    assert!(
        host.pans.iter().any(|&(_, p)| p == expected),
        "{:?}",
        host.pans
    );
}

#[test]
fn the_caption_names_the_speaker_then_the_message() {
    let mut ids = |i: u32| format!("<{i}>").encode_utf16().collect::<Vec<u16>>();
    let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    // A ship with a group: the group's name, then the message's.
    let ship = SpeakerNames {
        pilot: None,
        group_ids: Some(7),
        object_ids: 9,
    };
    assert_eq!(caption_text(Some(&ship), 5, &mut ids), Some(w("<7>\n<5>")));
    // A pilot and a group fill both lines; the message's name is left out.
    let piloted = SpeakerNames {
        pilot: Some(w("Juni")),
        ..ship.clone()
    };
    assert_eq!(
        caption_text(Some(&piloted), 5, &mut ids),
        Some(w("Juni\n<7>"))
    );
    // Without a pilot or a group: the object's name.
    let plain = SpeakerNames {
        pilot: Some(Vec::new()),
        group_ids: Some(0),
        object_ids: 9,
    };
    assert_eq!(caption_text(Some(&plain), 0, &mut ids), Some(w("<9>")));
    // No speaker: the message's name alone; nothing at all: no text.
    assert_eq!(caption_text(None, 5, &mut ids), Some(w("<5>")));
    assert_eq!(caption_text(None, 0, &mut ids), None);
}

#[test]
fn a_talking_head_makes_its_caption_and_hides_it_when_the_window_closes() {
    let mut host = Host::new();
    let mut inboxes = CommInboxes::default();
    let mut slots = CommSlots::default();
    assert!(inboxes.send(Some(1), msg(50, 1, &[10])));
    slots.update(&mut host, &mut inboxes, 1.0 / 30.0, true);
    // The host has no names: no text.
    assert_eq!(slots.a.channel.caption_ops, [CaptionOp::Create(None)]);
    slots.a.channel.caption_ops.clear();
    // The speaker goes: the window closes and the caption hides.
    host.objects.remove(&50);
    slots.update(&mut host, &mut inboxes, 1.0 / 30.0, true);
    assert_eq!(slots.a.channel.caption_ops, [CaptionOp::Hide]);
    slots.a.channel.caption_ops.clear();
    // The next talking head deletes it first.
    host.objects
        .insert(50, (Vector::new(1000.0, 0.0, 0.0), 100.0));
    for _ in 0..200 {
        host.advance();
        slots.update(&mut host, &mut inboxes, 1.0 / 30.0, true);
    }
    slots.a.channel.caption_ops.clear();
    assert!(inboxes.send(Some(1), msg(50, 1, &[10])));
    slots.update(&mut host, &mut inboxes, 1.0 / 30.0, true);
    assert_eq!(
        slots.a.channel.caption_ops,
        [CaptionOp::Delete, CaptionOp::Create(None)]
    );
}

#[test]
fn a_talking_head_poses_its_speaker_s_body_and_advances_it() {
    let body = neuron_client::engine::DeformableId::from_index(3);
    let mut host = Host::new();
    host.body = Some((body, 2));
    let mut inboxes = CommInboxes::default();
    assert!(inboxes.send(Some(1), msg(50, 1, &[10])));
    let mut slots = CommSlots::default();
    slots.a.channel.pose = PortraitPose {
        rotate: neuron_core::math::Matrix::IDENTITY,
        male: Vector::new(0.0, -1.25, -2.15),
        female: Vector::new(0.0, -1.15, -2.15),
    };
    slots.update(&mut host, &mut inboxes, 0.5, true);
    assert_eq!(slots.a.channel.body, Some(body));
    // A female speaker: her offset, its height the offset's y.
    assert_eq!(
        host.poses,
        [(
            [0.0, -1.15, -2.15],
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            -1.15
        )]
    );
    // Its voice's animations played after the pose.
    assert_eq!(host.animated, [1]);
    // The window's tick advances the body by the frame's time in steps of
    // at most 0.2.
    assert_eq!(host.advances.len(), 3);
    assert_eq!(&host.advances[..2], &[0.2, 0.2]);
    assert!((host.advances[2] - 0.1).abs() < 1e-6);
    // Without a body (the portrait detail off, or none made) nothing is
    // posed.
    let mut host = Host::new();
    let mut inboxes = CommInboxes::default();
    assert!(inboxes.send(Some(1), msg(50, 1, &[10])));
    let mut slots = CommSlots::default();
    slots.update(&mut host, &mut inboxes, 0.5, true);
    assert_eq!(slots.a.channel.body, None);
    assert!(host.poses.is_empty() && host.advances.is_empty() && host.animated.is_empty());
}

/// A speaker without a known gender stands at a male's offset; the hints'
/// costumes are made ahead, one after the other.
#[test]
fn an_unknown_gender_takes_the_males_place_and_hints_load_ahead() {
    let body = neuron_client::engine::DeformableId::from_index(3);
    let mut host = Host::new();
    host.body = Some((body, 0));
    let mut inboxes = CommInboxes::default();
    assert!(inboxes.send(Some(1), msg(50, 1, &[10])));
    let mut slots = CommSlots::default();
    slots.a.channel.pose = PortraitPose {
        rotate: neuron_core::math::Matrix::IDENTITY,
        male: Vector::new(0.0, -1.25, -2.15),
        female: Vector::new(0.0, -1.15, -2.15),
    };
    slots.update(&mut host, &mut inboxes, 0.5, true);
    assert_eq!(host.poses[0].0, [0.0, -1.25, -2.15]);

    let hint = |head| CommCostume {
        parts: [head, 2, 0, 0],
        accessories: vec![7],
    };
    host.costumes.clear();
    preload_costumes(&mut host, &[hint(1), hint(5)]);
    assert_eq!(host.costumes, [hint(1), hint(5)]);
}
