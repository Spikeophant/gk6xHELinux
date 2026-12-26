# Handoff, 2026-12-24

Read AGENTS.md first (rules), then PROTOCOL.md. Live writes need a yes for each run, and hands off that board.

## State
- GK68: feature complete and working. Macros are parked, the board ignored them.
- IF68 (36B0:30EE, QMK/VIA): the CLI reads everything. The window changes
  lighting, keys and the knob, with backup, full read back and undo
  (`gui/src/via.rs`, `writer::run_via`, `live_via::set` and `restore`). The owner
  used it live on 2026-12-24 and reports it works.
- `gk68 if68-test --write` passed live on 2026-12-24: 07 (lighting), 05 (key)
  and 15 (knob) changed and were put back. 09 (store lighting) was accepted,
  but it stored unchanged values, but only stored unchanged values. New
  lighting set in the window then survived a replug, so 09 does store.
- Tests: 145 library, 37 GUI, 9 notify, all passing.

- Semitek GK64 (1ea7:0907): `gk68 semitek-identity` passed live on 2026-12-25: model
  656801801, firmware 90206410, version 1.05. `semitek-light-test --write` was accepted by the keyboard on
  2026-12-25, 10.8 pictures per second. The owner saw only Escape lit, and the
  old reactive lighting came back. Keys type as usual meanwhile. Changing one key
  runs at 56 pictures per second. `semitek-map --write` found the lights of
  all keys (src/semitek/keys.rs). `semitek-theme FILE --write` shows a theme for 20 s and
  ran on 2026-12-25. `gk68-notify lights` (gk68-lights.service)
  keeps a theme on. Live on 2026-12-25: it stepped aside for semitek-identity and stopped
  cleanly. Not tried: replug, sleep, typing while it starts, hours of running. It also ripples for each
  message, with Escape green until dismissed (seen live on 2026-12-25). While it runs the keyboard is
  on the driver layer, so keys stored on layer 3 do not work. `--keys LAYER_FILE`
  loads keys and Fn combos there (16 01, 16 02), which works (the owner, 2026-12-25). Macros
  there are played by gk68-notify (18 01, 15 02), which works (the owner, 2026-12-25). `--music` shows a
  spectrum of the sound output (notify/src/music.rs), which works (the owner, 2026-12-25). The lights go
  back to the saved ones since they are turned off first.
  68s with the same protocol can follow.

- GK64 storage: `semitek-save FILE --write` stored CyberPastel on layer 3 on 2026-12-25 and
  the keyboard confirmed all blocks. It looks right and survives a replug. The key
  numbers are known. `semitek-keys KEY=ACTION... --write` stored
  Caps Lock as Escape on layer 3, and it works.
  `semitek-fn KEY=ACTION... --write` does Fn combos there, and it works.
  `semitek-layer FILE --write` does keys, Fn and macros together, and all of it works
  (the owner, 2026-12-25). See
  layers/gk64-example.json.
- GK64 in the window (gui/src/gk64.rs): layer 3 and the key counters. No new opcodes. Apply,
  the phrase and Undo work (the owner, 2026-12-25). src/semitek/layer.rs remembers what was stored, for all front ends. It forgets
  before the first erase, and stays empty if undoing fails too. It does not tell two GK64s
  apart, and does not notice changes by other software. Next: the 40% and the Keychron over VIA.
- Keychron K6 with white lights (05ac:024f, SN32F260): stock firmware 1.08 has no setup protocol
  that we found. SonixQMK with VIA was built on 2026-12-25 and fits, see PROTOCOL.md. The file,
  its keymap and the container recipe are in ~/.local/state/gk68/k6-qmk. It has not run on
  any keyboard. The flasher is built there too. The board's checksum
  matches our stock file with default settings (9122, live on 2026-12-25). The owner
  tried k6-full.bin on 2026-12-25: the tool stopped at CS1 to CS0, before writing any firmware.
  After a replug the board is not on USB and shows a red light, so stock was probably erased.
  Next: find the boot pin with a resistor (see PROTOCOL.md), then sonixflasher -v 0c45/7010 -i,
  and with CS0 flash k6-full.bin with -k and without -r. Only the owner flashes.
- Keyhive UT47.2 (a103:0472, QMK/VIA, src/ut472.rs): `ut472-read` works live since 2026-12-25.
  VIA 9, stock keys. Its special keys are numbered as in QMK 0.13 to 0.17 with VIA_ENABLE, see
  `modern` in src/via.rs. The owner ran `ut472-test --write` three times on 2026-12-25: the
  light changed, and all backups and a read afterwards are the same. The window shows and changes
  it too (Keyboard::Ut472, gui/src/via.rs serves both VIA keyboards).
  The owner used it live that day: a read shows L Ctrl where the bootloader key was, and new
  lighting. Not confirmed: that the lighting survives a replug. Right layer key + left Ctrl is its bootloader.

## Ideas from the owner, 2026-12-25
One service for every board that has something to show: the IF68 page as now, live
lighting on the GK64, for example with music. The GK68 cannot do live lighting: it ignored
0f on 2026-12-25, and the vendor's own check says it is not supported, see PROTOCOL.md.
Instead `gk68-notify alert APP...` turns it green for a message and then puts the stored
effect (07) back. The owner tested it live on 2026-12-25 and it works.
`gk68-notify alert-test --write` shows it for 5 s. Every program of ours now takes turns on the GK68 through gk68.lock.

## Next
1. The owner tries the Set screen clock button. The command `if68-clock --write`
   passed live on 2026-12-24 and the screen showed the right time.
2. Faster messages. `gk68-notify` works live. The owner keeps the screen on the clock:
   an upload shows a download page there, then the clock comes back, and the message
   is seen only on the picture page (Fn+O). No request to switch pages is known.
   The keycodes Screen picture and Screen home can go on one key each.

3. Live content on the GIF page, see "Found on the web" below.

Parked by the owner on 2026-12-24, do not start: the app rename (the owner is thinking of a
name, and does not want KeebPastel). The login service is installed after it, under the
new name. Then an RPM.

Later: Keychrons over VIA, older GK68s, multicolor effects.

## Setup on another machine
- Install `70-if68.rules` and the GK68 rule from this repo in
  `/etc/udev/rules.d/`, run `sudo udevadm control --reload`, replug the boards.
- `cargo test --workspace --locked`, then `cargo build --workspace --locked`.
- Not in git, copy by hand if wanted: `backups/` (vendor tools, manual,
  captures) and `~/.local/state/gk68/` (saved settings for undo). Keep private.

## IF68 screen, from Yunzii's web tool
`aa e2`, `aa e0`, `10`, `17` and `11` worked live, see PROTOCOL.md. The rest
was never tried.

The tool repeats `aa e0` every 400 ms until the screen is there, and has no
request to close it. Replies come without a report id, so reply indexes count
from the first data byte.

Over the keyboard's raw HID: `aa e2` asks the screen mode (reply byte 8 == 1 is
open), `aa e0` opens it, `aa e3` with [6]=1 [9]=n sets the GIF count.

The screen is then its own USB HID device: usage 00FF:1, 64-byte reports, report
id 0. It is 1919:1919 and was gone again minutes later, so use it at once.
Request indexes below count the leading report id, so [1]=aa.
- `10` begin, `11` end, `1c` connection (reply [9]: 0 BT, 1 2.4G, 2 USB).
- `12` [6]=56 size: reply [20..21] width, [22..23] height, both LE, [25] screens.
- Clock: `10`, then `17` [6]=56 with one digit per byte from [9]: year 4, month 2,
  weekday 1 (Sunday 0), day 2, hour 2, minute 2, second 2, then `11`.
- GIFs: `14` [6]=56. `15` [6]=56 [9]=0 [10]=count [11]=total 64K blocks, and per
  file from [12]: block offset, 0, size LE24. Two more `15` pages of zeros
  ([3]=56 [6]=56, then [3]=112 [6]=16). `16` [6]=56. Erase `18` [6]=1 [9]=blocks,
  wait 500 ms per block. Data `19`, address LE24 at [3..5], length at [6], up to
  56 bytes from [9], each file on a 64K boundary. `1a`, set the clock, `11`.
- Pictures: `1b` [6]=56, erase `1d`, data `1e`, laid out as above. `1a`, set the
  clock, `11`. Not QGIF: four zero bytes, then RGB565, high byte first. The tool
  may turn them first, by a value in device-profiles.json on yunzii.vip, which did
  not resolve on 2026-12-24. The IF68 needs no turning. Fn+O shows the pictures.
- The tool also sends the number of files with `aa e3`. We do not.
- GIF files are QGIF, made by a wasm encoder in the web tool. 2 GIF slots, 5
  picture slots. There is no known way to back them up.
- The owner accepts the risk of screen experiments. Never its firmware or boot keys.

## Found on the web, 2026-12-24. Other boards, not tried on the IF68
RDMCTMZT makes the board, and its screen is in several Epomaker boards too.
- https://github.com/wyattades/keyscreen (QK108): PROTOCOL.md and LOG.md. No license,
  so use the facts and do not copy its code. https://github.com/guysoft/rt82display (RT82)
  and https://github.com/rdmctmzt/keyboard-docs (the maker's own docs).
- The screen leaves USB after about 4 s without a command. `1c` keeps it.
- Up to 4 or more data reports in flight: about 55 KB/s instead of 18.
- `18` ignores its count and erases all blocks of the slot table. If `1d` does the
  same, that is why other pictures turned white.
- GIF page: changing the slot table between `10` and `11`, then `1a`, swaps what plays
  in 140 ms without a download page. Frames added to a playing file show in 0.4 s.
- QGIF is documented there: 4x4 tiles of 8 bytes, two RGB565 colors and 2-bit indices.
- It freezes on: `18` outside a session, `14` at an address other than 0, an erase of
  more than about 5 s, two programs at once, many `1b` to `1a` in a row (every 2.5 s).
  On the QK108 also `19` inside `1b`. Cure: unplug USB and switch the battery off for
  10 s.
- Chips: the RT82 keyboard has an Eastsoft ES32 (FS026). The screen chip is not
  known. Its bootloader is a700:0002 "X-Loader", with no public tool or protocol,
  and no known way to read the firmware out over USB.

## Live content, first step
`gk68 if68-live-test --write` passed live on 2026-12-24. It uses the order of Yunzii's tool for
the IF68, which has no `1b` for GIFs, then sends the frames 1 s ahead while they play.
It counted cleanly, with every frame at least 818 ms early. Next is a page that keeps running:
switching between files without a download page (`10`, list, `11`, `1a`, seen on the
QK108 only), then clock, load and messages on it.

`gk68 if68-switch-test --write` passed live on 2026-12-24: two pages, 7 switches 2 s apart, each
`10`, list, `11`, `1a`, then the list is read back with `14`. It went
1 2 1 2 1 2 1 2 with nothing in between, 183 ms at most, and with the right colors.
Only during the upload at the start did garbage show. Now
erasing used blocks between `10` and `11` is the last unknown for a page that keeps running.

`gk68 if68-erase-test --write` passed live on 2026-12-24: page 1 is replaced 3 times while page 2
shows, with `10`, a list that covers only block 0, `18`, `11`, then `19`. It went
1 2 3 2 4 2 5 and the 2 stayed whole. Garbage shows only during the first upload, which
the owner likes. Next is the page that keeps running, with clock, load and messages.

`gk68-notify page` ran live on 2026-12-24 and the owner loves it (src/screen/live/stream.rs,
notify/src/page.rs). 2 frames
per second, 5 ahead, so about 2.5 s behind. Blocks 0 to 5 play, 6 to 17 take a still copy
each time those are full, about every 2 minutes. Not reported yet: whether the change of
blocks every 2 minutes is clean, whether it steps aside for the window, the still copy after
Ctrl+C, and running for hours, which has erases of up to 17 blocks in steps of 5. Then the
service can run `page` instead of `watch`. Programs that wait for the IF68 hold a lock on
if68.want, which makes the page step aside.

Notifications on the page go away when dismissed (NotificationClosed with reason 2 or 3) or
after 15 minutes. COSMIC sent no signal when a popup of 2 s went away by itself, seen with
made-up messages on 2026-12-24. The owner says it works great.

The owner saw the page and white in turns for minutes, 2026-12-24. Two pages were running, one
from before, and each made the other step aside. Now `page` and `watch` refuse to start while
one of them runs (if68.page). A single page ran for more than 30 minutes without trouble.
Every start flashed, since the erase in 4 steps has nothing safe to show. A start now keeps
the still copy of the last time on the screen (it knows it by the list) and erases below it.
Only the first start, or one after other GIFs or many restarts, still flashes. The owner says it works great.
The service now runs `page`. Those of Claude Code
and Codex show up already. The owner considers the IF68 done for now.
