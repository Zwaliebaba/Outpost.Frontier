# State at the pause of 2026-12-25

The owner paused the work on 2026-12-25 and asked for all documentation to be
brought up to date. This page is the entry point on resume: the state, what is
open, what waits for the owner, and the order of the first steps. Each
package's own state and resume list stand in the [README's progress
table](README.md#progress); this page does not repeat them.

## State

- Phase 6 is open, and of Phase 5 what its packages' rows still name. Phase 7
  has not started, except P7.0's draft
  ([oracle-coverage.md](oracle-coverage.md)).
- `main` stood at `12eec8d92` when the pause began. The newest commit on which
  every check has run and is green is `853c1151e` (Client oracle run
  51686269076, Rust CI 51686269097, Data dumps 51686269101). The owner plays
  that one until a newer commit has all three.
- In `main` after it: PT307, PT314, PT333 with the faster contact search, the
  base tour and the multiplayer soak's options.

## Open pull requests

| Pull request | What | Next step |
| --- | --- | --- |
| #1138 (C) | Oracle runs fc1 (flight commands) and wb1 (base and cockpit at 1600x900); PT308 | Judged by the full comparison on #1139 |
| #1139 (B) | PT335, the crate of a mined rock; contains #1138 | One full comparison for both. Expected to move: dr1 from frame 285 |
| #1134 (D) | Oracle run jh1, the jump hole within one system | Its run 51686652569 is green. Read iclient's first difference, the shipview records and the four pictures, judge what is steady, then merge. The run's artifacts expire on 2027-01-01; after that, run it again |
| #1143 (C) | PT309, the ships' light in rooms, and the base tour on Direct3D's software vertex pipeline | Merge `main`, then a new base tour: nearly all pictures are expected within 0.5 % |
| #1085 (D) | PT141, the players saved when the server's window is closed | The owner's yes (below) |

D's play test of the job boards follows as a pull request of its own.

## Order on resume

1. Read `main`'s own runs of its newest commit.
2. The full comparison on #1139, then merge #1138 and #1139.
3. #1134, then the job boards' play test.
4. #1143 (PT309): the base tour again (14 bases), what still differs after it
   (rooms of fr02_01, or01_01, dm01_01 and ve04_01), then the other 46 bases.
5. PT316, the sounds and particle systems a docking leaves behind (A): the fix
   is in a pull request (2026-12-26), with a test that counts the sounds over
   three dockings. Left: its full comparison, because sounds then stop one by
   one at a docking, then the merge.
6. Whatever the owner has answered in the meantime.
7. The gate report of Phase 6 (G6.6).

The weekly two-hour single-player soak runs by itself on Sundays at 03:43 UTC;
its first scheduled run is on 2026-12-27. The multiplayer soak runs only by
hand.

Known and harmless: the ship dealer's pictures of run ds1 differ by 1.4 % or
by 2.6 %, depending on the C++ client's recording, while the port's pictures
are the same. An oracle script changed under `CppSource/` makes the C++
recordings anew.

The next free PT numbers: stream A 317 (to 319), B 336 (to 339), C 340 (to
349), D 325 (to 329).

## Questions to the owner

None of these is built or merged before the answer. "Yes" is recommended for
all.

1. PT247: may the multiplayer server leave the same places of asteroid and
   mine fields empty that the players see as empty? Changes the decision of
   2026-11-19 behind D198. Until then invisible mines can hurt players on the
   dedicated server. The most urgent question.
2. D995: may the server still tell a player with a slow connection that a ship
   is gone while it holds back everything else?
3. May the 57 outdated gate numbers in `initialworld.ini` be corrected and the
   six lines without a matching gate be removed?
4. May the game ask first and then replace the player's own character when the
   same name is used again on a server?
5. May these small differences stay for good: D1103, D1109, D1111, D1117,
   D1220, D1283, D1405's rest, D1429, D1705's rest, D1724, D1726, D1729, and
   the remainders of D1418, D1427, D1432 and D1435?
6. D920: may the server keep ignoring a request to leave a base the player is
   not in? The original disconnects the player.
7. May the multiplayer soak use these limits: server 160 MB and 0.1 MB a minute;
   flying client 640 MB and 0.5 MB; docking client 640 MB and 0.6 MB?
8. D1404: may the game carry on and write a line to its log when an effect has
   lost its ship, where the original crashes?
9. May these lines of the story's data be corrected: PT320 (`universe.ini`),
   PT321 (Mission 3), PT322 (Mission 6), PT258 (Mission 7), and one line of
   Mission 2 that only repeats a voice line?
10. May the load test use its five limits, and may the server skip outdated
    ship positions for a slow player and disconnect one who is more than 30
    seconds behind?
11. PT315: may ten wrong names in the archetype and effect files be corrected?
12. PT334: may enemy pilots speak first and then plan their attack, as in the
    original? D852 was accepted by the owner, so this changes a decision.

Older ones:

- PT141 (#1085): may `tokio`'s signals replace `ctrlc`? Changes decision O42's
  library list.
- P6.0: a fifth attempt to join a server with the original game? Without it
  G6.2 has no comparison with the C++.
- PT114: small text with sharp edges as in the original?
- D1732: may the light in the bar stay as it is, by Direct3D's documented
  rule?
- Two texts for the server list ("This server does not answer. It is asked
  again every few seconds." and "This server runs another version of the
  game.").
- A line in the decisions that the C++ oracle got an option for the ship's
  class and a scene in which a ship docks.

## Held-back work

These changes are written but wait for the answers above. They
exist only on the streams' own machines, which are not kept for ever, so each
can be lost; what it holds is therefore described in the row named, and can
be written again.

| Stream | Work | Described in |
| --- | --- | --- |
| A | P6.0's prepared fifth run (`p60-spike`, `c92e791a7`; the pushed branch has `34d044dd1`) | [reference-build.md](reference-build.md), P6.0's section |
| A | PT315's ten names, a patch file | PT315, line by line |
| B | PT334's trial `in-step-reports` (`9d772aaea`), the patch for D995, the probe test of PT247 | PT334, PT247, D995 |
| D | The story's data, nine lines (`story-data`, `8f9d7e948`) | PT258, PT320 to PT322 |
| D | The guard for an effect without its ship (`effect-guard`, `fb390e430`) | D1404 |
| D | The screenshot test that tells accepted differences from open ones: a reported scene counts as accepted when its reason says "accepted by the owner on" and the date (`accepted-shots`, `7f9e87257`). Needed once the owner has accepted such rows (question 5) | here |
| D | #1085 with a newer `main` merged in (`server-close`, `e938c9341`) | #1085 |

## Only the owner can do these

- Play Mission 1 (closes PT10), and the re-tests of PT43, PT49, PT60, PT73,
  PT80 and PT81.
- Listen: PT246 with headphones, PT233 behind another program.
- Look at walk mode's mouse look and at the new nebula, and decide on or off
  (G6.4).
- Measure frame times on their own PC ([frame-times.md](frame-times.md)); the
  limits are proposed from that.
- An evening on the server with others ([play-together.md](play-together.md),
  G6.7), better after question 1.

## Branches

Every branch of a merged pull request can be deleted. Checked on 2026-12-25
against `main`:

- Contained in `main`: `claude/p5-stream-b-tunnel-seed`,
  `claude/p5-stream-c-neb2-hold`, and of `claude/p6-stream-`:
  `a-options-frame`, `a-player-death`, `a-throttle`, `b-contact-record`,
  `b-contact-sides`, `b-jumped-ships`, `b-npc-mines`, `c-fx-load-order`,
  `c-jump-test`, `c-neb4-notes`, `c-planet-spin-next`, `c-ray-hits`,
  `c-round`, `c-sky-tour`, `d-door-pace`, `d-gdi-glyphs`, `d-hud-entry`,
  `d-rock-run`; and `wip-check-only`.
- Superseded or backups, no longer needed: `claude/p5-stream-b-` `backup-1`,
  `ffdraw`, `flash-lag`, `shipview`; `claude/p5-stream-c-` `backup-1`,
  `d1708-teardown`, `d1712-shadows`, `d1713-ik`, `d1727-prop-equipment`,
  `exclusion-shell`, `field-planes`, `planet-rings`, `ring-dust`;
  `claude/p6-stream-a-player-tractor`; `claude/p6-stream-d-` `beam-run`,
  `mp-soak`, `wide-run` and the six `backup` branches.
- Traces and trials whose code exists nowhere else; never merged, and not
  needed unless one wants to repeat the measurement: `claude/p5-stream-b-`
  `ensemble-240`, `ensemble-both`, `particle-trace`, `pt47-check`,
  `pt47-split`; `claude/p5-stream-c-` `neb1-rendertrace`, `objfree-trace`,
  `physmerge-trace`, `roomwrite-trace`; `claude/p6-stream-c-` `nebula-check`,
  `probe-spot`; `claude/p6-stream-d-` `close-check`, `draw-counts`,
  `play-check`.
- Keep: the open pull requests' branches; `claude/p5-stream-b-pt10-trace`
  until PT10 is closed; `claude/p6-stream-a-p60-spike` (P6.0),
  `claude/p6-stream-a-mp-hour`; `claude/p6-stream-c-probe-software` until
  PT309's base tour has run; `claude/p6-stream-d-gdi-shift` until PT114 is
  answered; `claude/p6-stream-d-job-play` (the job boards' play test, no pull request
  yet); `claude/p6-stream-b-replay-tools` (scripts that replay fights, never to
  be merged); `claude/p6-stream-c-backup-2`;
  `claude/p6-stream-a-space-end` (PT316, until its pull request is merged,
  which has its commit) and `claude/p6-stream-a-probes` (measuring tools,
  never to be merged).
