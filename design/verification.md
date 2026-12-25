# Verification strategy

How each work package of the [migration plan](migration-plan.md) is shown
to be correct. The C++ tree has no tests and the repository holds no game
data, so the reference has to be built (Phase 0).

## Fidelity tiers

| Tier | Meaning | Comparison | Typical content |
| --- | --- | --- | --- |
| A | Bit-exact | Byte or value equality | Hashes and IDs, INI parsing, number parsing and formatting, UTF container, asset parsers, save text and `FLS1` decoding (decision O12), account directory names, wire encodings and quantisers, the random generator, money and worth rules, asteroid cube IDs, mission script parsing, text catalogs, interface layout trees |
| B | Equal within tolerance | Per-value absolute or relative bound, stated in the test | Math kernels, animation and curve evaluation, audio attenuation and pan, camera solving, dead reckoning, physics scenarios, AI scenarios, mission runtime traces |
| C | Visually equivalent | Image difference under a threshold, then owner play-test | Rendering, materials, particles, text rasterising, effects |

Tier A items that involve floating point (money rules, cube IDs, quantisers)
use only basic arithmetic and are reproduced with the explicit `f32`/`f64`
sequence the C++ source spells out. The oracle runs them in 53-bit
precision, the dedicated server's mode (decision T11).

Default Tier B bounds, tightened per test where the data allows: 1 ulp for
single math kernels; 1e-5 relative for evaluated curves and transforms;
replay tests of physics, AI and damage on the oracle's recorded per-tick
state; scenario envelopes for closed-loop runs (position within a stated
distance, event times within a stated number of ticks), with bounds set in
P2.0 (decision O20).

## The oracle

Built in work packages P0.4 (the console harness in `CppSource/Oracle/`)
and P0.5 (the client instrumentation), and deleted with the C++ in P7.3.

| Part | What it produces |
| --- | --- |
| Console harness linked against the C++ DLLs | Vectors for exported functions: hashes, INI event streams, database dumps after load, codec bytes for given messages, save round trips, account names, scheduler traces, random-mission offers from a seed |
| `+oracle` mode in the C++ client | Interface-tree dumps per screen, parsed key map and layout files, screenshots at fixed resolution and time step, a log of calls into the client event interface for a scripted session |
| Logging proxy for the renderer interface | A frame's calls and buffers, replayable into the Rust renderer |
| Renderer trace player (`Oracle.exe render-replay`, P4.3) | The image DX8RENDERER draws for each synthetic trace of `crates/neuron-client/tests/vectors/render/`, committed as its `expected.bmp` (record 0004, point 15) |
| Scenario recorder on the physics and AI facades (`Oracle.exe sim`, P2.3) | Per-tick positions, orientations and events for scripted scenarios; per-PSI IVP core state and controller inputs; per-call damage and behaviour records; run-to-run spread ([sim-records.md](sim-records.md)) |

Vector files are line-oriented text (one JSON object per line) with floats
written as hexadecimal bit patterns, so comparison never depends on decimal
formatting.

Synthetic inputs live in each crate's `tests/fixtures/oracle/`, written by
the scripts beside them (`make_fixtures.py` for P1.1 and P1.2,
`make_<module>_fixtures.py` for later suites). Each later suite has its own
`oracle_<module>.cpp` in the harness and `tests/oracle_<module>.rs` in the
crate. Tier B suites compare the committed values within the bound the
test states; where NaN payloads are not part of the port, both sides write
every NaN as one pattern. The harness and the crate's `oracle_vectors` test
render the same suites from them; the committed `tests/vectors/` files must
equal both. `OUTPOST_BLESS_VECTORS=1 cargo test --test oracle_vectors`
rewrites the files from the Rust port. That is only for adding a suite: the
oracle job then shows whether the C++ agrees.

## Where test data lives

| Kind | Location | Runs in CI |
| --- | --- | --- |
| Vectors from synthetic input (no game content) | Committed under each crate's `tests/vectors/` | Yes |
| Small synthetic fixtures written for the tests (hand-made UTF archives, INI files, meshes) | Committed under `tests/fixtures/` | Yes |
| The original `DATA` and `EXE` trees | Committed in `outdir/` (decision O15); tests take the folder from `OUTPOST_DATA_DIR` | Yes, in the workflows "Data dumps" and "Client oracle trial" |
| Dumps and vectors made from the original data | Produced when the test runs, never committed; the oracle's dumps in `OUTPOST_ORACLE_DIR` | Yes, in the same workflows; they stay on the runner |

Tests that need the last two are skipped with a printed notice when the
variables are unset. They run a package's full set and write a short result
file that is attached to the pull request closing the package; for P1.2
this is the `data_dump` test after `Oracle.exe dump`
([reference-build.md](reference-build.md) section 7). CI makes the dumps and
the runs itself since decision O15 put the data in the repository;
[oracle-coverage.md](oracle-coverage.md) lists every comparison and where it
runs.

## Test kinds

| Kind | Used for |
| --- | --- |
| Golden vector | Tier A and B functions against oracle output |
| Round trip | Codecs, save files, containers: decode, encode, compare bytes |
| Property | Parsers and codecs on generated input: no panic, round-trip identity |
| Cross-implementation | The loopback transport with forced encode and decode; the Python UTF walker against the Rust reader |
| Scenario | Headless simulation and server runs against envelopes |
| Trace replay | C++ renderer traces into the Rust renderer |
| Golden image | Synthetic scenes on the software adapter in CI; real scenes on the data machine |
| Soak | Dedicated server under scripted clients (P6.2) |

## Load of the dedicated server

`apps/outpost-server/tests/load.rs` flies up to 128 scripted pilots over QUIC
against one release `OutpostServer` (P6.2): they fight, talk, dock, use a
lane, lose their line and come back, leave and log in again. The workflow
`Server load` runs it, by hand or on a pull request that changes the driver;
the runner's four cores carry the pilots as well as the server, and the
runners' processors differ, so each run also times two fixed pieces of work
before, during and after. The server simulates 30 frames a second; a frame is
late when its work takes more than 33 ms.

| Run, all 128 slots taken | Built from | Work of a frame, mean | Late | Mean in ticks of the fixed flight | Memory at most, rise after ten minutes |
| --- | --- | --- | --- | --- | --- |
| 51612327687, 3554 s | c9c022e02 | 13.9 ms | 0.1 % | 3.57 | 159 MiB, 0.02 MiB a minute |
| 51678146921, 5915 s | 0ff22bab2 | 21.7 ms | 3.4 % | 3.73 | 159 MiB, 0.03 MiB a minute |

The second machine was slower: a tick of the fixed flight took it 5.81 ms
against 3.89 ms. In both runs no living line was ever behind. Both were built
before #1131, whose contact search brought a hard case, 36 fighters beside a
station's many pieces, from 8.8 ms a step to 0.35 ms in a local test; no load
run has been made since.

Five bounds are proposed for Gate G6.3 and printed by each run, which judges
none of them until the owner has decided: the mean work at most 5.5 ticks of
the fixed flight; the last ten minutes' work at most 1.25 times that of
minutes 10 to 20; at most 192 MiB; a rise of at most 0.25 MiB a minute after
the first ten minutes; no living line more than 5 s behind. Both runs would
pass (the second bound with 1.07 in each).

## CI

State of 2026-12-25; the load test's workflow (`load.yml`) is described in
P6.2's row of the [README](README.md).

| Job | Target | Steps |
| --- | --- | --- |
| Windows (existing) | `x86_64-pc-windows-msvc` | format check, clippy with warnings denied, tests, release build of both executables |
| Host (added in P0.1) | the runner's native target | tests for `neuron-core`, `game-sim`, `neuron-server`, `game-logic` and the platform-neutral parts of the client crates |
| Policy (added in P0.1) | — | `cargo-deny`; a scan that fails on legacy API names, `asm!`, or `unsafe` outside the permitted modules |
| Oracle (added in P0.4) | `Win32` C++ build | builds `CppSource/Oracle`, runs it on the committed inputs and fails unless its output equals the committed vectors byte for byte (`neuron-core`'s, and from P2.2 `game-sim`'s, which the harness writes to a `game-sim` subdirectory; the protocol suites encode every packet and decode the bytes again with the C++ decoder, `protocol_decode_*.jsonl`); runs the `game-sim` mode on `crates/game-sim/tests/fixtures/oracle` (P2.1) and compares game-sim's vectors once both have written; runs the `neuron-client` mode on `crates/neuron-client/tests/fixtures/oracle` (P4.14: the Lua state after scene-script buffers, through the reference's Lua 3.2) and compares neuron-client's vectors; runs the data-dump mode on a synthetic installation; builds the eight resource DLLs and compares every string and card with the catalogs `cargo xtask catalog` builds (P1.6; that dump is game text and is not uploaded); removed in P7.3 |
| Data dumps (added for Gate G1) | `Win32` C++ build, original data | `.github/workflows/data.yml`, nightly, on pushes to `main` and on demand: `Oracle.exe dump` over `outdir/` (decision O15), then every `data_dump_<kind>` test compares the port with it. Kinds: `ini`, `utf`, `sur`, `anim`, `fx`, `texture`, `material`, `mesh`, `dfm`, `scene`, `scene_eval`; and for the game databases of P2.1, loaded from the `[Data]` list of `EXE/OutpostFrontier.ini` (`crates/game-sim/tests/data_dump.rs`): `constants`, `goods`, `loadouts`, `reputation`, `archetypes`, `universe`, `bases`, `fuses`, `characters`, `vibes`, `asteroid_fields`; for the scene scripts of P4.14 (`crates/neuron-client/tests/data_dump.rs`): `thn`. Then every scenario in `CppSource/Oracle/scenarios` through `Oracle.exe sim --runs 3` (P2.3, [reference-build.md](reference-build.md) section 10) and the replay of their PSIs (`sim_replay`). The dumps and records stay on the runner; only the summaries are kept |
| Client oracle (`client-oracle.yml`, added in Phase 5) | `Win32` C++ client, the port's executable, original data | on pushes that change the client or the simulation and on demand: both clients run the same scripts, then every record, window tree, sound call and picture is compared ([reference-build.md](reference-build.md) section 8). A branch leaves out the runs its list does not name; main takes all. On Sundays the port's two-hour soak alone (P6.6); on a dispatch with `sky` or `bases` the sky tour or the base tour alone |
| Features (`build.yml`; `features.yml`) | the runner's native target | lints and tests with the port-only features all off and all on in every pull request, the other combinations every night when main changed (Gate G6.4) |
| Real clients (`g62.yml`) | Windows | two `OutpostFrontier.exe` on one `OutpostServer.exe` (Gate G6.2), every night when main changed and on pull requests that touch it |
| Multiplayer soak (`mp-soak.yml`) | Windows | by hand: two real clients for an hour or longer on a real server, and the memory of all three (P6.6) |
| Legacy scan of the executables (in the Windows job) | the release build | `cargo xtask check-imports` (P6.7) |

## Definition of done for a work package

1. The scope listed in the plan is implemented with no placeholder code.
2. Tests at the assigned tier pass: committed vectors in CI, data-dependent
   vectors on a machine with the data, with the result file attached.
3. Each deliberate difference from the C++ has an entry in the divergence
   register.
4. Unknown reconstruction fields are carried as named unknowns, not
   interpreted.
5. The ledger rows and the port map are updated.
6. Format, lint and policy checks pass.

## Divergence register

`design/divergences.md`, created in P0.1. One row per deliberate
difference:

| Field | Content |
| --- | --- |
| ID | Sequential |
| Area | Crate and module |
| C++ behaviour | What the reference does, with file reference |
| Rust behaviour | What the port does |
| Reason | Undefined behaviour in the reference, legacy platform dependence, numeric policy, owner decision, or technical decision (citing its ID) |
| Observable effect | What a player, a save file or a peer could notice |

The owner reviews the register at every gate and signs it off at P7.1.

## Gates

G0 to G4 are passed. G5 and G6 are open: what is left of each is in the
[README](README.md)'s rows "Phase 5", "Phase 6" and "Gate G6.1" to "G6.7"
(Phase 6, paused by the owner 2026-12-25).

| Gate | Evidence |
| --- | --- |
| G0 | The C++ build runs on the original data; first vector suites exist; CI has all three jobs |
| G1 | Every covered file in `DATA` loads; Rust dumps equal oracle dumps |
| G2 | Replay tests of integrator, AI and damage within Tier B; headless scenarios inside the envelopes approved in P2.0 (O20); all codecs match C++ bytes |
| G3 | Headless server session over QUIC; saves interchange both ways; mission and random-mission vectors equal |
| G4 | Viewer shows models, characters, particles, menu; trace replays match within the image threshold |
| G5 | Campaign playable to the end; interface-tree dumps equal for every screen; saves interchange |
| G6 | Multiplayer session with several clients, scripted (four clients) and with the real executables; 128-client soak and client budgets within approved thresholds; extras work and can be switched off; no temporary row names a Phase 6 package (decision O65) |
| G7 | `CppSource/` deleted; legacy scan in CI; committed vectors remain as regression tests; live-only comparisons run from the `cpp-reference-final` tag (decision O65) |
