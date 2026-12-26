# Gate G5: the gate report

**Draft of 2026-12-26. The gate is not signed off and Phase 5 is not closed.**
This is work item G5.6 of decision O62. It holds the gate's evidence, what
still has to land, and what only the owner can do. The figures below are read
from `main` at `f57259fd` and are read again from the final commit (section 5).

## 1. The runs

| Workflow | Run on `f57259fd` | Result |
| --- | --- | --- |
| Client oracle | [51924139047](https://github.com/Zwaliebaba/Outpost.Frontier/actions/runs/51924139047) | green |
| Data dumps | [51924139038](https://github.com/Zwaliebaba/Outpost.Frontier/actions/runs/51924139038) | green |
| Rust CI | [51924139026](https://github.com/Zwaliebaba/Outpost.Frontier/actions/runs/51924139026) | green |

## 2. The gate's items (decision O62)

| Item | Evidence | State |
| --- | --- | --- |
| G5.1 screen inventory | `screen_inventory`: 29 screens and 11 HUD elements have a tree comparison, none is without one; 2 are parts of another screen, 12 are multiplayer's, 3 page files are never loaded | Met |
| G5.2 save interchange | `save_interchange_data`: 16 save points (the 14 mission files' starts, a base, a space point) in both directions. 31 of 32 are judged and equal line for line. The space point, C++ client on the port's save, is reported under D1421: in frame 222 the C++ run has a container the port's has not | Open until D1421's removal names the row that parts it |
| G5.3 mission runs | `mission_runs_data`: all 14 mission files equal up to frame 1979 in the server's messages, the sounds and the fades; `port_runs_data` judges their sessions and trees; both clients draw the same number of `rand()` values in every frame. They show that each mission starts, not that it can be finished | Met |
| G5.4 screenshots, CI's set | `screenshot_set`: 161 scenes compared. 61 are judged and pass. 100 are reported: 12 accepted (D1438), 72 for small text (D1731), 8 under D1421, 8 under D1425 | Open until those three rows are settled |
| G5.4 screenshots, default detail | [g54-runbook.md](g54-runbook.md) on the owner's machine | Open: the owner |
| G5.5 divergence review | Every temporary row of D1100 to D2299 has its outcome but D1421, D1425 and D1731 (decision O79 for the last ones accepted) | Open: three rows |
| G5.6 this report | | Draft |
| The owner's play-through | The campaign from a new game to its end in the port, its findings fixed | Open: the owner |

Beside the gate's items, `mission_play` plays all 14 mission files from start
to success through the whole client by hand, and loads every save written on
the way (last on 2026-12-26 at `73af70ac`, with
PT341's contacts: all plays end well). A hand moves the ship and removes the
enemies, so it does not take the place of the owner's play-through.

## 3. The exit of Phase 5 (decision O65 (1))

| Condition | State |
| --- | --- |
| Gate G5 signed off | Open |
| Every package P5.1 to P5.11 meets the definition of done | Open: all eleven rows of the [README](README.md) still say "In progress". Nothing is left to port in P5.1, P5.2 and P5.10; section 4 lists the rest |
| The README's table and the [ledger](library-ledger.md) say done | Open: the ledger's rows 10 and 30 name P5.9 and Phase 5 as open. Row 30 also holds Phase 6's packages, so its Phase 5 part is marked done, not the row |
| No temporary row names a Phase 5 package as its remover | Open: D1421 (P5.3), D1425 (P5.6) and D1731 (P5.10, P5.11) |

## 4. What is left

### To land

Landed since the runs of section 1: PT335 with the runs fc1 and wb1 (P5.6,
#1139 with #1138), and PT309, the ships' light in rooms (P5.9, #1143). The base
tour of #1143's branch, run
[51901713763](https://github.com/Zwaliebaba/Outpost.Frontier/actions/runs/51901713763),
has all 138 pictures of 14 bases within 0.5 %.

| What | Package | Pull request |
| --- | --- | --- |
| PT114, small text; then D1731's rest is accepted (O79 (4)) | P5.7, P5.11 | #1144 |
| The run jh1, Mission 11's kind of jump hole: its reading and its verdicts | P5.4, P5.11 | #1134 |
| PT316, the sounds and particle systems a docking leaves behind | P5.4, P5.5 | #1146 |
| PT334, the pilots' reports inside their tick (O79 (3)) | P5.6 | #1147 |
| PT340, turning with the keys (no fault: D1442 at a saved Turn Sensitivity) | P5.4 | #1150 |
| PT336, the engine flame in the jump tunnel: #1145 did not fix it (runs sp5 and sp13) | P5.6 | none yet |
| D1421 and D1425 removed, their scenes and the save point named under the rows that part them | P5.3, P5.6 | none yet, after #1147 |

### Named in the packages' rows, in no open work

None of these is a condition of its own. Each is finished, or moved to a named
place, before its package is called done.

- P5.8: the sky tour's `dm04-edge`, `fr01-edge` and `he01-edge`: moved to P6.8
  (decision O80).
- P5.9: the 46 bases the base tour has not visited: moved to P6.8 (decision
  O80). The verdicts of the 14 visited are reported and not judged.
- P5.3: PT67, the order of two calls in one frame (parked, no frame affected).

### Only the owner

1. The default-detail screenshots (section 2), about ten minutes for the
   script and then the review.
2. The campaign from a new game to its end. It also closes PT10 and serves for
   the re-tests of PT43, PT49, PT59, PT60, PT73, PT80 and PT81.
3. Listening: PT246 with headphones, and whether the 33 stereo sounds of the
   scenes sound narrower in the original (P5.5).
4. The sign-off of this report.

The screenshots and the campaign are best done on the commit on which
everything under "To land" is in and green.

## 5. Closing

1. All of "To land" is on `main`, and Rust CI, Data dumps and Client oracle are
   green on one commit. Sections 1 and 2 are read again from it.
2. The packages' rows and the ledger are marked done.
3. The owner does the four points above; findings are fixed, and the runs are
   read again if a fix changed the client or the simulation.
4. The owner signs off. The README gets the gate's result, and this page its
   date.
