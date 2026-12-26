//! The in-process single-player server behind the client's [`Session`]
//! (work package P5.1, decision O53 (1), record 0009 point 3).
//!
//! `StartServer` (`OutpostFrontier/Client/server_connect.cpp`) loads
//! `rpclocal.dll` in single player and starts the server with one player;
//! here [`start_local_server`] runs `game-logic`'s single-player start-up and
//! puts its [`ServerHost`] on a loopback transport, whose other end the
//! client keeps. [`LocalSession`] gives the client's frame the shared world
//! (record 0002), the server's pump and the server's frame.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use game_app::session::{LocalServerRequest, Session};
use game_logic::host::{ServerHost, drain_reports};
use game_logic::startup::{LocalStartupInfo, StartupError, startup_single_player};
use game_sim::object::World;
use game_sim::protocol::{ToClient, ToServer};
use neuron_core::net::transport::{LoopbackTransport, Transport, loopback};

/// The server's end of the loopback: it sends [`ToClient`].
pub type ServerEnd = LoopbackTransport<ToClient, ToServer>;

/// The client's end of the loopback: it sends [`ToServer`].
pub type ClientEnd = LoopbackTransport<ToServer, ToClient>;

/// Where the server's frame takes its wall-clock delta from
/// (`IServerImpl::ElapseTime`'s `g_TimingDelta.read_dt()`).
pub enum RealClock {
    /// The real clock, as the C++ reads it: since the last frame, or since
    /// the server's start or a game's load when that is later.
    Wall(Option<Instant>),
    /// The oracle's fixed clock (decision O53 (3)): the C++ adds the fixed
    /// frame, `GOracleSimHooks.FrameSeconds` (`kOracleFrameSeconds`, the
    /// double 1/30), whatever `dt` the frame passes as a float
    /// (`OracleSimFixElapsed`).
    Fixed,
}

impl RealClock {
    /// `g_TimingDelta.start()` at `at`.
    fn restart(&mut self, at: Instant) {
        if let Self::Wall(last) = self {
            *last = Some(at);
        }
    }

    fn delta(&mut self, _dt: f32) -> f64 {
        match self {
            Self::Fixed => game_app::oracle::script::FRAME_SECONDS,
            Self::Wall(last) => {
                let now = Instant::now();
                let delta = last.map_or(0.0, |l| now.duration_since(l).as_secs_f64());
                *last = Some(now);
                delta
            }
        }
    }
}

/// `srand(GOracleSimHooks.bFixedClock ? StartupSeed : timeGetTime())`
/// (`IServerImpl::Startup`): each start of the server has the clock's
/// milliseconds for its seed; the oracle's runs have the request's.
#[must_use]
pub fn startup_seed(request: &LocalServerRequest) -> u32 {
    if request.oracle {
        return request.seed;
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| (d.as_millis() & 0xFFFF_FFFF) as u32)
}

/// The client's single-player session: the in-process server and the world
/// both sides run over.
pub struct LocalSession {
    host: ServerHost<ServerEnd>,
    transport: Rc<RefCell<ServerEnd>>,
    clock: RealClock,
    /// The server's frame runs at the x87 FPU's 24-bit precision: the C++
    /// server (built for x87) inherits the precision control the client's
    /// frame leaves, and Direct3D 8's device sets it to 24 bits until the
    /// client's frame puts 53 back (`TryBeginFrame`, `EndSceneHalf`,
    /// `G_FpuPrecisionFound`). The port models it for the server clock only:
    /// the frame's addition `g_ElapsedTimeAccum += real_dt` is rounded to
    /// single precision (D1400).
    pub single_precision: bool,
}

impl LocalSession {
    /// The server's state, for the executable's own uses (saves, reports).
    pub fn host(&mut self) -> &mut ServerHost<ServerEnd> {
        &mut self.host
    }
}

/// `StartServer` in single player: the server started from the client's INI
/// and data, on a loopback whose client end is returned beside it.
///
/// # Errors
///
/// [`StartupError`] when the INI or its data path is missing.
pub fn start_local_server(
    info: &LocalStartupInfo,
    mut clock: RealClock,
) -> Result<(LocalSession, ClientEnd), StartupError> {
    clock.restart(Instant::now());
    let started = startup_single_player(info)?;
    let (client, server) = loopback::<ToServer, ToClient>();
    let transport = Rc::new(RefCell::new(server));
    let host = ServerHost::new(
        started.world,
        started.logic,
        started.files,
        Rc::clone(&transport),
    );
    Ok((
        LocalSession {
            host,
            transport,
            clock,
            single_precision: false,
        },
        client,
    ))
}

impl Session for LocalSession {
    fn world(&mut self) -> &mut World {
        &mut self.host.world
    }
    fn world_ref(&self) -> &World {
        &self.host.world
    }

    fn update(&mut self) {
        self.host.update();
    }

    fn elapse_time(&mut self, dt: f32) {
        if let Some(at) = self.host.logic.clock.restarted.take() {
            self.clock.restart(at);
        }
        let mut real_dt = self.clock.delta(dt);
        if self.single_precision {
            // The sum as the x87 FADD rounds it at 24 bits; the step is the
            // one that lands the clock there.
            let before = self.host.logic.clock.elapsed;
            #[allow(clippy::cast_possible_truncation)]
            let rounded = f64::from((before + real_dt.max(0.0)) as f32);
            real_dt = rounded - before;
        }
        self.host.elapse_time(dt, real_dt);
        self.transport.borrow_mut().flush();
        drain_reports(&mut self.host.logic.reports);
    }

    fn single_player(&self) -> bool {
        !self.host.logic.multiplayer_server
    }

    fn shutdown(&mut self) {
        self.host.shutdown();
    }

    fn serve_world_requests(&mut self) {
        let requests = self.host.world.take_ai_lane_stops();
        if !requests.is_empty() {
            game_logic::dock::server_requests(&mut self.host.cx(), requests);
        }
        for (system, event) in self.host.world.take_left_phantom_events() {
            game_logic::munitions::phantom_event(&mut self.host.cx(), system, &event);
        }
    }

    fn set_single_precision(&mut self, single: bool) {
        self.single_precision = single;
    }

    fn start_mission_trace(&mut self) {
        game_logic::content::mission::trace::start_live(&mut self.host.logic);
    }

    fn take_mission_trace(&mut self, frame: u32) -> Vec<String> {
        game_logic::content::mission::trace::take_live(&mut self.host.logic, frame)
    }

    fn start_affect_trace(&mut self) {
        game_logic::affect_trace::start(&mut self.host.logic);
    }

    fn take_affect_trace(&mut self) -> Vec<game_app::oracle::trace::Trace> {
        game_logic::affect_trace::take(&mut self.host.logic)
            .into_iter()
            .map(|n| game_app::oracle::trace::Trace::Affect {
                id: n.id,
                slot: n.slot,
                int: n.int,
                values: n.values,
            })
            .collect()
    }

    fn oracle_destroy_label(&mut self, label: &str) -> i32 {
        game_logic::content::mission::oracle::destroy_label(&mut self.host.cx(), label.as_bytes())
    }
}
