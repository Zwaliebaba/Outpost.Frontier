//! The address book's status query against a real QUIC host over the
//! loopback address (P6.1, O8, T16, T17): a row's status without a login,
//! a changed certificate, a server that is not there and a host name.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use game_app::address_book::address::{Host, ServerAddress};
use game_app::address_book::query::{NetQuery, NetStatusSource};
use game_app::address_book::{AddressBook, EntryId, State};
use game_sim::protocol::{ToClient, ToServer};
use neuron_client::net::ClientTiming;
use neuron_server::net::{HostConfig, HostSettings, HostTiming, QuicServer, ServerIdentity};

const WAIT: Duration = Duration::from_secs(20);

type Server = QuicServer<ToClient, ToServer>;

fn host(address: SocketAddr, identity: ServerIdentity) -> Server {
    QuicServer::bind(HostConfig {
        bind: address,
        identity,
        build: 77,
        settings: HostSettings {
            name: "Outpost\u{7} One".to_owned(),
            description: "Line one\nline two".to_owned(),
            password: "secret".to_owned(),
            max_players: 12,
            ..HostSettings::default()
        },
        timing: HostTiming::default(),
    })
    .unwrap()
}

fn timing() -> ClientTiming {
    ClientTiming {
        handshake_timeout: Duration::from_millis(500),
        ..ClientTiming::default()
    }
}

fn source() -> NetStatusSource {
    // Another build than the server's: a query is answered all the same.
    NetStatusSource::new(1, timing())
}

/// Pumps the book until no entry is unknown any more.
fn settle(book: &mut AddressBook<NetQuery>, source: &mut NetStatusSource) {
    let start = Instant::now();
    while book.entries().iter().any(|e| e.state() == &State::Unknown) {
        assert!(start.elapsed() < WAIT, "{:?}", book.entries());
        book.pump(source, start.elapsed().as_millis() as u64);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn state(book: &AddressBook<NetQuery>, id: EntryId) -> State {
    book.entry(id).unwrap().state().clone()
}

#[test]
fn a_row_shows_what_the_server_says_and_warns_of_a_new_certificate() {
    let identity = ServerIdentity::generate().unwrap();
    let server = host(SocketAddr::from(([127, 0, 0, 1], 0)), identity.clone());
    let address = server.local_address();
    let mut book = AddressBook::default();
    let mut source = source();
    let id = book.add(address.to_string().parse().unwrap()).unwrap();
    let named = book
        .add(ServerAddress {
            host: Host::Name("localhost".to_owned()),
            port: address.port(),
        })
        .unwrap();
    settle(&mut book, &mut source);
    let State::Online(answer) = state(&book, id) else {
        panic!("{:?}", state(&book, id));
    };
    assert_eq!(answer.status.name, "Outpost One");
    assert_eq!(answer.status.description, "Line one line two");
    assert_eq!((answer.status.build, answer.status.max_players), (77, 12));
    assert_eq!(answer.status.players, 0, "a query takes no slot");
    assert!(answer.status.password_required);
    assert_eq!(answer.address, address);
    // `localhost` may be looked up as ::1 first, where nothing answers.
    let State::Online(by_name) = state(&book, named) else {
        panic!("{:?}", state(&book, named));
    };
    assert_eq!(by_name.address, address);
    // The query did not pin the certificate; a join does.
    assert_eq!(book.entry(id).unwrap().pin(), None);
    book.remove(named);
    book.pin(id, identity.fingerprint());
    book.reset();
    settle(&mut book, &mut source);
    assert!(matches!(state(&book, id), State::Online(_)));

    // The same address with another certificate.
    drop(server);
    let server = host(address, ServerIdentity::generate().unwrap());
    book.reset();
    settle(&mut book, &mut source);
    assert_eq!(state(&book, id), State::CertificateChanged);
    assert_eq!(book.entry(id).unwrap().pin(), Some(identity.fingerprint()));

    // And nobody there.
    drop(server);
    book.reset();
    settle(&mut book, &mut source);
    assert_eq!(state(&book, id), State::Unreachable);
}

/// A name with an IPv6 address, where no server is, before the IPv4 one.
fn both_families(name: &str) -> Vec<IpAddr> {
    assert_eq!(name, "both.example.org");
    vec![Ipv6Addr::LOCALHOST.into(), Ipv4Addr::LOCALHOST.into()]
}

#[test]
fn a_server_on_ipv4_only_answers_under_a_name_with_both_families() {
    let v4 = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let server = host(v4, ServerIdentity::generate().unwrap());
    let address = server.local_address();
    let mut book = AddressBook::default();
    let mut source = NetStatusSource::with_resolver(1, timing(), both_families);
    let name = format!("both.example.org:{}", address.port());
    let id = book.add(name.parse().unwrap()).unwrap();
    settle(&mut book, &mut source);
    let State::Online(answer) = state(&book, id) else {
        panic!("{:?}", state(&book, id));
    };
    assert_eq!(answer.address, address, "the join's address");
}
