# GK68

Linux tools for configuring the wired Skyloong GK68 (model 2967, USB revision
`0x0405`) and Yunzii IF68. The Rust library owns keyboard I/O. The `gk68` CLI
and optional `gk68-gui` window use its checked operations. The workspace also
includes `gk68-notify` for the IF68 screen and an independent, read-only Python
reference for the original GK68 capture.

[PROTOCOL.md](PROTOCOL.md) records wire formats, vendor evidence, wired
observations and unresolved questions. Read it before changing transport code
or interpreting captured fields.

## Build and install

On Fedora, use a current stable Rust toolchain and the hidapi hidraw library
(`libhidapi-hidraw.so.0`). Live operations require the matching wired keyboard.
The notification watcher also needs `busctl` and a desktop notification bus.

```fish
cargo build --workspace --locked
cargo run -p gk68-gui --locked
```

For commands below, `gk68` and `gk68-notify` can be run from `target/debug/`
after the workspace build. To install the binaries under `~/.local/bin`:

```fish
cargo install --locked --path . --root ~/.local
cargo install --locked --path gui --root ~/.local
cargo install --locked --path notify --root ~/.local
```

Install the udev rule for each board you use, reload rules, then reconnect it.
The IF68 rule also covers its separate screen interface.

```fish
sudo install -m 0644 70-gk68.rules /etc/udev/rules.d/70-gk68.rules
sudo install -m 0644 70-if68.rules /etc/udev/rules.d/70-if68.rules
sudo install -m 0644 70-semitek.rules /etc/udev/rules.d/70-semitek.rules
sudo install -m 0644 70-ut472.rules /etc/udev/rules.d/70-ut472.rules
sudo udevadm control --reload-rules
```

Close other configurators before live operations. Keep the keyboard connected
and the process running until verification or undo finishes. Our IF68 programs
coordinate through a lock; browser configurators do not participate.

## GK68

### Inspect and preview

```fish
gk68 scan
gk68 identity
gk68 dynamic-light
mkdir -p -m 700 backups
gk68 snapshot backups/next.json
gk68 decode backups/next.json
gk68 decode backups/next.json --all
gk68 diff backups/before.json backups/after.json
```

Snapshots contain private device data. Keep them outside git. They cover only
part of the keyboard state and are not restore files. The decoder supports both
the original unversioned format and schema 2. It omits macro payloads, including
from diffs. Identical reads alone do not establish that a setting can be restored.

These previews work offline and send nothing to the keyboard.

```fish
gk68 rgb backups/next.json --mode steady --color 7850DC --brightness 3
gk68 keymap backups/next.json caps=esc
gk68 theme themes/cyberpastel.json
gk68 theme themes/cyberpastel.json --slot 4
```

### Configure and recover

The window provides key, Fn, lighting, theme and settings controls. It shows the keyboard
that is plugged in. With several, it stays on one and names the others. The CLI
examples below write to the keyboard. Setters save recovery data under
`$XDG_STATE_HOME/gk68` or `~/.local/state/gk68` and print the corresponding
restore command where applicable. Use the file printed by the setter.

| Task | Command | Recovery |
| --- | --- | --- |
| Main lighting | `gk68 rgb-set --mode steady --color 7850DC --brightness 3` | `gk68 rgb-restore FILE` |
| Per-key theme | `gk68 theme-set themes/cyberpastel.json` | `gk68 theme-restore FILE` |
| Active profile keys | `gk68 key-set caps=esc` | `gk68 key-restore FILE` |
| Windows Fn map | `gk68 fn-set up=pageup` | `gk68 fn-restore FILE` |
| Mac Fn map | `gk68 fn-set --mac up=pageup` | `gk68 fn-restore FILE` |
| Active profile | `gk68 profile-set 2` | `gk68 profile-set 1` if 1 was active |
| Switch type | `gk68 switch-all mechanical` or `gk68 switch-all magnetic` | `gk68 switch-restore FILE` |
| Debounce | `gk68 debounce-set 5` | `gk68 debounce-restore FILE` |
| Other settings | `gk68 option-set polling 4000` | `gk68 option-restore FILE` |

GK68 keymaps are per profile. The CLI changes keys on the active profile only.
Enter and Fn are locked. Fn maps, lighting and settings are shared across
profiles. Changes that could interrupt typing may ask you to type a phrase
to keep them. Follow the prompt and leave the process running for automatic
undo if confirmation fails.

Lighting accepts `--mode`, `--color`, `--raw-color`, `--brightness`,
`--speed`, `--option` and `--dazzle` where supported by the mode. Brightness
and speed use levels 0–4. Themes write picture slot 4 and accept
`--brightness 1-4`.

`option-set` accepts the following names and values.

| Name | Values |
| --- | --- |
| `polling` | `125`, `250`, `500`, `1000`, `2000`, `4000`, `8000` |
| `os` | `windows`, `mac` |
| `wasd-swap` | `on`, `off` |
| `sleep-bluetooth`, `sleep-wireless`, `deep-sleep-bluetooth` | 1–1080 minutes, subject to timer ordering |

### Diagnostics

`gk68 chatter 120` observes fast repeated key presses for 120 seconds. It
requires access to Linux input events. Do not type passwords while it runs.

The following tests write to the keyboard and attempt to restore the original
state. Run them yourself with other configurators closed.

```fish
gk68 fn-test --write
gk68 option-test --write
gk68 profile-test --write
gk68 rgb-test backups/rgb-original.json --write
```

The profile test switches to profile 2 and returns to profile 1. If interrupted,
`gk68 profile-home` returns to profile 1. The RGB test requires lighting on.
Macro writes remain parked because the board ignored the tested formats.
`macro-test` is not a general macro editor.

`rgb-paint cyberpastel --write` and `rgb-paint dazzle --write` replace saved
colors across color-capable effects. Only the currently displayed effect can
be backed up. Obtain the owner's approval before using either command.

## Yunzii IF68

With the IF68 plugged in, use the window to edit keys, the knob and lighting over VIA.
The writer saves the affected state, reads it back and undoes mismatches.
Typing-layer changes require a typed confirmation. Enter and Fn remain locked.
Close VIA in the browser first.

```fish
gk68 if68-read
```

For a live write check and recovery, use `gk68 if68-test --write` and
`gk68 if68-restore FILE`. The test makes small changes and attempts to undo
them. `gk68 if68-clock --write` sets the screen clock to the computer's local
time. `gk68 if68-screen-open --write` opens the screen's USB interface and
lists what appears. The vendor tool has no known close request.

### Screen content and notifications

The screen can show pictures (Fn+O) and GIFs (Fn+P). Screen content cannot be
backed up with these tools. Uploads replace existing content, and pictures
may turn white during replacement. If the screen hangs, unplug USB and switch
the battery off for 10 seconds.

```fish
gk68-notify preview message.ppm 'Example' 'Build finished' 'All checks passed'
gk68-notify preview-page page.ppm 'Example' 'Build finished' 'All checks passed'
gk68-notify send 'Example' 'Build finished' 'All checks passed'
gk68-notify names
gk68-notify watch
gk68-notify page
```

Previews create new PPM files without connecting to the keyboard. `send`
replaces the first picture. `watch` forwards desktop notifications to that
picture. `page` replaces GIF content with a live page showing time, system load
and the latest notification. Add app names after `watch` or `page` to filter
notifications. By default both forward all apps. Message text is not logged.
On the page, a notification goes away once it is dismissed or closed by its app,
or after 15 minutes. The one before it then shows again, if still open.
The live page steps aside when another project program needs the IF68. Only one
`page` or `watch` can run at a time.

To start the live page at login, install the user service. For `watch` instead,
change its `ExecStart` to `%h/.local/bin/gk68-notify watch` in a user service
override.

```fish
install -Dm 0644 gk68-notify.service ~/.config/systemd/user/gk68-notify.service
systemctl --user daemon-reload
systemctl --user enable --now gk68-notify
```

### Message alerts on the GK68 HE

```fish
gk68-notify names
gk68-notify alert-test --write
gk68-notify alert 'Example' 'Another app'
```

`names` prints the names of apps as they notify. `alert-test` turns the keyboard green
for 5 seconds and puts the lighting back. `alert` turns it green when one of the named apps
sends a message, until all of them are dismissed or closed, or after 15 minutes. Then the
lighting from before is back. At least one app must be named. More messages meanwhile change nothing,
and two alerts begin at least 30 seconds apart, since each one changes the stored lighting
twice and it is not known if that wears the memory. If the lighting is off, it stays off. If you change the
lighting during an alert, your change stays. The lighting from before is kept in
`~/.local/state/gk68/gk68-alert.json` meanwhile. If the keyboard was unplugged or the
program was killed, the next start puts it back.

### GK64 (Semitek, 1ea7:0907)

With the GK64 plugged in, use the window to put keys, Fn combos, macros and a theme on layer 3, and to
see how often each key was pressed. Fn+R changes to layer 3 and back. The base layer is
never written. The keyboard cannot tell what a layer holds, so what was stored is kept in
`~/.local/state/gk68/semitek-layer3.json`, also by the `semitek-keys`, `semitek-fn` and
`semitek-layer` commands. That file has the macros in plain text and only you can read it.
Layer files like `layers/gk64-example.json` go in `~/.config/gk68/layers`.

`gk68-notify lights [THEME_FILE]` keeps a theme on the keyboard while it runs,
CyberPastel if no file is named. A message from any app sends a ripple over the
keyboard, and Escape stays green until all are dismissed. What they say is not used.
Keys stored on the keyboard's own layers do not work meanwhile. Add `--keys LAYER_FILE`
to use the keys, Fn combos and macros of a file like `layers/gk64-example.json`. With
`--music`, bars show what the computer plays, and the theme is back after 3 s of silence.
That needs parec from pulseaudio-utils. It listens to the output, not to a microphone.
The lighting saved on the keyboard is not changed and
comes back when it stops, on the base layer. To start it at login:

```fish
install -Dm 0755 target/debug/gk68-notify ~/.local/bin/gk68-notify
install -Dm 0644 gk68-lights.service ~/.config/systemd/user/gk68-lights.service
systemctl --user daemon-reload
systemctl --user enable --now gk68-lights
```

Emoji rendering requires a monochrome emoji font. The screen writer finishes
an in-progress upload before stopping.

### Screen experiments

These commands replace screen content without a backup. They are intended for
manual hardware testing.

```fish
gk68 if68-picture-test --write
gk68 if68-live-test --write
gk68 if68-switch-test --write
gk68 if68-erase-test --write
```

The live test sends a counter while the GIF plays. The switch and erase tests
exercise switching between two pages and replacing one while the other shows.
See [PROTOCOL.md](PROTOCOL.md) for the observed limits.

## Python reference

`gk68.py` independently checks the original GK68 interface and exports its
smaller, unversioned capture. It has no configuration setters.

```fish
python3 gk68.py scan
python3 gk68.py identity
python3 gk68.py snapshot backups/python.json
```

## Safety boundaries

- The tools target the exact supported interfaces and verify device identity.
  Keep raw sending private to the library.
- No firmware flashing, bootloader, reset, pairing, calibration, unknown-opcode
  probing or replay of vendor initialization.
- GK68 macro slots end at 31. Higher slots are picture storage. Keep macro
  payloads and recovery files private.
- Restore coverage varies by setting. Never use a snapshot as hardware command
  bytes or assume a successful read proves recovery.

## Offline verification

```fish
cargo test --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
```

These checks do not exercise live hardware. Run live tests separately.
