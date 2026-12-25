# What the oracle comparisons rest on

Draft of the coverage statement of P7.0 (decision O65 (3)), taken from main
on 2026-12-23 and last checked against the tests on 2026-12-24, with main
853c1151e (stream D). It lists every comparison of the port with the C++ and
says whether committed vectors pin it, or whether only a run of the C++ on
the data checks it; then what is tested in the port alone, what was compared
by reading only, and what by nothing. It is the input to P7.4: what is pinned
stays as it is when `CppSource/` goes; what is live only moves to the job
that builds the C++ from the tag `cpp-reference-final`. Nothing of phase 7
starts with this page.

- **Pinned**: the C++'s output is in the repository. `cargo test` compares
  the port with it on every pull request, on any host, without the C++.
  Today CI's job "Oracle vectors" also rebuilds the C++ and checks that it
  still writes the same; that part ends with P7.3.
- **Live only**: the C++ runs in the job, and its output is thrown away
  after the comparison, because it is made from the original data, which is
  committed only once (O15).
- **Tested only**: the port runs and is judged by its own rules. It shows
  that the port works, not that it does what the original does.
- **By reading**: somebody read the two sources side by side. It holds for
  the day it was done. No test fails if the port changes afterwards, and a
  reader can miss a thing: two streams read `IServerImpl.cpp` on the same
  day, and one of them missed PT255.
- **By nothing**: neither run nor read against the original.

## In short

| | Pinned | Live only | Tested only | By reading only | By nothing |
| --- | --- | --- | --- | --- | --- |
| Library code on synthetic input: formats, arithmetic, physics primitives, AI, protocol, materials, particles, sound, text, interface | 144 suites and 11 render traces | - | - | - | - |
| The same code on the original data | - | the data dumps | - | - | - |
| The simulation and the server over time | the physics and AI steps they consist of | every whole run | load, two hours of play | what only a multiplayer server does | - |
| The story | - | each mission's start, Mission 1A to its end, one point each of Missions 3, 5, 7 and 13 | all 14 mission files from start to success, every save on the way | - | the rest of the missions beside the original |
| The client: screens, HUD, scenes, frames, sounds asked for, saves, pictures | `account`, `effect_arch`, `perf_options` | everything else that a script reaches; the sky of every system | - | commands no script gives | full screen, surfaces other than 1024x768 and 1600x900 |
| Two players together | the wire format | what the server sends each client | logins, chat, groups, trade, lanes, gates, fights, deaths, reconnecting, an hour of play | the multiplayer branches | a session of the original |
| What a player hears and how it feels | - | - | - | the sound code | sound out of the speakers, real mice, keyboards and graphics cards |

So without the C++, the parts stay checked, and their work together does
not. For the second, P7.4's job is the only guard.

## Pinned by committed vectors

| Where | Files | What | Written by |
| --- | --- | --- | --- |
| `neuron-core/tests/vectors` | 56 | hashes, names, numbers, INI, UTF and file system, math, animation, scenes, meshes, textures, materials, `.sur`, effect data, wire format, physics damage and drive, random numbers, log, timing | `Oracle.exe` |
| `neuron-client/tests/vectors` | 50 | materials and batches, particles, beams, deformables, meshes, sound (levels, pitch, range, voices, reverb), scene scripts, rich text and fonts, interface controls, the input method | `Oracle.exe neuron-client`, `gdi-fonts` |
| `neuron-client/tests/vectors/render` | 11 traces | a trace of draw calls and the picture DX8RENDERER makes of it | `Oracle.exe render-replay` |
| `game-sim/tests/vectors` | 32 | the message catalog, AI (steering, navigation, combat, states), asteroid cubes, zones, reputation, object math, turrets | `Oracle.exe`, `Oracle.exe game-sim` |
| `game-app/tests/vectors` | 3 | the account's key, effect archetypes, performance options | `Oracle.exe game-app` |
| `neuron-server/tests/vectors` | 3 | accounts, chat spaces, the controller bus | `Oracle.exe neuron-server` |

The suites hold synthetic input made to reach the branches of the code, so
they pin the rules, not the shipped data. An input that only the data has is
covered by the next section alone.

## Live only: the workflow "Data dumps" (`data.yml`)

It runs every night, on main and on pull requests that touch what it covers.
It needs `Oracle.exe` and the C++ libraries, no window and no graphics card.

| Comparison | Test | Pinned beside it |
| --- | --- | --- |
| Every file of a kind in `outdir/`: INI, UTF, textures, materials, meshes, `.dfm`, `.sur`, animations, scenes, effects | `neuron-core`: `data_dump_*` (11 kinds) | the reader's suite |
| The game's databases: goods, equipment, characters, bases, universe, zones, loadouts, reputation, constants, fuses, AI states | `game-sim`: `data_dump_*` (12) | parts: `zones`, `reputation`, `vibes`, the AI suites |
| Scene scripts: parsed, built, saved | `neuron-client`: `data_dump_thn*` (3) | `scene_script*` |
| Effect archetypes | `game-app`: `effects_data` | `effect_arch` |
| Character templates read and written, a single-player account | `game-logic`: `save_dump`, `save_writer`, `login` | `neuron-server`'s `account` |
| Content's tables, mission scripts, random missions, and the save sections of all three | `content_tables`, `content_loaders`, `mission_scripts`, `mission_saves`, `random_missions` | nothing |
| The C++ loads the port's mission and random-mission saves | `mission_saves`, `random_missions`, `rm_session` (`rust_*`, then `oracle_loads_*`) | nothing |
| Sessions: a base visit, Mission 1A's opening and its space part, the story, a random mission | `base_session`, `mission_trace`, `mission_session`, `story_session`, `rm_session` | nothing |
| Each physics step of the scenarios | `neuron-core`: `sim_replay` | `physics_*` |
| Flight controllers, damage, AI ticks, asteroid cubes and docking points of the scenarios, each from the C++'s own inputs | `game-sim`: `controller_replay`, `damage_replay`, `behavior_replay`, `field_replay` | `physics_drv`, `physics_damage`, `ai_*`, `asteroid_*` |
| The scenarios as closed runs, with the seed ensemble's envelopes | `game-sim`: `scenario_replay`; `game-logic`: `scenario_hooks` | nothing |
| Content's start-up, every system's load, what the server sends each client | `content_startup`, `system_loads`, `content_systems`, `replication_oracle` | the wire format only |

In "Rust CI", also live only, though not on the game's data: the text
catalogs against the resource DLLs (`catalog_dump`), and GDI's glyphs
against DirectWrite's (`gdi_glyphs`).

## Live only: the workflow "Client oracle trial" (`client-oracle.yml`)

It runs on pushes that change the client or the simulation. On a branch it
leaves out the runs its list does not name; main and a manual run take all.
Every week it runs the two-hour soak alone. It needs the whole C++ client,
built with the DirectX 8.1 SDK and run in a window with `+oracle`.

| Comparison | Test |
| --- | --- |
| The key map, the preferences, the page files, the rooms' files | `keymap_data`, `preferences_data`, `page_data`, `room_data` |
| Windows and pages, node by node: start-up, menu, options, loading screen, Load Game, HUD, the NeuroNet bar and panels, dealers, repair, the bar's vendors, the navigation bar | `boot_interface_data`, `intro_menu_data`, `options_data`, `loading_screen_data`, `char_select_single_data`, `hud_data`, `neuronet_data`, `nn_panels_data`, `cargo_data`, `player_info_data`, `dealer_data`, `ship_trader_data`, `repair_data`, `bar_vendors_data`, `navbar_data` |
| What a system or a room makes on entry: solar lights, rocks, clouds, the room's runtime, its sound | `system_lights`, `entry_fields`, `environment_data`, `room_runtime_data`, `location_audio` |
| The player's shots | `weapons_fire_data` |
| The client in the test's process over the in-process server: a new game, the opening, a loaded game, flight, the base's scene | `local_server`, `new_game`, `sp_opening`, `load_game`, `hud_flight`, `base_scene_draws` |
| The real `OutpostFrontier.exe` on the scripts the C++ client ran: screens, records, sounds, pictures | `client_run_data`, `port_runs_data` |
| The story missions' runs (Gate G5.3) | `mission_runs_data` |
| Saves in both directions between the two clients (Gate G5.2) | `save_interchange_port`, `save_interchange_data` |
| The screenshot set (Gate G5.4) | `screenshot_set` |
| The jumps: a gate and a hole to another system, and the hole back into its own system (jh1) | `port_runs_data`, `screenshot_set` |
| The dealers in the states a player meets them in, over 40 steps (ds1) | `port_runs_data`, `screenshot_set` |
| The sky of every system, ahead and behind, and the edge of each nebula: 90 places, 77 judged (the sky tour) | `sky_tour`, **only by hand** (dispatch with `sky`) |
| The rooms of 14 bases, 61 of the data's 139 room scripts, two pictures of each (the base tour) | `base_tour`, **only by hand** (dispatch with `bases`) |

Pinned beside these are only the suites of the parts (interface controls,
rich text, materials, particles, sound), none for a screen or a run.

## Comparisons that no workflow runs

Three tests compare with a C++ run when its folder is named, and no workflow
names it, so they print a notice and pass. They are live only on paper:

| Test | What it would compare |
| --- | --- |
| `game-app`: `client_context_data` | the context's screens and trees on `menu_walk.txt`; `client_run_data` compares the real program on the same script |
| `game-app`: `client_fuses` | the random numbers Freeport 7's fuses draw in run bp1 |
| `game-logic`: `content_population`, `the_load_draws_equal_the_oracle` | the random numbers of a system's load, draw by draw; the recorded totals are checked without the C++ |

A fourth, `neuron-client`'s `recorded_traces_match_their_frame_images`, needs
traces recorded on the owner's machine (Gate G4's runbook) and is run by
hand.

## Tested in the port alone

These need nothing of the C++, so they stay as they are when it goes. They
show that the port works; whether it does the same as the original they do
not say. Beside them stand the tests of each crate with values worked out by
hand.

| What | Test | When it runs |
| --- | --- | --- |
| The story played: every mission from its start to its success through the whole client, and every save written on the way loaded | `hud_flight`: `mission_play` (13 tests, 14 mission files) | **by hand only**, see below |
| The jobs of the bars' boards played: every kind in every kind of place, to its pay; given up, lost, saved and loaded; and the next one taken | `hud_flight`: `job_play` | **by hand only**, see below |
| The story's scripts read: each mission can reach its success; every name it uses is in the data | `mission_graph`, `mission_names` | every pull request |
| Two and four scripted clients on the real server: login, launch, chat, group, trade, dock, fight, death, lost connection | `g3_client`, `g6_session` | every pull request |
| Two real clients on the real server (Gate G6.2) | `g6_real_clients`, `g6_real_clients_together` (`g62.yml`) | every night when main changed |
| Up to 128 scripted pilots on one server (P6.2) | `load` (`load.yml`) | when the driver changes, and by hand |
| Every window two players use on a server, in pictures that somebody has to look at | `g6_real_clients_windows` (`g62.yml`) | every night when main changed |
| An hour of two real clients on a real server: memory (no limit set yet) | `mp_soak` (`mp-soak.yml`) | by hand |
| Each system of a server runs the same with players in others | `system_rates` | every pull request |
| Two hours of single player: memory, textures, errors in the log | `soak_data` on `port-soak-long` (`client-oracle.yml`) | every week |
| The frame times on the owner's machine | `frame_times` ([frame-times.md](frame-times.md)) | by hand |
| The port's own features in the combinations no pull request builds | `features.yml` | every night when main changed |

### The story play is run by hand

`mission_play.rs` takes about 35 minutes for all missions on four cores, so
its tests are `#[ignore]` and no workflow runs them. Run them

- before every release, and
- after every change to the missions, the AI or the saving,

with the command at the head of the file. All 14 mission files passed on
2026-12-24, and all 154 saves written on the way loaded; one of them came up
where nobody can play on (PT320). A hand answers by clicks and commands, puts
the ship near the next place and removes enemies, and the ship cannot be shot
down. So the tests show that no mission waits for what cannot come, not that
a fight or a flight feels as in the original. They found what no comparison
could, because no run gets that far: the story stopped at Mission 11's jump
hole (PT293; both clients jump through it in the run jh1 since), and at a
launch after a landing in the middle of a fight in Mission 9 (PT324). Played
again on 2026-12-24 with the NPC's mines (PT332), all missions pass; the last
line of a run counts the mines and names who dropped them.

### The jobs are played by hand too

`job_play.rs` docks a pilot at a base, has the server offer until the board
has the job asked for, takes it in the board's window, flies it with the same
kind of hand, lands and takes the next. It asserts that what is to be done
can be read, that the pay and the faction's thanks come once, and that no
mission, zone or object of the job is left. Its two tests take about six
minutes; `JP_JOB` plays any other job.

On 2026-12-25 each kind was played for each of the 44 factions that offers
it, 291 jobs from 114 bases, eight of them in another system, and 106 more
were given up, saved and loaded, or had the player killed on the way. All
came out right. Two things are as in the original's code: a game saved in
the seconds between a job's last kill and its pay loads without the job
(`CanSave`), and a friendly ship of a job stays where it is until the player
lands.

With the feelings a new game begins with, 60 jobs drawn from the boards of
Helion and Vespera: 50 were played, each to its pay, and no base refused the
dock afterwards (the coldest felt -0.28; the dock is refused from -0.6 on).
The other 10 are never offered, because their factions do not like the
pilot. Farther out it can happen: one of Corsa's bases, at -0.57 before a
job, was at -0.6 after it and closed.
Not played: a locked gate on the way to one of the few jobs in another
system (the pilots' gates are open). Which place a job gets is the original's
rule over the same data.

### Names of the data that no model holds

Names in the original's data that no model holds are gaps of the original:
both clients pass them by in the same way. Checked on 2026-12-24 by a program
over all archetype, fuse, loadout and dealer files (stream A); the loadouts
and the dealers' goods have none.

- `freeport7`: `dock1` to `dock8`, and `glass01` to `glass03` of its dome
  (`SOLAR/solararch.ini`).
- Eight groups that a fuse destroys on an object without them: four of
  `ge_liner` with the prison ship's fuse, `clamp02` of `ge_lifter`,
  `trans_mid` of `mission02_burning_transport`, and `li_engine01` of
  `suprise_transport` and `suprise_transport_large`.
- 65 pairs of a fuse and a hardpoint, mostly fuses that several ships share
  and one of them lacks the hardpoint.

## Compared by reading: the commands each window takes

No comparison run presses every key, so the handlers were compared class by
class on 2026-12-24 (stream D): the message ids each `OnEvent` of the C++
registers for and answers, against the port's. The ids are hexadecimal, the
places of `keymap/nicknames.rs` (63 is `USER_NAV_MAP`). Once `CppSource/`
goes, this table and the tests of the rows it names are what is left of it.

| Class (C++) | Message ids it takes | In the port |
|---|---|---|
| `HUD_Core` | 6D (minimize HUD) | added (PT212) |
| `HUD_Status` | 5E, 6D (sent by `HUD_Core`), 3A-3E, 56, 57, 6F, 8F-A0, A1-AA, AB-B6, B7-BA, BC-BE, C0, C1, 0F | present |
| `HudTarget` | 5F, 6D (sent by `HUD_Core`), 21-26, 54, 58, 59, 8A, 8B, BB, C9, CA, CC | present (the panel's own invite and trade buttons: added, PT211) |
| `HUD_Maneuvers` | 74, 76-7B, 7E-80, C6, 45, 81-88, 43, 44, 04, 0F | present |
| `HUD_ContactList` | 1D, 1E | present |
| `HudTargetableObjects` | 06 (posts select target, 1C) | present |
| `NN_MainButton` | 63, 65-6B, 6E, 10 (cancel stack) | present |
| `FHudCamera`, first and third person | 5C, 2A-2F, C7, C8 | present |
| `FThirdPersonCamera` | 3F (level camera) | not ported: `keymap.ini` and the options have no key for it and nothing posts it |
| `FTurretCamera` | 32-36 | present |
| `FSpaceAppEventFace` | 0F, 31, 38, 39, BF; registered without an arm: C3, C4 | present, the same two without an arm |
| `FWin3DInputHandler` | 01, 02, 04-0D | present |
| `FGameflowHotspotHandler` | 05, 06 | present |
| `FMainCommandHandler` | exit, pause, reset, screen shot; full screen registered and not taken | present, the same |
| `FChatCommandHandler` | 5D | present |
| `ChatTextInputDisplay` | 14, else the edit box's | present |
| `RichTextEditWin`, `UITextEdit` | 01, 02, 0F | present |
| `FGfScriptManager`, `FRoomRuntime` | 0F (skip a scene, a camera's way) | present; the room's: added (PT215) |
| `NeuroNetNavMap` | 0F in the briefing | present |
| `NnPause` | 0F, 11, 14 | present |
| `NnExit`, `NnConfirm` | 0F, 12, 11, 13 | present |
| `NnPrompt` | 13, 0F, 12 | present |
| `NnError`, `NnNetworkOperation` | 0F, 11 | present |
| `NnLoadSave`, `NnOfferDialog`, `NnScanner`, `NnCommodityByBase` | 0F | present |
| `NnNews`, `NnRepair`, `NnMissionVendor`, `NnShipTrader` | 10 (cancel stack) | present |
| `NnTrade` | takes any, registers for none | nothing to port |
| `TypeSelect` and the menu's column | 0F | present |
| Pages: single player's list, server, account, character, new character | 0F | present |

## Compared by reading: answers the client never gives

A part of the port asks its surroundings through a trait or a field, and a
test's stand-in answers. If the running client forgets to, the default counts
and no test fails (PT245). Searched by script on 2026-12-24 (stream D):

- every trait method with a default body that no implementation outside the
  tests overrides, in all crates: 21 traits. Where the default is empty the
  C++ has nothing there either, or a row of
  [divergences.md](divergences.md) says so (the scene scripts' queue D1705,
  the input methods). One was a fault: the comm's question for a scene's
  camera (PT245).
- every field that is read and that only a test writes, in `game-app`,
  `game-logic` and the interface toolkit. One was a fault without an effect:
  a slider of the options that is locked during a game kept its colour and
  its use; the original list locks only one, and it is not on the page.

## Compared by reading: single player and multiplayer

The comparison runs of the client play single player, and those of the server
its own scenarios, so a branch on `SinglePlayer()` or `IsMPServer()` is often
taken by no run. On 2026-12-24 they were all read body against body: the
client's and `Common`'s (163 places, on 2c77aaafe) and the server's by stream
C, Content's by stream D; `IServerImpl.cpp`, `server_gameobject.cpp` and
`server_savegame.cpp` were read by both.

- In the client and `Common` the reading found PT242, PT252, PT253 and PT254;
  the rest is equal.
- In Content 62 of 62 are equal, in the server all but one: the original
  moves the doors and gun joints once per frame, and the port did it once per
  system with players (PT255). The condition was there, at the wrong level.
- This is a reading, not a run. Gate G3's test client, the soaks and the
  sessions of Gate G6.2 play multiplayer against the port's own server; none
  of them has the original beside it.

## Compared by reading: how often a frame does what

PT255 was a call at the wrong level: once per system instead of once per
frame. No run has players in two systems beside the original, so on
2026-12-24 (stream D) everything the original does per frame was compared
with the port for how often it runs.

| C++ | How often there | In the port | The same |
|---|---|---|---|
| `ServerThreadProc`: `Update`, `UpdateGlobalTime`, `ElapseTime` | once per frame, with or without players | `ServerHost::frame` | yes |
| `Server_StepSystems`: `AnimDB::Update` | once per frame, before any system, multiplayer only | was in each system's step, not at all without players | **no, PT255**; now `World::frame_anim` |
| `Server_StepSystems`: `StarSystem_Update` | once per system with an active player | `step_systems` | yes |
| `StarSystem_Update`: ships, missiles, solars near a player, loot, bullets, mines, asteroid fields, dock queue | per step of at most 0.2 s (single player: one step) and system | `World::sub_step` | yes |
| the same: bullets' move, `PhySys::Update`, collisions | per step and system that has players in it, multiplayer only | the same function | yes |
| `PhysicalSystem::Update`: `G_PhySysSimAccumulator` | one clock for all systems, though each adds to it | `PhysicsSystems::accumulator`, one too | yes |
| the deferred deletes | per step, the system's own list | per step, the dead objects of all systems | no; an object deleted in a system goes with the next step of any system. No effect found |
| `SystemPlayerView_Update` | per player in the system and frame, with the whole frame's time | `update_observers` | yes |
| `StarSystem_SendChangedAffiliations` | per system and frame | `send_changed_affiliations` | yes |
| `Server_PumpPhantomEvents`, the dying ships | once per frame, after the systems | `physics_update` | yes |
| `BaseDB::update`, controller heartbeats, timers | once per frame | `tick::elapse_time` | yes |
| `IServerImpl::Dock`: `StarSystem_Update(0.2)` | one more step of that system, without `AnimDB::Update` | `force_land` | yes, since PT255 |
| Heartbeats of Content: missions 1/30 s; space support, game support, random missions 1 s; space population 3 s; story 5 s; base population and the story's launcher none | per period | the same periods | yes |
| `FSpaceSupport`'s heartbeat: ships' lives, flagged objects, reputation, hostile contacts, delayed comm lines | the first three per system with the period, the hostile contacts per player and the comm's delays with the elapsed time | the same | yes |
| `TickClientFrame`: time, interface, local server, state | once per frame; a prompt's loop runs interface and state only | `update_client_frame`, `prompt_loop_frame` | yes |
| `UpdateSpaceState`: objects, `AnimDB::Update`, physics of the active system, bullets, collisions, lanes, docking, camera, `StarSysUpdate` | once per frame, none while the local server is held | `space_state::update` | yes |

## Compared by reading: sound

- **By vectors**: the arithmetic of levels, pitch, range, voices, listener
  and reverb (`audio_*.jsonl`).
- **By runs**: the calls the game makes, in every run with audio records
  (`audio.jsonl`): which sound, when, where, how loud it is asked for, music
  and voices. Not what is heard: the runners have no sound device.
- **By reading only** (stream C): `menu_sound_arch.cpp`,
  `voice_profiles.cpp`, `gf_scenescript_sound.cpp`; the rest of
  `SoundManager.cpp` (start offset, `WavLib`) and `SoundStreamer.cpp`
  (states, filling, trim, loop). The port's device code (`platform/audio`)
  has no counterpart to compare with and was read for faults of its own.
- **Only listening can judge**: X3DAudio against DirectSound 3D (D220, D275),
  the MP3 decoder against the Fraunhofer codec (D273), DirectSound's volume
  and pan curves (D229), and how wide the stereo background of a field or a
  room is (PT246). Reverb (D224) is heard on neither side: none of the 1506
  scene scripts asks for it.

## Compared by nothing

What the statement cannot claim, so that nobody reads it into the tables:

- **A multiplayer session.** The original's server and client have not
  played one on the runner (P6.0, open). What two players see of each other
  is asserted (Gate G6.2) and what the server does is read, but neither was
  held against the original in play.
- **What is heard.** See the section on sound.
- **The story between the points that are played.** The runs start all 14
  mission files at their beginning (Gate G5.3) and play Mission 1A to its
  end, its pirates removed by a command in the last part. Of Missions 3, 5, 7
  and 13 they play one point each, with damage to the player switched off.
  The mission scripts are read alike in both (`mission_scripts`), but the
  whole story has not been played in both clients.
  In the port alone it has, see "The story play is run by hand".
- **Other surfaces.** The runs draw 1024x768 in a window, and one of them
  1600x900 (ws1). Full screen and other sizes are read, or tested against the
  port's own rules.
- **What the port stops at and the original does not.** The asserts and
  expectations of the client were read for what an object the server has
  taken away can reach within a frame: one is left, an effect's freeze
  without its object (D1404), and there the original ends too.
- **Real devices.** The scripts post commands and set the cursor; they do not
  move a mouse or press a key on hardware. The pictures come from the
  runner's video adapter, not from a player's graphics card.
- **Time.** The longest runs beside the original last minutes. The two-hour
  soak and the hour of two players run the port alone.

## What P7.4 has to settle

- The live job needs two C++ builds from the tag: `Oracle.exe` with its
  libraries, and the client with its renderer. Both take their inputs from
  `outdir/`, and the session scripts in `CppSource/Oracle/` and
  `CppSource/OutpostFrontier/oracle/`. The port's own scripts and tests read
  the latter from main today; those files have to stay or to move.
- A change to `outdir/` after the tag changes both sides, except for the
  texts: the resource DLLs come from `CppSource/Resources/`, so
  `catalog_dump` fails with the first text that is changed on purpose. It
  should end with P7.3.
- A deliberate change of the port's behaviour makes a live comparison fail
  for good. The tests' lists of accepted differences are where it is
  recorded, with its row in [divergences.md](divergences.md).

## For the release

Found while writing the guide of Gate G6.7; nothing of it is due before
phase 7.

- Both programs need `VCRUNTIME140.dll`, which a PC without Visual Studio may
  not have. If the runtime is linked statically instead of shipped, the C
  library's math functions may come from another version than the one all
  comparisons ran with, so that change needs a full client-oracle run.
- `GAME_BUILD` goes up with each release. Today it is the same for every
  state of main, so a client and a server of different states join each
  other.
