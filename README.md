# GK68 wired inspection

The Rust CLI targets the Skyloong GK68 (model 2967, USB version 0x0405).
It can change the main lighting and nothing else. Build with Rust 2024 (rustc 1.88+)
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
