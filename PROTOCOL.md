# Skyloong GK68 wired protocol

## Evidence

The [entry bundle](https://qmk.top/js/index.BF4OrFlC.js) has SHA-256
`2c0e3aa32a28e61d4481c38a65a2d5edba28b1cafd767d1d0ce18b120f4af13b`.
Prettier 3.8.3 produced the local work/pretty.js in the parent workspace.
Search for ___encodeCmd, ___getDeviceId, class Jre extends H, ___cmdGetKeyConfig,
___cmdGetFnKeyConfig and layoutV4Common67_GK68. The [catalog](https://qmk.top/v4/supported-devices.json)
routes ID 2967 to [v4](https://qmk.top/v4/js/index.2c52dd80.js), SHA-256
`0c3f4ccd2e4c5ddf190c6264900b20250b8458d3af3339610dc63fef9d0e1f2e`.
Its id 2967 entry selects ry5088_jz_gk68_3m_8k_8k, Common67_GK68,
magnetism, four layers and one Fn matrix per Windows and Mac. The DM class
Xre and Common68 layout are separate candidates excluded by that entry.

Observed USB 3151:5030 bcdDevice 0405. Interface 00 keyboard, 01 composite
input, 02 vendor usage FFFF:0002, unnumbered 64-byte feature. The latter was
hidraw7 during capture. No serial-based uniqueness assumed. The installed
70-gk68.rules uses Fedora's 60-persistent-hidraw properties and active-seat
uaccess. This ACL allows writes at OS level. Command restrictions live in the CLI.

## Wire format

USB only. hidapi SET_FEATURE followed by GET_FEATURE with 10 ms before each.
Both buffers are 65 bytes with leading report ID zero. Offsets below exclude
that byte. Requests are 64 bytes, zero-filled except listed fields and byte 7,
which is 255 minus the low byte of the sum of bytes 0 through 6. Hex opcodes.

| Request prefix | Reply |
| --- | --- |
| 8f | 8f then LE32 model at 1 and LE16 USB version at 7. Observed 2967 and 0x0405 |
| 84 | Profile index at 1, observed 0 |
| 87 | Mode, speed field, brightness, flags, R G B at 1 through 7 |
| 8a layer ff page bank | Raw 64-byte matrix page without echoed header |
| 90 os 00 ff page | Raw Fn page, OS 0 Windows or 1 Mac |

Layer and bank each run 0 through 3. Concatenate pages 0 through 7 in order.
Each 512-byte matrix contains 128 four-byte slots. Compare raw bytes by
position, preserving duplicates and unknown types. A zero slot can represent
a disabled assignment or unused location. Standard Escape is 00 00 29 00.
Encoder slots 90, 91, 92 at offsets 360, 364, 368 contain 03 00 ea 00
(volume down), 03 00 e9 00 (volume up), 03 00 e2 00 (mute). UI order differs.
Physical turn direction has not been exercised.

## Original capture

Python and Rust each read twice. The parsed JSON objects match. Each contains
identity and 146 reports encoded as hex pages. All bank 0 matrices match Jre
defaultMatrix. Banks 1 through 3 returned zero throughout. Empty and unsupported
banks cannot be distinguished. Windows Fn matches defaultFnMatrix. Mac Fn differs
from defaultFnMacMatrix at zero-based slots 11 (0a030000 became 00000000)
and 17 (00000000 became 0a080000). Cause unknown. Preserve both differences.
RGB prefix 87 06 02 04 08 96 96 96 indicates Raindrop, speed 4 minus 2,
brightness 4 and dazzle mode 8. Stored color bytes may be inactive.

This is a partial snapshot. Excludes macro bodies, custom lighting maps,
side lighting, magnetic calibration, actuation settings and other device
options. The bundle declares macro getter 0x8b but the request layout has
not been verified. Do not infer it from a setter. No restore has been tested.
