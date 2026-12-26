//! The process's memory in an oracle run (port only, P6.6, decision
//! O65 (4)): every [`EVERY`] frames a `mem` line with the working set and
//! the private bytes, appended to the run's own [`FILE`] and flushed at
//! once, so that a soak killed at its time limit still has every sample.
//! The soak's test judges the lines against fixed bounds; no comparison with
//! the C++ client reads the file, and nothing here draws from any `rand()`.
//!
//! The sample's source is the platform's (`neuron_client::platform::process`
//! on Windows); elsewhere there is none and no line is written.
//!
//! Each line also carries what splits a rise between its owners
//! ([`MemExtra`]): the bytes of the lines the oracle run holds until it
//! writes its files at the end, the renderer's running counts of the
//! pipeline states and textures it made, the textures and buffers its
//! backend holds now, the textures the renderer's model holds now, and how
//! many names, scene instances, numbered buffers, animations, sound
//! sources and particle systems the client has.

use std::io::Write;

/// The run's file of `mem` lines, beside its compared files and read by
/// none of their comparisons.
pub const FILE: &str = "memory.jsonl";

/// Frames between two samples: ten seconds at the oracle's 1/30 s.
pub const EVERY: u32 = 300;

/// One sample of the process's memory, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemSample {
    /// The working set (`WorkingSetSize`).
    pub working_set: u64,
    /// The private bytes (`PrivateUsage`), what a leak grows.
    pub private_bytes: u64,
    /// What is allocated in the process heap; 0 when the system cannot say.
    pub heap_used: u64,
    /// What the system holds for that heap.
    pub heap_committed: u64,
}

/// What a line carries beside the process's counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemExtra {
    /// The bytes of the lines the oracle run holds
    /// ([`crate::oracle::OracleRun::held_bytes`] and the IClient log's).
    pub held: u64,
    /// The pipeline states the renderer made so far (its cache never
    /// lets one go, so this is the cache's size).
    pub pipelines: u64,
    /// The textures the renderer made so far.
    pub textures: u64,
    /// The texture bytes the renderer uploaded so far.
    pub texture_bytes: u64,
    /// The textures the backend holds now.
    pub live_textures: u64,
    /// The vertex and index buffers the backend holds now.
    pub live_buffers: u64,
    /// Their bytes.
    pub live_buffer_bytes: u64,
    /// The textures the renderer's model holds now.
    pub model_textures: u64,
    /// Their levels' bytes in the model.
    pub model_texture_bytes: u64,
    /// The text's pages (`font_atlas`), which are model textures too, and
    /// those of them a string has now; the others wait to be used again.
    pub font_pages: u64,
    pub font_pages_used: u64,
    /// The client state's number (0 space, 1 a base, 2 the menu, 3 the
    /// briefing), -1 without one.
    pub state: i32,
    /// The names and standings of pilots and stations the client holds.
    pub names: u64,
    /// The scene's instances.
    pub instances: u64,
    /// The vertex and index buffers the renderer has numbered.
    pub numbered_buffers: u64,
    /// The material animations that play.
    pub animations: u64,
    /// The sound sources.
    pub sounds: u64,
    /// The particle systems.
    pub effects: u64,
}

/// The source of the samples: the platform's query, `None` when it cannot
/// say.
pub type Source = Box<dyn FnMut() -> Option<MemSample>>;

/// The probe: a sample every `every` frames, from frame 0, written as a line
/// to `sink`.
pub struct MemoryProbe {
    every: u32,
    source: Source,
    sink: Box<dyn Write>,
}

impl MemoryProbe {
    /// A probe over `source` writing to `sink`; `every` of 0 counts as 1.
    #[must_use]
    pub fn new(every: u32, source: Source, sink: Box<dyn Write>) -> Self {
        Self {
            every: every.max(1),
            source,
            sink,
        }
    }

    /// Whether frame `frame` takes a sample.
    #[must_use]
    pub fn due(&self, frame: u32) -> bool {
        frame.is_multiple_of(self.every)
    }

    /// The end of client frame `frame`: on every `every`-th frame, a sample
    /// and its line with `extra` (asked for only then), flushed. A source
    /// without an answer, or a sink that fails, writes nothing.
    pub fn end_frame(&mut self, frame: u32, extra: impl FnOnce() -> MemExtra) {
        if !self.due(frame) {
            return;
        }
        let Some(sample) = (self.source)() else {
            return;
        };
        let _ = writeln!(self.sink, "{}", line(frame, sample, extra()));
        let _ = self.sink.flush();
    }
}

/// A sample's line: `{"frame":N,"rec":"mem","ws":W,"private":P,"heap":U,
/// "heap_committed":C,"held":H,
/// "pipelines":S,"textures":T,"texture_bytes":B,"live_textures":LT,
/// "live_buffers":LB,"live_buffer_bytes":LBB,"model_textures":MT,
/// "model_texture_bytes":MTB,"font_pages":FP,"font_pages_used":FU,"state":S,
/// "names":N,"instances":I,"numbered_buffers":NB,"animations":A,
/// "sounds":SS,"effects":FX}`.
#[must_use]
pub fn line(frame: u32, sample: MemSample, extra: MemExtra) -> String {
    format!(
        "{{\"frame\":{frame},\"rec\":\"mem\",\"ws\":{},\"private\":{},\"heap\":{},\"heap_committed\":{},\"held\":{},\"pipelines\":{},\"textures\":{},\"texture_bytes\":{},\"live_textures\":{},\"live_buffers\":{},\"live_buffer_bytes\":{},\"model_textures\":{},\"model_texture_bytes\":{},\"font_pages\":{},\"font_pages_used\":{},\"state\":{},\"names\":{},\"instances\":{},\"numbered_buffers\":{},\"animations\":{},\"sounds\":{},\"effects\":{}}}",
        sample.working_set,
        sample.private_bytes,
        sample.heap_used,
        sample.heap_committed,
        extra.held,
        extra.pipelines,
        extra.textures,
        extra.texture_bytes,
        extra.live_textures,
        extra.live_buffers,
        extra.live_buffer_bytes,
        extra.model_textures,
        extra.model_texture_bytes,
        extra.font_pages,
        extra.font_pages_used,
        extra.state,
        extra.names,
        extra.instances,
        extra.numbered_buffers,
        extra.animations,
        extra.sounds,
        extra.effects
    )
}

/// The run's file of `tex` lines (port only, P6.6): read by the soak's
/// test, by none of the compared files' comparisons.
pub const TEXTURE_FILE: &str = "textures.jsonl";

/// The renderer model's live textures, followed frame by frame: whenever
/// their count changes, a `tex` line with the frame, the count, the
/// textures added (`WxH/format/levels`, `/cube` for a cube map), how many
/// went and which (`gone`), flushed at once. A change that keeps the count is seen at
/// the next one.
pub struct TextureProbe {
    /// The live textures last seen, by handle key, with their descriptions.
    seen: std::collections::BTreeMap<u64, String>,
    sink: Box<dyn Write>,
}

impl TextureProbe {
    /// A probe writing to `sink`, with no texture seen yet.
    #[must_use]
    pub fn new(sink: Box<dyn Write>) -> Self {
        Self {
            seen: std::collections::BTreeMap::new(),
            sink,
        }
    }

    /// The end of client frame `frame` with `count` live textures; `live`
    /// (asked for only when the count changed) lists them by key with
    /// their descriptions.
    pub fn end_frame(
        &mut self,
        frame: u32,
        count: usize,
        live: impl FnOnce() -> Vec<(u64, String)>,
    ) {
        if count == self.seen.len() {
            return;
        }
        let now: std::collections::BTreeMap<u64, String> = live().into_iter().collect();
        let added: Vec<&String> = now
            .iter()
            .filter(|(k, _)| !self.seen.contains_key(k))
            .map(|(_, d)| d)
            .collect();
        let gone: Vec<&String> = self
            .seen
            .iter()
            .filter(|(k, _)| !now.contains_key(k))
            .map(|(_, d)| d)
            .collect();
        let list = |of: &[&String]| {
            let quoted: Vec<_> = of.iter().map(|d| format!("\"{d}\"")).collect();
            quoted.join(",")
        };
        let _ = writeln!(
            self.sink,
            "{{\"frame\":{frame},\"rec\":\"tex\",\"live\":{},\"added\":[{}],\"removed\":{},\"gone\":[{}]}}",
            now.len(),
            list(&added),
            gone.len(),
            list(&gone),
        );
        let _ = self.sink.flush();
        self.seen = now;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    /// A sink the test reads back.
    #[derive(Clone, Default)]
    struct Shared(Rc<RefCell<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_line_every_nth_frame_from_frame_zero() {
        let sink = Shared::default();
        let mut next = 1000_u64;
        let source: Source = Box::new(move || {
            next += 10;
            Some(MemSample {
                working_set: next,
                private_bytes: next * 2,
                heap_used: 7,
                heap_committed: 8,
            })
        });
        let mut probe = MemoryProbe::new(3, source, Box::new(sink.clone()));
        let mut asked = Vec::new();
        for frame in 0..7 {
            probe.end_frame(frame, || {
                asked.push(frame);
                MemExtra {
                    held: u64::from(frame) * 100,
                    pipelines: 22,
                    textures: 5,
                    texture_bytes: 4096,
                    live_textures: 4,
                    live_buffers: 3,
                    live_buffer_bytes: 300,
                    model_textures: 2,
                    model_texture_bytes: 64,
                    font_pages: 6,
                    font_pages_used: 1,
                    state: -1,
                    names: 11,
                    instances: 12,
                    numbered_buffers: 13,
                    animations: 14,
                    sounds: 15,
                    effects: 16,
                }
            });
        }
        assert_eq!(asked, [0, 3, 6], "the extra is asked for on samples only");
        let text = String::from_utf8(sink.0.borrow().clone()).expect("text");
        let extra = |held: u32| {
            format!(
                ",\"heap\":7,\"heap_committed\":8,\"held\":{held},\"pipelines\":22,\"textures\":5,\"texture_bytes\":4096,\"live_textures\":4,\"live_buffers\":3,\"live_buffer_bytes\":300,\"model_textures\":2,\"model_texture_bytes\":64,\"font_pages\":6,\"font_pages_used\":1,\"state\":-1,\"names\":11,\"instances\":12,\"numbered_buffers\":13,\"animations\":14,\"sounds\":15,\"effects\":16}}\n"
            )
        };
        assert_eq!(
            text,
            format!(
                "{{\"frame\":0,\"rec\":\"mem\",\"ws\":1010,\"private\":2020{}\
                 {{\"frame\":3,\"rec\":\"mem\",\"ws\":1020,\"private\":2040{}\
                 {{\"frame\":6,\"rec\":\"mem\",\"ws\":1030,\"private\":2060{}",
                extra(0),
                extra(300),
                extra(600)
            )
        );
    }

    #[test]
    fn a_tex_line_when_the_count_changes() {
        let sink = Shared::default();
        let mut probe = TextureProbe::new(Box::new(sink.clone()));
        let tex = |k: u64, d: &str| (k, d.to_owned());
        probe.end_frame(1, 2, || {
            vec![tex(1, "64x64/A8R8G8B8/7"), tex(2, "32x32/DXT1/1")]
        });
        probe.end_frame(2, 2, || panic!("not asked when the count holds"));
        probe.end_frame(3, 2 + 1, || {
            vec![
                tex(1, "64x64/A8R8G8B8/7"),
                tex(2, "32x32/DXT1/1"),
                tex(9, "256x256/A8R8G8B8/9"),
            ]
        });
        probe.end_frame(4, 1, || vec![tex(9, "256x256/A8R8G8B8/9")]);
        let text = String::from_utf8(sink.0.borrow().clone()).expect("text");
        assert_eq!(
            text,
            "{\"frame\":1,\"rec\":\"tex\",\"live\":2,\"added\":[\"64x64/A8R8G8B8/7\",\"32x32/DXT1/1\"],\"removed\":0,\"gone\":[]}\n\
             {\"frame\":3,\"rec\":\"tex\",\"live\":3,\"added\":[\"256x256/A8R8G8B8/9\"],\"removed\":0,\"gone\":[]}\n\
             {\"frame\":4,\"rec\":\"tex\",\"live\":1,\"added\":[],\"removed\":2,\"gone\":[\"64x64/A8R8G8B8/7\",\"32x32/DXT1/1\"]}\n"
        );
    }

    #[test]
    fn no_sample_no_line() {
        let sink = Shared::default();
        let mut probe = MemoryProbe::new(0, Box::new(|| None), Box::new(sink.clone()));
        for frame in 0..5 {
            probe.end_frame(frame, MemExtra::default);
        }
        assert!(sink.0.borrow().is_empty());
    }
}
