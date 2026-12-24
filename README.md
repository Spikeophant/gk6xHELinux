# GK68 wired inspection

The Rust CLI targets the Skyloong GK68 (model 2967, USB version 0x0405).
It can change the main lighting, custom picture slot 4, the debounce
value the stored switch types and key assignments,
nothing else. Build with Rust 2024 (rustc 1.88+)
and Fedora hidapi (`libhidapi-hidraw.so.0`).

## Inspect a saved snapshot

These commands work with the keyboard disconnected. No hidraw access is needed.

```fish
cargo build --locked
target/debug/gk68 decode backups/original.json
target/debug/gk68 decode backups/gk68-v2.json --all
```

By default, `decode` compares all base and Fn matrices to the vendor defaults.
For auxiliary banks it prints nonzero slots. Each changed row gives the slot,
physical position, current raw bytes, and default → current assignment. Empty
means four zero bytes. Unknown assignments retain their raw value. Knob order
is volume-down position, volume-up position, then press. No clockwise direction
is assumed.

`--all` adds unchanged mapped positions, picture colors by position, and the
keys sharing each group of magnetic settings. Both modes summarize macro
records without printing the recorded keystrokes. Treat raw captures as
sensitive. The original unversioned format and schema 2 are supported.
Malformed pages, missing groups and unknown versions fail validation.

## Compare two snapshots

```fish
target/debug/gk68 diff backups/before.json backups/after.json
```

`diff` is offline and validates both files first. It lists changed bytes,
key positions and settings. Changed macro slots are named but their contents
are withheld. Groups present in only one file are listed as not compared.

To test a provisional setting, take a snapshot, change that one setting with
the keyboard's own Fn shortcut, take another, and diff them. A reply that
stops matching its request shows the read returns device data. No change
proves nothing: the shortcut may not affect that report.

## Preview an RGB change

```fish
target/debug/gk68 rgb backups/gk68-v2.json
target/debug/gk68 rgb backups/gk68-v2.json --mode steady --color 7850DC --brightness 3
```

`rgb` prints the bytes the vendor app would send for a main lighting change,
plus the snapshot's setting as a restore frame. It is offline and has no way
to send either one. Flags: `--mode NAME`, `--speed 0-4`, `--brightness 0-4`,
`--option N`, and one of `--color RRGGBB`, `--raw-color RRGGBB` or `--dazzle`. An unknown mode name
lists the valid ones. Unspecified fields keep the snapshot's values, except
that a mode change resets the option.

## Check for double presses

```fish
target/debug/gk68 chatter 120
```

`chatter` listens to ordinary key events while you type and reports keys that
were pressed again within 40 ms of release, faster than a deliberate double
tap. It shows the key, the gap and the previous hold time, and stores no typed
text. It needs membership of the `input` group and never opens the vendor
interface.

## Change the debounce value

These change the keyboard. Close other configurators first.

```fish
target/debug/gk68 debounce-set 5
target/debug/gk68 debounce-restore ~/.local/state/gk68/debounce-1234567890123.json
```

`debounce-set` takes 0 to 10, saves the old value, writes once and reads it
back. The vendor app does not offer debounce for this model, so the keyboard
may ignore it. Measure with `chatter` before and after. The unit is not
confirmed. A value of 0 cannot be told from an echoed request, so it is always
shown as provisional.

On the one board tested, `switch-all mechanical` with `debounce-set 10` cut
double presses from 18 in 1,814 to 1 in 865. Debounce 5 made no clear
difference.

The window's Settings tab does the same, and `switch-all` too.

## Window

```fish
cargo run -p gk68-gui
```

The first build takes a couple of minutes, because the drawing code is always
optimized. Without that the window is very slow.

Shows the keys and Fn combos the board holds, and lets you remap keys by
clicking. Close other configurators first.

Apply to keyboard changes the keyboard, with the same checks as `key-set`
below. Type the phrase it shows to keep the change. Undo now, closing the
window, or 60 seconds without the phrase puts the old keys back. For
changes from an earlier run, use `key-restore`. Do not kill the program or unplug the
keyboard during a change.

The Fn tabs work the same way, one map each for Windows and Mac mode. They need
no phrase, because normal typing does not use them. A failed check puts the old
combos back.

The Lighting tab sets the effect, brightness, speed and color like `rgb-set`,
and stores per-key themes like `theme-set`. These need no phrase. Undo last
change steps back through every change made since the window opened. Your own
theme files go in `~/.config/gk68/themes`, in the format of
`themes/cyberpastel.json`.

The keyboard remembers a color for each effect. Undo brings back the effect that
was showing, but not the color another effect had before you changed it.

Under All effects, Paint in CyberPastel gives every effect that takes a color
one of five palette colors, and Back to rainbow sets them all to dazzle. It
keeps the speed and brightness, resets variants except on the effect showing,
and ends on that effect. It cannot be fully undone, so it asks first.
`rgb-paint cyberpastel --write` does the same from a terminal.

## Reprogram keys

`keymap` is an offline preview. `key-set` changes the keyboard. Close other
configurators first.

```fish
target/debug/gk68 keymap backups/after-replug.json caps=esc "knob press=play"
target/debug/gk68 key-set caps=esc "knob press=play"
target/debug/gk68 key-restore ~/.local/state/gk68/keymap-1234567890123.json
```

`key-set` changes layer 0, the one in use. It saves every keymap, writes, and
checks all layers and both Fn maps. It then asks you to type a phrase that uses
none of the changed keys, and puts the old keys back if you do not within 60
seconds. Do not press Ctrl+C or unplug the keyboard at that prompt.
`key-restore` returns layer 0 to the saved keys.

Actions are plain keys, modifiers, media keys and `none`. Enter and Fn cannot be
changed. `key-test --write` checks the write command: it sets Caps Lock to Esc on unused
layer 3, checks all four layers and both Fn maps, and puts it back.
`fn-test --write` does the same for the Fn write command, with the empty Fn+A
combo in the Mac map.

```fish
target/debug/gk68 fn-set up=pageup down=pagedown "pageup=brightness+"
target/debug/gk68 fn-restore ~/.local/state/gk68/keymap-1234567890123.json
```

`fn-set` changes what Fn plus a key does, in the Windows map or with `--mac` in
the Mac one. KEY is the key's
factory name, even if you remapped it with `key-set`. Besides the `key-set` actions
it takes win lock, battery check, power save, effect groups 1 and 2 (Fn+[ and Fn+]),
brightness, speed and cycle color.
Wireless and mode combos can only go back on their own keys. It checks every
layer and undoes itself on a mismatch. `fn-restore` returns both Fn maps to the
saved ones.

## Change other settings

The window's Settings tab offers these too. Close other configurators first,
and on a new keyboard run the test once before the rest.

```fish
target/debug/gk68 option-test --write
target/debug/gk68 option-set polling 4000
target/debug/gk68 option-restore ~/.local/state/gk68/option-1234567890123.json
```

| Name | Values |
| --- | --- |
| `polling` | 125, 250, 500, 1000, 2000, 4000 or 8000 Hz |
| `os` | `windows` or `mac`, which picks the Fn map |
| `wasd-swap` | `on` or `off`, meant to trade W A S D with the arrows |
| `sleep-bluetooth`, `sleep-wireless`, `deep-sleep-bluetooth` | 1 to 1080 minutes |

`option-test` makes a small change to each of the four kinds, checks it and
puts it back. It compares everything a snapshot covers before and after, so it
takes about a minute. `option-set` saves the old value, writes one setting and
checks the settings, the main keys and both Fn maps. If anything else changed,
it undoes itself. `polling` and `wasd-swap on` also ask you to type a phrase. OS detection is missing because the keyboard
ignored it.

## Test macro storage

```fish
target/debug/gk68 macro-test --write
```

Macros cannot be made here yet. This stores one tap of F24 in an unused slot
that no key plays, checks every slot, erases it, and compares everything a
snapshot covers. It takes about a minute. If the keyboard clears the end of the
slot, up to 32 bytes there may stay cleared, and the test says so.

## Set all keys to mechanical

For boards with mechanical switches. Close other configurators first.

```fish
target/debug/gk68 switch-all mechanical
target/debug/gk68 switch-all magnetic
```

This sets the stored switch type of the 67 real keys. The knob and unused
positions get 0. Key assignments are not touched. It saves the current switch
settings, writes, and checks that nothing else changed. For `mechanical` it
then asks you to type a phrase on the GK68 within 60 seconds. Otherwise it sets
every type to 0, which is how the board started. Do not press Ctrl+C or unplug
the keyboard at that prompt. `magnetic` is the undo, and asks for nothing, so
you can paste it with the mouse. The effect on calibration is unknown.

## Try the mechanical switch type on I

**Do not run this for now.** The first live run also changed the stored type of
the other keys from 0 to 255, and `switch-restore` cannot undo that part. See
PROTOCOL.md.

An experiment for boards with mechanical switches. It changes the stored type
of the I key only. Close other configurators first.

```fish
target/debug/gk68 switch-set I mechanical
target/debug/gk68 switch-restore ~/.local/state/gk68/switch-1234567890123.json
```

`switch-set` saves every per-key switch setting, writes once and checks that
nothing else changed. It then asks you to type `i` and Enter on the GK68. If
you do not within 30 seconds, it puts the old type back. Do not press Ctrl+C or
unplug the keyboard at that prompt, because then nothing undoes the change. If
I stops working later, paste the printed restore command with the mouse. The
effect on calibration is unknown, and calibration cannot be backed up.

## Change the lighting

These change the keyboard. Close other configurators first.

```fish
target/debug/gk68 rgb-set --mode steady --color 7850DC --brightness 3
target/debug/gk68 rgb-restore ~/.local/state/gk68/rgb-1234567890123.json
```

`rgb-set` takes the same flags as the `rgb` preview but starts from the live
setting. It saves the old one under `$XDG_STATE_HOME/gk68` (by default
`~/.local/state/gk68`), prints the exact undo command, writes once and checks
the reply. If nothing would change it neither writes nor saves. When lighting
is off, `--brightness` is required to turn it on.

`--color` takes a normal screen color and converts it for the LEDs, which
otherwise wash it out. `7850DC` is sent as `431DFF`. The conversion keeps hue
and drops darkness, so use `--brightness` for intensity. Use `--raw-color` to
send exact values.

`rgb-restore` accepts only unedited files from `rgb-set` or `rgb-test` for the
same model and firmware. If either command reports that a write was not
verified, the lighting may have changed. Nothing is retried automatically.

## Preview a per-key theme

```fish
target/debug/gk68 theme themes/cyberpastel.json
```

`theme` draws the keyboard in the theme's colors and prints the seven requests
that would store it in custom picture slot 4, or another with `--slot 0-4`. It
is offline and sends nothing. A theme names its colors, sets a default and
lists the keys that differ. An unknown key name lists the valid ones. Colors
are normal screen colors, converted for the LEDs like `rgb-set --color`.

## Put a theme on the keyboard

These change the keyboard. Close other configurators first and do not unplug
it or press Ctrl-C while they run.

```fish
target/debug/gk68 theme-set themes/cyberpastel.json
target/debug/gk68 theme-restore ~/.local/state/gk68/theme-1234567890123.json
```

`theme-set` saves all five pictures and the lighting, prints the undo command,
writes slot 4, checks all five pictures, then switches the lighting to slot 4.
`--brightness 1-4` is optional, and required if lighting is off. `theme-restore`
puts slot 4 back. If slot 4 is on display it returns to the saved lighting
first, otherwise the lighting is left alone.

A picture takes seven requests, so an interruption can leave slot 4 partly
written. Both commands report anything unverified and never retry a write. Run
`theme-restore` with the saved file to recover.

## Live RGB write test

This changes the keyboard. Close other configurators first and keep it plugged
in. Lighting must be on, with brightness 1 or higher.

```fish
target/debug/gk68 rgb-test backups/rgb-original.json --write
```

It reads the RGB setting twice, saves it to a new file, lowers brightness one
step, verifies that, waits two seconds, then restores and verifies the
original. It stops before writing if the reads differ or the state is not
fully documented. After a write is attempted it always tries to restore, with
one retry. A normal run sends two writes, at most three. Whether each write
reaches flash is unknown, so do not loop it. Ctrl-C during the two-second wait
skips the restore and leaves brightness one step low.

## Capture over USB

Close qmk.top and any other configurators first. On a new Fedora workstation,
install the rule, reload udev, then reconnect the keyboard.

```fish
sudo install -m 0644 70-gk68.rules /etc/udev/rules.d/70-gk68.rules
sudo udevadm control --reload-rules
```

```fish
target/debug/gk68 scan
target/debug/gk68 identity
mkdir -p -m 700 backups
target/debug/gk68 snapshot backups/next.json
target/debug/gk68 decode backups/next.json
```

Scan uses sysfs. Identity and snapshot send only vendor read requests via
HID feature reports. Avoid switching profiles or changing settings during the
two passes. A new 0600 file is published only if both passes match. Use a
fresh name on a filesystem supporting hard links. Keep backups out of git.
The Python 3 ctypes reference still captures only the original subset.

**Recovery remains unverified.** Some zero settings are indistinguishable
from request echoes. The CLI flags them as provisional. Calibration,
dynamic RGB frames and inactive-profile magnetic settings remain outside
coverage. See [protocol notes](PROTOCOL.md) for evidence and limitations.

## Offline checks

```fish
cargo test --locked
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
```
