<img src="assets/icon-256.png" alt="" width="96" align="right">

# RocketPing

Live server location, ping and controller overlay for Rocket League on Windows (unofficial).

```
18.157.48.212:9006   ~830 km
Frankfurt, Hesse, Germany
20 ms   avg 20   jitter 0.6   loss 0%
```

<!-- Screenshot: save it as docs/screenshot.png, then remove the comment marks around the next line.
![RocketPing overlay in a match](docs/screenshot.png)
-->

- Shows which server you play on, where it is, how far away, and your live ping, jitter
  and packet loss.
- Finds the match server by watching your own network traffic, no setup needed.
- Can stay visible, or show only while you hold the scoreboard key or button.
- Optional controller overlay: an Xbox, PS4 or PS5 controller that shows what you press and
  what it does (Boost, Jump, ...).
- Light: about 6 MB of memory and almost no CPU. It runs at low priority, so the game
  always goes first. The controller overlay adds a few MB and, while you move the sticks, up
  to about 6% of one CPU core.
- In-game settings menu, one exe, nothing to install.

RocketPing is a hobby project. It is not made, approved or supported by Psyonix or Epic
Games. Rocket League is a trademark of its owner.

## Quick start

You need 64-bit Windows 11 or Windows 10. There is nothing to install, `rocketping.exe` is
the whole program.

1. Download `rocketping.exe` from the [latest release](https://github.com/aronkv/rocketping/releases/latest)
   and put it in a folder of its own.
2. In Rocket League, set **Settings > Video > Display Mode** to **Borderless** (Windowed
   works too). In Fullscreen the overlay may not be visible.
3. With Rocket League running, double-click `rocketping.exe` and click **Yes** when Windows
   asks for administrator rights. They are needed for `pktmon`, the packet monitor built
   into Windows.
4. Join an online match. The server shows up within a few seconds.

There is no program window, only an icon next to the clock (maybe behind the **^** arrow).
Right-click it for Settings, Show/Hide and Quit. RocketPing closes by itself when you close
Rocket League.

| Key | Does |
|-----|------|
| F6  | settings menu (arrow keys, Enter, Esc, or the mouse when the game shows its cursor) |
| F7  | hide / show the overlays |
| F9  | move mode: drag the overlays, press F9 again to lock them |
| F10 | quit |

The keys work only while Rocket League is in front and can be changed in the menu. While
the menu is open, the arrow keys, Enter and Esc go to the menu, not to the game.

**Show overlay: While scoreboard held** shows it only while you hold the scoreboard key or
button. It starts with the game's default bindings (Tab / LB). If you use others, set
"Scoreboard binding" to Manual. For the supported controllers see below.

## Controller overlay

![Xbox, PS4 and PS5 controller with pressed buttons](docs/controllers.png)

Press F6 and set **Show controller** to Xbox, PS4 or PS5. This only chooses the drawing: any
of the supported controllers works with any of the three. Size, opacity and the texts can be
changed in the same menu, and so can the color: ready-made ones (white, black, red, ...) or
**Custom**, mixed from red, green and blue.

- **Position:** bottom left at first. Press F9, drag it, press F9 again.
- **Binds:** there are texts for driving and the camera; other buttons (scoreboard, chat, ...)
  only light up. They start with the game's default bindings. If you changed yours in the
  game, open **Controller binds...** in the menu and set them there too. The game stores them
  encrypted, so RocketPing cannot read them. For texts of your own, edit
  `[controller_binds]` in `%APPDATA%\RocketPing\config.toml` while RocketPing is closed.
- **Controllers:** Xbox and Xbox-compatible ones, DualShock 4 and DualSense (USB or
  Bluetooth). PlayStation support follows the known data formats but has not been tested with
  a real controller yet. Others need a tool that makes them look like an Xbox controller.

## Easy Anti-Cheat

Rocket League needs Easy Anti-Cheat for online play on PC. RocketPing is only a separate
window above the game. It does not inject anything, read or change the game's memory, hook
into it or send input to it.

We know of no official statement on whether such external overlays are allowed, so there is
no guarantee. Use it at your own risk.

## Windows warns about the file

The exe is not signed (a certificate costs money), so warnings are expected:

- **SmartScreen, "Windows protected your PC"**: click *More info*, then *Run anyway*.
- **"Unknown publisher"** in the administrator prompt: same reason.
- **Antivirus**: a small unsigned program that captures packets can look suspicious. Do not
  turn your antivirus off for it.

Check that you have the original file: this command must print the hash from
`SHA256SUMS.txt` on the release page.

```powershell
(Get-FileHash .\rocketping.exe).Hash.ToLower()
```

With the [GitHub CLI](https://cli.github.com) you can also check that GitHub built it from
this source code: `gh attestation verify rocketping.exe --repo aronkv/rocketping`

## If something does not work

- **No overlay:** use Borderless, press F7, and check that you are in an online match.
- **"Already used by another program":** choose another key in the settings menu.
- **Windows 10 older than version 2004:** not tested; its `pktmon` may lack commands that
  RocketPing uses.
- **Anything else:** quit RocketPing, open a terminal in its folder, run
  `.\rocketping.exe --debug`, repeat the problem, then send `rocketping-debug.log` (next to the
  exe). It contains server addresses and your approximate location, so do not post it
  publicly.
- **After a crash:** the capture may still be running. Starting RocketPing again cleans it up,
  or run `pktmon stop` as administrator.

To remove RocketPing, quit it and delete the exe and the folders `%APPDATA%\RocketPing`
(settings) and `%LOCALAPPDATA%\RocketPing` (place name cache).

## Options

```
rocketping.exe            overlay
rocketping.exe --tui      text panel in its own console window
rocketping.exe --verify   show the evidence that the measurement is right, then exit
rocketping.exe --debug    overlay, plus a console window and a log file
rocketping.exe --help     all options
```

## Good to know

- The ping is an ICMP echo to the game server. The game measures its own ping over
  UDP, so the in-game number can differ by a few ms.
- Location is the data-centre city of the server (from its AWS hostname and an IP
  geolocation lookup), not an exact address. The distance is a straight line between
  two approximate points.

## Privacy: what is sent where

- **ip-api.com** (plain HTTP): the game server's IP, to look up its city and
  provider. If no manual or Windows location is available, also one request
  without an IP, which tells the service your public IP (it returns your
  approximate city).
- **OpenStreetMap Nominatim** (`nominatim.openstreetmap.org`, HTTPS): when your
  position comes from the Windows location service or from `--my-lat/--my-lon`
  without `--my-label`, your coordinates **rounded to 2 decimals (about 1 km, city
  level)** are sent once to get the place name for the distance row. The result is
  cached in `%LOCALAPPDATA%\RocketPing\places.json`, so the same place is never looked
  up again. Use `--my-label` (with `--my-lat/--my-lon`) or `--no-windows-location`
  to avoid this request. Usage policy:
  https://operations.osmfoundation.org/policies/nominatim/
- **The game server**: one small ping per second while you are in a match. Its name is also
  looked up through your normal DNS server.
- Nothing is sent to the author of RocketPing.
- Your local/private IP and MAC addresses are never shown or logged. The `--debug`
  log masks all addresses in its capture sample.

Place names © OpenStreetMap contributors, available under the
[Open Database License](https://www.openstreetmap.org/copyright).

## Build it yourself

Needs Rust (MSVC toolchain) and the Windows SDK. `cargo build --release` makes
`target\release\rocketping.exe`. Development builds (`cargo run`) keep the normal console and
do not ask for administrator rights, so start them from an administrator terminal.

## License

[GPL-3.0-or-later](LICENSE): you may use, change and share RocketPing. If you share a changed
version, you must share its source code under the same license. There is no warranty.
