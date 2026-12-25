# The game's frame times on your machine

This is for the owner of the project: ten minutes of normal play, and one
file to send. The numbers in it decide how fast the game has to be (package
P6.6, decision O65 (4)).

## What to do

You need nothing new: it works in the folder and with the tools with which
Visual Studio Code builds the game for you.

1. **Start.** Open the project in Visual Studio Code, on the branch `main`
   with its newest state. Choose *Terminal > New Terminal*, paste this line
   and press Enter:

   ```powershell
   powershell -ExecutionPolicy Bypass -File design\scripts\frame-times.ps1
   ```

   It builds a measuring game first, which takes a while the first time, and
   then starts it. It is the normal game, with your settings and your saves.
   Small columns of numbers at the top left show that it measures.
2. **Play** for about ten minutes, with the settings you always use: a base
   and its bar, a launch, a trade lane, a fight, and an asteroid field or a
   nebula if one is near.
3. **Quit** the game from its menu. The terminal then puts
   `frame-times.zip` on your desktop.
4. **Send** `frame-times.zip`.

If something is not right, the line stops with a sentence that says what to
do. It never changes your files or your branch.

**With the new nebula.** To measure the volumetric nebula as well, paste the
same line with `-Nebula` at its end:

```powershell
powershell -ExecutionPolicy Bypass -File design\scripts\frame-times.ps1 -Nebula
```

The two are compared, so play the same places in both, in the same order and
with the same settings: load the same save, fly into a nebula, look around in
it for five minutes, lightning included, then look at it from outside for two.
The file on the desktop is `frame-times-nebula.zip`; the first one stays.

**What you send:** for each picture its number, how many milliseconds each
part of the game took, and whether you were in space, in a base or in the
menu; and your graphics card, the resolution, the monitor's refresh rate and
whether the new nebula was in the game.
No names, no saves and no folders of your computer.

**Your normal game** stays as it is: start it as always. The measuring game
is in the folder `target\frame-times`, which you can delete afterwards.

## What comes out

For whoever reads the file: `cargo test -p game-app --test frame_times --
--nocapture`, with `OUTPOST_FRAME_TIMES` set to `tick_profile.jsonl` from the
zip file, prints a table with a line for each minute of play and one for all of it. The test
refuses a file that holds any other text than numbers and a script's labels.

The game shows each picture at the monitor's next refresh. The time from one
frame to the next is therefore never shorter than the monitor's interval,
16.7 ms at 60 Hz, on any machine, and a bound of 16.7 ms on it could not be
met. The table gives two times instead:

- **the interval**: how long a picture stood. It is about 16.7 ms when the
  next one was ready in time, and 33.3 ms or more when it was not, whether
  the game or the graphics card was late;
- **the work**: what the game itself computed for the frame, without the
  graphics card's part and the wait for the monitor.

Loading screens and the frame that enters a base or space are left out of
both.

**State on 2026-12-25:** no file has come from the owner's machine yet, so
nothing is measured there and the budget is a guess. The script and the table
work (tried on Windows in CI, which has no graphics card).

The budget is a proposal until it is measured, and the owner's to approve:

| What | Proposal |
| --- | --- |
| Work | 99 % of the frames under 16.7 ms |
| Pictures | 99 % in time (interval under 25 ms), none over 50 ms |
