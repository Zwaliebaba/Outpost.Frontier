//! The client's server list behind the server page: the address book with
//! its queries, the login history and the per-user files.

use std::time::Instant;

use neuron_client::ui::controls::fast_table::TableEdges;
use neuron_client::user_state::{self, Protector, UserPaths};
use neuron_core::net::pin::{CertificateFingerprint, ServerTrust};

use super::address::{ServerAddress, command_line_servers};
use super::file::{Loaded, Problem};
use super::query::StatusSource;
use super::{AddError, AddressBook, EntryId, MAX_SERVERS, State};
use crate::intro::char_select::ServerInfo;
use crate::intro::server_select::{ServerList, ServerRow, TableView};
use crate::login_history::{self, LoginHistory};
use crate::remote::JoinTarget;
use crate::table_layouts::{self, Edges, TableLayouts};

/// A file that could not be written, in the dump log.
fn warn(file: &str, error: &dyn std::fmt::Display) {
    neuron_core::diag::dump(
        neuron_core::diag::DumpFlags::WARNING,
        &format!("*** WARNING: {file}: {error}\n"),
    );
}

/// The servers the notice names before it only counts them.
const NAMED: usize = 3;

/// What the player reads of the servers left out because their certificate
/// was lost: added again, such a server is one the client does not know.
fn pins_lost_notice(lost: &[ServerAddress]) -> String {
    let mut names: Vec<String> = lost.iter().take(NAMED).map(ToString::to_string).collect();
    if let Some(more) = lost.len().checked_sub(NAMED).filter(|&n| n > 0) {
        names.push(format!("{more} more"));
    }
    format!(
        "The saved certificate of a server could not be read. Left out of the list: {}. \
         Check with the server's owner before you add it again.",
        names.join(", ")
    )
}

/// The address book as the server page's list.
pub struct ClientServers<S: StatusSource> {
    pub book: AddressBook<S::Query>,
    source: S,
    logins: LoginHistory,
    /// Seals the history's passwords.
    protector: Box<dyn Protector>,
    layouts: TableLayouts,
    paths: UserPaths,
    started: Instant,
    /// What was wrong with the file; the page tells the player of the
    /// servers whose certificate was lost.
    pub problem: Option<Problem>,
}

impl<S: StatusSource> ClientServers<S> {
    /// The book of `paths` and the servers of the command line, with what
    /// the log should say.
    #[must_use]
    pub fn open<T: AsRef<str>>(
        paths: UserPaths,
        tokens: &[T],
        (logins, protector): (LoginHistory, Box<dyn Protector>),
        layouts: TableLayouts,
        source: S,
    ) -> (Self, Vec<String>) {
        let mut notices = Vec::new();
        let Loaded { mut book, problem } = AddressBook::load(&paths);
        if let Some(p) = &problem {
            notices.push(format!("{}: {}", super::file::FILE_NAME, p.text));
        }
        let (servers, refused) = command_line_servers(tokens);
        for (token, e) in refused {
            notices.push(format!("{token}: {e}"));
        }
        for address in servers {
            // One the book has already stays as it is.
            let _ = book.add_direct(address);
        }
        let list = Self {
            book,
            source,
            logins,
            protector,
            layouts,
            paths,
            started: Instant::now(),
            problem,
        };
        (list, notices)
    }

    /// The address-book entry of a row's server.
    #[must_use]
    pub fn entry(&self, id: EntryId) -> Option<&super::Entry> {
        self.book.entry(id)
    }

    /// The book's changes on disk. A failure is logged once per change of
    /// the book; the next one tries again.
    fn save(&mut self) {
        if let Err(e) = self.book.save(&self.paths) {
            warn(super::file::FILE_NAME, &e);
        }
    }
}

impl<S: StatusSource> ServerList for ClientServers<S> {
    fn pump(&mut self) -> bool {
        let now = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let changed = self.book.pump(&mut self.source, now);
        if changed {
            self.save();
        }
        changed
    }

    fn reset(&mut self) {
        self.book.reset();
    }

    fn rows(&self, view: &TableView) -> Vec<ServerRow> {
        let (column, ascending) = view.sort();
        self.book
            .rows(&view.choice.filter, column, ascending, &self.logins)
            .into_iter()
            .filter_map(|id| self.book.entry(id))
            .map(|e| ServerRow::new(e, &self.logins))
            .collect()
    }

    fn target(&self, server: EntryId) -> Option<JoinTarget> {
        let entry = self.book.entry(server)?;
        let State::Online(answer) = entry.state() else {
            return None;
        };
        Some(JoinTarget {
            address: answer.address,
            trust: entry
                .pin()
                .map_or(ServerTrust::FirstUse, ServerTrust::Pinned),
            server_id: answer.status.server_id,
            info: ServerInfo {
                name: entry.display_name(),
                description: answer.status.description.clone(),
                password: answer.status.password_required,
                new_players: answer.status.new_players,
            },
        })
    }

    fn add(&mut self, address: &str) -> Result<EntryId, String> {
        let not_added = |why: &dyn std::fmt::Display| format!("The server was not added: {why}.");
        let address: ServerAddress = address.parse().map_err(|e| not_added(&e))?;
        let added = match self.book.add(address) {
            Ok(id) | Err(AddError::Duplicate(id)) => id,
            Err(AddError::Full) => {
                return Err(not_added(&format!("the list holds {MAX_SERVERS} already")));
            }
        };
        self.save();
        Ok(added)
    }

    fn remove(&mut self, server: EntryId) {
        self.book.remove(server);
        self.save();
    }

    fn joined(&mut self, server: EntryId, certificate: CertificateFingerprint) {
        self.book.pin(server, certificate);
        self.save();
    }

    fn logged_in(&mut self, server_id: u32, account: &str, time: u32) {
        let record = self.logins.records.entry(server_id).or_default();
        record.account = account.encode_utf16().collect();
        record.time = time;
        match self.logins.to_toml(self.protector.as_ref()) {
            Ok(table) => {
                let file = self.paths.file(login_history::FILE_NAME);
                if let Err(e) = user_state::save(&file, &table) {
                    warn(login_history::FILE_NAME, &e);
                }
            }
            Err(e) => warn(login_history::FILE_NAME, &format!("{e:?}")),
        }
    }

    fn take_notice(&mut self) -> Option<String> {
        let lost = self.problem.take()?.pins_lost;
        (!lost.is_empty()).then(|| pins_lost_notice(&lost))
    }

    fn edges(&self, table: &str) -> Option<TableEdges> {
        let edges = self.layouts.tables.get(table)?;
        Some(TableEdges {
            rows: edges.rows.clone(),
            cols: edges.columns.clone(),
        })
    }

    fn keep_edges(&mut self, table: &str, edges: &TableEdges) {
        let edges = Edges {
            columns: edges.cols.clone(),
            rows: edges.rows.clone(),
        };
        let old = self.layouts.tables.insert(table.to_owned(), edges);
        if old.as_ref() == self.layouts.tables.get(table) {
            return;
        }
        let file = self.paths.file(table_layouts::FILE_NAME);
        if let Err(e) = user_state::save(&file, &self.layouts.to_toml()) {
            warn(table_layouts::FILE_NAME, &e);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::intro::server_select::TABLE_NAME;
    use neuron_core::net::transport::DisconnectReason;

    use super::super::query::Answered;
    use super::*;

    /// Seals nothing.
    struct Plain;

    impl Protector for Plain {
        fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, user_state::ProtectError> {
            Ok(plain.to_vec())
        }
        fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, user_state::ProtectError> {
            Ok(sealed.to_vec())
        }
    }

    /// No server answers.
    struct Silent;

    impl StatusSource for Silent {
        type Query = ();
        fn start(&mut self, _: &ServerAddress, _: ServerTrust) -> Option<()> {
            Some(())
        }
        fn poll(&mut self, (): &mut ()) -> Option<Result<Answered, DisconnectReason>> {
            None
        }
    }

    #[test]
    fn the_player_hears_of_a_lost_certificate_once() {
        let lost = |n: u16| -> Vec<ServerAddress> {
            (1..=n)
                .map(|port| format!("a.org:{port}").parse().unwrap())
                .collect()
        };
        let mut servers = ClientServers {
            book: AddressBook::default(),
            source: Silent,
            logins: LoginHistory::default(),
            protector: Box::new(Plain),
            layouts: TableLayouts::default(),
            paths: UserPaths::at(std::env::temp_dir()),
            started: Instant::now(),
            problem: Some(Problem {
                text: String::new(),
                pins_lost: lost(5),
            }),
        };
        let notice = servers.take_notice().expect("a notice");
        assert!(notice.contains("list: a.org:1, a.org:2, a.org:3, 2 more. "));
        assert_eq!(servers.take_notice(), None);
        assert!(pins_lost_notice(&lost(3)).contains("a.org:3. "));
        // Another fault is the log's alone.
        servers.problem = Some(Problem {
            text: "1 entries damaged".to_owned(),
            pins_lost: Vec::new(),
        });
        assert_eq!(servers.take_notice(), None);
    }

    #[test]
    fn the_command_line_joins_the_saved_servers_and_the_edges_are_kept() {
        let dir = std::env::temp_dir().join(format!("outpost-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = UserPaths::at(dir);
        let open = |tokens: &[&str]| {
            let layouts = user_state::load(&paths.file(table_layouts::FILE_NAME))
                .unwrap()
                .and_then(|t| TableLayouts::from_toml(&t))
                .unwrap_or_default();
            ClientServers::open(
                paths.clone(),
                tokens,
                (LoginHistory::default(), Box::new(Plain)),
                layouts,
                Silent,
            )
        };
        let (mut servers, notices) = open(&["-sb.org:1", "-sb.org:x", "+w"]);
        assert_eq!(notices, ["-sb.org:x: not a port from 1 to 65535"]);
        servers.book.add("a.org".parse().unwrap()).unwrap();
        assert!(servers.pump(), "the first pump rebuilds the table");
        assert!(servers.edges(TABLE_NAME).is_none());
        let edges = TableEdges {
            rows: vec![0.0, -0.1],
            cols: vec![0.0, 0.5],
        };
        servers.keep_edges(TABLE_NAME, &edges);

        // The next run: the saved server and the edges, not the last run's
        // command line.
        let (servers, notices) = open(&["-sa.org:14041"]);
        assert!(notices.is_empty());
        let view = TableView::default();
        let rows: Vec<String> = servers.rows(&view).into_iter().map(|r| r.address).collect();
        assert_eq!(rows, ["a.org:14041"]);
        assert_eq!(servers.rows(&view)[0].ping, -2);
        assert_eq!(servers.edges(TABLE_NAME), Some(edges));
        std::fs::remove_dir_all(paths.root()).unwrap();
    }
}
