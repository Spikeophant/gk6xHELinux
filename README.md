# GK68

Linux tools for inspecting and configuring the wired Skyloong GK68 (model
2967, USB version `0x0405`). The Rust library owns all keyboard I/O; `gk68`
is the CLI and `gk68-gui` is an optional window. `gk68.py` is an independent
Python/hidapi reference for the original, smaller capture.

The project is specific to this model and firmware. Read [PROTOCOL.md](PROTOCOL.md)
before changing transport code or interpreting captured fields. It records
what comes from the vendor driver and what has been observed on hardware.

## Build

Requirements: Rust 1.89+, Fedora's `libhidapi-hidraw.so.0`, and a wired GK68
for live commands.

```fish
cargo build --locked
cargo run -p gk68-gui
```

Install `70-gk68.rules` (or `70-if68.rules` for the Yunzii IF68) and reconnect the keyboard if you need USB access:

```fish
sudo install -m 0644 70-gk68.rules /etc/udev/rules.d/70-gk68.rules
sudo udevadm control --reload-rules
```

## Offline snapshots

Captures are sensitive. Keep them private and out of git. Snapshot files are
partial: some device state, including calibration and dynamic lighting, is not
covered. Equal reads do not prove that a value can be restored.

```fish
mkdir -p -m 700 backups
target/debug/gk68 scan
target/debug/gk68 identity
target/debug/gk68 snapshot backups/next.json
target/debug/gk68 decode backups/next.json
target/debug/gk68 decode backups/next.json --all
target/debug/gk68 diff backups/before.json backups/after.json
```

`decode` summarizes differences from vendor defaults; `--all` includes
unchanged mapped positions and more detail. Macro contents are never printed.
`diff` validates both snapshots and identifies changed macro slots without
showing their data. Both the original unversioned capture and schema 2 are
supported.

Preview changes without connecting to the keyboard:

```fish
target/debug/gk68 rgb backups/next.json --mode steady --color 7850DC --brightness 3
target/debug/gk68 keymap backups/next.json caps=esc
target/debug/gk68 theme themes/cyberpastel.json
```

`rgb` previews main lighting. `keymap` previews key assignments. `theme`
previews a per-key theme for picture slot 4 (or `--slot 0-4`). Preview
commands send nothing.

## Live commands

Close other keyboard configurators before live operations. Setters save a
recovery file under `~/.local/state/gk68` and print a restore command. Keep
the keyboard connected and the process running through any verification or
typed-confirmation prompt.

| Task | Command |
| --- | --- |
| Set main lighting | `gk68 rgb-set --mode steady --color 7850DC --brightness 3` |
| Restore lighting | `gk68 rgb-restore FILE` |
| Apply a per-key theme | `gk68 theme-set themes/cyberpastel.json` |
| Restore picture slot 4 | `gk68 theme-restore FILE` |
| Change keys on the active profile | `gk68 key-set caps=esc` |
| Change Windows Fn combos | `gk68 fn-set up=pageup` |
| Change Mac Fn combos | `gk68 fn-set --mac up=pageup` |
| Switch profile | `gk68 profile-set 2` |
| Restore keymaps | `gk68 key-restore FILE` or `gk68 fn-restore FILE` |
| Set switch types | `gk68 switch-all mechanical` or `gk68 switch-all magnetic` |
| Set debounce | `gk68 debounce-set 5` |
| Set an option | `gk68 option-set polling 4000` |
| Restore settings | `gk68 debounce-restore FILE` or `gk68 option-restore FILE` |

For supported option names and values, see the Settings section in the GUI or
`src/live_options.rs`. `key-set` changes the active profile; Enter and Fn
are fixed. Fn combos, lighting and settings are shared by all four profiles.
`fn-set` selects the Windows map by default and the Mac map with `--mac`.
Key changes that could interrupt typing ask you to type a phrase to keep them;
otherwise they undo automatically.

The window offers key, Fn, lighting, theme, and settings controls:

```fish
cargo run -p gk68-gui
```

## Diagnostics and write checks

`chatter` reports fast repeated key presses while you type. It does not save
typed text and needs access to Linux input events; do not type passwords while
it runs.

```fish
target/debug/gk68 chatter 120
```

The following commands write temporary values and restore them. Run only when
you understand the indicated test and its limits:

```fish
target/debug/gk68 fn-test --write
target/debug/gk68 option-test --write
target/debug/gk68 macro-test --write
target/debug/gk68 profile-test --write
target/debug/gk68 rgb-test backups/rgb-original.json --write
```

`profile-test` switches to profile 2 and back. If it is interrupted, run
`profile-home` to return to profile 1. `option-test` checks the four option
setters. `macro-test` uses an unused
macro slot and one test key in the Mac Fn map. `rgb-test` requires lighting to be on; do not loop it. For a
one-key theme or RGB effect sweep, `rgb-paint cyberpastel --write` changes the
saved color for all color-capable effects. It can back up only the currently
shown effect, so ask the owner before using it. The `switch-set` command is
retired; use `switch-all`.

## Yunzii IF68

The IF68 button in the window shows and changes the keys, knob and lighting of a
wired Yunzii IF68 over VIA. Every change is saved first, read back in full, and
undone if anything is off. Changes to the Windows or Mac keys also need a typed
phrase. Undo puts back the keys, knob and lighting together. Enter and Fn stay
as they are. Close VIA in the browser first.

`gk68 if68-read` only reads. `gk68 if68-test --write` makes three small changes
and undoes them. `gk68 if68-restore FILE` puts a backup back.

`gk68 if68-screen-open --write` asks the keyboard to connect its screen over USB
and lists what appears. It uploads nothing. Yunzii's tool has no way to close
it again.

`gk68 if68-clock --write` opens the screen and sets its clock to the local time
of this computer. The window has a button for it. Both need the second line of `70-if68.rules`.

`gk68 if68-picture-test --write` replaces the first picture on the screen with a
test picture. The other pictures may turn white. None of them can be saved.

`gk68 if68-live-test --write` replaces all GIFs on the screen with a counter from 1 to
20, most of which is sent while it plays. Press Fn+P first to see it. The GIFs cannot
be saved. If the screen hangs, unplug USB and switch the battery off for 10 seconds.

`gk68 if68-switch-test --write` puts two still pages there, 1 and 2, and switches between
them. `gk68 if68-erase-test --write` replaces one page while the other is showing. Same
warnings as above.

`gk68-notify page` keeps a page on the GIF page of the screen (Fn+P): time, processor and
memory load, and the latest notification. Name apps after it to show only those. It
replaces all GIFs. When another command or the window needs the IF68, it leaves a still
copy and comes back after. `gk68-notify preview-page NEW_FILE.ppm APP TITLE BODY` draws it
to a file. Run either this or `watch`, not both.

`gk68-notify watch` shows desktop notifications on the screen. Name apps after it to
show only those. `gk68-notify names` prints the names of apps as they notify. If several
arrive during an upload, only the newest is shown. To start it at login:

```fish
cargo install --locked --path notify --root ~/.local
install -Dm 0644 gk68-notify.service ~/.config/systemd/user/gk68-notify.service
systemctl --user daemon-reload
systemctl --user enable --now gk68-notify
```

Emoji need a font in one color, such as Fedora's `google-noto-emoji-fonts`.

`gk68-notify send APP TITLE BODY` shows a message in place of the first picture.
Fn+O goes to the pictures. `gk68-notify preview FILE.ppm APP TITLE BODY` draws it
to a file and does not touch the keyboard. Build both with
`cargo build --workspace --locked`. The text stays on the keyboard until something
replaces it.

## Limits

- No flash, bootloader, reset, erase, pairing, calibration, unknown-opcode
  probing, or replay of vendor-app initialization.
- No macros. The keyboard ignored every one the test tried to store.
- Macro slots end at 31; slots 32 and above are picture storage.
  Existing macro data is not overwritten by the test.
- Recovery is incomplete for some settings. The CLI flags provisional reads;
  never treat a successful read as proof that the board supports restoration.


Detailed wire formats, validation behavior, test evidence, and open questions
are in [PROTOCOL.md](PROTOCOL.md).

## Offline checks

```fish
cargo test --locked
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
```
