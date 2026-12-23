# The client's frame times on the owner's machine

Package P6.6 (decision O65 (4)) sets a budget for the time a frame may take.
It is the owner's to approve, on numbers from the owner's machine. The way to
them is ten minutes of normal play with a build that writes each frame's
time down (P6.5).

## What to do

1. Build it, from a checkout of `main`:

   ```powershell
   cargo build --locked --release -p outpost-frontier --features tick-profile
   ```

   It is the normal game, and it is installed and started as the normal one.
2. Play for about ten minutes at your usual options: a base with its bar, a
   launch, a trade lane, a fight, and an asteroid field or a nebula if one is
   near. Nothing special needs doing for the measurement.
3. Quit the game. The numbers are in
   `Documents\My Games\OutpostFrontier\tick_profile.jsonl`.
4. Send that file, and say which graphics card and which screen resolution
   you played with. The file holds a line of numbers for each frame, no name
   and no path.

## What comes out

`cargo test -p game-app --test frame_times -- --nocapture`, with
`OUTPOST_FRAME_TIMES` set to the file, prints a table with a line for each
minute of play: how long the frames took (half of them, 95 and 99 of 100, the
longest), how many took more than a sixtieth of a second and more than a
twentieth, and which parts of the game took the time. Loading screens are
left out. The test refuses a file that holds any other text than numbers and
a script's labels.
