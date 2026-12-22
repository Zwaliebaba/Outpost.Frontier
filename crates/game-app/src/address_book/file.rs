//! `servers.toml`, the address book in the per-user folder: each server's
//! address, the last name it gave and its pinned certificate (T16). It
//! holds no account name and no password.
//!
//! A file that cannot be read never stops the client: it is kept aside as
//! `servers.toml.bad` and what was readable is used.

use std::path::{Path, PathBuf};

use neuron_client::user_state::{self, StateError, UserPaths};
use neuron_core::net::pin::CertificateFingerprint;

use super::address::ServerAddress;
use super::{AddressBook, MAX_SERVERS, NAME_LIMIT, clean_text};

/// The state file of the address book.
pub const FILE_NAME: &str = "servers.toml";
/// The name a damaged file is kept under.
pub const BAD_FILE_NAME: &str = "servers.toml.bad";
/// The format version of `servers.toml`.
pub const VERSION: i64 = 1;

/// How the file was read.
#[derive(Debug)]
pub struct Loaded<Q> {
    pub book: AddressBook<Q>,
    /// What was wrong with the file, for the log.
    pub problem: Option<String>,
    /// Whether the book may be saved: false when the damaged file could
    /// not be kept aside, so that a save would lose it.
    pub may_save: bool,
}

/// One server of the file. None when a field is missing or wrong: a server
/// whose pin cannot be read must not come back without it, or a changed
/// certificate would pass as a first one.
fn server(value: &toml::Value) -> Option<(ServerAddress, String, Option<CertificateFingerprint>)> {
    let table = value.as_table()?;
    let address = table.get("address")?.as_str()?.parse().ok()?;
    let name = match table.get("name") {
        Some(name) => clean_text(name.as_str()?, NAME_LIMIT),
        None => String::new(),
    };
    let pin = match table.get("certificate") {
        Some(pin) => Some(pin.as_str()?.parse().ok()?),
        None => None,
    };
    Some((address, name, pin))
}

impl<Q> AddressBook<Q> {
    /// The saved servers as the TOML of `servers.toml`, in their order.
    #[must_use]
    pub fn to_toml(&self) -> toml::Table {
        let text = |s: String| toml::Value::String(s);
        let servers = self
            .entries
            .iter()
            .filter(|e| e.saved)
            .map(|e| {
                let mut t = toml::Table::new();
                t.insert("address".into(), text(e.address.to_string()));
                if !e.name.is_empty() {
                    t.insert("name".into(), text(e.name.clone()));
                }
                if let Some(pin) = e.pin {
                    t.insert("certificate".into(), text(pin.to_string()));
                }
                toml::Value::Table(t)
            })
            .collect();
        let mut table = toml::Table::new();
        table.insert("version".into(), toml::Value::Integer(VERSION));
        table.insert("server".into(), toml::Value::Array(servers));
        table
    }

    /// Reads a `servers.toml` table: the servers that are whole, and what
    /// was wrong with the rest.
    #[must_use]
    pub fn from_toml(table: &toml::Table) -> (Self, Option<String>) {
        let mut book = Self::default();
        let version = table.get("version").and_then(toml::Value::as_integer);
        if version != Some(VERSION) {
            return (book, Some(format!("version {version:?}, not {VERSION}")));
        }
        let servers = match table.get("server") {
            None => return (book, None),
            Some(toml::Value::Array(servers)) => servers,
            Some(_) => return (book, Some("`server` is not an array".to_owned())),
        };
        let mut bad = 0;
        for value in servers {
            let kept = server(value)
                .and_then(|(address, name, pin)| book.insert(address, name, pin, true).ok());
            bad += usize::from(kept.is_none());
        }
        let problem = (bad > 0).then(|| {
            format!("{bad} servers damaged, listed twice or over the limit of {MAX_SERVERS}")
        });
        (book, problem)
    }

    /// Reads the book of `paths`; an empty one without a file.
    #[must_use]
    pub fn load(paths: &UserPaths) -> Loaded<Q> {
        let file = paths.file(FILE_NAME);
        let (book, problem) = match user_state::load(&file) {
            Ok(None) => (Self::default(), None),
            Ok(Some(table)) => Self::from_toml(&table),
            Err(e) => (Self::default(), Some(e.to_string())),
        };
        let may_save = problem.is_none() || keep_aside(&file, &paths.file(BAD_FILE_NAME));
        Loaded {
            book,
            problem,
            may_save,
        }
    }

    /// Whether the file differs from the book.
    #[must_use]
    pub fn unsaved(&self) -> bool {
        self.unsaved
    }

    /// Writes the book when it changed since it was read or written.
    ///
    /// # Errors
    /// The file could not be written; the book stays unsaved.
    pub fn save(&mut self, paths: &UserPaths) -> Result<(), StateError> {
        if self.unsaved {
            user_state::save(&paths.file(FILE_NAME), &self.to_toml())?;
            self.unsaved = false;
        }
        Ok(())
    }
}

/// Copies the damaged file aside, over an older one. The file itself stays
/// until a save replaces it.
fn keep_aside(file: &Path, bad: &PathBuf) -> bool {
    std::fs::copy(file, bad).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    type Book = AddressBook<()>;

    fn temp(name: &str) -> UserPaths {
        let dir = std::env::temp_dir().join(format!("outpost-book-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        UserPaths::at(dir)
    }

    fn addresses(book: &Book) -> Vec<String> {
        book.entries()
            .iter()
            .map(|e| e.address().to_string())
            .collect()
    }

    #[test]
    fn the_file_keeps_the_players_servers_and_their_pins() {
        let paths = temp("round-trip");
        let loaded = Book::load(&paths);
        assert!(loaded.problem.is_none() && loaded.may_save);
        let mut book = loaded.book;
        assert!(book.entries().is_empty() && !book.unsaved());
        let pinned = book.add("[::1]:2302".parse().unwrap()).unwrap();
        book.add("play.example.org".parse().unwrap()).unwrap();
        book.add_direct("10.0.0.1:1".parse().unwrap()).unwrap();
        let joined = book.add_direct("10.0.0.2:1".parse().unwrap()).unwrap();
        let pin = CertificateFingerprint::from_bytes([7; 32]);
        book.pin(pinned, pin);
        book.pin(joined, pin);
        assert!(book.unsaved());
        book.save(&paths).unwrap();
        assert!(!book.unsaved());

        // The command line's server is kept only once a join pinned it.
        let back = Book::load(&paths);
        assert!(back.problem.is_none());
        assert_eq!(
            addresses(&back.book),
            ["[::1]:2302", "play.example.org:14041", "10.0.0.2:1"]
        );
        let pins: Vec<_> = back.book.entries().iter().map(|e| e.pin()).collect();
        assert_eq!(pins, [Some(pin), None, Some(pin)]);
        assert!(back.book.entries().iter().all(|e| e.saved()));
        assert!(!back.book.unsaved());
        std::fs::remove_dir_all(paths.root()).unwrap();
    }

    #[test]
    fn a_damaged_file_is_kept_aside_and_the_client_starts() {
        let paths = temp("damaged");
        for text in ["not = = toml", "version = 2", "", "version = 1\nserver = 3"] {
            std::fs::write(paths.file(FILE_NAME), text).unwrap();
            let loaded = Book::load(&paths);
            assert!(loaded.book.entries().is_empty(), "{text}");
            assert!(loaded.problem.is_some() && loaded.may_save, "{text}");
            let kept = std::fs::read_to_string(paths.file(BAD_FILE_NAME)).unwrap();
            assert_eq!(kept, text);
        }
        // Not even readable as text, and no place to keep it.
        std::fs::remove_file(paths.file(BAD_FILE_NAME)).unwrap();
        std::fs::create_dir(paths.file(BAD_FILE_NAME)).unwrap();
        std::fs::write(paths.file(FILE_NAME), [0xff, 0xfe]).unwrap();
        let loaded = Book::load(&paths);
        assert!(loaded.problem.is_some() && !loaded.may_save);
        std::fs::remove_dir_all(paths.root()).unwrap();
    }

    #[test]
    fn a_damaged_server_is_left_out_and_never_loses_its_pin_only() {
        let pin = CertificateFingerprint::from_bytes([1; 32]);
        let text = format!(
            "version = 1\n\
             [[server]]\naddress = \"a.org\"\nname = \"A\\u0007\\u202eB\"\n\
             [[server]]\naddress = \"b.org\"\ncertificate = \"{pin}\"\n\
             [[server]]\naddress = \"c.org\"\ncertificate = \"00\"\n\
             [[server]]\naddress = \"d.org:0\"\n\
             [[server]]\nname = \"no address\"\n\
             [[server]]\naddress = \"B.org:14041\"\n"
        );
        let (book, problem) = Book::from_toml(&text.parse().unwrap());
        assert_eq!(addresses(&book), ["a.org:14041", "b.org:14041"]);
        assert_eq!(book.entries()[0].display_name(), "AB");
        assert_eq!(book.entries()[1].pin(), Some(pin));
        assert!(problem.unwrap().starts_with("4 servers"));
    }
}
