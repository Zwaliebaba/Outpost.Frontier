# The game's frame times on your machine

This is for the owner of the project: ten minutes of normal play, and one
file to send. The numbers in it decide how fast the game has to be (package
P6.6, decision O65 (4)).

## What to do

You need nothing new: it works in the folder and with the tools with which
Visual Studio Code builds the game for you. What is measured is a build of
its own, which the first line makes and starts.

1. **Start.** Open the project in Visual Studio Code, on `main`, choose
   *Terminal > New Terminal*, paste this line and press Enter. The first
   time it builds for a while, then the game starts.

   ```powershell
   git pull; if ($?) { cargo build --locked --release -p outpost-frontier --features tick-profile }; if ($?) { cargo xtask catalog --out target\x86_64-pc-windows-msvc\release }; if ($?) { Start-Process -FilePath "$PWD\target\x86_64-pc-windows-msvc\release\OutpostFrontier.exe" -WorkingDirectory "$PWD\outdir" }
   ```

   It is the normal game, with your settings and your saves. Small columns
   of numbers at the top left show that it measures. If you see none, stop
   and tell us what the terminal says.
2. **Play** for about ten minutes, with the settings you always use: a base
   and its bar, a launch, a trade lane, a fight, and an asteroid field or a
   nebula if one is near.
3. **Quit** the game from its menu. Do not start it again before the next
   step, as each start begins the file anew.
4. **Pack the file.** Paste this line into the same terminal. It puts
   `frame-times.zip` on your desktop.

   ```powershell
   Compress-Archive -Force -Path "$([Environment]::GetFolderPath('MyDocuments'))\My Games\OutpostFrontier\tick_profile.jsonl" -DestinationPath "$([Environment]::GetFolderPath('Desktop'))\frame-times.zip"
   ```

5. **Send** `frame-times.zip`, and say which graphics card you have, which
   resolution you played in, and how often your monitor shows a picture
   (60 Hz, 144 Hz; Windows: *Settings > System > Display > Advanced
   display*).

The file holds a line of numbers for each picture, no name and no path. The
next time you start the game from Visual Studio Code, it is the normal build
again.

## What comes out

For whoever reads the file: `cargo test -p game-app --test frame_times --
--nocapture`, with `OUTPOST_FRAME_TIMES` set to the unpacked file, prints a
table with a line for each minute of play and one for all of it. The test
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

The budget is a proposal until it is measured, and the owner's to approve:

| What | Proposal |
| --- | --- |
| Work | 99 % of the frames under 16.7 ms |
| Pictures | 99 % in time (interval under 25 ms), none over 50 ms |
