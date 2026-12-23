//! The address book: the servers a multiplayer client can join and what
//! each answered (work package P6.1; decisions O8, T16, T17; D1310).
//!
//! `CLoginMgr`'s direct-server half (`Client/login_mgr.cpp`:
//! `AddDirectServer`, `ResetServerLists`, `PingServers`, `OnAddHost`,
//! `PumpServerList`, `GetFilteredServers`), `ServerFilter::Match`
//! (`server_filter.cpp`) and the server page's column comparators
//! (`page_server_select.cpp:74-250`). The C++ list also came from the list
//! server and the LAN; both are gone (O8), so a server is here because the
//! player added it or the command line named it.
//!
//! - [`address`]: the strict reading of what a player types.
//! - [`file`]: `servers.toml` in the per-user folder.
//! - [`query`]: the status query over QUIC.
//! - [`AddressBook`]: the entries, their queries and their rows.
//!
//! A certificate is pinned only by [`AddressBook::pin`], which a join
//! calls (T16). A status query is told the pin and never sets one.

pub mod address;
pub mod client_list;
pub mod file;
pub mod query;

use std::cmp::Ordering;
use std::net::SocketAddr;

use game_sim::data::vc6::vc6_sort;
use neuron_core::net::frame::{RejectReason, ServerStatus};
use neuron_core::net::pin::{CertificateFingerprint, ServerTrust};
use neuron_core::net::transport::DisconnectReason;

use self::address::ServerAddress;
use self::query::{Answered, StatusSource};
use crate::login_history::LoginHistory;

/// The queries that run at once (`Field_0x25c >= 5`).
pub const MAX_QUERIES: usize = 5;
/// The tries of an entry before it is given up (`Field_0x34 < 5`).
pub const MAX_TRIES: u32 = 5;
/// A try lasts at least this long, in milliseconds, before the next one.
pub const TRY_MS: u64 = 1000;
/// A server that gave no answer is asked again this many milliseconds
/// after it was asked last, as long as the list is pumped. The C++ did it
/// for the servers on the LAN alone, by an enumeration without an end
/// (`CDPClient::EnumerateHosts`); the time is the port's own (PT144).
pub const ASK_AGAIN_MS: u64 = 5000;
/// The list is redrawn at most once in this many milliseconds.
pub const REFRESH_MS: u64 = 1000;
/// The entries a book holds.
pub const MAX_SERVERS: usize = 256;
/// The characters kept of a server's name and of its signature.
pub const NAME_LIMIT: usize = 128;
/// The characters kept of a server's description: what the enumeration's
/// reply of 0x400 bytes could hold (D898).
pub const DESCRIPTION_LIMIT: usize = 512;

/// A server's text made fit to show and to keep: control characters and
/// the invisible ones that reorder or hide text are dropped (a line break
/// or a tab becomes a space), and at most `limit` characters are kept.
#[must_use]
pub fn clean_text(text: &str, limit: usize) -> String {
    let kept: String = text
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}' => None,
            c if c.is_control() => None,
            c => Some(c),
        })
        .take(limit)
        .collect();
    kept.trim().to_owned()
}

/// What a server answered, its texts cleaned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The handshake's round trip in milliseconds.
    pub ping: u32,
    /// The status; its texts passed [`clean_text`].
    pub status: ServerStatus,
    /// The address that answered: a join goes there, not to another one of
    /// the host name's.
    pub address: SocketAddr,
}

/// The state of an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Not answered yet (the C++'s ping -2, "????").
    #[default]
    Unknown,
    /// Answered.
    Online(Answer),
    /// Gave no answer in [`MAX_TRIES`] tries (the C++'s ping -1, "-").
    Unreachable,
    /// Showed another certificate than the pinned one (T16): the player is
    /// to be warned before a join.
    CertificateChanged,
    /// Refused the query, for example for its protocol version.
    Refused(RejectReason),
}

/// The id of an entry, unique in its book's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(u32);

/// One server of the book.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    id: EntryId,
    address: ServerAddress,
    /// The last name the server gave, cleaned; empty before the first.
    name: String,
    pin: Option<CertificateFingerprint>,
    /// Whether the file keeps it; a command-line server is not kept until
    /// a join pins it.
    saved: bool,
    state: State,
}

impl Entry {
    #[must_use]
    pub fn id(&self) -> EntryId {
        self.id
    }

    #[must_use]
    pub fn address(&self) -> &ServerAddress {
        &self.address
    }

    #[must_use]
    pub fn pin(&self) -> Option<CertificateFingerprint> {
        self.pin
    }

    #[must_use]
    pub fn saved(&self) -> bool {
        self.saved
    }

    #[must_use]
    pub fn state(&self) -> &State {
        &self.state
    }

    /// The name to show: the last one the server gave, else its address.
    #[must_use]
    pub fn display_name(&self) -> String {
        if self.name.is_empty() {
            self.address.to_string()
        } else {
            self.name.clone()
        }
    }

    fn status(&self) -> Option<&ServerStatus> {
        match &self.state {
            State::Online(a) => Some(&a.status),
            _ => None,
        }
    }

    /// `FServerInfo::Ping` as the unsigned compares read it: the round
    /// trip, -2 before an answer, -1 without one.
    fn ping_key(&self) -> u32 {
        match &self.state {
            State::Online(a) => a.ping,
            State::Unknown => (-2_i32).cast_unsigned(),
            _ => (-1_i32).cast_unsigned(),
        }
    }

    /// `CLoginMgr::IsKnownLogin`: the history has the server's id.
    #[must_use]
    pub fn known(&self, logins: &LoginHistory) -> bool {
        self.status()
            .is_some_and(|s| logins.records.contains_key(&s.server_id))
    }
}

/// `ServerFilter`: a server passes when every criterion that is set
/// matches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerFilter {
    /// The least and the greatest ping.
    pub ping: Option<(u32, u32)>,
    /// Whether the player logged in there before.
    pub known: Option<bool>,
    /// The least and the greatest build.
    pub version: Option<(u32, u32)>,
    /// Whether the server takes new players (`Field_0x95`).
    pub new_players: Option<bool>,
    pub password: Option<bool>,
}

impl ServerFilter {
    /// `ServerFilter::Match`. A server without an answer has the C++'s
    /// defaults: version 0, no password, new players taken.
    #[must_use]
    pub fn matches(&self, entry: &Entry, logins: &LoginHistory) -> bool {
        let status = entry.status();
        let within = |v: u32, range: Option<(u32, u32)>| {
            range.is_none_or(|(least, greatest)| (least..=greatest).contains(&v))
        };
        within(entry.ping_key(), self.ping)
            && self.known.is_none_or(|k| k == entry.known(logins))
            && within(status.map_or(0, |s| s.build), self.version)
            && self
                .new_players
                .is_none_or(|n| n == status.is_none_or(|s| s.new_players))
            && self
                .password
                .is_none_or(|p| p == status.is_some_and(|s| s.password_required))
    }
}

/// The columns of the server table, in its order; the reference's one of
/// the servers on the LAN is gone (O8, D1311).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Address,
    KnownLogin,
    Ping,
    Players,
    Version,
    /// The password, then PvP (`Field_0x96`).
    Lock,
}

/// `_wcsicoll` in the "C" locale: UTF-16 units, A to Z as a to z.
fn compare_names(a: &str, b: &str) -> Ordering {
    let folded = |s: &str| -> Vec<u16> {
        s.encode_utf16()
            .map(|u| match u {
                0x41..=0x5a => u + 0x20,
                _ => u,
            })
            .collect()
    };
    folded(a).cmp(&folded(b))
}

/// Why an address was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddError {
    /// The book has it already.
    Duplicate(EntryId),
    /// The book holds [`MAX_SERVERS`].
    Full,
}

/// A query in flight.
#[derive(Debug)]
struct Flight<Q> {
    id: EntryId,
    /// The entry's tries, this one included; more than [`MAX_TRIES`] for a
    /// silent server that is asked again.
    tries: u32,
    started: u64,
    /// None when it could not start or has failed: the try's second runs
    /// out before the next one.
    query: Option<Q>,
}

/// The entries and their queries. `Q` is the [`StatusSource`]'s query.
#[derive(Debug)]
pub struct AddressBook<Q> {
    entries: Vec<Entry>,
    next_id: u32,
    /// `Field_0x160` without the entries in flight.
    /// Each with the tries it has had.
    waiting: Vec<(EntryId, u32)>,
    /// `Field_0x170`.
    retry: Vec<(EntryId, u32)>,
    /// The servers that gave no answer, each with the time it is asked
    /// again ([`ASK_AGAIN_MS`]), the first one due in front.
    silent: Vec<(EntryId, u64)>,
    flights: Vec<Flight<Q>>,
    /// `Field_0x238`: a row changed since the last refresh.
    changed: bool,
    refreshed: Option<u64>,
    /// The file differs from the entries.
    unsaved: bool,
    /// The damaged file this book was read from is not kept aside yet: a
    /// save must do that first ([`AddressBook::save`]).
    keep_aside: bool,
}

impl<Q> Default for AddressBook<Q> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 0,
            waiting: Vec::new(),
            retry: Vec::new(),
            silent: Vec::new(),
            flights: Vec::new(),
            changed: false,
            refreshed: None,
            unsaved: false,
            keep_aside: false,
        }
    }
}

impl<Q> AddressBook<Q> {
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    #[must_use]
    pub fn entry(&self, id: EntryId) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    fn entry_mut(&mut self, id: EntryId) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    /// Adds a server the player named; the file keeps it. One the command
    /// line named is kept from now on.
    ///
    /// # Errors
    /// [`AddError`].
    pub fn add(&mut self, address: ServerAddress) -> Result<EntryId, AddError> {
        if let Some(e) = self.entries.iter_mut().find(|e| e.address == address) {
            if e.saved {
                return Err(AddError::Duplicate(e.id));
            }
            e.saved = true;
            self.unsaved = true;
            return Ok(e.id);
        }
        let id = self.insert(address, String::new(), None, true)?;
        self.unsaved = true;
        Ok(id)
    }

    /// `AddDirectServer`: a server of the command line, for this run only.
    ///
    /// # Errors
    /// [`AddError`].
    pub fn add_direct(&mut self, address: ServerAddress) -> Result<EntryId, AddError> {
        self.insert(address, String::new(), None, false)
    }

    fn insert(
        &mut self,
        address: ServerAddress,
        name: String,
        pin: Option<CertificateFingerprint>,
        saved: bool,
    ) -> Result<EntryId, AddError> {
        if let Some(e) = self.entries.iter().find(|e| e.address == address) {
            return Err(AddError::Duplicate(e.id));
        }
        if self.entries.len() >= MAX_SERVERS {
            return Err(AddError::Full);
        }
        let id = EntryId(self.next_id);
        self.next_id += 1;
        self.entries.push(Entry {
            id,
            address,
            name,
            pin,
            saved,
            state: State::Unknown,
        });
        self.waiting.push((id, 0));
        self.changed = true;
        Ok(id)
    }

    /// Removes a server and drops its query. False when there is none.
    pub fn remove(&mut self, id: EntryId) -> bool {
        let Some(at) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        let entry = self.entries.remove(at);
        self.waiting.retain(|w| w.0 != id);
        self.retry.retain(|w| w.0 != id);
        self.silent.retain(|w| w.0 != id);
        self.flights.retain(|f| f.id != id);
        self.changed = true;
        self.unsaved |= entry.saved;
        true
    }

    /// The certificate a join accepted, kept as the server's pin (T16);
    /// the file keeps the server from now on.
    pub fn pin(&mut self, id: EntryId, fingerprint: CertificateFingerprint) {
        if let Some(e) = self.entry_mut(id)
            && (e.pin != Some(fingerprint) || !e.saved)
        {
            e.pin = Some(fingerprint);
            e.saved = true;
            self.unsaved = true;
        }
    }

    /// `ResetServerLists`, the page's opening and its Refresh: every query
    /// dropped, every entry asked again.
    pub fn reset(&mut self) {
        self.flights.clear();
        self.retry.clear();
        self.silent.clear();
        self.waiting = self.entries.iter().map(|e| (e.id, 0)).collect();
        for e in &mut self.entries {
            e.state = State::Unknown;
        }
        self.changed = true;
    }

    /// `PumpServerList`: takes the answers, starts the queries that are due
    /// and tells whether to rebuild the table, at most once in
    /// [`REFRESH_MS`]. `now` is a millisecond clock that does not go back.
    pub fn pump<S: StatusSource<Query = Q>>(&mut self, source: &mut S, now: u64) -> bool {
        self.take_answers(source);
        self.end_tries(now);
        self.start_queries(source, now);
        let due = self
            .refreshed
            .is_none_or(|last| now.saturating_sub(last) >= REFRESH_MS);
        if self.changed && due {
            self.changed = false;
            self.refreshed = Some(now);
            return true;
        }
        false
    }

    /// `OnAddHost`, for the queries that ended. A changed certificate and a
    /// refusal are the server's answer, so they end the tries.
    fn take_answers<S: StatusSource<Query = Q>>(&mut self, source: &mut S) {
        let mut ended = Vec::new();
        self.flights.retain_mut(|flight| {
            let Some(result) = flight.query.as_mut().and_then(|q| source.poll(q)) else {
                return true;
            };
            let state = match result {
                Ok(answered) => State::Online(answer(answered)),
                Err(DisconnectReason::CertificateChanged) => State::CertificateChanged,
                Err(DisconnectReason::Rejected(reason)) => State::Refused(reason),
                Err(_) => {
                    flight.query = None;
                    return true;
                }
            };
            ended.push((flight.id, state));
            false
        });
        for (id, state) in ended {
            self.settle(id, state);
        }
    }

    fn settle(&mut self, id: EntryId, state: State) {
        let mut renamed = false;
        if let Some(e) = self.entry_mut(id) {
            // Still silent: the row stays as it is.
            if e.state == state {
                return;
            }
            if let State::Online(a) = &state
                && !a.status.name.is_empty()
                && a.status.name != e.name
            {
                e.name.clone_from(&a.status.name);
                renamed = e.saved;
            }
            e.state = state;
        }
        self.unsaved |= renamed;
        self.changed = true;
    }

    /// The tries whose second is over without an answer: back for another,
    /// or given up after [`MAX_TRIES`] until [`ASK_AGAIN_MS`] are over. A
    /// query still under way keeps its place (a slow handshake is not cut
    /// off).
    fn end_tries(&mut self, now: u64) {
        let mut given_up = Vec::new();
        let retry = &mut self.retry;
        self.flights.retain(|flight| {
            if flight.query.is_some() || now.saturating_sub(flight.started) < TRY_MS {
                return true;
            }
            if flight.tries < MAX_TRIES {
                retry.push((flight.id, flight.tries));
            } else {
                given_up.push((flight.id, flight.started + ASK_AGAIN_MS));
            }
            false
        });
        for (id, due) in given_up {
            self.silent.push((id, due));
            self.settle(id, State::Unreachable);
        }
        self.silent.sort_by_key(|s| s.1);
    }

    /// The queries due: the retries once every entry had its turn, then the
    /// waiting entries, [`MAX_QUERIES`] at once. With none of these left
    /// the silent servers whose time has come, all but one place at most: a
    /// server the player adds finds that one free.
    fn start_queries<S: StatusSource<Query = Q>>(&mut self, source: &mut S, now: u64) {
        // A silent server's query does not hold the retries up.
        if self.waiting.is_empty() && self.flights.iter().all(|f| f.tries > MAX_TRIES) {
            self.waiting.append(&mut self.retry);
        }
        let free = MAX_QUERIES.saturating_sub(self.flights.len());
        if self.waiting.is_empty() && self.retry.is_empty() {
            let due = self.silent.iter().take_while(|s| s.1 <= now).count();
            let again = self.silent.drain(..due.min(free.saturating_sub(1)));
            self.waiting.extend(again.map(|(id, _)| (id, MAX_TRIES)));
        }
        let due = self.waiting.len().min(free);
        for (id, tries) in self.waiting.drain(..due) {
            let Some(entry) = self.entries.iter().find(|e| e.id == id) else {
                continue;
            };
            let trust = entry.pin.map_or(ServerTrust::FirstUse, ServerTrust::Pinned);
            let query = source.start(&entry.address, trust);
            self.flights.push(Flight {
                id,
                tries: tries + 1,
                started: now,
                query,
            });
        }
    }

    /// `GetFilteredServers`: the entries `filter` accepts, sorted by
    /// `column` as the page's comparators and VC6's `std::sort` do. The
    /// C++'s pointer compares are the book's order here.
    #[must_use]
    pub fn rows(
        &self,
        filter: &ServerFilter,
        column: Column,
        ascending: bool,
        logins: &LoginHistory,
    ) -> Vec<EntryId> {
        let mut rows: Vec<usize> = (0..self.entries.len())
            .filter(|&i| filter.matches(&self.entries[i], logins))
            .collect();
        let order = |a: usize, b: usize| self.order(a, b, column, logins);
        vc6_sort(&mut rows, |&a, &b| {
            order(a, b)
                == if ascending {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
        });
        rows.into_iter().map(|i| self.entries[i].id).collect()
    }

    /// The ascending comparator of `column`; each descending one is its
    /// mirror.
    fn order(&self, a: usize, b: usize, column: Column, logins: &LoginHistory) -> Ordering {
        let (ea, eb) = (&self.entries[a], &self.entries[b]);
        let (sa, sb) = (ea.status(), eb.status());
        let number = |f: fn(&ServerStatus) -> u32| (sa.map_or(0, f), sb.map_or(0, f));
        match column {
            Column::Name => compare_names(&ea.display_name(), &eb.display_name()),
            Column::Address => ea.address.sort_key().cmp(&eb.address.sort_key()),
            Column::KnownLogin => match (ea.known(logins), eb.known(logins)) {
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                // `GetLoginTime` reads the current login's record whatever
                // server it is asked about (`login_mgr.h`, `GetTime`), so
                // two known servers always tie.
                (true, true) => Ordering::Equal,
                (false, false) => ea
                    .display_name()
                    .encode_utf16()
                    .cmp(eb.display_name().encode_utf16()),
            },
            Column::Ping => ea.ping_key().cmp(&eb.ping_key()),
            Column::Players => {
                let (pa, pb) = number(|s| u32::from(s.players));
                let (ma, mb) = number(|s| u32::from(s.max_players));
                (pa, ma).cmp(&(pb, mb))
            }
            Column::Version => {
                let (va, vb) = number(|s| s.build);
                va.cmp(&vb)
            }
            // The set flag first.
            Column::Lock => {
                let (pa, pb) = number(|s| u32::from(!s.password_required));
                let (va, vb) = number(|s| u32::from(!s.pvp));
                let key = |s: Option<&ServerStatus>, p, v| s.map_or((1, 0), |_| (p, v));
                key(sa, pa, va).cmp(&key(sb, pb, vb)).then(a.cmp(&b))
            }
        }
    }
}

/// The reply as a row keeps it.
fn answer(answered: Answered) -> Answer {
    let Answered { reply, address } = answered;
    let mut status = reply.status;
    status.name = clean_text(&status.name, NAME_LIMIT);
    status.description = clean_text(&status.description, DESCRIPTION_LIMIT);
    status.server_signature = clean_text(&status.server_signature, NAME_LIMIT);
    // -1 and -2 mean something else (`Entry::ping_key`).
    let most = u32::MAX - 2;
    Answer {
        ping: u32::try_from(reply.round_trip.as_millis())
            .unwrap_or(most)
            .min(most),
        status,
        address,
    }
}

#[cfg(test)]
mod tests;
