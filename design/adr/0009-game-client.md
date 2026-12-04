# 0009 — The game client: context, frame, session and screen oracle

Status: accepted by the owner on 2026-11-26 (Phase 5, before P5.1); decision
O53. Questions 1 to 5 answered as recommended. Builds on
records 0001 (object model), 0002 (single player keeps one shared world),
0006 (controller bus) and 0007 (server world), on Phase 4's `neuron-client`
as accepted at Gate G4, and on Phase 3's `game-logic::host::ServerHost`.

## Context

Paths are relative to `CppSource/` unless they name a crate.

### What the client is

- **Size.** `OutpostFrontier/Client/` is 246 `.cpp` and 245 `.h` files,
  233,040 lines ([assessment 06](../assessment/06-client-app.md) section 1).
  Phase 4 took the engine half of it: window, pump, clock, user state,
  renderer, toolkit, fonts, rich text, input, IME, audio, scene scripts,
  movies and the `Engine` value (P4.1 to P4.16). What is left is the game:
  the state machine, the session with the server, the client's view of the
  objects, cameras, effects rules, HUD, front end, NeuroNet screens and
  bases, about 150,000 lines over sub-systems 2 to 9 and 11 of the
  assessment.
- **Global state.** About 1,000 `G_*` identifiers and 110 `g_*` names, and
  state singletons reached through getters (`GetSpaceState`,
  `GetGameflowState`, `GetHudStatus`, `G_LoginMgr`, `g_client`); factories
  and command handlers register from static constructors, and teardown is
  40-odd ordered `atexit` calls (`main.cpp:500-585`). Two order
  dependencies are documented: `vis_effect_arch.cpp` after
  `client_cliobj.cpp`, and gameflow's hotspot handler before Win3D's
  (`gameflow.cpp:52-64`).
- **What `game-app` holds today.** The Phase 4 pieces that belong to the
  game: the profile and its registry import, `PerfOptions.ini`, the render
  mode pick, the low-machine warning, login history, account keys, table
  layouts, the client clock (`timing`), the input router, the startup
  movies and a camera stub, and `run()`, which builds the engine and runs
  its frame until the window closes. It does not yet depend on `game-sim`;
  the policy graph (`xtask/src/graph.rs`) already allows it.

### The frame

`TickClientFrame` (`OutpostFrontier/Client/client_frame_tick.cpp:187-293`)
runs, in this order: the global time (skipped while the server tick is
paused); the multiplayer disconnect check; `Win3DUpdateAll(dt)`;
`TickLocalServer(dt)`, which is `G_Server->Update()` then
`G_Server->ElapseTime(dt)` (`server_connect.cpp:155-162`); and the current
state's `Update(dt)`, which returns the next state id. Each state draws and
presents inside its own `Update`; in space that is the client object
update, `AnimDB::Update`, `PhySys::Update`, beams, collisions, lanes,
lights, docking, camera, the sound mixer, the scene, `Win3DDrawAll` and the
present (`space_state.cpp:1017-1205`). State ids are in `client_state.h`
(1 quit, 2 space, 3 base, 6 intro, 7 load game, 8 mission briefing).

### How single player moves messages

`local_server = rpclocal.dll`. Both directions are queues:
`PushToClient` enqueues every server-to-client call
(`rpclocal/rpc_client_proxy.cpp:257-261`), and the client's
`G_Server->Update()` is rpclocal's `IServerImpl::Update`
(`rpclocal/rpclocal.cpp:536-550`):

1. `GiveServerRunPermission`;
2. drain the client-bound queue into the client (`HandlePacket`, which
   calls the real `IClient` slot);
3. `WaitForClientRunPermission`;
4. the client pump (`RpcClientPump`, `rpc_client_proxy.cpp:376-400`):
   drain the server-bound queue into the server (`RpcDispatchToServer`).

`ElapseTime` then runs the server's frame, which fills the client-bound
queue again. So a call the server makes in frame N reaches the client in
frame N+1's `TickLocalServer`, before the server hears what the client sent
during frame N's state update. Record 0002 keeps one world and keeps these
messages (point 3); this order is what the loopback must reproduce.

### Modal dialogs

`NnErrorRunModal` (`nn_error.cpp:221-252`) and three `nn_prompt` variants,
the server filter dialog and the connect handshake run nested loops: sleep
10 ms, pump messages, `G_Server->Update()` only when the caller asked for
it (else wait for the run permission), `Win3DUpdateAll`, draw the
interface, until the dialog is gone. The state's `Update` and the server's
`ElapseTime` do not run meanwhile. `neuron-client::ui` already has the
modal stack that replaces the capture count (P4.13).

### The client oracle

`+oracle` (P0.5, [reference-build.md](../reference-build.md) section 8)
runs a script at a fixed 1/30 s step and seed and writes `session.jsonl`,
`tree.jsonl` per dump, `keymap.jsonl`, `layout.jsonl`, `iclient.jsonl` (one
line per call into the client event interface, logged where
`GetClientInterface` hands it out) and screenshots. On the owner's machine
`menu_walk.txt` repeats byte for byte; `single_player.txt` repeats in its
session, trees, layouts and key map, but not in its IClient log or its
space screenshots: the in-process server's time and seed come from the real
clock (question 3), and two payloads carry bytes the sender never sets.
Gate G5 asks that interface-tree dumps equal the oracle for every screen.

## Decision

1. **One owning value.** `game-app` holds the client's state in one
   `ClientContext` (the engine, the state machine, the session, the
   client's object view, cameras, HUD, screens, options and key map),
   built and dropped in the C++ order. No statics. Registrations that ran
   from static constructors become explicit tables built in `ClientContext`
   construction, with the two documented order dependencies written as
   order. Teardown is `Drop` in the order of `main.cpp:500-585`.

2. **The state machine.** `ClientState` is an enum with the C++ ids;
   `update(&mut ClientContext, dt) -> Option<ClientStateId>` per state, and
   `EnterClientState` as one function. The menu's states (1 to 19 of
   `menu_enter_state.cpp`) and the room changes are their own enums. A
   state draws and presents inside its update, as in the C++.

3. **The session seam.** `game-app` defines a trait `Session` that the
   executable implements; `game-app` never sees `game-logic`:

   ```rust
   pub trait Session {
       fn world(&mut self) -> &mut game_sim::object::World;
       fn update(&mut self);              // the server's pump: server-bound messages
       fn elapse_time(&mut self, dt: f32);
       fn single_player(&self) -> bool;
   }
   ```

   The client's own end of the transport (`ToServer` out, `ToClient` in)
   stays in `game-app`. `TickLocalServer` becomes: drain the client's
   inbox into the event receiver (step 2 above), `session.update()` (step
   4), `session.elapse_time(dt)`. In single player `apps/outpost-frontier`
   implements `Session` over `ServerHost<LoopbackTransport>` and its world
   (`ServerHost::world` is public, so no `game-logic` API changes); in
   multiplayer (P6.1) over the client's own world, with `update` and
   `elapse_time` as no-ops and the QUIC connection as the transport. The
   run permissions have no counterpart: both sides run on one thread.
   `ServerHost` was written for the dedicated server; P5.3 checks what a
   single-player host needs beside it (the loopback's connection event, the
   single-player `SAVEGAME`, which `ServerHost` leaves to its caller through
   `game_logic::saves::server_save_game`) and names any change to
   `game-logic` in its pull request.

4. **The event receiver.** `game-app::receiver` takes each
   `game_sim::protocol::ToClient` and calls one handler per `IClient` slot
   (126 slots, `include/rpc_iclient.h`), in delivery order. The client's
   view of the objects follows record 0002: in single player a create
   message finds the shared world's object by id
   (`client_iclient_space.cpp:445` and the other creates) and the client
   adds its own state in a side table, `ClientObjects`, keyed by
   `ObjHandle`, as record 0007 keeps `ServerObjects`; in multiplayer the
   same message creates the object in the client's world. The client's
   `SinglePlayer()` tests are ported as they are.

5. **Modal frames.** A modal dialog pushed on the toolkit's modal stack
   switches the frame to the nested loop's body: pump, `session.update()`
   only when the dialog asked for it, `Win3DUpdateAll`, the interface draw;
   no state update and no `elapse_time`. The 10 ms sleep is the frame
   pacing. The script runner of point 6 waits while a modal frame runs, as
   the C++ script stops.

6. **The port's oracle mode.** `OutpostFrontier.exe +oracle <script>
   <out>` exists in the Rust client too, always compiled, with the same
   script language and the same JSON Lines records, written by
   `game-app::oracle` at the hooks section 8 lists. The comparison:
   `tree.jsonl`, `layout.jsonl` and `keymap.jsonl` equal after leaving out
   `rtti` (port-specific by design) and the `start` record's paths;
   `session.jsonl` equal in its screen changes, dumps and frames;
   `iclient.jsonl` equal for the menu scripts, and for scripts with a
   session only once question 3 is settled; screenshots by the Tier C image
   metric of record 0004. Platform-free parts (the state machine, the
   receiver, the script runner over a recording toolkit, the dumps) are
   tested on every host; the Rust client's own runs need Windows.

7. **Order of work.** P5.1 (boot, config, loading screen, state machine)
   and P5.2 (front end, options, key map) first: they rest on Phase 4 only
   and give the first screen comparisons (`menu_walk.txt`). P5.3 (session,
   receiver, new and load game) next; it is where Phase 3's open packages
   can still change the protocol. P5.4 to P5.8 then, and P5.9 and P5.10
   last, after P3.5c4, P3.5c5 and P3.5d, which they show.

8. **Registers.** Divergence rows D1100 to D1999 (O50). A change to
   `game-sim`'s object model or protocol, or to any file Phase 3 owns, is
   named in its pull request.

## Consequences

- Single player runs the C++ order without a second world or a lock, and
  without a new API in `game-logic`. The cost is that `game-app` reaches the
  world only through `Session`, so a borrow of the world cannot span a call
  to `update` or `elapse_time`; the C++ has the same shape (the server runs
  between the client's passes).
- The loopback delivers a server message one frame later, as rpclocal
  does. A design that delivered synchronously would change what the client
  sees in a frame and is not taken.
- Gate G5's screen criterion becomes a mechanical comparison of the two
  oracle modes' files. Where the C++ mode cannot run in CI (the trial job
  `.github/workflows/client-oracle.yml`), the comparison runs on the
  owner's machine from a runbook, as Gate G4's did. The trial ran
  `menu_walk.txt` there on 2026-11-26 (question 5).
- Saves: the C++ client writes no save files (`nn_load_save.cpp:611`,
  `:814` call the server). G5's interchange criterion rests on Phase 3's
  writer; Phase 5 adds the client's raw state blobs the server stores
  (interface state, visited state, weapon groups: `game_options.cpp:167`,
  `character_select_equip.cpp:523`, `hud_weapon_groups.cpp:304`), pinned
  byte for byte.

## Options rejected

- **`ServerHost` taking `&mut World` per call, the world owned by the
  executable.** Cleaner ownership, but it changes Phase 3's host API and
  every caller for no behaviour the trait cannot give.
- **The client's frame split into before-server and after-server
  functions sequenced by the executable.** Keeps `game-app` unaware of the
  server, but the modal loop decides inside the client whether the server
  updates, and the split would leak that decision into the executable.
- **A synchronous loopback** (deliver into the receiver inside the server's
  send). Not what rpclocal does; changes the frame a client sees an event
  in.
- **The Rust oracle mode as a Cargo feature.** Saves little; a separate
  build would be the build compared instead of the one shipped.

## Questions for the owner

Answered by the owner on 2026-11-26, each as recommended.

1. The `Session` trait of point 3, with single player over
   `ServerHost<LoopbackTransport>`. Recommended.
2. The Rust `+oracle` mode always compiled and switched on by the command
   line (point 6). Recommended.
3. The C++ in-process server on the oracle's fixed step. The cause is in
   `Server.dll`, not in the step: single player runs the server on the
   client's thread with the client's fixed `dt`, but
   `IServerImpl::ElapseTime` adds the real clock's delta
   (`g_TimingDelta.read_dt()`) to the server time, and `IServerImpl::Startup`
   seeds `rand()` from `timeGetTime()`. The scenario oracle's hooks in
   Common.dll (`GOracleSimHooks.bFixedClock`, `include/oracle_sim_hooks.h`)
   already replace both; the proposed oracle instrumentation sets them from
   the client's `+oracle` mode (`OutpostFrontier/Client/oracle_mode.cpp`,
   commit `2c37d7b1`, on this branch, not merged). With it two runs of
   `single_player.txt` on a hosted runner have equal session, trees, key map
   and layouts and the same 225 IClient calls in the same frames; seven
   payloads differ only in bytes the sender never sets (the costume's
   accessory slots beyond `AccessoryCount`, `FServerBurnFuseInfo`'s padding),
   which the comparison masks by those rules; one screenshot of seven
   differs ([reference-build.md](../reference-build.md) section 8, "Hosted
   runner"). Recommended: accept the hook and the two masks.
4. The comparison rules of point 6 (`rtti` left out, `flags` bits 0 to 3
   as the dump already writes). Recommended.
5. Where Gate G5's comparisons run. The trial job
   (`.github/workflows/client-oracle.yml`, [reference-build.md](../reference-build.md)
   section 8, "Hosted runner") ran `menu_walk.txt` on a hosted runner on
   2026-11-26 with the owner run's figures and two runs equal in their
   session, trees, key map, layouts and screenshots; the IClient log
   differed by one call between them (a second `SendServerLoginResponse` in
   the first run on a fresh runner, which a sixth run traced to the missing
   single-player user folder), and the runner has no
   sound device
   (the client's sound warning is answered Yes). Recommended: the C++
   oracle's menu scripts run in CI and the Rust client's comparison with
   them is a CI job; the owner compares one CI artifact with a local run
   once, to confirm the runner's files equal the owner's; scripts with a
   session follow question 3, and screenshots keep the Tier C metric
   because the runner's adapter and default options differ from the
   owner's.

## Amendment 1 (2026-12-01): the client during the interface update

Status: accepted by the owner on 2026-12-03; decision O70. Proposed by
stream A on 2026-12-01; the conductor agreed the direction (one mechanism,
not one hook per row), with this note, the `UiServices` coordination with
stream D and a comparison per removed row as conditions.

**Problem.** A window gets `&mut Ui` only. What it must reach in the C++
during `Win3DUpdateAll` or the HUD dispatch lives in `ClientCore` or in a
client state: the login manager (`PageCharacterSelectSingle::Slot23`'s
`DestroyCharacter`), the session's world at the moment of a click
(`HudTargetableObjects::OnEvent` 6), the space state's weapons
(`CliShipFireWeapons` from the HUD's fire commands), the loading screen.
The ports so far either mirror a snapshot into `ClientServiceState`
(behind `Rc<RefCell>`) or queue a request the client finishes in a hook
after the update. Three temporary rows have that one cause: D1283 (the
pick reads the last `Render`'s scene), D1287 (the HUD's fire after the
server tick) and D1103 (Delete Game finished after `Win3DUpdateAll`).
With the shared CRT `rand` state (#310), D1287's order changes what the
single-player AI draws.
Stream D named rows of the same shape, which the mechanism serves too:
the contact list's row selection (`SelectEntry`, kept as `pending_select`
and applied by `hud::apply_commands`; D2003, with the waypoint rows'
`HudWaypointSelect*` of decision O66), and the target and status panels'
pending sub-target, clear, enemy and ship commands (D2002's applied-later
part). D2018's `HudWaypointOnPlayerWaypointsCleared` comes from the event
receiver, not a window; it is served only if the receiver's handlers get
the same channel, which the first code increment decides and records.

**Decision (proposed).** A scoped request channel, served in place:

1. `Ui` keeps an ordered queue of typed requests, `ClientRequest` (an enum
   `game-app` defines; `neuron-client` stores them as an opaque
   `Box<dyn Any>`, so the toolkit gains no game types). A window pushes
   one and returns; it never holds a reference to the client.
2. `Ui::update_all_serving(dt, serve)` and the HUD dispatch's
   `dispatch_serving(.., serve)` take `serve: &mut dyn FnMut(&mut Ui,
   ClientRequest)`. After each window's `update` (and each handler's
   `on_event`) the toolkit drains the queue through `serve` before it
   moves to the next window, so a request is served where the C++ made the
   call, up to the window boundary.
3. `serve` is a closure the client builds over disjoint fields: the login
   link, the session, the location, the loading screen and, in space, the
   space app's weapons, borrowed as separate `&mut`s by destructuring
   `ClientCore` and the state, which the compiler checks. It gets `&mut Ui`
   back, so it can hand an answer to the requesting window by calling it
   (`finish_delete`, the pick's select) inside the same drain.
4. No `RefCell` and no `Rc` in the path: nothing is borrowed twice, so
   nothing can panic at run time (the real-exe `BorrowMutError` of #268 is
   the case this avoids). A window that needs an answer in the middle of
   its own body is split at the request, and the split is named in its row
   until the C++'s statement order inside that body is proven equal by a
   comparison.
   The drain is depth-first, as the C++'s calls nest: a request pushed
   while `serve` runs (by the window it called back, or by another window
   that call reached) is served before the requests queued after the one
   being served, and the drain returns to the next window only when the
   queue is empty. FIFO across the whole drain would run a nested call's
   effect after its caller's later siblings, which the C++ never does.
5. The existing snapshot fields of `ClientServiceState` stay for reads
   that are pure state (`player_ship`, `docked`, ...); the queue is for
   calls that act on the client or the world. `UiServices` gains no
   further client methods; stream A owns the trait's edits from this
   note until the change merges, and adds stream D's in that window.

**Removal evidence.** Each row goes only with a comparison that shows the
C++ order: D1287 in port-t1 (`iclient.jsonl`'s `FireWeapon` before the
frame's server elapse, and the AI's draws through D1421's records), D1103
in port-m1 or port-l1 (a Delete Game segment), D1283 in port-t1 (a click
pick at a moving target).

**Hand-over for D1421's trace.** When this lands, the draw order changes
only in frames where the HUD fires (the status and target panels' fire
commands) and in the oracle's `fire` lines, which take the same path
today (`space_state::oracle_fire`, run f1 of `weapons_fire.txt`): the
fire path's `CliShipFireWeapons` draws move from after the frame's
`TickLocalServer` to before it, as in the C++. No other frame's draws
move: the pick (D1283) and Delete Game (D1103) make no draws. Stream B,
diffing the rand logs, is told the frames of f1's two `fire` lines and
of any HUD fire in the runs it traces before the change merges.

**Options rejected.** A lifetime on `Ui` so it can hold `&mut ClientCore`
(every widget signature changes); `Rc<RefCell<ClientCore>>` shared with the
services (run-time borrow panics, #268); keeping one hook per row (three
orders to keep in step by hand).

**First code increment (2026-12-03, stream A).** The queue alone, with no
row served yet: `Ui::request` and `Ui::drain_requests` (depth-first, as
point 4), `Ui::update_all_serving` (drained after each top-level window's
update, then once more before it returns), `hud_events::dispatch_serving`
(drained after each handler and after the cancel stack's window). Three
callers run with the client's server: the input router
(`GameRouter::serving`, every dispatch), the oracle's script host
(`ClientHost::serve`: after a `click`, `clickat` or `row` line, and per
handler in a `command` line) and the client's interface update. `game-app`'s
`ClientRequest` starts empty; `RequestParts` lends the login link, the
session and the clock, and gains the space state's parts with the first row
that needs them. The event receiver's handlers (D2018) do not get the
channel in this increment; a row that needs it adds it and says so here.
