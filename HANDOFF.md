# Handoff, 2026-12-24

Read AGENTS.md first (rules), then PROTOCOL.md. The owner runs all live writes.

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
- Tests: 140 library, 36 GUI, all passing.

## Next
1. The owner installs the new `70-if68.rules`, runs `gk68 if68-clock --write`
   (`src/screen.rs`) and shares what it prints and what the screen shows.
2. A clock button in the window, then pictures and GIFs.
3. Update PROTOCOL.md with the VIA writes and the screen notes below.
4. App rename. KeebPastel was suggested, the owner has not picked.

Later: Keychrons over VIA, older GK68s, multicolor effects.

## Setup on another machine
- Install `70-if68.rules` and the GK68 rule from this repo in
  `/etc/udev/rules.d/`, run `sudo udevadm control --reload`, replug the boards.
- `cargo test --workspace --locked`, then `cargo build --workspace --locked`.
- Not in git, copy by hand if wanted: `backups/` (vendor tools, manual,
  captures) and `~/.local/state/gk68/` (saved settings for undo). Keep private.

## IF68 screen, from Yunzii's web tool
Only `aa e2` and `aa e0` were tried live, see PROTOCOL.md.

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
  clock, `11`.
- Files are QGIF, made by a wasm encoder in the web tool. We need our own encoder
  or theirs. 2 GIF slots, 5 picture slots. Uploading erases what is there, and no
  way to back it up is known.
- The owner accepts the risk of screen experiments. Never its firmware or boot keys.
