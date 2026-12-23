//! The queue, the states, the filter and the sort over a source the test
//! answers for.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use neuron_client::net::StatusReply;

use super::*;
use crate::login_history::LoginRecord;

type Reply = Result<Answered, DisconnectReason>;

/// Answers a query with what the test set for its address, once it has.
#[derive(Default)]
struct Source {
    /// The addresses asked, in order, with the trust.
    asked: Vec<(String, ServerTrust)>,
    replies: Rc<RefCell<BTreeMap<String, Reply>>>,
    /// Addresses whose query does not start.
    dead: Vec<String>,
}

impl Source {
    fn set(&self, address: &str, reply: Reply) {
        self.replies.borrow_mut().insert(address.to_owned(), reply);
    }

    fn asked(&mut self) -> Vec<String> {
        self.asked.drain(..).map(|(a, _)| a).collect()
    }
}

impl StatusSource for Source {
    type Query = String;

    fn start(&mut self, address: &ServerAddress, trust: ServerTrust) -> Option<String> {
        let address = address.to_string();
        self.asked.push((address.clone(), trust));
        (!self.dead.contains(&address)).then_some(address)
    }

    fn poll(&mut self, query: &mut String) -> Option<Reply> {
        self.replies.borrow().get(query).cloned()
    }
}

type Book = AddressBook<String>;

fn status(name: &str) -> ServerStatus {
    ServerStatus {
        build: 1,
        name: name.to_owned(),
        description: String::new(),
        players: 0,
        max_players: 8,
        password_required: false,
        pvp: false,
        new_players: true,
        server_id: 0,
        server_signature: String::new(),
    }
}

fn reply(ms: u64, status: ServerStatus) -> Reply {
    Ok(Answered {
        reply: StatusReply {
            status,
            round_trip: Duration::from_millis(ms),
            fingerprint: Some(CertificateFingerprint::from_bytes([9; 32])),
        },
        address: SocketAddr::from(([10, 0, 0, 1], 1)),
    })
}

fn add(book: &mut Book, address: &str) -> EntryId {
    book.add(address.parse().unwrap()).unwrap()
}

fn at(n: usize) -> String {
    format!("10.0.0.{n}:1")
}

#[test]
fn five_servers_are_asked_at_once_and_five_times() {
    let mut book = Book::default();
    let mut source = Source::default();
    let ids: Vec<EntryId> = (1..=7).map(|n| add(&mut book, &at(n))).collect();
    for n in 1..=7 {
        source.set(&at(n), Err(DisconnectReason::Failed));
    }
    let addresses = |r: std::ops::RangeInclusive<usize>| -> Vec<String> { r.map(at).collect() };
    book.pump(&mut source, 0);
    assert_eq!(source.asked(), addresses(1..=5));
    // The failures are known, but a try lasts its second.
    book.pump(&mut source, 999);
    assert!(source.asked().is_empty());
    book.pump(&mut source, 1000);
    assert_eq!(source.asked(), addresses(6..=7));
    // The first five wait until the last two had their try.
    book.pump(&mut source, 1999);
    assert!(source.asked().is_empty());
    let mut now = 2000;
    for _ in 2..=MAX_TRIES {
        assert_eq!(book.entry(ids[0]).unwrap().state(), &State::Unknown);
        book.pump(&mut source, now);
        assert_eq!(source.asked(), addresses(1..=5));
        book.pump(&mut source, now + 1);
        now += 1000;
        book.pump(&mut source, now);
        assert_eq!(source.asked(), addresses(6..=7));
        book.pump(&mut source, now + 1);
        now += 1000;
    }
    assert_eq!(book.entry(ids[0]).unwrap().state(), &State::Unreachable);
    book.pump(&mut source, now);
    assert!(source.asked().is_empty(), "given up");
    assert!(
        book.entries()
            .iter()
            .all(|e| e.state() == &State::Unreachable)
    );
    // Refresh asks all of them again; a server that is up then answers.
    source.set(&at(1), reply(40, status("Up")));
    book.reset();
    assert!(book.entries().iter().all(|e| e.state() == &State::Unknown));
    book.pump(&mut source, 20_000);
    book.pump(&mut source, 20_001);
    assert_eq!(source.asked(), addresses(1..=6));
    assert!(matches!(book.entry(ids[0]).unwrap().state(), State::Online(a) if a.ping == 40));
}

/// PT144: a server that starts after the game turns up by itself.
#[test]
fn a_silent_server_is_asked_again_until_it_answers() {
    let mut book = Book::default();
    let mut source = Source::default();
    let id = add(&mut book, &at(1));
    source.set(&at(1), Err(DisconnectReason::Failed));
    // The five tries, one a second; the last one starts at 4000.
    let mut last = 0;
    for now in (0..=5000).step_by(500) {
        book.pump(&mut source, now);
        if !source.asked().is_empty() {
            last = now;
        }
    }
    assert_eq!(last, 4000);
    assert_eq!(book.entry(id).unwrap().state(), &State::Unreachable);
    // Then once in five seconds, and its row does not move meanwhile.
    let mut times = Vec::new();
    for now in (5500..=24_000).step_by(500) {
        assert!(!book.pump(&mut source, now), "nothing changed at {now}");
        assert_eq!(book.entry(id).unwrap().state(), &State::Unreachable);
        if !source.asked().is_empty() {
            times.push(now);
        }
    }
    assert_eq!(times, [9000, 14_000, 19_000, 24_000]);
    // It started: the next answer makes the row live, and ends the asking.
    source.set(&at(1), reply(40, status("Up")));
    assert!(book.pump(&mut source, 24_500));
    assert!(matches!(book.entry(id).unwrap().state(), State::Online(a) if a.ping == 40));
    for now in (25_000..=60_000).step_by(500) {
        assert!(!book.pump(&mut source, now));
    }
    assert!(
        source.asked().is_empty(),
        "an answered server is left alone"
    );
}

/// PT144: queries of silent servers that hang neither starve each other
/// nor hold up a server the player adds.
#[test]
fn the_silent_servers_leave_a_place_for_a_new_one() {
    let mut book = Book::default();
    let mut source = Source::default();
    let ids: Vec<EntryId> = (1..=6).map(|n| add(&mut book, &at(n))).collect();
    for n in 1..=6 {
        source.set(&at(n), Err(DisconnectReason::Failed));
    }
    let silent = |book: &Book| {
        ids.iter()
            .all(|id| book.entry(*id).unwrap().state() == &State::Unreachable)
    };
    let mut now = 0;
    while !silent(&book) {
        book.pump(&mut source, now);
        now += 500;
    }
    source.asked();
    // From here on a query hangs.
    source.replies.borrow_mut().clear();
    now += 10_000;
    book.pump(&mut source, now);
    let first = source.asked();
    assert_eq!(first.len(), MAX_QUERIES - 1);
    let new = add(&mut book, &at(9));
    source.set(&at(9), Err(DisconnectReason::Failed));
    book.pump(&mut source, now + 1);
    assert_eq!(source.asked(), [at(9)], "at once");
    // Its next try does not wait for the four either.
    book.pump(&mut source, now + 2);
    source.set(&at(9), reply(5, status("New")));
    book.pump(&mut source, now + 1001);
    assert_eq!(source.asked(), [at(9)], "a second later");
    book.pump(&mut source, now + 1002);
    assert!(matches!(book.entry(new).unwrap().state(), State::Online(_)));
    // The four fail; the two that had to wait are next.
    for n in 1..=6 {
        source.set(&at(n), Err(DisconnectReason::Failed));
    }
    book.pump(&mut source, now + 1004);
    book.pump(&mut source, now + 1005);
    let next = source.asked();
    assert_eq!(next.len(), 2);
    assert!(next.iter().all(|a| !first.contains(a)));
    // A removed server is not asked any more.
    for id in ids {
        book.remove(id);
    }
    book.pump(&mut source, now + 60_000);
    assert!(source.asked().is_empty());
}

#[test]
fn a_slow_answer_counts_and_an_answered_server_is_not_asked_again() {
    let mut book = Book::default();
    let mut source = Source::default();
    let id = add(&mut book, "slow.org");
    assert!(book.pump(&mut source, 0));
    assert!(!book.pump(&mut source, 4000), "nothing changed");
    assert_eq!(source.asked().len(), 1, "one query under way");
    source.set("slow.org:14041", reply(900, status("Slow")));
    assert!(book.pump(&mut source, 4500));
    assert_eq!(book.entry(id).unwrap().display_name(), "Slow");
    book.pump(&mut source, 60_000);
    assert!(source.asked().is_empty());
}

#[test]
fn the_table_is_rebuilt_once_a_second_at_most() {
    let mut book = Book::default();
    let mut source = Source::default();
    add(&mut book, &at(1));
    assert!(book.pump(&mut source, 500));
    add(&mut book, &at(2));
    assert!(!book.pump(&mut source, 1499));
    assert!(book.pump(&mut source, 1500));
    assert!(!book.pump(&mut source, 9000));
}

#[test]
fn a_query_checks_the_pin_and_never_sets_one() {
    let mut book = Book::default();
    let mut source = Source::default();
    let (new, pinned) = (add(&mut book, &at(1)), add(&mut book, &at(2)));
    let pin = CertificateFingerprint::from_bytes([3; 32]);
    book.pin(pinned, pin);
    source.set(&at(1), reply(1, status("New")));
    source.set(&at(2), Err(DisconnectReason::CertificateChanged));
    book.pump(&mut source, 0);
    assert_eq!(source.asked[0].1, ServerTrust::FirstUse);
    assert_eq!(source.asked[1].1, ServerTrust::Pinned(pin));
    book.pump(&mut source, 1);
    assert_eq!(book.entry(new).unwrap().pin(), None);
    let changed = book.entry(pinned).unwrap();
    assert_eq!(changed.state(), &State::CertificateChanged);
    assert_eq!(changed.pin(), Some(pin), "the old pin stays");
    book.pump(&mut source, 5000);
    assert_eq!(source.asked.len(), 2, "a changed certificate is final");
}

#[test]
fn a_refusal_is_final_and_a_query_that_does_not_start_is_a_try() {
    let mut book = Book::default();
    let mut source = Source {
        dead: vec![at(2)],
        ..Source::default()
    };
    let (old, dead) = (add(&mut book, &at(1)), add(&mut book, &at(2)));
    let refusal = RejectReason::ProtocolVersion;
    source.set(&at(1), Err(DisconnectReason::Rejected(refusal)));
    // Up to the first time a silent server is asked again (at 9000).
    for now in (0..9).map(|n| n * 1000) {
        book.pump(&mut source, now);
    }
    assert_eq!(book.entry(old).unwrap().state(), &State::Refused(refusal));
    assert_eq!(book.entry(dead).unwrap().state(), &State::Unreachable);
    let asked = source.asked();
    assert_eq!(asked.iter().filter(|a| **a == at(1)).count(), 1);
    assert_eq!(asked.iter().filter(|a| **a == at(2)).count(), 5);
}

#[test]
fn a_servers_texts_are_cleaned_and_bounded() {
    assert_eq!(clean_text("  A\u{7}B\u{202e}C\r\nD\u{200b} ", 50), "ABC  D");
    assert_eq!(clean_text(&"\u{e9}".repeat(200), 128).chars().count(), 128);
    let mut book = Book::default();
    let mut source = Source::default();
    let id = add(&mut book, &at(1));
    let long = "x\u{0}".repeat(2000);
    source.set(
        &at(1),
        reply(
            5,
            ServerStatus {
                description: long.clone(),
                server_signature: long.clone(),
                ..status(&long)
            },
        ),
    );
    book.pump(&mut source, 0);
    book.pump(&mut source, 1);
    let entry = book.entry(id).unwrap();
    let State::Online(a) = entry.state() else {
        panic!("{:?}", entry.state());
    };
    assert_eq!(a.status.name, "x".repeat(NAME_LIMIT));
    assert_eq!(a.status.server_signature, "x".repeat(NAME_LIMIT));
    assert_eq!(a.status.description, "x".repeat(DESCRIPTION_LIMIT));
    assert_eq!(entry.display_name(), a.status.name);
}

#[test]
fn adding_and_removing_keeps_the_book_whole() {
    let mut book = Book::default();
    let mut source = Source::default();
    let id = add(&mut book, "a.org");
    assert_eq!(
        book.add("A.org:14041".parse().unwrap()),
        Err(AddError::Duplicate(id))
    );
    // A server of the command line that the player adds is kept.
    let direct = book.add_direct(at(1).parse().unwrap()).unwrap();
    assert!(!book.entry(direct).unwrap().saved());
    assert_eq!(book.add(at(1).parse().unwrap()), Ok(direct));
    assert!(book.entry(direct).unwrap().saved());
    book.pump(&mut source, 0);
    source.set("a.org:14041", reply(1, status("A")));
    assert!(book.remove(id) && !book.remove(id));
    book.pump(&mut source, 1);
    assert_eq!(book.entries().len(), 1);
    // An id is not used again.
    assert!(add(&mut book, "a.org") > direct);
    for n in book.entries().len()..MAX_SERVERS {
        add(&mut book, &format!("h{n}.org"));
    }
    assert_eq!(book.add("more.org".parse().unwrap()), Err(AddError::Full));
}

/// Four servers with an answer and one without.
fn answered() -> (Book, Vec<EntryId>) {
    let mut book = Book::default();
    let mut source = Source::default();
    let servers = [
        (
            "10.0.0.9:1",
            80,
            ServerStatus {
                players: 3,
                server_id: 7,
                build: 2,
                ..status("beta")
            },
        ),
        (
            "10.0.0.2:1",
            20,
            ServerStatus {
                players: 3,
                max_players: 4,
                password_required: true,
                ..status("Alpha")
            },
        ),
        (
            "play.org:1",
            20,
            ServerStatus {
                pvp: true,
                server_id: 5,
                ..status("GAMMA")
            },
        ),
        (
            "10.0.0.5:1",
            300,
            ServerStatus {
                new_players: false,
                ..status("alpha")
            },
        ),
    ];
    let mut ids = Vec::new();
    for (address, ms, s) in servers {
        ids.push(add(&mut book, address));
        source.set(address, reply(ms, s));
    }
    ids.push(add(&mut book, "10.0.0.1:1"));
    book.pump(&mut source, 0);
    book.pump(&mut source, 1);
    (book, ids)
}

fn logins() -> LoginHistory {
    let mut history = LoginHistory::default();
    for (id, time) in [(5, 100), (7, 200)] {
        let record = LoginRecord {
            time,
            ..LoginRecord::default()
        };
        history.records.insert(id, record);
    }
    history
}

#[test]
fn the_columns_sort_as_the_pages_comparators() {
    let (book, ids) = answered();
    let history = logins();
    let rows = |column, ascending| -> Vec<usize> {
        book.rows(&ServerFilter::default(), column, ascending, &history)
            .iter()
            .map(|id| ids.iter().position(|i| i == id).unwrap())
            .collect()
    };
    // "10.0.0.1:1" is the name of a server that never answered; Alpha and
    // alpha are equal without case.
    assert_eq!(rows(Column::Name, true), [4, 1, 3, 0, 2]);
    assert_eq!(rows(Column::Name, false), [2, 0, 1, 3, 4]);
    assert_eq!(rows(Column::Address, true), [4, 1, 3, 0, 2]);
    // Known servers first, tied; the others by name with case.
    assert_eq!(rows(Column::KnownLogin, true), [0, 2, 4, 1, 3]);
    assert_eq!(rows(Column::Ping, true), [1, 2, 0, 3, 4]);
    assert_eq!(rows(Column::Players, true), [4, 2, 3, 1, 0]);
    assert_eq!(rows(Column::Version, false), [0, 1, 2, 3, 4]);
    // The password first, then PvP; without an answer PvP counts as set.
    assert_eq!(rows(Column::Lock, true), [1, 2, 4, 0, 3]);
    assert_eq!(rows(Column::Lock, false), [3, 0, 4, 2, 1]);
}

#[test]
fn the_filter_matches_as_server_filter() {
    let (book, ids) = answered();
    let history = logins();
    let rows = |filter: ServerFilter| -> Vec<usize> {
        let rows = book.rows(&filter, Column::Name, true, &history);
        let mut rows: Vec<usize> = rows
            .iter()
            .map(|id| ids.iter().position(|i| i == id).unwrap())
            .collect();
        rows.sort_unstable();
        rows
    };
    let none = ServerFilter::default;
    assert_eq!(rows(none()), [0, 1, 2, 3, 4]);
    let ping = Some((0, 80));
    assert_eq!(rows(ServerFilter { ping, ..none() }), [0, 1, 2]);
    let known = |k| ServerFilter {
        known: Some(k),
        ..none()
    };
    assert_eq!(rows(known(true)), [0, 2]);
    assert_eq!(rows(known(false)), [1, 3, 4]);
    let version = Some((1, 1));
    assert_eq!(rows(ServerFilter { version, ..none() }), [1, 2, 3]);
    let new_players = Some(false);
    assert_eq!(
        rows(ServerFilter {
            new_players,
            ..none()
        }),
        [3]
    );
    let password = Some(true);
    assert_eq!(rows(ServerFilter { password, ..none() }), [1]);
}
