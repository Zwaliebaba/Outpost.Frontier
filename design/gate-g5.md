# Gate G5: the gate report

**State of 2026-12-27: everything that can be checked without the owner is
done. The gate is not signed off and Phase 5 is not closed.** This is work item
G5.6 of decision O62. What is left is the owner's: section 4.

## 1. The runs

| Workflow | Run on `main` at `e3af06d2` | Result |
| --- | --- | --- |
| Client oracle | [52022214732](https://github.com/Zwaliebaba/Outpost.Frontier/actions/runs/52022214732) | green |
| Data dumps | [52022214719](https://github.com/Zwaliebaba/Outpost.Frontier/actions/runs/52022214719) | green |
| Rust CI | [52022214737](https://github.com/Zwaliebaba/Outpost.Frontier/actions/runs/52022214737) | green |

## 2. The gate's items (decision O62)

| Item | Evidence | State |
| --- | --- | --- |
| G5.1 screen inventory | `screen_inventory`: 29 screens and 11 HUD elements have a tree comparison, none is without one; 2 are parts of another screen, 12 are multiplayer's, 3 page files are never loaded | Met |
| G5.2 save interchange | `save_interchange_data`: 16 save points (the 14 mission files' starts, a base, a space point) in both directions. 31 of 32 are judged and equal line for line. The space point, C++ client on the port's save, parts in frame 222: the C++ run has a container the port's has not. It is reported under D87, the accepted difference in contacts | Met, with one accepted difference |
| G5.3 mission runs | `mission_runs_data`: all 14 mission files equal up to frame 1979 in the server's messages, the sounds and the fades; `port_runs_data` judges their sessions and trees; both clients draw the same number of `rand()` values in every frame. They show that each mission starts, not that it can be finished | Met |
| G5.4 screenshots, CI's set | `screenshot_set`: 184 scenes compared, 80 judged, and all 80 pass. The other 104 stand under accepted rows (below) | Met, with accepted differences |
| G5.4 screenshots, default detail | [g54-runbook.md](g54-runbook.md) on the owner's machine | Open: the owner |
| G5.5 divergence review | [divergences.md](divergences.md) has no temporary row left; the last were accepted by decision O79 or removed (D1421, D1425; #1155) | Met |
| G5.6 this report | | Waits for the sign-off |
| The owner's play-through | The campaign from a new game to its end in the port, its findings fixed | Open: the owner |

The 104 scenes that are reported and not judged:

| Row | Scenes | Over 0.5 % | Largest | What differs |
| --- | --- | --- | --- | --- |
| D1731 | 74 | 64 | 4.0 % | The smoothing of text, mostly the dealers' windows |
| D1438 | 12 | 3 | 1.6 % | The last shots of an explosion |
| D87 | 9 | 9 | 95.9 % | Contacts part the shared `rand()`, so fog, tunnels and a landing's effects roll other numbers |
| D11 | 8 | 8 | 54.3 % | Last bits part the shared `rand()`: jump tunnels and a battle |
| D1732 | 1 | 1 | 1.5 % | The runner's display driver has its own spot light formula |

These pictures do not guard against a later fault: a change that spoils one of
them does not fail CI. For the 17 under D87 and D11 the difference is large
enough to hide a fault, so they are worth an eye during the play-through: fog,
jump tunnels, landings and battles.

Beside the gate's items:

- `mission_play` plays all 14 mission files from start to success through the
  whole client, and loads every save written on the way. Last run by hand on
  2026-12-26 at `73af70ac`: all end well. Since then only tests changed. A hand
  moves the ship and removes the enemies, so it does not take the place of the
  owner's play-through.
- The base tour (run
  [51901713763](https://github.com/Zwaliebaba/Outpost.Frontier/actions/runs/51901713763)
  of #1143's branch) has all 138 pictures of 14 bases within 0.5 %.

## 3. The exit of Phase 5 (decision O65 (1))

| Condition | State |
| --- | --- |
| Gate G5 signed off | Open: the owner |
| Every package P5.1 to P5.11 meets the definition of done | Met; the rows say what is left of play-testing |
| The README's table and the [ledger](library-ledger.md) say done | Met. The ledger's row 30 also holds Phase 6's packages, so its Phase 5 part is marked done, not the row |
| No temporary row names a Phase 5 package as its remover | Met |

Moved to P6.8 by the owner (decision O80): the 46 bases the base tour has not
visited, and the sky tour's `dm04-edge`, `fr01-edge` and `he01-edge`. Parked:
PT67, the order of two calls in one frame, which affects no frame.

## 4. What is left: the owner

1. The default-detail screenshots ([g54-runbook.md](g54-runbook.md)): about ten
   minutes for the script, then the review.
2. The campaign from a new game to its end. It also closes PT10 and serves for
   the re-tests of PT43, PT49, PT59, PT60, PT73, PT80 and PT81.
3. Listening: PT246 with headphones, and whether the 33 stereo sounds of the
   scenes sound narrower in the original (P5.5).
4. The sign-off of this report.

Findings are fixed before the sign-off. If a fix changes the client or the
simulation, sections 1 and 2 are read again from the commit that has it. After
the sign-off the README gets the gate's result and this page its date.
