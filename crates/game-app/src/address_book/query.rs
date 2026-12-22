//! Where a row's status comes from: a handshake without login over QUIC
//! (T17), in place of `CDPClient::EnumerateHost`.

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use neuron_client::net::{ClientTiming, StatusQuery, StatusReply};
use neuron_core::net::pin::ServerTrust;
use neuron_core::net::transport::DisconnectReason;

use super::address::{Host, ServerAddress};

/// Asks servers for their status without waiting.
pub trait StatusSource {
    /// A query in flight; dropping it drops the query.
    type Query;

    /// Starts a query; None when it cannot start. `trust` is the pin of
    /// the server, which the query checks and never sets.
    fn start(&mut self, address: &ServerAddress, trust: ServerTrust) -> Option<Self::Query>;

    /// The answer once it is there; it must come in the end, so a server
    /// that never answers ends in an error.
    fn poll(&mut self, query: &mut Self::Query) -> Option<Result<StatusReply, DisconnectReason>>;
}

/// The queries over the network.
#[derive(Clone, Copy, Debug)]
pub struct NetStatusSource {
    /// The client's build number, which the `Hello` states.
    pub build: u32,
    pub timing: ClientTiming,
}

/// A query over the network.
#[derive(Debug)]
pub struct NetQuery {
    trust: ServerTrust,
    stage: Stage,
}

#[derive(Debug)]
enum Stage {
    /// The host's name is looked up on a thread of its own: the system's
    /// call blocks.
    Lookup(Receiver<Option<SocketAddr>>),
    Asking(StatusQuery),
}

impl NetStatusSource {
    fn ask(&self, address: SocketAddr, trust: ServerTrust) -> Option<Stage> {
        StatusQuery::start(address, self.build, trust, self.timing)
            .ok()
            .map(Stage::Asking)
    }
}

impl StatusSource for NetStatusSource {
    type Query = NetQuery;

    fn start(&mut self, address: &ServerAddress, trust: ServerTrust) -> Option<NetQuery> {
        let stage = match &address.host {
            Host::Ip(ip) => self.ask(SocketAddr::new(*ip, address.port), trust)?,
            Host::Name(name) => {
                let (sender, found) = mpsc::channel();
                let target = (name.clone(), address.port);
                std::thread::Builder::new()
                    .name("address-book-lookup".to_owned())
                    .spawn(move || {
                        let first = target.to_socket_addrs().ok().and_then(|mut a| a.next());
                        let _ = sender.send(first);
                    })
                    .ok()?;
                Stage::Lookup(found)
            }
        };
        Some(NetQuery { trust, stage })
    }

    fn poll(&mut self, query: &mut NetQuery) -> Option<Result<StatusReply, DisconnectReason>> {
        if let Stage::Lookup(found) = &query.stage {
            let address = match found.try_recv() {
                Ok(address) => address,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
            };
            match address.and_then(|a| self.ask(a, query.trust)) {
                Some(stage) => query.stage = stage,
                None => return Some(Err(DisconnectReason::Failed)),
            }
        }
        match &mut query.stage {
            Stage::Asking(q) => q.poll(),
            Stage::Lookup(_) => None,
        }
    }
}
