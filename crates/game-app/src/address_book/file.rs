//! `servers.toml`, the address book in the per-user folder: each server's
//! address, the last name it gave and its pinned certificate (T16). It
//! holds no account name and no password.
//!
//! A file that cannot be read never stops the client: it is kept aside as
//! `servers.toml.bad` and what was readable is used.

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

/// What was wrong with the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// For the log.
    pub text: String,
    /// The servers left out because their pin was lost (unreadable, two
    /// different ones, over the limit). The player must be told: such a
    /// server, added again, starts without a pin.
    pub pins_lost: Vec<ServerAddress>,
}

/// How the file was read.
#[derive(Debug)]
pub struct Loaded<Q> {
    pub book: AddressBook<Q>,
    pub problem: Option<Problem>,
}

/// The pin of a server of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pin {
    None,
    Read(CertificateFingerprint),
    /// Unreadable, or not the same in two entries of the server: the
    /// server must not come back without it, or a changed certificate
    /// would pass as a first one.
    Lost,
}

impl Pin {
    /// The pin of a server listed twice.
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (a, b) if a == b => a,
            (Self::None, pin) | (pin, Self::None) => pin,
            _ => Self::Lost,
        }
    }
}

/// One entry of the file, and whether its name was damaged. None without a
/// readable address.
fn server(value: &toml::Value) -> Option<(ServerAddress, String, Pin, bool)> {
    let table = value.as_table()?;
    let address = table.get("address")?.as_str()?.parse().ok()?;
    let name = table.get("name").map(toml::Value::as_str);
    let pin = match table.get("certificate") {
        None => Pin::None,
        Some(pin) => pin
            .as_str()
            .and_then(|p| p.parse().ok())
            .map_or(Pin::Lost, Pin::Read),
    };
    let text = clean_text(name.flatten().unwrap_or_default(), NAME_LIMIT);
    Some((address, text, pin, name == Some(None)))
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
    /// was wrong with the rest. A server listed twice is one, with the pin
    /// either entry has.
    #[must_use]
    pub fn from_toml(table: &toml::Table) -> (Self, Option<Problem>) {
        let mut book = Self::default();
        let whole = |text: String| {
            let pins_lost = Vec::new();
            Some(Problem { text, pins_lost })
        };
        let version = table.get("version").and_then(toml::Value::as_integer);
        if version != Some(VERSION) {
            return (book, whole(format!("version {version:?}, not {VERSION}")));
        }
        let servers = match table.get("server") {
            None => return (book, None),
            Some(toml::Value::Array(servers)) => servers,
            Some(_) => return (book, whole("`server` is not an array".to_owned())),
        };
        let mut damaged = 0;
        let mut read: Vec<(ServerAddress, String, Pin)> = Vec::new();
        for value in servers {
            let Some((address, name, pin, bad_name)) = server(value) else {
                damaged += 1;
                continue;
            };
            damaged += usize::from(bad_name);
            if let Some(first) = read.iter_mut().find(|r| r.0 == address) {
                damaged += 1;
                first.2 = first.2.merge(pin);
                if first.1.is_empty() {
                    first.1 = name;
                }
            } else {
                read.push((address, name, pin));
            }
        }
        let mut pins_lost = Vec::new();
        for (address, name, pin) in read {
            let fingerprint = match pin {
                Pin::None => None,
                Pin::Read(p) => Some(p),
                Pin::Lost => {
                    pins_lost.push(address);
                    continue;
                }
            };
            if book
                .insert(address.clone(), name, fingerprint, true)
                .is_err()
            {
                damaged += 1;
                if fingerprint.is_some() {
                    pins_lost.push(address);
                }
            }
        }
        let problem = (damaged > 0 || !pins_lost.is_empty()).then(|| Problem {
            text: format!(
                "{damaged} entries damaged, listed twice or over the limit of {MAX_SERVERS}; \
                 {} servers left out for their certificate",
                pins_lost.len()
            ),
            pins_lost,
        });
        (book, problem)
    }

    /// Reads the book of `paths`; an empty one without a file. A damaged
    /// file is kept aside now, or by the first save.
    #[must_use]
    pub fn load(paths: &UserPaths) -> Loaded<Q> {
        let file = paths.file(FILE_NAME);
        let (mut book, problem) = match user_state::load(&file) {
            Ok(None) => (Self::default(), None),
            Ok(Some(table)) => Self::from_toml(&table),
            Err(e) => {
                let (text, pins_lost) = (e.to_string(), Vec::new());
                (Self::default(), Some(Problem { text, pins_lost }))
            }
        };
        book.keep_aside = problem.is_some() && keep_aside(paths).is_err();
        Loaded { book, problem }
    }

    /// Whether the file differs from the book.
    #[must_use]
    pub fn unsaved(&self) -> bool {
        self.unsaved
    }

    /// Writes the book when it changed since it was read or written.
    ///
    /// # Errors
    /// The file could not be written, or it is a damaged one that could not
    /// be kept aside and so is not replaced; the book stays unsaved.
    pub fn save(&mut self, paths: &UserPaths) -> Result<(), StateError> {
        if self.unsaved {
            if self.keep_aside {
                keep_aside(paths)?;
                self.keep_aside = false;
            }
            user_state::save(&paths.file(FILE_NAME), &self.to_toml())?;
            self.unsaved = false;
        }
        Ok(())
    }
}

/// Copies the damaged file aside, over an older one. The file itself stays
/// until a save replaces it.
fn keep_aside(paths: &UserPaths) -> std::io::Result<()> {
    std::fs::copy(paths.file(FILE_NAME), paths.file(BAD_FILE_NAME)).map(drop)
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
        assert!(loaded.problem.is_none());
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
            assert!(loaded.problem.is_some(), "{text}");
            let kept = std::fs::read_to_string(paths.file(BAD_FILE_NAME)).unwrap();
            assert_eq!(kept, text);
        }
        // Not even readable as text, and no place to keep it: a save
        // refuses to replace it until there is one.
        let bad = paths.file(BAD_FILE_NAME);
        std::fs::remove_file(&bad).unwrap();
        std::fs::create_dir(&bad).unwrap();
        let damaged = [0xff, 0xfe];
        std::fs::write(paths.file(FILE_NAME), damaged).unwrap();
        let mut book = Book::load(&paths).book;
        book.add("a.org".parse().unwrap()).unwrap();
        assert!(book.save(&paths).is_err() && book.unsaved());
        assert_eq!(std::fs::read(paths.file(FILE_NAME)).unwrap(), damaged);
        std::fs::remove_dir(&bad).unwrap();
        book.save(&paths).unwrap();
        assert_eq!(std::fs::read(&bad).unwrap(), damaged);
        assert_eq!(addresses(&Book::load(&paths).book), ["a.org:14041"]);
        std::fs::remove_dir_all(paths.root()).unwrap();
    }

    /// The addresses and pins of a file with `servers`, each an address
    /// and its certificate line; and what was wrong.
    fn read(servers: &[(&str, &str)]) -> (Vec<(String, bool)>, Option<Problem>) {
        let mut text = "version = 1\n".to_owned();
        for (address, certificate) in servers {
            text += &format!("[[server]]\naddress = \"{address}\"\n{certificate}\n");
        }
        let (book, problem) = Book::from_toml(&text.parse().unwrap());
        let row = |e: &super::super::Entry| (e.address().to_string(), e.pin().is_some());
        (book.entries().iter().map(row).collect(), problem)
    }

    #[test]
    fn a_damaged_server_is_left_out_and_never_loses_its_pin_only() {
        let certificate = |byte: u8| {
            let pin = CertificateFingerprint::from_bytes([byte; 32]);
            format!("certificate = \"{pin}\"")
        };
        let (one, two) = (certificate(1), certificate(2));
        let unreadable = "certificate = \"00\"";
        let lost = |p: Option<Problem>| -> Vec<String> {
            let lost = p.expect("a problem").pins_lost;
            lost.iter().map(ToString::to_string).collect()
        };

        let (rows, problem) = read(&[("a.org", "name = 3"), ("b.org", &one), ("d.org:0", "")]);
        assert_eq!(
            rows,
            [("a.org:14041".into(), false), ("b.org:14041".into(), true)]
        );
        assert!(lost(problem).is_empty());

        // Listed twice: the pin of either entry, in either order.
        for pair in [["", &one], [&one, ""], [&one, &one]] {
            let (rows, problem) = read(&[("a.org", pair[0]), ("A.org:14041", pair[1])]);
            assert_eq!(rows, [("a.org:14041".into(), true)], "{pair:?}");
            assert!(lost(problem).is_empty(), "{pair:?}");
        }
        // Two different pins, or one that cannot be read: left out, also
        // when a third entry has none, and the player is told.
        for pair in [
            [&*one, &*two],
            [&two, &one],
            [unreadable, ""],
            ["", unreadable],
            [unreadable, &one],
        ] {
            let (rows, problem) = read(&[
                ("a.org", pair[0]),
                ("a.org", pair[1]),
                ("a.org", ""),
                ("b.org", ""),
            ]);
            assert_eq!(rows, [("b.org:14041".into(), false)], "{pair:?}");
            assert_eq!(lost(problem), ["a.org:14041"], "{pair:?}");
        }
        // Over the limit: a pinned server is told as well.
        let names: Vec<String> = (0..=MAX_SERVERS).map(|n| format!("h{n}.org")).collect();
        let many: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), one.as_str())).collect();
        let (rows, problem) = read(&many);
        assert_eq!(rows.len(), MAX_SERVERS);
        assert_eq!(lost(problem), [format!("h{MAX_SERVERS}.org:14041")]);
    }

    #[test]
    fn a_name_is_cleaned_as_it_is_read() {
        let (book, problem) = Book::from_toml(
            &"version = 1\n[[server]]\naddress = \"a.org\"\nname = \"A\\u0007\\u202eB\"\n"
                .parse()
                .unwrap(),
        );
        assert!(problem.is_none());
        assert_eq!(book.entries()[0].display_name(), "AB");
    }
}
