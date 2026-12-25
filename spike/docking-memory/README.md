# Measuring what a docking leaves in memory (never merged)

Tools of PT256, PT311, PT315 and PT316, kept while Phase 6 is paused.

- `zz_remote_leak.rs.txt`: copy it to `apps/outpost-frontier/tests/zz_remote_leak.rs`.
  The headless client plays on a real server in the same process: launch, fly,
  dock, again. It prints the client's heap and what the engine keeps in the
  base and in space. Run the test `zz_remote_leak` from `apps/outpost-frontier`
  with `TRAFFIC=1 SOAK=1 CYCLES=3 FLY=600 TRACED=99` (about 200 s). `TRACED=1`
  lists what the second round leaves by call site; that takes more than nine
  minutes.
- `probe.py.txt`: run it in the repository on `claude/p6-stream-a-space-end`. It
  adds a tally of the sound sources by who made them, which the test prints.
  With `ZZOFF` set the fix of PT316 is off, for a comparison. In that branch's
  formatted `client.rs` its second replacement has to be put in by hand,
  before the `if let (Some(mut app), ...` of the space state's `destroy`.
- `names.py.txt`, `table.py.txt`: every part, hardpoint and animation name of
  the archetype, fuse and loadout files against the models (PT315).
- `zz_names.rs.txt`: a test for `crates/game-logic/tests/` that shows what the
  ten names of PT315 change.
