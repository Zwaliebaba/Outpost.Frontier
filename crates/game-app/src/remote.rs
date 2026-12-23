//! The client's end of a server connection, in this process or over the
//! network, and the session of a remote server (P6.1; record 0009
//! point 3).
//!
//! In multiplayer the server is another process: the client keeps a world
//! of its own over the same game data, and the session has no server to
//! pump or to run a frame of.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use game_sim::data::config::GameData;
use game_sim::object::World;
use game_sim::object::world::{Assets, WorldConfig};
use game_sim::protocol::{MultiplayerToClient, MultiplayerToServer, ToClient, ToServer};
use neuron_client::net::QuicClient;
use neuron_core::net::frame::RejectReason;
use neuron_core::net::pin::ServerTrust;
use neuron_core::net::transport::{
    ConnectionId, DisconnectReason, LinkStats, Transport, TransportError, TransportEvent,
};

use crate::intro::char_select::ServerInfo;
use crate::receiver::ClientLink;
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

impl ClientEnd {
    /// `CDPClient::GetPingDelay` in milliseconds; `None` for the in-process
    /// server. The reference pings once a second and answers the last
    /// round trip, or how long the open ping has waited when that is
    /// longer. Here the round trip is QUIC's, whose keep-alive is a second
    /// too, and a silence counts from when an answer was due (D2007).
    #[must_use]
    pub fn ping_delay(&self) -> Option<u32> {
        let Self::Remote(end) = self else {
            return None;
        };
        Some(delay(end.round_trip(), end.since_last_receive()))
    }
}

/// [`ClientEnd::ping_delay`] of the round trip and the time since the last
/// datagram.
fn delay(round_trip: Option<std::time::Duration>, silence: Option<std::time::Duration>) -> u32 {
    let waited = silence
        .unwrap_or_default()
        .saturating_sub(std::time::Duration::from_secs(1));
    let longest = round_trip.unwrap_or_default().max(waited);
    u32::try_from(longest.as_millis()).unwrap_or(u32::MAX)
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
    /// An empty client world over `data`, with the files of `root`, the data
    /// root the data was read from.
    #[must_use]
    pub fn new(data: Arc<GameData>, root: &Path) -> Self {
        let config = WorldConfig {
            single_player: false,
            server_physics: false,
            ..WorldConfig::default()
        };
        Self {
            world: World::new(data, config).with_assets(Assets::new(root)),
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

/// The server the client joins (`G_LoginMgr`'s current server).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinTarget {
    /// The address whose status query answered.
    pub address: SocketAddr,
    /// The certificate to accept (decision T16).
    pub trust: ServerTrust,
    pub server_id: u32,
    /// What the character page shows of it.
    pub info: ServerInfo,
}

/// The answer a [`RemoteWait`] waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitKind {
    /// `CLoginMgr::Connect`: the connect response.
    Connect,
    /// `CLoginMgr::Login`: the login response.
    Login,
    /// `CLoginMgr::RequestCharacterInfo`: the character list.
    Characters,
    /// `CLoginMgr::DestroyCharacter`: the list without the character.
    Delete,
    /// `CLoginMgr::SelectCharacter`: the selection verified.
    Select,
    /// `CLoginMgr::CreateNewCharacter`: the list with the character, or an
    /// empty one for a refused name.
    Create,
}

/// `WaitForServerResponse(bResponse, 5.0f, 60.0f)` in multiplayer. The
/// reference loops inside the call; here the client's frames go on, with
/// the interface blocked, and look at the wait ([`RemoteWait::step`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RemoteWait {
    pub kind: WaitKind,
    /// When the wait began, in seconds.
    pub started: f64,
    /// `NN_NetworkOperation` has been opened.
    pub window: bool,
}

/// What a frame of the wait finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitStep {
    Wait,
    /// The first seconds are over: the window with the way to cancel.
    OpenWindow,
    /// The result: 1 answered, 0 dropped or out of time, 2 cancelled, 4 the
    /// server is full, 6 the wrong password, 5 any other refusal.
    Done(i32),
}

/// The wait's first part and its whole time (`MpTimeout`, `SpTimeout`).
const QUIET_SECONDS: f64 = 5.0;
const WAIT_SECONDS: f64 = 60.0;
/// [`WAIT_SECONDS`] for the transport's handshake.
pub const WAIT_LIMIT: Duration = Duration::from_secs(60);

impl RemoteWait {
    #[must_use]
    pub fn new(kind: WaitKind, now: f64) -> Self {
        Self {
            kind,
            started: now,
            window: false,
        }
    }

    /// One look at the wait: the answer first, then the connection's end,
    /// the player's cancel (the window opened and `window_up` no more) and
    /// the time.
    #[must_use]
    pub fn step(&self, link: &ClientLink<ClientEnd>, window_up: bool, now: f64) -> WaitStep {
        let login = &link.receiver.login;
        let answered = match self.kind {
            WaitKind::Connect => login.connected,
            WaitKind::Login => login.login_response,
            WaitKind::Select => login.char_select_verified,
            WaitKind::Characters | WaitKind::Delete | WaitKind::Create => {
                login.character_info_arrived
            }
        };
        if answered {
            return WaitStep::Done(1);
        }
        if login.server_disconnected {
            return WaitStep::Done(match link.dropped {
                Some(DisconnectReason::Rejected(RejectReason::Password)) => 6,
                Some(DisconnectReason::Rejected(RejectReason::Full)) => 4,
                // The handshake failed before there was a connection.
                _ if self.kind == WaitKind::Connect => 5,
                _ => 0,
            });
        }
        let elapsed = now - self.started;
        if self.window && !window_up {
            WaitStep::Done(2)
        } else if elapsed > WAIT_SECONDS {
            WaitStep::Done(0)
        } else if elapsed > QUIET_SECONDS && !self.window {
            WaitStep::OpenWindow
        } else {
            WaitStep::Wait
        }
    }
}

/// What the player reads when a server's certificate is not the one kept
/// from the first join (decision T16); port only.
pub const CERTIFICATE_CHANGED: &str = "This server is not the one you joined before: its \
     certificate has changed. The client did not log in. Ask the server's owner whether the \
     change is meant. If it is, remove the server from the list and add it again.";

/// The error box of a refused handshake (`ids`), where the refusal says
/// more than `ConnectToServer`'s boxes: banned (0x742), the account in use
/// (0x753), no new accounts (0x739).
#[must_use]
pub fn refusal_ids(dropped: Option<DisconnectReason>) -> Option<u32> {
    let Some(DisconnectReason::Rejected(reason)) = dropped else {
        return None;
    };
    match reason {
        RejectReason::Banned => Some(0x742),
        RejectReason::AlreadyConnected => Some(0x753),
        RejectReason::NewPlayersClosed => Some(0x739),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receiver::ClientReceiver;
    use neuron_core::net::transport::loopback;

    #[test]
    fn a_wait_ends_by_the_answer_the_connection_the_player_or_the_clock() {
        let link = || {
            let (client, _server) = loopback();
            ClientLink::new(ClientEnd::Local(client), ClientReceiver::new(false))
        };
        let connect = RemoteWait::new(WaitKind::Connect, 100.0);
        let login = RemoteWait::new(WaitKind::Login, 100.0);
        let mut waiting = link();
        // Five seconds without the window, then with it, a minute in all;
        // an equal time goes on, as the x87 test does.
        assert_eq!(connect.step(&waiting, false, 105.0), WaitStep::Wait);
        assert_eq!(connect.step(&waiting, false, 105.1), WaitStep::OpenWindow);
        let shown = RemoteWait {
            window: true,
            ..connect
        };
        assert_eq!(shown.step(&waiting, true, 160.0), WaitStep::Wait);
        assert_eq!(shown.step(&waiting, true, 160.1), WaitStep::Done(0));
        assert_eq!(shown.step(&waiting, false, 106.0), WaitStep::Done(2));

        // Each wait has its own answer, which counts whatever else happened.
        waiting.receiver.login.connected = true;
        assert_eq!(login.step(&waiting, false, 101.0), WaitStep::Wait);
        assert_eq!(shown.step(&waiting, false, 200.0), WaitStep::Done(1));
        waiting.receiver.login.login_response = true;
        assert_eq!(login.step(&waiting, false, 101.0), WaitStep::Done(1));

        let ended = |wait: RemoteWait, reason| {
            let mut link = link();
            link.receiver.login.server_disconnected = true;
            link.dropped = Some(reason);
            wait.step(&link, false, 101.0)
        };
        use DisconnectReason::{Closed, Failed, Rejected};
        for (reason, result) in [
            (Rejected(RejectReason::Password), 6),
            (Rejected(RejectReason::Full), 4),
            (Rejected(RejectReason::Build), 5),
            (Failed, 5),
        ] {
            assert_eq!(ended(connect, reason), WaitStep::Done(result));
        }
        assert_eq!(ended(login, Closed), WaitStep::Done(0));
    }

    /// PT163: the round trip, or how long an answer is overdue: a datagram
    /// is due every second.
    #[test]
    fn a_silent_connection_has_a_growing_delay() {
        let ms = |n| Some(Duration::from_millis(n));
        assert_eq!(delay(None, None), 0);
        assert_eq!(delay(ms(45), ms(100)), 45);
        assert_eq!(delay(ms(700), ms(990)), 700);
        assert_eq!(delay(ms(45), ms(1700)), 700);
        assert_eq!(delay(ms(45), ms(9000)), 8000);
        let (local, _server) = loopback();
        assert_eq!(ClientEnd::Local(local).ping_delay(), None);
    }

    #[test]
    fn a_refusal_names_the_accounts_trouble() {
        let ids = |reason| refusal_ids(Some(DisconnectReason::Rejected(reason)));
        assert_eq!(ids(RejectReason::Banned), Some(0x742));
        assert_eq!(ids(RejectReason::AlreadyConnected), Some(0x753));
        assert_eq!(ids(RejectReason::NewPlayersClosed), Some(0x739));
        assert_eq!(ids(RejectReason::Password), None);
        assert_eq!(refusal_ids(Some(DisconnectReason::Failed)), None);
    }
}
