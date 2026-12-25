# Outpost:Frontier

Outpost:Frontier is a Windows x64 game workspace using Rust 2024. It builds
two executables: `OutpostFrontier.exe`, the game, which hosts single player
itself, and `OutpostServer.exe`, the dedicated server for playing with
others. To run a server for an evening, follow
[design/play-together.md](design/play-together.md).

## Build on Windows

Install Rust with rustup and the x64 MSVC build tools and Windows SDK. The
workspace selects stable Rust and `x86_64-pc-windows-msvc`. See the
[Rust Windows MSVC target documentation](https://doc.rust-lang.org/rustc/platform-support/windows-msvc.html).

```powershell
cargo build --locked --release --workspace --bins
.\target\x86_64-pc-windows-msvc\release\OutpostFrontier.exe
.\target\x86_64-pc-windows-msvc\release\OutpostServer.exe
```

The game runs in `outdir`, where its data is, with the text catalogs beside the
executable (`cargo xtask catalog --out <folder of the executable>`); the entries
in `.vscode` do both.

`OutpostFrontier.exe` is a window program, as the original is. It opens no
console, and what it prints may not show in the terminal that started it, with
`cargo run` and the Visual Studio Code entries too. Its messages, a panic's among
them, are in `Documents\My Games\OutpostFrontier\FLSpew.txt`, and an error that
ends the game is shown in a box. To keep the printed lines, redirect them:
`Start-Process -RedirectStandardOutput out.txt ...`. `OutpostServer.exe` is a
console program.

## Workspace

| Package | Responsibility |
| --- | --- |
| `outpost-frontier` | Builds `OutpostFrontier.exe` and enters GameApp. |
| `outpost-server` | Builds `OutpostServer.exe` and enters GameLogic. |
| `game-app` | GameApp handles client game flow and presentation. |
| `game-logic` | GameLogic handles authoritative game rules and state. |
| `game-sim` | GameSim holds the simulation that client and server share. |
| `neuron-core` | NeuronCore provides shared engine facilities. |
| `neuron-client` | NeuronClient provides the client engine. |
| `neuron-server` | NeuronServer provides the server engine. |
| `lua32-compiler` | Compiles the Lua 3.2 subset of the scene scripts, for `xtask` and tests. |
| `xtask` | Workspace tooling, run as `cargo xtask`. |

```text
OutpostFrontier.exe ─┬─> GameApp ───> NeuronClient ─┐
                     │      └──> GameSim ───────────┤
                     │             ^                ├─> NeuronCore
                     └─> GameLogic ┴─> NeuronServer ┘
OutpostServer.exe ─────> GameLogic
```

The executable links GameLogic to host the server in-process for single
player. `cargo xtask check-policy` rejects any edge outside this graph.
`lua32-compiler` stands beside it: only `xtask` and NeuronClient's tests use
it.

`cargo xtask` offers `check-policy` (crate graph, legacy APIs, unsafe
placement, comparisons no workflow runs), `check-imports` (the libraries the
release executables import), `ini` (list INI files through the ported
reader), `catalog` (build the text catalogs from `outdir/data/text/`),
`shaders` (compile the renderer's shaders) and `thn-decompile` (a scene
script as text).

## Migration from C++

`CppSource/` holds the C++ code base being migrated. The plan, decisions and
per-library status are in [design/](design/README.md). Single player and
playing with others both run in the port; the work is in Phase 6 of 7 and
paused by the owner since 2026-12-25. To build the C++ as
the reference, follow [design/reference-build.md](design/reference-build.md).

The [port map](design/port-map.md) assigns the C++ subsystems to their Rust
owners. See [AGENTS.md](AGENTS.md) for naming, dependency boundaries, and
the checks run by [CI](.github/workflows/build.yml).
