use super::*;

/// A host whose texts read as their template id (ids of 0x9000 and above
/// as log lines), with the ids it resolved, revealed and sent kept.
#[derive(Default)]
struct Host {
    single: bool,
    letterbox: bool,
    banner: bool,
    closed: u32,
    sent: Vec<Vec<u8>>,
    revealed: Vec<u32>,
}

impl StoryStarHost for Host {
    fn single_player(&self) -> bool {
        self.single
    }
    fn letterbox_visible(&mut self) -> bool {
        self.letterbox
    }
    fn format(&mut self, text: &FmtStr) -> Vec<u16> {
        let star = if text.mad_lib_id >= 0x9000 { "*" } else { "" };
        let values: String = text
            .values
            .iter()
            .map(|v| match v {
                FmtValue::Value { value, .. } => format!(" {value}"),
                _ => String::new(),
            })
            .collect();
        format!("{star}{}{values}", text.mad_lib_id)
            .encode_utf16()
            .collect()
    }
    fn reveal(&mut self, text: &FmtStr) {
        self.revealed.push(text.mad_lib_id);
    }
    fn resolve(&mut self, tag: u16, id: u32) -> Option<u32> {
        (tag != 0x5a).then_some(id + 1000)
    }
    fn send_mission_log(&mut self, block: Vec<u8>) {
        self.sent.push(block);
    }
    fn banner_up(&mut self) -> bool {
        self.banner
    }
    fn close_banner(&mut self, _pending_empty: bool) {
        self.banner = false;
        self.closed += 1;
    }
}

fn ids(list: &VecDeque<FmtStr>) -> Vec<u32> {
    list.iter().map(|f| f.mad_lib_id).collect()
}

#[test]
fn type_0_queues_a_heading_and_opens_the_log() {
    let mut s = StoryStar::default();
    let mut h = Host::default();
    let mut text = FmtStr::new(1);
    text.append_int(5);
    assert_eq!(s.on_mission_message(&text, 0, &mut h), MissionLogOpen::Open);
    assert_eq!(ids(&s.pending), [0x412]);
    // The heading has no values.
    assert!(s.pending[0].values.is_empty());
    assert_eq!(ids(&s.history), [0x412]);
    // Template 0 queues the message itself.
    let mut s = StoryStar::default();
    s.on_mission_message(&FmtStr::new(0), 0, &mut h);
    assert_eq!(ids(&s.pending), [0]);
}

#[test]
fn types_2_and_3_reset_first_and_3_records_the_message_and_the_heading() {
    let mut s = StoryStar::default();
    let mut h = Host {
        banner: true,
        ..Host::default()
    };
    s.pending.push_back(FmtStr::new(0x77));
    s.has_last_objective = true;
    assert_eq!(
        s.on_mission_message(&FmtStr::new(0x500), 3, &mut h),
        MissionLogOpen::No
    );
    assert_eq!(h.closed, 1);
    assert!(!s.has_last_objective);
    assert_eq!(ids(&s.pending), [0x4cf]);
    // The heading is newer than the message.
    assert_eq!(ids(&s.history), [0x4cf, 0x500]);
    s.on_mission_message(&FmtStr::new(0x501), 2, &mut h);
    assert_eq!(ids(&s.pending), [0x501]);
    assert_eq!(ids(&s.history), [0x501, 0x4cf, 0x500]);
}

#[test]
fn types_5_7_8_9_record_or_queue() {
    let mut s = StoryStar::default();
    let mut h = Host::default();
    assert_eq!(
        s.on_mission_message(&FmtStr::new(10), 5, &mut h),
        MissionLogOpen::Open
    );
    s.on_mission_message(&FmtStr::new(11), 7, &mut h);
    s.on_mission_message(&FmtStr::new(12), 8, &mut h);
    s.on_mission_message(&FmtStr::new(13), 9, &mut h);
    s.on_mission_message(&FmtStr::new(14), 4, &mut h);
    assert_eq!(ids(&s.pending), [11, 13]);
    assert_eq!(ids(&s.history), [13, 12, 10]);
}

#[test]
fn the_deferred_objective_is_kept_aside_and_requeued() {
    let mut s = StoryStar::default();
    let mut h = Host::default();
    s.push_pending(&FmtStr::new(IDS_DEFERRED_OBJECTIVE), &mut h);
    assert!(s.pending.is_empty() && s.has_last_objective);
    s.requeue_last_objective(true);
    assert!(s.pending.is_empty());
    s.requeue_last_objective(false);
    assert_eq!(ids(&s.pending), [IDS_DEFERRED_OBJECTIVE]);
    s.forget_last_objective();
    s.pending.clear();
    s.requeue_last_objective(false);
    assert!(s.pending.is_empty());
}

#[test]
fn a_repeat_is_dropped_and_the_letterbox_starts_the_queue_over() {
    let mut s = StoryStar::default();
    let mut h = Host::default();
    s.push_pending(&FmtStr::new(20), &mut h);
    s.push_pending(&FmtStr::new(20), &mut h);
    s.push_pending(&FmtStr::new(21), &mut h);
    assert_eq!(ids(&s.pending), [20, 21]);
    assert_eq!(h.revealed, [20, 20, 21]);
    h.letterbox = true;
    s.push_pending(&FmtStr::new(22), &mut h);
    assert_eq!(ids(&s.pending), [22]);
}

#[test]
fn ids_are_resolved_and_markers_become_ids() {
    let mut h = Host::default();
    let mut text = FmtStr::new(1);
    text.append_system(7);
    text.append_zone_id(9);
    text.append_int(3);
    resolve_ids(&mut text, &mut h);
    let values: Vec<u32> = text
        .values
        .iter()
        .map(|v| match v {
            FmtValue::Value { value, .. } => *value,
            _ => 0,
        })
        .collect();
    // The system resolved, the unknown zone and the number kept.
    assert_eq!(values, [1007, 9, 3]);
}

#[test]
fn the_history_drops_a_repeat_of_its_newest_entry_and_sends_in_single_player() {
    let mut s = StoryStar::default();
    let mut h = Host {
        single: true,
        ..Host::default()
    };
    s.add_history(Some(&FmtStr::new(30)), &mut h);
    // A log line in between does not count as the newest entry.
    s.add_history(Some(&FmtStr::new(0x9001)), &mut h);
    s.add_history(Some(&FmtStr::new(30)), &mut h);
    assert_eq!(ids(&s.history), [0x9001, 30]);
    assert_eq!(h.sent.len(), 2);
    assert_eq!(h.sent[0][..8], [1, 0, 0, 0, 1, 0, 0, 0]);
    // A deferred objective at the front is replaced.
    s.history.push_front(FmtStr::new(IDS_DEFERRED_OBJECTIVE));
    s.add_history(Some(&FmtStr::new(31)), &mut h);
    assert_eq!(ids(&s.history), [31, 0x9001, 30]);
    s.add_history(None, &mut h);
    assert_eq!(s.history.len(), 3);
}

#[test]
fn pruning_keeps_the_log_lines_and_resends_them_oldest_first() {
    let mut s = StoryStar::default();
    let mut h = Host {
        single: true,
        banner: true,
        ..Host::default()
    };
    s.history = [0x9002, 40, 0x9001].into_iter().map(FmtStr::new).collect();
    s.pending.push_back(FmtStr::new(IDS_RANK_UP));
    s.on_mission_message(&FmtStr::new(0), 0xa, &mut h);
    assert_eq!(ids(&s.history), [0x9002, 0x9001]);
    assert_eq!(h.sent[0], pack_mission_log(0, None));
    assert_eq!(h.sent[1], pack_mission_log(1, Some(&FmtStr::new(0x9001))));
    assert_eq!(h.sent[2], pack_mission_log(1, Some(&FmtStr::new(0x9002))));
    // The rank-up banner stays; the queue empties.
    assert_eq!(h.closed, 0);
    assert!(s.pending.is_empty());
}

#[test]
fn loading_replaces_the_history_and_the_queue() {
    let mut s = StoryStar::default();
    s.pending.push_back(FmtStr::new(1));
    s.has_last_objective = true;
    let mut block = pack_mission_log(1, Some(&FmtStr::new(50)));
    block[4] = 2;
    block.extend(FmtStr::new(51).flatten().expect("flattens"));
    s.load_history(&block);
    assert_eq!(ids(&s.history), [50, 51]);
    assert!(s.pending.is_empty() && !s.has_last_objective);
    s.keep_pending = true;
    s.pending.push_back(FmtStr::new(1));
    s.load_history(&pack_mission_log(0, None));
    assert!(s.history.is_empty());
    assert_eq!(s.pending.len(), 1);
}
