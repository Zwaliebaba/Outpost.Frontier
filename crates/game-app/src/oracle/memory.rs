//! The process's memory in an oracle run (port only, P6.6, decision
//! O65 (4)): every [`EVERY`] frames a `mem` line with the working set and
//! the private bytes, appended to the run's own [`FILE`] and flushed at
//! once, so that a soak killed at its time limit still has every sample.
//! The soak's test judges the lines against fixed bounds; no comparison with
//! the C++ client reads the file, and nothing here draws from any `rand()`.
//!
//! The sample's source is the platform's (`neuron_client::platform::process`
//! on Windows); elsewhere there is none and no line is written.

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

    /// The end of client frame `frame`: on every `every`-th frame, a sample
    /// and its line, flushed. A source without an answer, or a sink that
    /// fails, writes nothing.
    pub fn end_frame(&mut self, frame: u32) {
        if !frame.is_multiple_of(self.every) {
            return;
        }
        let Some(sample) = (self.source)() else {
            return;
        };
        let _ = writeln!(self.sink, "{}", line(frame, sample));
        let _ = self.sink.flush();
    }
}

/// A sample's line: `{"frame":N,"rec":"mem","ws":W,"private":P}`.
#[must_use]
pub fn line(frame: u32, sample: MemSample) -> String {
    format!(
        "{{\"frame\":{frame},\"rec\":\"mem\",\"ws\":{},\"private\":{}}}",
        sample.working_set, sample.private_bytes
    )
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
            })
        });
        let mut probe = MemoryProbe::new(3, source, Box::new(sink.clone()));
        for frame in 0..7 {
            probe.end_frame(frame);
        }
        let text = String::from_utf8(sink.0.borrow().clone()).expect("text");
        assert_eq!(
            text,
            "{\"frame\":0,\"rec\":\"mem\",\"ws\":1010,\"private\":2020}\n\
             {\"frame\":3,\"rec\":\"mem\",\"ws\":1020,\"private\":2040}\n\
             {\"frame\":6,\"rec\":\"mem\",\"ws\":1030,\"private\":2060}\n"
        );
    }

    #[test]
    fn no_sample_no_line() {
        let sink = Shared::default();
        let mut probe = MemoryProbe::new(0, Box::new(|| None), Box::new(sink.clone()));
        for frame in 0..5 {
            probe.end_frame(frame);
        }
        assert!(sink.0.borrow().is_empty());
    }
}
