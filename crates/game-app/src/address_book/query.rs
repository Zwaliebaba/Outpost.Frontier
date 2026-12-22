//! Where a row's status comes from: a handshake without login over QUIC
//! (T17), in place of `CDPClient::EnumerateHost`.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, OnceLock};

use neuron_client::net::{ClientTiming, StatusQuery, StatusReply};
use neuron_core::net::pin::ServerTrust;
use neuron_core::net::transport::DisconnectReason;

use super::address::{Host, ServerAddress};

/// The name lookups that run at once. A lookup cannot be stopped, so one
/// whose query was dropped (Refresh, a removed server) still counts.
pub const MAX_LOOKUPS: usize = 16;
/// The addresses of a name that a try asks.
pub const MAX_ADDRESSES: usize = 8;

/// A server's status and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
    pub reply: StatusReply,
    /// The address that answered, of those a host name has.
    pub address: SocketAddr,
}

/// Asks servers for their status without waiting.
pub trait StatusSource {
    /// A query in flight; dropping it drops the query.
    type Query;

    /// Starts a query; None when it cannot start. `trust` is the pin of
    /// the server, which the query checks and never sets.
    fn start(&mut self, address: &ServerAddress, trust: ServerTrust) -> Option<Self::Query>;

    /// The answer once it is there; it must come in the end, so a server
    /// that never answers ends in an error.
    fn poll(&mut self, query: &mut Self::Query) -> Option<Result<Answered, DisconnectReason>>;
}

/// Looks a host name up; it may block. Empty when the name has no address.
pub type Resolver = fn(&str) -> Vec<IpAddr>;

/// The system's lookup.
fn resolve(name: &str) -> Vec<IpAddr> {
    (name, 0)
        .to_socket_addrs()
        .map(|found| found.map(|a| a.ip()).collect())
        .unwrap_or_default()
}

/// A lookup on its thread, shared by the queries that wait for it.
type Lookup = Arc<OnceLock<Vec<IpAddr>>>;

/// The queries over the network.
#[derive(Debug)]
pub struct NetStatusSource {
    /// The client's build number, which the `Hello` states.
    build: u32,
    timing: ClientTiming,
    resolver: Resolver,
    /// The lookups that were running when the last one started.
    lookups: Vec<(String, Lookup)>,
}

/// A query over the network. The addresses of a name are asked in the
/// system's order until one answers.
#[derive(Debug)]
pub struct NetQuery {
    trust: ServerTrust,
    port: u16,
    lookup: Option<Lookup>,
    /// The addresses not asked yet, the next one last.
    left: Vec<IpAddr>,
    asking: Option<(SocketAddr, StatusQuery)>,
    failure: DisconnectReason,
}

impl NetStatusSource {
    #[must_use]
    pub fn new(build: u32, timing: ClientTiming) -> Self {
        Self::with_resolver(build, timing, resolve)
    }

    /// A source whose names `resolver` looks up.
    #[must_use]
    pub fn with_resolver(build: u32, timing: ClientTiming, resolver: Resolver) -> Self {
        Self {
            build,
            timing,
            resolver,
            lookups: Vec::new(),
        }
    }

    /// The lookup of `name`: the one still running for it, else a new one.
    /// None when [`MAX_LOOKUPS`] run or the thread does not start.
    fn look_up(&mut self, name: &str) -> Option<Lookup> {
        self.lookups.retain(|(_, l)| l.get().is_none());
        if let Some((_, running)) = self.lookups.iter().find(|(n, _)| n == name) {
            return Some(Arc::clone(running));
        }
        if self.lookups.len() >= MAX_LOOKUPS {
            return None;
        }
        let lookup = Lookup::default();
        let (result, target, resolver) = (Arc::clone(&lookup), name.to_owned(), self.resolver);
        std::thread::Builder::new()
            .name("address-book-lookup".to_owned())
            .spawn(move || {
                let _ = result.set(resolver(&target));
            })
            .ok()?;
        self.lookups.push((name.to_owned(), Arc::clone(&lookup)));
        Some(lookup)
    }

    /// Asks the next address that a query can start for.
    fn ask_next(&self, query: &mut NetQuery) {
        query.asking = None;
        while let Some(ip) = query.left.pop() {
            let address = SocketAddr::new(ip, query.port);
            match StatusQuery::start(address, self.build, query.trust, self.timing) {
                Ok(started) => {
                    query.asking = Some((address, started));
                    return;
                }
                Err(_) => query.failure = DisconnectReason::Failed,
            }
        }
    }
}

impl StatusSource for NetStatusSource {
    type Query = NetQuery;

    fn start(&mut self, address: &ServerAddress, trust: ServerTrust) -> Option<NetQuery> {
        let (lookup, left) = match &address.host {
            Host::Ip(ip) => (None, vec![*ip]),
            Host::Name(name) => (Some(self.look_up(name)?), Vec::new()),
        };
        let mut query = NetQuery {
            trust,
            port: address.port,
            lookup,
            left,
            asking: None,
            failure: DisconnectReason::Failed,
        };
        self.ask_next(&mut query);
        Some(query)
    }

    fn poll(&mut self, query: &mut NetQuery) -> Option<Result<Answered, DisconnectReason>> {
        if let Some(lookup) = &query.lookup {
            let found = lookup.get()?;
            query.left = found.iter().take(MAX_ADDRESSES).rev().copied().collect();
            query.lookup = None;
            self.ask_next(query);
        }
        while let Some((address, asking)) = &mut query.asking {
            let address = *address;
            match asking.poll()? {
                Ok(reply) => return Some(Ok(Answered { reply, address })),
                // The server's own answers; another address is not asked,
                // so that a changed certificate is never passed over.
                Err(
                    reason @ (DisconnectReason::CertificateChanged | DisconnectReason::Rejected(_)),
                ) => return Some(Err(reason)),
                Err(reason) => {
                    query.failure = reason;
                    self.ask_next(query);
                }
            }
        }
        Some(Err(query.failure))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use super::*;

    static GATE: Mutex<()> = Mutex::new(());
    static CALLS: AtomicUsize = AtomicUsize::new(0);

    /// A lookup that blocks while the test holds the gate.
    fn gated(_: &str) -> Vec<IpAddr> {
        CALLS.fetch_add(1, Ordering::SeqCst);
        drop(GATE.lock().unwrap_or_else(PoisonError::into_inner));
        Vec::new()
    }

    #[test]
    fn a_running_lookup_is_shared_and_lookups_are_capped() {
        let gate = GATE.lock().unwrap();
        let mut source = NetStatusSource::with_resolver(1, ClientTiming::default(), gated);
        let start = |source: &mut NetStatusSource, name: &str| {
            source.start(&name.parse().unwrap(), ServerTrust::FirstUse)
        };
        // Refresh after Refresh: the queries go, the lookup stays one.
        for _ in 0..20 {
            drop(start(&mut source, "blocked.org").unwrap());
        }
        for n in 1..MAX_LOOKUPS {
            assert!(start(&mut source, &format!("h{n}.org")).is_some());
        }
        assert!(start(&mut source, "more.org").is_none());
        let mut waiting = start(&mut source, "blocked.org:9").unwrap();
        assert!(source.poll(&mut waiting).is_none());
        drop(gate);
        // A name without an address ends in an error, and the place is free.
        let begun = Instant::now();
        let answer = loop {
            if let Some(answer) = source.poll(&mut waiting) {
                break answer;
            }
            assert!(begun.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(answer, Err(DisconnectReason::Failed));
        assert!(start(&mut source, "more.org").is_some());
        assert!(CALLS.load(Ordering::SeqCst) <= MAX_LOOKUPS + 1);
    }
}
