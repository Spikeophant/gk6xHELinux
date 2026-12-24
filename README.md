# GK68 wired inspection

Build with Rust 2024 and Fedora hidapi (libhidapi-hidraw.so.0).
The Python 3 reference uses ctypes with the same library. Close qmk.top first.

```fish
cargo test --locked
cargo build --locked
target/debug/gk68 scan
target/debug/gk68 identity
mkdir -p -m 700 backups
target/debug/gk68 snapshot backups/second.json
```

Scan reads sysfs only. Identity and snapshot send vendor read requests.
Snapshot requires model 2967 revision 0405 and two equal passes. Use a
fresh file on a filesystem supporting hard links. Never commit captures.
Python supports the same commands and an offline matrix FILE command for
512-byte raw matrices. See [protocol notes](PROTOCOL.md) for coverage.

On another Fedora workstation install the rule and reconnect the keyboard.

```fish
sudo install -m 0644 70-gk68.rules /etc/udev/rules.d/70-gk68.rules
sudo udevadm control --reload-rules
```
