## Summary

What the first base tour (run 51691476535) showed: one fault of the port, and a driver on the runner that computes spot lights by a formula of its own.

- **PT309**: a ship standing in a room took the room's ambient light. In the original it never does.
- **Base tour**: the C++ client now runs with Direct3D's software vertex pipeline, so that the tour compares the game's light and not the runner's driver (D1732).

## Where to see PT309

Twelve of the game's 461 rooms have both a ship and an ambient light. The ship was too bright there, in a talk as well:

| Base | Room | Ambient light |
| --- | --- | --- |
| Planet Breakwater | both landing pads, own ship and the one for sale | 168, 160, 168 |
| Planet Sprague | bar | 168, 168, 168 |
| Planet Sprague | both landing pads | 71, 71, 120 |
| California Minor | landing pad, own ship and the one for sale | 71, 71, 120 |
| Mining Station Glorious | deck | 192, 192, 192 |
| Alcatraz Depot | ship dealer | 117, 155, 164 |
| Mactan Base | ship dealer | 117, 155, 164 |
| Planet Toledo | equipment room | 117, 155, 164 |
| Battleship Osiris | its room | 255, 255, 255 |
| Planet Whiteharbor | equipment room (hardly visible) | 15, 15, 15 |

## Changes

- `room_runtime::load_ship_model`, `LocationHost::apply_room_changes`: `FObjectShip::IsVisible` and `FDealerShipObject::IsVisible` answer false always, so `ApplyObjectLighting` gives them a black ambient, whatever flags a script sets. Test: `a_rooms_ship_takes_no_ambient_light`, which fails without the fix.
- `client-oracle.yml`, job `tour`: `SOFTWARE_VERTEXPROCESSING` for the base tour's C++ client; its cache key goes to v3 and a base has 240 seconds instead of 180. The sky tour and its cache stay as they are.
- D1732's row: the runner draws black what a spot light with equal inner and outer cones (theta = phi, a division by zero) shines on. Every black scene of the tour has such a light in its script.
- `reference-build.md`: `engineinst` has no rows in the port for a ship's mounted equipment and the characters' accessories. Both are loaded.

## Decisions

None.

## Divergences

D1732 amended. It still waits for the owner's decision.

## Shots and records expected to change

- Base tour: `roomobjlight` of ep01_01's equipment room equal in every row. The pictures that differed by the spot lights should come within the limit.
- In the other runs: only pictures of a ship in one of the rooms above, if a run shows one. Mission 1's landing on Planet Breakwater is such a place.

## Testing

@SUITE@

Not tested here: the C++ client with the software pipeline in the tour. It ran so once in r1 (run 51436662163).

## Open items

- The tour's verdicts stay `reported` until the next run is read.
- fr02_01's bar, or01_01's city and bar, dm01_01's trader and ve04_01's equipment room are looked at again after that run.



---

- [x] `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo test --locked --workspace --all-targets` pass (Linux host)
- [x] `cargo xtask check-policy` passes
- [ ] `cargo deny check` was not run locally (no dependency changes)
- [x] Committed vectors were not rewritten to make a failing comparison pass; no dumps or vectors made from `outdir/` are committed
- [x] Ledger rows, the port map, `design/README.md` progress and `AGENTS.md` are updated where the change affects them

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01HfJX44X8Huka7WGbKHPGY1
