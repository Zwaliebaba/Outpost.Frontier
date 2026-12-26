# Gate G5.4: the screenshot set at default detail

Gate G5.4 ([migration plan](migration-plan.md) section 6, decision O62) is
the visual check: screenshots of a fixed set of scenes taken by the port's
client and by the C++ client, compared by record 0004's Tier C metric
(`t = 8`, `p = 0.5 %`, `m = 1.5`) for the owner's review. It has two parts
(owner, 2026-12-03):

- **CI's set**, judged on every client-oracle run: the scenes of
  `crates/game-app/tests/fixtures/screenshot_set.txt` at the oracle job's
  detail. Its `PerfOptions.ini` holds only the version and the
  machine-warning skip, so on the GPU-less runner every detail option is 0:
  no star sphere, no sun effects, the lowest texture detail. The report is in
  the run's summary, and the images are in `screenshot-set/` of the
  `client-oracle-trial` artifact.
- **The owner's set**, taken once on the owner's machine beside the
  play-test (this page): the same scenes at the default detail the C++
  client chooses for that machine, so the parts CI's set never draws are
  seen too.

Every file this produces is made from the game data: keep it outside the
repository (AGENTS.md, test data), and share it only in the conversation.

## 1. Requirements

- The machine and run folder of [g4-runbook.md](g4-runbook.md) section 0:
  Windows 10 or 11 with a Direct3D 12 GPU, the C++ reference build
  (`Release|Win32`) and an oracle run folder that plays no startup movies
  ([reference-build.md](reference-build.md) sections 3 and 8), with its
  `data\` refreshed from `outdir\data`.
- On a display scaled above 100 %, the run folder's `OutpostFrontier.exe`
  marked DPI aware, as in [g4-runbook.md](g4-runbook.md) section 1, step 2.
  Otherwise the C++ client's screenshots copy the wrong part of the screen.
- The Rust toolchain and a checkout of `main` at or after the commit that
  added this page.
- Nothing else running in the game's per-user folder. The script saves
  `Documents\My Games\OutpostFrontier` and the client's registry key first
  and puts both back at the end.

## 2. Run the set

From the checkout, with the mouse left alone and the client windows in front
and uncovered while they run (about ten minutes):

```powershell
.\design\scripts\g54-screenshot-set.ps1 -Bin <run folder>\bin -Out C:\g54
```

The script:

1. Builds the port's release client and puts it beside the C++ client as
   `OutpostFrontierPort.exe`, with the text catalogs, as CI does.
2. Runs the C++ client once on a fresh per-user state (`C:\g54\seed`). At
   start-up it seeds its graphics options from the machine's graphics score
   (`NnPreferences::SeedGraphicsDefaults`) and saves `PerfOptions.ini`. That
   file, with the machine warnings skipped, becomes
   `C:\g54\PerfOptions-default.ini`, and every run of both clients starts
   with it. The port does not seed on its own (D533), so both clients get
   the same options this way.
3. Runs the C++ client on CI's scenes:
   - `bp1` (`basic_play.txt`: the main menu and the opening's fight)
   - `l1` (`load_game.txt`: the first base's room)
   - `e1` (`environment_visit.txt`) and `neb1` (`nebula_visit.txt`), after
     CI's SpaceSave has moved the save to he01: 2.5 km past the dock ring,
     and the centre of the Badlands nebula.

   Each run's starting user folder is kept.
4. Runs the port's client on the same scripts from those user folders
   (`port-bp1`, `port-l1`, `port-e1`, `port-neb1`).
5. Runs `cargo test -p game-app --test screenshot_set` on `C:\g54`. It writes
   `C:\g54\screenshot-set\report.md` and one image per scene: the C++ shot,
   the port's and the difference side by side. In the difference, grey is the
   error times 8 and red marks a pixel that does not match. The report names
   the options both clients ran with. Under its table it gives the main
   menu's button strips and, for each scene that fails by less than
   5 % of its pixels, its ten worst 64-pixel tiles: the pixels off in each
   and the mean difference per colour, port minus C++.

The four `approach-o` scenes are listed as not run (`port-bp1o not run on
this branch`). In CI they take the opening's approach at a new install's
options (`owner_perf_options.ini`) as a stand-in for default detail. Here
`bp1` already runs at this machine's default detail, so its `approach-1` to
`approach-4` are the scenes to look at.

The jump tunnel's scenes (`jump-gate` to `jump-arrival`) come from the run
`port-jg1` (`jump_gate.txt`). The arrival is judged; the gate and the tunnel
name D11, which parts the run's shared `rand` before the jump.

## 3. When the seed writes no options

The script stops with "the C++ client wrote no seeded PerfOptions.ini" when
the seed run's `PerfOptions.ini` lists no options. Start the C++ client
normally once from the run folder, leave it at the main menu, and quit. Then
copy `Documents\My Games\OutpostFrontier\PerfOptions.ini` to
`C:\g54\PerfOptions-default.ini` and run the script again. Report it in the
conversation either way.

## 4. What to send

- `C:\g54\screenshot-set\report.md`, and the scene images you want to
  discuss. The report's tile lines are text, so they can go in the
  conversation as they are.
- For any scene that looks wrong in the port, a sentence on what you see. A
  scene outside the metric that CI's set passes points at a detail option
  CI never turns on. Its fix or divergence row goes to the stream that owns
  the drawing.
