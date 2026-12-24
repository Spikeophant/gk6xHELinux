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
| 84 | Profile index at 1. Zero is provisional because the request and reply match |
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

## Legacy capture (unversioned)

Python and Rust each read twice. The parsed JSON objects match. Each contains
identity and 146 reports encoded as hex pages. All bank 0 matrices match Jre
defaultMatrix. Banks 1 through 3 returned zero throughout. Empty and unsupported
banks cannot be distinguished. Windows Fn matches defaultFnMatrix. Mac Fn differs
from defaultFnMacMatrix at zero-based slots 11 (0a030000 became 00000000)
and 17 (00000000 became 0a080000). Cause unknown. Preserve both differences.
RGB prefix 87 06 02 04 08 96 96 96 indicates Raindrop, speed 4 minus 2,
brightness 4 and dazzle mode 8. Stored color bytes may be inactive.

The unversioned capture contains no macro bodies, custom lighting, magnetic
settings or other device options. It remains readable without conversion.

## Schema 2 and v4 evidence

The [v4 loader](https://qmk.top/v4/js/25eecfd4.js) maps the exact model to
[8244f62f.js](https://qmk.top/v4/js/8244f62f.js), SHA-256
`6ad5dbe60238fb4277d9b9ee1025553ab77904282662967be5f976d30d08786a`.
All three default matrices match Jre byte for byte. The
[v4 common driver](https://qmk.top/v4/js/2ffccdcf.js), SHA-256
`3f8ce8aa2e8669245013c21e33f9acf6a23d08d718bffad0ac1b415330eede22`,
defines getMacro, getMultiMagnetismInfo, getFeatureList, getKBOption and
the other reads below. Prefer it when the entry bundle differs. The
[model layout](https://qmk.top/v4/js/23cb8341.js) separates the knob from
ordinary keys. Slots 93–95 are auxiliary entries without confirmed controls.
Fn bracket assignments 0d010400 and 0d010500 remain unidentified.

The JSON envelope adds `schema_version: 2` to `identity` and `reports`.
Identity retains numeric model_id, usb_version and the raw identity_payload.
Every report group is an array of hex pages in request order. Each page
has 128 hex digits, excluding hidapi's leading report ID. Numbers in the
request column are hex. Field offsets and counts are decimal.

| Request | Group | Reply interpretation |
| --- | --- | --- |
| 80 | rf | LE16 at 1. Zero falls back to USB for precision |
| 83 | rate | Byte 2 selects 8000 Hz divided by 2 raised to the code, 0–6 |
| 85 | power | Byte 1 is power saving |
| 86 | debounce | Byte 1 retained as raw setting |
| 88 | side_rgb | Mode, direct speed, brightness, flags, RGB at 1–7. Separate mode table from 87 |
| 89 | options | OS, Fn index, mistouch, RT stability code, WASD swap at 1–5. OS 0 Windows, 1 Mac, 2 iOS, 3 Android in v4 |
| 8b id page | macro0…49 | One to four raw pages per slot, see below |
| 8c index ff page | picture0…4 | Six pages per map, 128 RGB triples by matrix position |
| 91 | sleep | LE16 seconds at 8, 10, 12, 14 for Bluetooth, 2.4 GHz, then their deep sleep timers |
| 97 | auto_os | Byte 1 from getAutoOsen |
| e6 | features | Feature list valid only with aa at byte 1. Precision code at 2 |
| e5 parameter 01 page | magnetic groups below | Raw position-indexed arrays, scoped to current profile |

The shared capture/parse plan checks the model, revision, page lengths,
group membership, opcode for single settings and exact counts. It rejects
identical matrix pages except all-zero auxiliary banks. A paged data reply
identical to its request fails. Some genuine zero settings have exactly
the same bytes as a request, including the checksum. These scalar replies
are retained and flagged. Equal reads detect drift but cannot prove support,
page ordering, calibration accuracy or restorability.

### Macros

The entry class caps IDs at 49 and v4 allocates indices below maxMacro=50.
The configurator reads referenced macros. The backup queries all 50 IDs
to cover unassigned data. It mirrors getMacro and its helper st, stopping
after any page containing four consecutive zero bytes or after page 3.
This is a logical capture. Bytes beyond the stop condition remain unknown.

The first LE16 is the repeat field. Event codes 4–239 are keyboard usages,
240–244 are mouse buttons. Byte 1 holds the down bit and a seven-bit delay.
Zero delay bits select a following LE16. Mouse movement 249 uses four bytes,
plus an LE16 when byte 1 is zero. The decoder counts records and reports
truncation or unexpected data, without printing event values. Matrix type
09 references the slot in byte 2. FF-filled and zero-filled pages are
reported literally. Neither proves erasure.

### Magnetic settings

All arrays use 128 positions. LE16 arrays take four pages and byte arrays
take two. The CLI captures the documented arrays even when modes are
inactive. v4 normally skips some inactive modes. The summary interprets
mode-specific values only for mapped keys in the corresponding mode.

| Parameter (hex) | Group | Encoding |
| --- | --- | --- |
| 00, 01 | actuation, release | LE16 travel |
| 02, 03 | rt_press, rt_release | LE16 rapid-trigger distances |
| 04 | dks_top | LE16 dynamic keystroke threshold |
| 05 | mt_time | Mod-tap hold, 10 ms per unit |
| 06 | bottom_deadzone | LE16 travel |
| 07 | modes | Bit 7 rapid trigger. Low 7 bits select normal 0, DKS 2, mod-tap 3, toggles 4/5 or snap 7 |
| 09 | snap_partner | Partner position |
| 0a | dks_flags | Eight pages, four planes of 128 flag bytes |
| fb | top_deadzone | One byte per slot in travel units |
| fc | switches | Switch enum, zero is the vendor's 高特 entry |

The v4 precision codes 0, 1, 2 divide travel by 100, 200, 1000 respectively
to obtain millimeters. Without a valid feature list this revision uses
100, based on USB 0405 and the returned zero RF value. Unlike the entry
bundle, v4 applies this divisor to the top dead zone and uses the DKS
threshold directly. Decoded distances are configured values inferred
from the driver's logic. No physical travel measurements were made.

### Observed OS toggle

Two schema 2 captures on 2026-12-23, taken around the keyboard's own Fn+E
shortcut (Mac mode in the vendor Fn map), with no writes from this CLI.
Reply 89 changed from 89 00 to 89 01 at byte 1. This confirms that 89
returns device state and supports the v4 meaning of byte 1 for Windows 0
and Mac 1. Values 2 and 3 and bytes 2 through 5 remain untested.

Byte 7 of the Mac reply is still 76, the request checksum, which is not
a valid checksum for the changed reply. The firmware appears to overwrite
fields in the request buffer and return it (inference). A supported read of
an all-zero setting would then look like an echo. That explains the
ambiguity but does not validate the other provisional reads. Undocumented
reply bytes may be request residue.

The top_deadzone array also changed at unmapped slot 126: 77 in both
earlier captures, 63 in the Windows capture, 77 in the Mac capture. Slot 127
stayed 01. The 63 capture was also Windows mode, like the earlier 77 ones,
so OS mode does not explain it. Meaning unknown. Do not treat these two
bytes as settings or restore them. A change between passes would make a
snapshot fail, which is intended.

### Main RGB write (vendor code only, never sent)

Source: setLightSetting in the v4 common driver, and ___encodeCmd, sendMsg
and vendorSleep in the v4 index bundle, both matching the hashes above.
Nothing in this section has been observed on the keyboard. The CLI can
preview the frame offline but has no code to send it. The first live write needs explicit approval.

| Byte | Field |
| --- | --- |
| 0 | 07 |
| 1 | Mode, same table as reply 87 |
| 2 | 4 minus UI speed |
| 3 | Brightness |
| 4 | Option in the high nibble, color mode in the low. 7 custom, 8 dazzle |
| 5–7 | R G B |
| 8 | 255 minus the low byte of the sum of bytes 0 through 7 |
| 9–63 | Zero |

Reads put the checksum at byte 7 over bytes 0 through 6 (vendor Bit7).
This write uses byte 8 over bytes 0 through 7 (Bit8) because byte 7 is blue.
Using the read framing here would overwrite blue. Bytes 1 through 7 have
the same layout as reply 87, so a captured reply can be compared with an
intended write field by field. For the captured setting the frame is
07 06 02 04 08 96 96 96 22, then zeros.

Exceptions to byte 4: custom picture (13) stores only the option nibble,
and forces RGB to 00 c8 c8. Music modes 20 and 22 use 0 for dazzle or 4.
Screen color (21) sends 0. The UI sends white ffffff as fafffa.

The v4 index entry for model 2967 uses lightLayout b. It allows brightness
0–4 and speed 0–4, with option counts wave 4, snake 2, kaleidoscope 2, line
wave 2, circle wave 2 and custom picture 5. Steady, custom picture and
screen color take no speed. Modes 20, 23, 24 and 25 are in the common mode
table but not offered for this model. The offline rgb preview enforces these
limits and also omits the host-fed modes 21 and 22. Off is previewed with
brightness 0, UI speed 0 and custom color mode, following the vendor UI.

sendMsg waits 10 ms, sends one feature report and reads no reply. The
setter then waits 100 ms. Success means only that the transfer succeeded,
so verification requires a separate 87 read. The setter sends no separate
save command. Whether the firmware writes flash on each 07 is unknown.
Avoid repeated writes such as animation until that is understood.

The same driver defines 01 as reset and ac as flash chip erase. The base
class defines 30 as OLED bootloader entry. Never send these.

### Live verification and remaining gaps

The expanded GK68 capture has 409 reports plus identity per pass. All
146 original reports and identity matched. The two passes agreed on all
groups. The profile, rate, power, debounce, options, auto_os, features and
rf replies are byte-identical to their requests. A value such as 8000 Hz
is therefore provisional. The later OS toggle above resolves options only.
Keymaps contain zero macro references, yet the
slot reads include nonuniform data. Treat the backup as private.

No stored calibration getter was confirmed. v4's calibration loop uses
live travel samples and calibration commands. Neither is used here.
There is no verified read path for dynamic RGB frames or for selecting
inactive magnetic profiles without changing state. These gaps, unverified
macro tails, ambiguous settings and lack of a tested restore prevent
claiming a complete recovery image. Writes remain disabled.
