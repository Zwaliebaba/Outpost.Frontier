//! The save files on the disk: how one is replaced ([`Draft`]) and the
//! thread that does it beside the server's step ([`SaveFiles`]).
//!
//! The original writes a save in the middle of the server's frame and does
//! not wait for the disk. The port writes it through to the disk (PT310,
//! D1325), which takes milliseconds, so the step only hands it over.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::JoinHandle;

/// A new save while it is written: a file of its own, which takes the old
/// save's place in one step once it is whole and on the disk. Whatever stops
/// it, the process's end or the machine's, leaves the whole old save or the
/// whole new one (PT310, D1325).
struct Draft {
    file: File,
    /// `None` when the save itself is written.
    temp: Option<PathBuf>,
    save: PathBuf,
}

impl Draft {
    /// The draft of `save` in the file `temp`.
    fn new(temp: PathBuf, save: &Path) -> io::Result<Self> {
        Ok(Self {
            file: File::create(&temp)?,
            temp: Some(temp),
            save: save.to_owned(),
        })
    }

    /// The draft of `save` in a file beside it. Where no file can be made,
    /// the save itself is written over, as the original does.
    fn beside(save: &Path) -> io::Result<Self> {
        let mut temp = save.as_os_str().to_owned();
        temp.push(".tmp");
        Self::new(temp.into(), save).or_else(|_| {
            Ok(Self {
                file: File::create(save)?,
                temp: None,
                save: save.to_owned(),
            })
        })
    }

    /// The text written, and the draft made the save. When that fails the
    /// draft goes and the old save stays.
    fn finish(self, text: &[u8]) -> io::Result<()> {
        self.finish_with(|file| file.write_all(text))
    }

    fn finish_with(mut self, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
        let written = write(&mut self.file).and_then(|()| self.file.sync_data());
        drop(self.file);
        let done = written.and_then(|()| match &self.temp {
            Some(temp) => std::fs::rename(temp, &self.save),
            None => Ok(()),
        });
        if done.is_err() {
            let _ = std::fs::remove_file(self.temp.as_ref().unwrap_or(&self.save));
        }
        done
    }
}

/// A save to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    /// The save's file.
    pub path: PathBuf,
    /// The file its text goes into first; `None` for one beside it, or the
    /// save itself where that cannot be made.
    pub temp: Option<PathBuf>,
    /// The file's bytes.
    pub bytes: Vec<u8>,
    /// Whom a failure concerns, for the caller.
    pub owner: Option<u32>,
}

/// Where a save failed. The old one is still there ([`Draft`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No file could be made for it.
    Open,
    /// It could not be written, or not take the old one's place.
    Write,
}

/// A save that was not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedSave {
    /// The save's file.
    pub path: PathBuf,
    /// [`Save::owner`].
    pub owner: Option<u32>,
    /// What failed.
    pub failure: Failure,
}

impl Save {
    fn write(&self) -> Result<(), Failure> {
        let draft = match &self.temp {
            Some(temp) => Draft::new(temp.clone(), &self.path),
            None => Draft::beside(&self.path),
        };
        let draft = draft.map_err(|_| Failure::Open)?;
        draft.finish(&self.bytes).map_err(|_| Failure::Write)
    }
}

/// One piece of the thread's work.
type Job = Box<dyn FnOnce() -> Result<(), Failure> + Send>;

/// The thread, what it is to do and what became of it, in this order.
struct Writer {
    jobs: Sender<Job>,
    done: Receiver<Result<(), Failure>>,
    thread: JoinHandle<()>,
}

impl Writer {
    fn start() -> io::Result<Self> {
        let (jobs, work) = channel::<Job>();
        let (answer, done) = channel();
        let thread = std::thread::Builder::new()
            .name("saves".to_owned())
            .spawn(move || {
                for job in work {
                    if answer.send(job()).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { jobs, done, thread })
    }
}

/// A save handed over and not known to be written.
struct Waiting {
    save: Arc<Save>,
    /// A test's own work in place of the save.
    #[cfg(test)]
    job: Option<Job>,
}

/// The saves on the disk and those on their way there. One thread writes
/// them in the order they came, so the last state of a character is the one
/// that stays. A save on its way is read as if it were written. Whoever
/// deletes a save waits first ([`Self::finish`]); the end of `SaveFiles`
/// waits by itself.
#[derive(Default)]
pub struct SaveFiles {
    writer: Option<Writer>,
    waiting: VecDeque<Waiting>,
    failed: Vec<FailedSave>,
}

impl SaveFiles {
    /// Hands `save` over to the thread.
    pub fn write(&mut self, save: Save) {
        self.hand_over(Waiting {
            save: Arc::new(save),
            #[cfg(test)]
            job: None,
        });
    }

    #[cfg_attr(not(test), allow(unused_mut))]
    fn hand_over(&mut self, mut waiting: Waiting) {
        if self.writer.is_none() {
            self.writer = Writer::start().ok();
        }
        let save = Arc::clone(&waiting.save);
        let job: Job = Box::new(move || save.write());
        #[cfg(test)]
        let job = waiting.job.take().unwrap_or(job);
        self.waiting.push_back(waiting);
        match &self.writer {
            // An ended thread is noticed where its answer is missed.
            Some(writer) => drop(writer.jobs.send(job)),
            // No thread can be made: the caller does it.
            None => {
                let result = job();
                self.done(result);
            }
        }
    }

    /// The oldest waiting save's end.
    fn done(&mut self, result: Result<(), Failure>) {
        let Some(Waiting { save, .. }) = self.waiting.pop_front() else {
            return;
        };
        if let Err(failure) = result {
            self.failed.push(FailedSave {
                path: save.path.clone(),
                owner: save.owner,
                failure,
            });
        }
    }

    /// The thread ended by itself (a panic): what it was at has failed, and
    /// a new thread does the rest.
    fn ended(&mut self) {
        if let Some(writer) = self.writer.take() {
            let _ = writer.thread.join();
        }
        self.done(Err(Failure::Write));
        for waiting in std::mem::take(&mut self.waiting) {
            self.hand_over(waiting);
        }
    }

    /// Waits until every save handed over is written or has failed.
    pub fn finish(&mut self) {
        while !self.waiting.is_empty() {
            match self.writer.as_ref().map(|w| w.done.recv()) {
                Some(Ok(result)) => self.done(result),
                _ => self.ended(),
            }
        }
    }

    /// The saves that failed since the last call, as far as is known.
    pub fn failed(&mut self) -> Vec<FailedSave> {
        while !self.waiting.is_empty() {
            match self.writer.as_ref().map(|w| w.done.try_recv()) {
                Some(Ok(result)) => self.done(result),
                Some(Err(TryRecvError::Empty)) => break,
                _ => self.ended(),
            }
        }
        std::mem::take(&mut self.failed)
    }

    fn on_its_way(&self, path: &Path) -> Option<&Waiting> {
        self.waiting.iter().rev().find(|w| w.save.path == path)
    }

    /// The bytes of the save `path`, the newest of those on their way or the
    /// file's.
    ///
    /// # Errors
    /// The file's, when it cannot be read.
    pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.on_its_way(path) {
            Some(waiting) => Ok(waiting.save.bytes.clone()),
            None => std::fs::read(path),
        }
    }

    /// Whether a save `path` is on its way.
    #[must_use]
    pub fn is_waiting(&self, path: &Path) -> bool {
        self.on_its_way(path).is_some()
    }

    /// The names of the `*.fl` files in a folder
    /// ([`crate::account::list_save_files`]) with those on their way there.
    #[must_use]
    pub fn list(&self, dir: &Path) -> Vec<String> {
        let mut names = crate::account::list_save_files(dir);
        let paths = self.waiting.iter().map(|w| &w.save.path);
        for path in paths.filter(|p| p.parent() == Some(dir)) {
            let name = path.file_name().unwrap_or_default();
            let name = name.to_string_lossy().into_owned();
            if let Err(at) = names.binary_search(&name) {
                names.insert(at, name);
            }
        }
        names
    }
}

impl Drop for SaveFiles {
    /// What was handed over is written before the program goes on or ends.
    fn drop(&mut self) {
        self.finish();
        if let Some(Writer { jobs, thread, .. }) = self.writer.take() {
            drop(jobs);
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn save(path: &Path, temp: Option<PathBuf>, text: &[u8]) -> Save {
        Save {
            path: path.to_owned(),
            temp,
            bytes: text.to_vec(),
            owner: Some(7),
        }
    }

    /// The thread does `job` in place of the save `path`.
    fn hand_over(files: &mut SaveFiles, path: &Path, job: Job) {
        files.hand_over(Waiting {
            save: Arc::new(save(path, None, b"")),
            job: Some(job),
        });
    }

    /// The thread waits for the sender's word (or end) before it goes on.
    fn hold(files: &mut SaveFiles) -> Sender<()> {
        let (go, wait) = channel();
        let job = move || {
            let _ = wait.recv();
            Ok(())
        };
        hand_over(files, Path::new(""), Box::new(job));
        go
    }

    /// PT310: a save stopped at any point, or one that cannot take the old
    /// one's place, leaves the old one whole.
    #[test]
    fn a_save_that_ends_halfway_leaves_the_old_one() {
        let dir = folder("replace");
        let save = dir.join("character.fl");
        let temp = dir.join("character.fl.tmp");
        let text = |path: &Path| std::fs::read(path).unwrap();
        std::fs::write(&save, b"old").unwrap();

        // The process ends in the middle of the text.
        let killed = std::panic::catch_unwind(|| {
            Draft::beside(&save).unwrap().finish_with(|file| {
                file.write_all(b"ne")?;
                panic!("the server is killed");
            })
        });
        assert!(killed.is_err());
        assert_eq!(
            (text(&temp), text(&save)),
            (b"ne".to_vec(), b"old".to_vec())
        );

        // The disk is full.
        let full = |_: &mut File| Err(io::ErrorKind::StorageFull.into());
        assert!(Draft::beside(&save).unwrap().finish_with(full).is_err());
        assert_eq!(text(&save), b"old");
        assert!(!temp.exists());

        // Something holds the old file (here a folder of its name).
        let held = dir.join("held.fl");
        std::fs::create_dir_all(held.join("inside")).unwrap();
        assert!(Draft::beside(&held).unwrap().finish(b"new").is_err());
        assert!(held.is_dir());

        assert!(Draft::beside(&save).unwrap().finish(b"new").is_ok());
        assert_eq!(text(&save), b"new");
        assert!(!temp.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Where the draft cannot be made (here a folder has its name) the save
    /// is written over, as the original does; a multiplayer server's is not.
    #[test]
    fn a_save_without_a_draft_is_written_over() {
        let dir = folder("no-draft");
        let save = dir.join("AutoSave.fl");
        std::fs::write(&save, b"the old save").unwrap();
        let temp = dir.join("AutoSave.fl.tmp");
        std::fs::create_dir(&temp).unwrap();
        assert!(Draft::new(temp, &save).is_err());
        let draft = Draft::beside(&save).unwrap();
        assert!(draft.temp.is_none());
        assert!(draft.finish(b"new").is_ok());
        assert_eq!(std::fs::read(&save).unwrap(), b"new");

        // No save can be made at all.
        assert!(Draft::beside(&dir.join("missing").join("Save0001.fl")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The saves on their way are read, found and listed as if they were
    /// written, the newest of a character first; they reach the disk in
    /// their order, through a server's one temporary file.
    #[test]
    fn a_save_on_its_way_counts_as_written() {
        let dir = folder("queue");
        let account = dir.join("account");
        std::fs::create_dir_all(&account).unwrap();
        let (ann, bob) = (account.join("ann.fl"), account.join("bob.fl"));
        std::fs::write(&ann, b"old").unwrap();
        let temp = || Some(dir.join("temp.fl"));

        let mut files = SaveFiles::default();
        assert_eq!(files.read(&ann).unwrap(), b"old");
        let go = hold(&mut files);
        files.write(save(&ann, temp(), b"first"));
        files.write(save(&bob, temp(), b"bob"));
        files.write(save(&ann, temp(), b"second"));
        assert_eq!(std::fs::read(&ann).unwrap(), b"old");
        assert!(!bob.exists());
        assert_eq!(files.read(&ann).unwrap(), b"second");
        assert_eq!(files.read(&bob).unwrap(), b"bob");
        assert!(files.is_waiting(&bob) && !files.is_waiting(&dir.join("temp.fl")));
        assert_eq!(files.list(&account), ["ann.fl", "bob.fl"]);
        assert!(files.failed().is_empty());

        go.send(()).unwrap();
        files.finish();
        assert!(!files.is_waiting(&ann) && files.failed().is_empty());
        assert_eq!(std::fs::read(&ann).unwrap(), b"second");
        assert_eq!(std::fs::read(&bob).unwrap(), b"bob");
        assert_eq!(files.list(&account), ["ann.fl", "bob.fl"]);
        assert!(!dir.join("temp.fl").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The end of the storage waits for what is on its way.
    #[test]
    fn the_end_waits_for_the_saves() {
        let dir = folder("end");
        let path = dir.join("character.fl");
        let mut files = SaveFiles::default();
        let go = hold(&mut files);
        for n in 0..20u8 {
            files.write(save(&path, None, &[n]));
        }
        assert!(!path.exists());
        drop(go);
        drop(files);
        assert_eq!(std::fs::read(&path).unwrap(), [19]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A failed save is told once, with what failed; the next ones go on.
    #[test]
    fn a_failed_save_is_told() {
        let dir = folder("failed");
        let held = dir.join("held.fl");
        std::fs::create_dir_all(held.join("inside")).unwrap();
        let missing = dir.join("missing").join("temp.fl");
        let path = dir.join("character.fl");
        let mut files = SaveFiles::default();
        files.write(save(&path, Some(missing), b"lost"));
        files.write(save(&held, None, b"lost"));
        files.write(save(&path, None, b"new"));
        files.finish();
        let failed = |path: &Path, failure| FailedSave {
            path: path.to_owned(),
            owner: Some(7),
            failure,
        };
        assert_eq!(
            files.failed(),
            [failed(&path, Failure::Open), failed(&held, Failure::Write)]
        );
        assert!(files.failed().is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A thread that ends in the middle of a save is told as this save's
    /// failure; the saves behind it, and later ones, are still written.
    #[test]
    fn a_new_thread_does_what_an_ended_one_left() {
        let dir = folder("ended");
        let (lost, ann, bob) = (dir.join("lost.fl"), dir.join("ann.fl"), dir.join("bob.fl"));
        let mut files = SaveFiles::default();
        let go = hold(&mut files);
        hand_over(&mut files, &lost, Box::new(|| panic!("the thread ends")));
        files.write(save(&ann, None, b"first"));
        files.write(save(&ann, None, b"second"));
        drop(go);
        files.finish();
        let failed = files.failed();
        assert_eq!(failed.len(), 1);
        assert_eq!(
            (&failed[0].path, failed[0].failure),
            (&lost, Failure::Write)
        );
        assert_eq!(std::fs::read(&ann).unwrap(), b"second");

        // With nothing behind it, the next step or save notices.
        hand_over(&mut files, &lost, Box::new(|| panic!("the thread ends")));
        files.write(save(&bob, None, b"bob"));
        drop(files);
        assert_eq!(std::fs::read(&bob).unwrap(), b"bob");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// How long one save takes on this disk, and what of it the server's
    /// step waits for (PT310). A server's save comes from the accounts' one
    /// temporary file, single player's from one beside it.
    #[test]
    fn a_save_takes() {
        let dir = folder("time");
        let account = dir.join("account");
        std::fs::create_dir_all(&account).unwrap();
        let path = account.join("character.fl");
        let text = vec![b'x'; 8000];
        let temp = || dir.join("temp.fl");
        let mut files = SaveFiles::default();
        let mut ways: [(&str, &mut dyn FnMut()); 4] = [
            ("not written through", &mut || {
                std::fs::write(temp(), &text).unwrap();
                std::fs::rename(temp(), &path).unwrap();
            }),
            ("of a server", &mut || {
                save(&path, Some(temp()), &text).write().unwrap();
            }),
            ("in single player", &mut || {
                save(&path, None, &text).write().unwrap();
            }),
            ("handed over by the step", &mut || {
                files.write(save(&path, Some(temp()), &text));
            }),
        ];
        for (way, write) in &mut ways {
            let mut times: Vec<_> = (0..200)
                .map(|_| {
                    let start = std::time::Instant::now();
                    write();
                    start.elapsed()
                })
                .collect();
            times.sort_unstable();
            let [median, most, worst] = [100, 190, 199].map(|n| times[n]);
            println!("a save {way}: median {median:?}, 95 % {most:?}, worst {worst:?}");
        }
        files.finish();
        assert!(files.failed().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
