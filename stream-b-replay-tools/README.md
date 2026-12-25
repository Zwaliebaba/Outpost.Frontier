# Stream B's local replays (tools, never to be merged)

They fly the client oracle's scripts through the port on Linux, without a
picture, and write the port's records (`rand`, `ai`, `effects`, `iclient`,
`mission`), so that two builds can be compared draw for draw.

- The branch's change to `apps/outpost-frontier/tests/hud_flight.rs` is the
  harness: the ignored test `zz_chain`, driven by environment variables
  (`Z_SCRIPT` the script, `Z_USER` the user folder, `RT_MAX` the last frame,
  `RT_OPTIONS` the options file, `Z_OUT` the folder of the records,
  `Z_LANE=1`, `Z_PIC=1` for a line a frame). `PICF n` is printed after frame
  n, so what follows it belongs to frame n+1.
- `bh.sh <tag>` builds it as `hf_<tag>`; `one.sh` defines `one <name>
  <script> <user folder> <last frame> <tag>`; `all13.sh <tag> <tag to compare
  with>` flies thirteen runs (`next.sh` nine of them) and compares them with
  `cmpruns.py`. The paths at their heads are those of the container they were
  written in: `S` is the folder for builds and records, `O` is
  `CppSource/OutpostFrontier/oracle`.
- The saves are not here: they are made from the original data and are never
  committed (decision O15). `freesave.py`, `spacesave.py` and
  `missionsave.py` make them from a save that a new game of the port writes;
  the place and the cargo of each run are in
  `.github/workflows/client-oracle.yml` (`FreeSave`). Used: sn1
  -29590,0,-29708 with `commodity_cardamine, 5`; ast1 -7550.8,-59,63482 with
  `commodity_water, 5`; dr1 -53865,0,4297 with `commodity_water, 1`; jg1
  -13278,0,-80576 with `commodity_water, 1` and the `locked_gate` lines
  taken out; neb1 -7460,0,63000 through `spacesave.py`; all in he01.
- The options are the client oracle's stub, or
  `crates/game-app/tests/fixtures/owner_perf_options.ini` for la1 and dr1.
  The sp runs take the same file with `DIFFICULTY_SCALE = 0.00`.
