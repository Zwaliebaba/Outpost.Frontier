# Playing together on your own server

This is for the owner of the project: an evening with at least one other
player, on a server that runs on your PC (Gate G6.7). You need what you have:
the project's folder, Visual Studio Code and the tools that build the game
for you. A second PC in the same house is enough for the gate; the internet
part is optional.

## 1. Start the server

1. Open the project in Visual Studio Code, on the branch `main` with its
   newest state. Choose *Terminal > New Terminal*, paste this line and press
   Enter:

   ```powershell
   powershell -ExecutionPolicy Bypass -File design\scripts\play-together.ps1
   ```

2. It builds the game and the server, which takes a while the first time.
   Then it asks twice, only at the first start: for the server's name, which
   the others see, and for a password. Press Enter for no password; with
   people from your house you need none.
3. Windows may ask whether `OutpostServer.exe` may use the network. Tick
   **private networks** only and choose **Allow** (Windows wants an
   administrator for this). The server listens on port 14041, protocol UDP
   (QUIC). If you chose *Cancel*, the server runs, but nobody on another PC
   reaches it, and Windows does not ask again: see *When it does not work*.
4. The server is ready when the window says
   `Server running, ready for log in.` Six lines above it that speak of
   `no msg_id_prefix information` are normal: they are the original game's.

**To stop it,** type `quit` in this window and press Enter. It saves everybody
first and says `Server stopped.` Do that before you switch the PC off or log
off; Windows then ends the server without giving it time to save.
`help` lists the other commands: `players` shows who is there, `say` talks to
all.

The PC must stay awake while others play: a sleeping PC drops them.

The server keeps its players' characters from evening to evening. Its
settings are in `OutpostServer.toml` in *Documents\My Games\OutpostFrontier*;
change them while it is stopped. The characters are in the folder
`Accts\MultiPlayer` beside it. Copy that folder as a whole if you want a
backup: the server's certificate is in it, and without it the players' games
do not know the server and their characters again.

## 2. Join from the same PC

Leave the server's window open and start the game as always. In the game:

1. Choose **MULTIPLAYER** and answer the notice with yes. The first time a
   page shows your account ID. It is your key to your characters, so write it
   down, and press **CREATE**.
2. On the servers' page press **Add server...** and type `127.0.0.1`, which
   means "this PC". Your server appears in the list; select it and press
   **CONNECT**. If it has a password, the game asks for it, each time.
3. Press **NEW CHARACTER**, type a name and press **CREATE**. Select the
   character in the list and press **LOAD CHARACTER**. You start in a base
   and launch from there.

The game remembers the server. Next time, start at **CONNECT**. To leave, use
the pause menu (F1); your character is saved then.

## 3. Join from a second PC in the house

The second PC needs the same state of the game as the server.

1. **Get the game there.** On your PC, in a second terminal (*Terminal > New
   Terminal*), paste:

   ```powershell
   powershell -ExecutionPolicy Bypass -File design\scripts\play-together.ps1 -Copy
   ```

   It makes the folder `target\play-together\OutpostFrontier`, about 900 MB.
   Copy the whole folder to the other PC, for example with a USB stick, and
   start `OutpostFrontier.exe` in it with a double click. Nothing has to be
   installed there. If Windows says that it protected the PC, choose *More
   info* and *Run anyway*: the game has no signature yet. Make the folder
   again after each update of the project.

   A PC with Visual Studio Code and the project can also build the game
   itself, from the same newest state of `main`.
2. **Join.** The server's window shows the address for the other PCs, for
   example `192.168.178.20`. Do there what section 2 says, with this address
   in the place of `127.0.0.1`. The address can be another one on another evening; the
   window always shows today's.

Both PCs have to be in the same network, by cable or in the same Wi-Fi, and
not in its guest network.

## What to know while you play

- **Your character is saved** when you land, launch, jump to another system or
  leave the game, not in between. If the server's PC or program stops without
  `quit`, everybody goes on from there.
- **Players cannot hurt each other** as the server comes. Whoever wants to
  fight sets `allow_pvp = true` in `OutpostServer.toml` and starts the server
  again.
- **When your ship is destroyed** you come back to the last base. The goods in
  your hold are lost, also for whoever destroyed you; the ship, what is
  mounted on it, ammunition, repair kits, batteries and money stay.
- **Chat:** a line as you type it goes to the players near you, `/s` before it
  sends it to everybody in the system. `/u`, to everybody on the server, works
  only for administrators, and the game does not say so; at the server's
  window `say` does the same.
- **Missiles need their target in front of them.** One fired while the mouse
  is at the edge of the screen flies straight on.

## 4. Join over the internet (not needed for the gate)

Read this first: it lets everybody on the internet knock at one program on
your PC, the game's server. Do it only with a password, for the evening, with
people you know, and undo it afterwards.

1. Stop the server. In `OutpostServer.toml` set a `password` that you use
   nowhere else, and start the server again.
2. In your router's settings, look for *port forwarding* (also *port
   sharing*). Forward **UDP port 14041** to your PC, to the address the
   server's window shows for the house. Forward nothing else.
3. Tell your friends your internet address, which the router shows (*WAN* or
   *internet* address), and the password, both by a private message. They
   type the address in **Add server...**.
4. When everybody has a character, you can set `allow_new_players = false`
   and start again: then nobody else gets in.
5. Afterwards type `quit` and remove the forwarding from the router.

With some providers this does not work, because several customers share one
address. The router then shows a WAN address that begins with `100.` or
`10.`, and only the provider can change that.

## When it does not work

| What you see | What to do |
| --- | --- |
| The server is not reachable from the second PC, but it is from the first | The firewall or the network. In Windows, open *Allow an app through Windows Firewall*, *Change settings*, and tick `OutpostServer` for *private*. Look whether your network is set to *private* (*Settings > Network & internet > Properties*); the server's window says so if it is not. Is the second PC in the guest Wi-Fi? |
| The server is grey in the list and **CONNECT** does nothing | It has not answered yet. While the list is open the game asks it again every few seconds, so a server that starts later turns up by itself. If it stays grey: does the server's window still say `ready for log in`? Is the address right? |
| Things are odd on one PC only: ships missing, wrong places | The two PCs may have different states of the game, which the game does not notice by itself. Make the copy again |
| "That account is already in use" | After a crash or a lost connection, wait 20 seconds and connect again: the server first has to notice. You go on from the last save (the last landing, launch or jump). Otherwise two games run with one account; each PC, or each Windows user, has its own |
| The certificate has changed | The game recognises a server by a certificate it made at its first start. If you deleted the server's files or play on another PC's server at the same address, take the server off the list with **Remove** and add it again. If you did neither, do not type the password, and tell us |

## If something goes wrong

Before you start the server again, paste this on its PC:

```powershell
powershell -ExecutionPolicy Bypass -File design\scripts\play-together.ps1 -Report
```

It puts `play-together.zip` on your desktop: what the server said this time
and the time before, its errors, and what the game on this PC wrote
(`FLSpew.txt`). The accounts, the certificate, the addresses and your
Windows name are taken out; the names of characters can be in it. Send us the
zip file, and what you saw and when.

On the second PC, before the game is started again, double-click `Report a
problem.cmd` in the game's folder. It makes the same file there.

Send the zip file, not the logs themselves: addresses stand in them. Never
send the files `account.toml`, `servers.toml`, `OutpostServer.toml` or
the folder `Accts`: they hold account keys, addresses, the password and the
server's own key.
