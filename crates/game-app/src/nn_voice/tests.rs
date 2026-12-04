use super::*;

#[derive(Default)]
struct Host {
    letterbox: bool,
    started: Vec<u32>,
    finished: std::collections::BTreeSet<u32>,
    released: Vec<u32>,
    fail: bool,
    /// The play's calls in order: preloads, starts and categories.
    calls: Vec<String>,
}

impl NnVoiceHost for Host {
    fn letterbox(&self) -> bool {
        self.letterbox
    }
    fn play_if_idle(&mut self, profile: u32, msg: u32, _key_bit2: bool) -> Option<SourceKey> {
        assert_eq!(profile, super::profile());
        if self.fail {
            return None;
        }
        self.started.push(msg);
        self.calls.push(format!("start {msg}"));
        Some(SourceKey(msg))
    }
    fn finished(&self, source: SourceKey) -> bool {
        self.finished.contains(&source.0)
    }
    fn release(&mut self, source: SourceKey) {
        self.released.push(source.0);
    }
    fn preload(&mut self, profile: u32, msg: u32) {
        assert_eq!(profile, super::profile());
        self.calls.push(format!("preload {msg}"));
    }
    fn set_category(&mut self, source: SourceKey, category: i32) {
        self.calls.push(format!("category {} {category}", source.0));
    }
}

/// `NnVoicePlay`: the line preloaded, started, then its source in the
/// voice category 5; under the letterbox none of it.
#[test]
fn a_played_line_is_preloaded_first_and_its_source_takes_the_voice_category() {
    let mut host = Host::default();
    let mut q = NnVoice::default();
    q.enqueue(&mut host, 7, false);
    assert_eq!(host.calls, ["preload 7", "start 7", "category 7 5"]);
    let mut host = Host {
        letterbox: true,
        ..Host::default()
    };
    NnVoice::default().enqueue(&mut host, 7, false);
    assert!(host.calls.is_empty());
}

#[test]
fn the_queue_plays_its_head_moves_on_when_it_finishes_and_holds_four() {
    let mut host = Host::default();
    let mut q = NnVoice::default();
    q.enqueue(&mut host, 1, false);
    q.enqueue(&mut host, 2, false);
    q.enqueue(&mut host, 2, false);
    assert_eq!(q.queued(), [1, 2], "a queued message is not queued twice");
    assert_eq!(host.started, [1], "only the head plays");
    q.enqueue(&mut host, 3, false);
    q.enqueue(&mut host, 4, false);
    q.enqueue(&mut host, 5, false);
    assert_eq!((q.queued().len(), q.overflows), (4, 1));
    q.tick(&mut host);
    assert_eq!(q.queued()[0], 1, "still playing");
    host.finished.insert(1);
    q.tick(&mut host);
    assert_eq!(q.queued(), [2, 3, 4]);
    assert_eq!(
        (host.released.clone(), host.started.clone()),
        (vec![1], vec![1, 2])
    );
}

#[test]
fn a_line_that_does_not_start_or_the_letterbox_lets_the_next_tick_move_on() {
    let mut host = Host {
        letterbox: true,
        ..Host::default()
    };
    let mut q = NnVoice::default();
    q.enqueue(&mut host, 1, false);
    q.enqueue(&mut host, 2, false);
    assert!(host.started.is_empty(), "nothing plays under the letterbox");
    host.letterbox = false;
    host.fail = true;
    q.tick(&mut host);
    assert_eq!(q.queued(), [2], "a head without a source leaves");
    q.tick(&mut host);
    assert!(q.queued().is_empty());
}
