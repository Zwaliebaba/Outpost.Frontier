//! The client's end of a server connection, in this process or over the
//! network, and the session of a remote server (P6.1; record 0009
//! point 3).
//!
//! In multiplayer the server is another process: the client keeps a world
//! of its own over the same game data, and the session has no server to
//! pump or to run a frame of.

use std::sync::Arc;

use game_sim::data::config::GameData;
use game_sim::object::World;
use game_sim::object::world::WorldConfig;
use game_sim::protocol::{MultiplayerToClient, MultiplayerToServer, ToClient, ToServer};
use neuron_client::net::QuicClient;
use neuron_core::net::transport::{
    ConnectionId, DisconnectReason, LinkStats, Transport, TransportError, TransportEvent,
};

use crate::session::{LocalClientEnd, Session};

/// The client's end of a QUIC connection (`FRemoteServerImpl`).
pub type RemoteClientEnd = QuicClient<MultiplayerToServer, MultiplayerToClient>;

/// The client's end of `G_Server`'s connection.
#[derive(Debug)]
pub enum ClientEnd {
    /// The in-process server's loopback.
    Local(LocalClientEnd),
    /// A remote server.
    Remote(Box<RemoteClientEnd>),
}

impl From<LocalClientEnd> for ClientEnd {
    fn from(end: LocalClientEnd) -> Self {
        Self::Local(end)
    }
}

impl Transport for ClientEnd {
    type Outgoing = ToServer;
    type Incoming = ToClient;

    fn send(&mut self, connection: ConnectionId, message: ToServer) -> Result<(), TransportError> {
        match self {
            Self::Local(end) => end.send(connection, message),
            Self::Remote(end) => end.send(connection, message.into()),
        }
    }

    fn poll(&mut self) -> Option<TransportEvent<ToClient>> {
        let end = match self {
            Self::Local(end) => return end.poll(),
            Self::Remote(end) => end,
        };
        Some(match end.poll()? {
            TransportEvent::Connected(connection) => TransportEvent::Connected(connection),
            TransportEvent::Disconnected { connection, reason } => {
                TransportEvent::Disconnected { connection, reason }
            }
            TransportEvent::Message {
                connection,
                message,
            } => TransportEvent::Message {
                connection,
                message: message.0,
            },
        })
    }

    fn disconnect(
        &mut self,
        connection: ConnectionId,
        reason: DisconnectReason,
    ) -> Result<(), TransportError> {
        match self {
            Self::Local(end) => end.disconnect(connection, reason),
            Self::Remote(end) => end.disconnect(connection, reason),
        }
    }

    fn link_stats(&self, connection: ConnectionId) -> Option<LinkStats> {
        match self {
            Self::Local(end) => end.link_stats(connection),
            Self::Remote(end) => end.link_stats(connection),
        }
    }

    fn flush(&mut self) {
        match self {
            Self::Local(end) => end.flush(),
            Self::Remote(end) => end.flush(),
        }
    }

    fn link_saturation(&self, connection: ConnectionId) -> f64 {
        match self {
            Self::Local(end) => end.link_saturation(connection),
            Self::Remote(end) => end.link_saturation(connection),
        }
    }
}

/// `G_Server` in multiplayer: the client's own world.
pub struct RemoteSession {
    world: World,
}

impl RemoteSession {
    /// An empty client world over `data`.
    #[must_use]
    pub fn new(data: Arc<GameData>) -> Self {
        let config = WorldConfig {
            single_player: false,
            server_physics: false,
            ..WorldConfig::default()
        };
        Self {
            world: World::new(data, config),
        }
    }
}

impl Session for RemoteSession {
    fn world(&mut self) -> &mut World {
        &mut self.world
    }
    fn world_ref(&self) -> &World {
        &self.world
    }
    fn update(&mut self) {}
    fn elapse_time(&mut self, _dt: f32) {}
    fn single_player(&self) -> bool {
        false
    }
}
