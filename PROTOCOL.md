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
Fn bracket assignments 0d010400 and 0d010500 each cycle one group of lighting effects.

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
Only 0 to 31 are macros on this board, see Macro setter below.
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

### Main RGB write

Source: setLightSetting in the v4 common driver, and ___encodeCmd, sendMsg
and vendorSleep in the v4 index bundle, both matching the hashes above.
Observed on 2026-12-23 with rgb-test, run by the owner under the exception
in AGENTS.md. Starting from 87 06 02 04 08 96 96 96, the frame
07 06 02 03 08 96 96 96 23 changed the 87 reply to brightness 3 with every
other byte unchanged. The frame 07 06 02 04 08 96 96 96 22 then restored a
reply identical to the original on the first attempt.

This confirms opcode 07, the byte 8 checksum framing as accepted by the
firmware, and brightness at byte 3. Only the brightness value was changed.
Other modes, speeds, colors, options and the field exceptions below remain
vendor code only. Whether a setting survives a power cycle is unknown.

Two more runs followed in mode 19. The owner saw the board dim and recover.
Mode 19 (vendor name LightPressActionOff) looked like a static red to blue
gradient with no reaction to key presses, so the label "Key release" in
decode is doubtful.

The first rgb-set run changed raindrop to steady, custom 7850dc, brightness 3.
A later full capture reports exactly those values and no other setting changed
apart from the drifting top_deadzone slot 126. The board first looked white,
then on a closer look pale purple, so the custom color appears to take effect
but washed out. 431dff, which is 7850dc with the sRGB curve removed and the
peak scaled to 255, looked clearly purple. This fits LEDs that respond
linearly. rgb-set --color now applies that conversion. It has been compared by
eye for this one color only.

Yellow Left Alt: noticed after the first run and at first suspected as a side
effect. It ignores mode and brightness, goes out when USB is unplugged and
returns as soon as USB is plugged in. No captured setting accounts for it.
It is the charging light, not a result of the write. Left Alt
is the battery check key in the Fn map, and an older GK68 manual lists Fn+Alt
as the charging indicator toggle. The manual supplied with this keyboard does
not mention it. A short Fn+Left Alt press had no visible effect. A long press turns
the light off, which confirms it is an indicator. Whether the
light changes at full charge has not been observed.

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

### Custom picture write

Source: _setLightPic and setLightPic in the v4 common driver. On 2026-12-23
The owner ran theme-set with the CyberPastel theme and reported that it works on
the keyboard. Seven requests, each with the byte 7 checksum and no reply:

0c slot ff page length last 00 checksum, then 56 data bytes.

Slot is 0–4 and page 0–6. Length is 38 (56), or 2a (42) on page 6, where last
is 1. That covers 378 bytes, matrix slots 0–125 as RGB triples in the same
order as the 8c reply. Slots 126 and 127 are not sent. The vendor starts from
an all-black picture, so keys it does not list are cleared. It does not remap
white here, waits 10 ms before each request and 100 ms after the last. Mode 13
with the slot as its option shows the picture. What a partial transfer leaves
behind, and whether each request reaches flash, are unknown.

Slots 0–89 are 15 columns of 6 rows, slot = column * 6 + row. In the captures
all five pictures are unchanged by the RGB tests. Slot 4 is all black.

### Animation paths (vendor code only, never sent)

Built-in effects such as raindrop take one custom color or the firmware's own
multicolor cycle (byte 4). No palette field is known.

12 is setUserGif in the v4 common driver: a start request, then frames of
seven requests carrying frame index, page, 01, frame count and LE16 delay
before 56 color bytes. It pairs with mode 25, which the vendor does not offer
for model 2967. 0f is the live color stream described below.

### Macro setter

Vendor code only until macro-test has run. 0b slot page 56 last, checksum in
byte 7, then 56 data bytes. The data is the LE16 repeat count and the events
described above. An assignment is 09 mode slot 00, with mode 0 to repeat that
many times, 1 to toggle and 2 to play while held. v4 sends only pages with
nonzero data, and up to five of them, which is 280 bytes for a slot that reads
back as 256. This program sends at most four.

The board has 32 slots, not the vendor's 50. On 2026-12-24 macro reads of 35
returned the first 256 bytes of picture 4, and 32 the first 256 of picture 0.
35 had changed when the theme was first stored. So 32 and up show picture
storage. A write to 47 was ignored: it still read back as something other than
the macro sent, and a full capture was unchanged. A write to slot 3, with no key
playing it, was ignored too. The bytes match what the vendor's own encoder
produces. The order does not: for one key, v4 sends the assignment and then the
macro. macro-test now does the same on an empty Mac Fn combo. That was ignored too on
2026-12-24, so the order was not the reason, at least for a combo in the map
not in use. A macro on an active key was not tried. The setter may not work on
this firmware, and macros are parked. Slot 0 holds eight key events
the owner did not record, probably from the factory, slot 1 is zero-filled, and 2
to 31 are FF-filled.

### Profile setter

04 profile, checksum in byte 7, and a 200 ms wait. The profile number is also
the layer number of 8a and 0a. On 2026-12-24 profile-test switched to profile 1
(the second) and back. 84 followed, so its byte 1 is confirmed. No other group
differed there, though debounce, switch types, polling and lighting were not at
their factory values, so those are shared. The v4 entry for 2967 has layer 4 and
fnSysLayer win 1, mac 1, so the Fn maps are shared as well and 10 always uses
profile 0. Not known: whether the choice survives a power cycle.
The owner then used the window to switch profiles and reported that it works.

### Option setters

In v4 the setters are 03 rate, 09
options, 11 sleep and 17 auto_os. Each is its read opcode without the top bit,
with the fields at the same offsets as in the reply and a checksum in byte 7.
09 sends OS, Fn index, mistouch, stability code and WASD swap together, so a
change must keep the others. 11 sends all four timers. The vendor lists this
model's USB interface at 8000 Hz and offers all seven rates. It limits sleep to
18 hours and offers no 2.4 GHz deep sleep, which is why that timer is only
kept. The vendor allows 0 for sleep. Its meaning is unknown, so it is refused.
On 2026-12-24 option-test on the real board changed, read back and undid
Bluetooth sleep, OS, WASD swap and 8000 to 4000 Hz. The connection held and a
full capture was unchanged afterwards. 17 did not take: 97 did not report the
new value. The vendor never shows a control for it. Only read-back was tested,
not what the settings do.

A capture in Mac mode on 2026-12-23 showed options byte 1 as 1 and the
checksum unchanged from the request.

### Vendor action names

The v4 index bundle has a table naming four-byte key assignments. These are
vendor names only. Most have not been tried on the GK68, and the firmware may
not support them. Entries of interest that are absent from its default maps:

| Bytes | Vendor name |
| --- | --- |
| 0a090000, 0d000000 | LED on/off |
| 0a0a0000 | WASD change |
| 0a0d0000 | Fn lock |
| 0a0e0000 | Wheel swap |
| 0a0f0000 | Caps swap |
| 0a070000 | KB lock |
| 0a100000, 0a100100 | Sleep switch, sleep time cycle |
| 0a130000 | Fn key swap |
| 0a160000 | Charge LED on/off |
| 0d050000 | Direction loop |
| 0d068000 | User picture |
| 05000300, 08000300 | Report rate loop, profile loop |
| 0a020000 | Reset. Do not assign |

The default Fn map has 0d010400 on [ and 0d010500 on ]. The vendor table does
not name them. On 2026-12-24 a snapshot before and after one Fn+[ press showed
mode 6 become 7 and the color change from custom ff53f3 to dazzle with stored
969696. Speed, brightness and option stayed, and none of the other 95 groups
changed. Dazzle with 969696 is also what raindrop and mode 19 held before any
write from this tool.

Follow-up the same day: the owner set one reactive effect to a color from the
window and cycled both groups. Only that effect kept the new color, and
raindrop came back as ff53f3, which a read confirmed. So each effect remembers
its own color, not each group. Speed and brightness may be shared or separate,
not tested. The owner says one bracket cycles the reactive effects and the other
the rest. Which modes belong to which is not recorded.

Consequences: 87 only returns the effect on display, so the memory of the other
effects cannot be read or backed up without switching to each one. Writing 07
with another mode replaces what that effect remembered, and rgb-restore brings
back only the effect that was showing.
Long presses are a separate firmware behavior and appear in no
vendor table found so far.

### Dynamic RGB app

Static reading of the Windows app "Dynamic RGB" 0.0.16. Installer SHA-256
`7a8c627d7e95fd54678fd363134ae625c324633bc29adce7f910ab1985ba419b`,
its dist/index.-xCgVy8Z.js
`974330cb9ef6fcaa4060d67f4cab7922e8e4bd347d799c9299fdc6879ad001db`.
The app was not run. Its device list has 3151:5030 usage ffff:0002 interface
2, but no model IDs, so support on the GK68 is unverified. The v4 common
driver has 0f too (sendSyncColor), but not 14 or 94.

| Request | Vendor meaning |
| --- | --- |
| 94 | getMicrosoftDynamicLightEnabled. Byte 1 equal to 1 means on |
| 14 state | setMicrosoftDynamicLightEnabled. State 0 or 1 |
| 0f 01 page 38 last 00 00 | sendSyncColor. 56 data bytes from byte 8, last is 1 on the final page |

All three use the byte 7 checksum. sendSyncColor adds no delay and reads
no reply. Its color data is a picture of 21 columns by 6 rows (setRank(21,6),
updateOutputs), R G B for each point, left to right and then down: 378 bytes, so
seven pages, the last with 42 bytes. Byte 3 says 56 on that one too. The app
draws every 30 ms and skips a turn while it is still sending. It uses the same
size for every such keyboard, so which point lights which key of the GK68 is
not known, nor what ends it. With 14 on, the app
drives lighting through Windows Dynamic Lighting. None of the three HID
interfaces seen on Linux has a LampArray (usage page 59) descriptor.

94 was read once on 2026-12-23 with the yellow Left Alt lit. The reply was
byte-identical to the request, so off and unsupported cannot be told apart.
14 has never been sent. 0f was sent on 2026-12-25 with a test that is not kept: 30 pictures
of seven pages with only the first point lit, twice, while Raindrop ran with 14 not on. Every
transfer was accepted, the owner saw Raindrop run on unchanged, and all groups of a
snapshot were equal before and after. The v4 common driver explains it: supportsLightSync
is true only if byte 11 of the 8f reply is 1, and only by cable. This board has 0 there. So it
does not support 0f. Check that byte first on any other board of this family. Modes 21
(screen color) and 22 (music) are listed for this model, but no request that feeds them was
found in the saved vendor files.

### Key assignment writes

The one-key 0a and one-key Fn forms are confirmed live. The whole-layer form is
vendor code only.

- One key: 0a layer slot 00 00 01 bank, byte 7 checksum, four assignment bytes
  at 8 to 11 (setKeyConfigSimple). The caller can clear byte 5. Its meaning is
  not named.
- Whole layer: 0a layer ff page length last bank, byte 7 checksum, 56 bytes per
  page (_setKeyConfig).
- One Fn key: 10 os profile slot, byte 7 checksum, assignment at 8 to 11
  (setFnKeyConfigSimple). OS 0 is Windows, 1 Mac, 2 iOS, 3 Android.

Assignments use the same four bytes as the 8a and 90 reads. In the after-replug
capture all four layers hold the same 74 entries, equal to the vendor default,
and layer 0 is active according to a provisional profile read. The one-key form
of 65 had an unexpected side effect on other slots, so the first 0a write should
go to an unused layer and be followed by a check of all layers and both Fn maps.

One-key writes to a layer that is not active are not safe. On 2026-12-24 a
write and undo of Caps Lock on layer 3, with layer 0 active, also changed slots
86, 87 and 88 there from the factory 4c, 4b, 4e to 4a, 4d, 4c, which is what
layer 0 held. It looks like the firmware edits a copy of the active layer and
stores that. key-test could not show it, because both layers were alike then.
Layer 3 still holds those three. The Fn maps do not do this: fn-test passed
with different Windows and Mac maps.

Result on 2026-12-23: key-test set Caps Lock to Esc on layer 3 and back. Both
writes read back exactly, with no change on any other layer or Fn map. A full
snapshot afterwards matched the one from before in all 96 groups. The owner then
ran key-set on layer 0 and confirmed that Caps Lock sends Esc and the knob press
plays and pauses, so slot 92 is the knob press.

Fn result on 2026-12-24: fn-test set Fn+A in the Mac map to Esc and cleared it.
The owner reported a pass, which means both writes read back exactly with no change
on any layer or in the Windows map. The owner then changed
Fn+Up and Fn+Down, brightness by default, to Page Up and Page Down. The printed
manual says the brightness controls cannot be changed. A snapshot confirms the
new values. Whether brightness (0d02xx00) works on another key is untested.

### Switch stability

All 68 keys hold actuation 200 and release 280, 2.0 and 2.8 mm. The v4 bundle
uses the same pair as its fallback defaults, so this is stock. Release is
therefore probably measured from the bottom of travel, but no source states
that. Mistouch prevention (options byte 3) and RT stability (byte 4, percent
divided by 25) read as 0. The vendor describes both as adding stability at the
bottom of travel, RT stability at the cost of delay. Debounce (86) also reads
0, but its reply cannot be told from an echo.

The owner's board has mechanical switches fitted, yet every key reads switch type
0, a magnetic type. Type 7 is the vendor's mechanical entry and is listed as
supported for model 2967. The keys work anyway, so the firmware may detect
mechanical switches itself. What the stored type changes is unknown.

Two setters are relevant. Only debounce has been sent. Debounce is 06 value with the
byte 7 checksum. The vendor gives several mechanical-only models a default of
10 and lists none for this one, which hides the control in its app. A related
board limits the control to 1–10. In the v4 index every one of the 389 device
entries that has a debounce value has 10. No larger value has been tried, so
whether this firmware clamps, rejects or misreads one is unknown. The unit is unconfirmed. Switch type is 65 fc
01 page last with the byte 7 checksum and 56 data bytes per page, one byte per
matrix slot. Its effect on calibration, which cannot be backed up, is unknown.

Baseline on 2026-12-23, gk68 chatter 120 during normal typing: 962 presses, 9
suspected doubles. O 3, I 2, A 2, P 1, S 1. Every gap was 0.5 to 3.0 ms after a
normal hold of 56 to 123 ms. That is contact bounce on release, too fast for a
finger. It suggests no effective debounce at this scale. For a comparable run
after a change, 0 suspects counts as fixed, 1 or 2 as improved and 3 or more as
no clear effect.

Result: debounce-set 5 changed the 86 reply from 0 to 5 at byte 1 and a later
capture still reads 5. This confirms opcode 06 and that 86 returns stored
state. The follow-up run gave 9 suspects in 852 presses, so no clear effect.
Eight gaps were 0.8 to 2.7 ms and one, on N, was 35.6 ms. A stored value of 5
does not filter these bounces. Possible reasons, none tested: the firmware
applies debounce only to switch type 7, the unit is smaller than 1 ms, or this
model ignores the value.

Switch type. The one-key form was sent live for I, slot 50. See the result below. The v4 driver encodes types with
the app's own enum, so mechanical is 7. It has two write forms:

- All keys: 65 fc 01 page last, as above.
- One key: 65 fc 00 slot 01 00 00 checksum value, byte 7 checksum, value at
  byte 8. setMagnetismInfoSimple sends this when a key's type changes.

The app's save action for a switch type only marks the selected keys as
changed. It does not start calibration. Calibration is a separate page using
opcodes 1c and 1e, which must never be sent here. This shows what the app
sends, not what the firmware does on receiving a new type, so an effect on
calibration remains possible. Neither vendor file examined shows special
handling of type 7. All seven captures that include switch types read 0 in all
128 positions.

Live result on 2026-12-23: the one-key form has a side effect. Before the first
switch-set all 128 types read 0. Before the second, slots 0 to 125 except I
read 255 and I read 0. After it, I reads 7 and the others still 255. Slots 126
and 127 stayed 0. No other switch setting changed apart from the known drift,
and a full snapshot differs from the previous one only in switches. A likely
reading, not proven, is that the table was never stored, read as 0 by default,
and the first write created it with erased flash bytes. v4 shows an unknown
type such as 255 as its default, 0. What the firmware does with 255 is unknown.
switch-restore writes only I, so it cannot undo this. switch-set now refuses to
run on such a table. The full undo needs the all-keys
form, which switch-all sends as three pages of 56, 56 and 16 types.

Live result on 2026-12-23: after switch-all mechanical a full snapshot shows 67
slots at 7 and 61 at 0, so the 255s are gone. Only switches differs from the
snapshot before the switch type work. This confirms the all-keys form. With
debounce still 5, chatter 120 gave 5 suspects in 778 presses: O 2, A 1, S 1,
L 1, gaps 0.9 to 2.5 ms. That is 0.64%, against 18 in 1814 (0.99%) over the two
earlier runs. By the limits set beforehand, 3 or more is no clear effect, and a
drop this size happens by chance about one time in four. Type 7 with debounce 5
therefore does not filter these bounces. O has 5 of all 23 suspects in the
three typing runs.

Then debounce-set 10, confirmed as 0a in a full snapshot, with type 7 kept. One
suspect in 865 presses, on T, gap 1.1 ms. That is 0.12% and counts as improved.
At the original 0.99% rate about 8.6 were expected, and 1 or fewer would happen
by chance under 1% of the time. Against type 7 with debounce 5 alone the
evidence is weaker, about 9%. Debounce 10 with type 0 was not tested, so whether
type 7 matters is open. One bounce of 1.1 ms still got through, so this is not a
plain 10 ms filter. Presses were just under the 950 aimed for. Both
settings survived a USB replug: a snapshot 14 seconds after reconnecting differs
only in the drifting top_deadzone slot 126. The board has a battery, so this
does not show that they survive a full power loss.

With I at 7 and the rest at 255, a 90 second run of mostly I taps gave 363
presses, about 137 of them I, with no double on I and one on A, 0.8 ms. There
was no matching run before the change, so this is encouraging, not proof.

The owner's board has a rotary knob and no Insert key. The vendor base map puts
Insert at slot 85, and decode still shows that name. Slots 90 to 92 hold volume
down, volume up and mute, so they are probably the knob, and slot 85 is
probably unused. The press
is confirmed, turning is not. The vendor drawing puts Insert outside the grid.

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
claiming a complete recovery image. All writes except main RGB, picture slot 4,
debounce, switch types and single keys on layers 0 and 3 remain disabled.

## Yunzii IF68 (36B0:30EE)

VIA over raw HID (usage FF60:61, 32 bytes, no report id), as in QMK's via.c.

Observed on 2026-12-24, wired:
- 05 (key), 15 (knob) and 07 (lighting) take effect and read back.
- 09 03 stores the lighting. A new setting survived a replug.

The screen, from Yunzii's web tool (`getScreenMode`, `openScreenMode`), observed
on 2026-12-24:
- `aa e2`: asks about the screen. Byte 8 of the reply is 1 if it is open.
- `aa e0`: opens it. The tool repeats this every 400 ms until the screen shows up
  as a USB HID device with usage 00FF:1. It has no request to close it.
  Replies repeat the request. The settings of the keyboard stayed as they were.
- What appears is 1919:1919 "IF68 Gaming Keyboard LCD": interface 00 is a mouse,
  interface 01 has usage 00FF:1 and 64-byte reports both ways without an id.
  It was gone again minutes later. Whether it leaves by itself is not known.
- Reports starting with d1 or d2 are status messages, not replies.

The clock of the screen, from `syncTime`, observed on 2026-12-24. The screen
showed the right time, and its replies repeated the requests. Offsets are from
the first data byte of the 64-byte report:
- `aa 10` begins and `aa 11` ends.
- `aa 17` with 56 at 5, then one digit per byte from 8: year 4, month 2, weekday 1
  (Sunday 0), day 2, hour 2 (24 hours), minute 2, second 2.

Pictures of the screen, from the web tool, observed on 2026-12-24 with one picture:
- `aa 12` with 56 at 5, between begin and end: width at 20 and height at 22 of the
  reply, both little endian. This one is 200 by 480.
- `aa 1b` with 56 at 5 begins. `aa 1d` with 1 at 5 and the number of 64 KiB blocks at
  8 erases, and the tool then waits 500 ms per block. `aa 1e` writes: address at
  2 to 4, little endian, length at 5, up to 56 bytes from 8. `aa 1a` leaves, then the
  clock is set and `aa 11` ends.
- A picture is four zero bytes, then RGB565, high byte first, row by row from the
  upper left. It is not turned or mirrored.
- 3429 writes took about 9 seconds. Every reply repeated the whole request.
- After erasing 3 blocks and writing 192004 bytes, other pictures had turned white
  too. Erased flash reads as white, so the erase probably covers more than it was
  asked for. Not proven.
- During an upload the screen shows a download page. It then goes back to the page it
  was on, so a new picture is seen at once only from the picture page.

### GIFs on the IF68's screen
From Yunzii's tool. This order worked live on 2026-12-24. Same layout as the pictures:
- `aa 14` (56 at 5) reads the list. From byte 8: 0, number of GIFs, blocks in use, then
  for each GIF its first block, 0 and its length in 3 bytes, little endian.
- `aa 15` writes the list in three parts: 56 bytes at 0, 56 at 56, 16 at 112. `aa 16`
  (56 at 5) ends it. `aa 18` (1 at 5, blocks at 8) erases, then 500 ms per block.
- `aa 19` writes data like `1e`. Then `1a`, the clock, `11`. There is no `1b` here, unlike
  what keyscreen reports for the QK108.
Observed on 2026-12-24: a counter of 20 s at 10 frames per second, sent while it played,
counted without white or broken parts. Each frame was in flash at least 818 ms before
its time. The corner colors are right.
Also observed: `10`, the list, `11` and `1a` switch to another file in flash in 183 ms or
less, with no download page. `14` then reads back the list as sent. During the upload
itself garbage showed for a while (the owner does not mind), probably because the old GIF, whose flash was being
rewritten, was still playing. Not proven.
Between `10` and `11`, a list that covers only the first block followed by `18` erased
that block while the file in the second one was showing and stayed whole. `19` then wrote
the first block again. Three times in a row, no download page.
From keyscreen (QK108, not seen here): byte 7 of a reply is 0f if refused, and the screen
reads about 3 frames ahead.
The format QGIF is described in src/qgif.rs.

## Semitek GK6X (older GK64 and GK68)

Observed on 2026-12-25 from sysfs only: USB 1ea7:0907 bcdDevice 0300, SEMITEK
"USB-HID Gaming Keyboard", serial SN0000000001. Interface 01 is vendor usage
FF00:50 with 64-byte unnumbered input (endpoint 83) and output (04) reports. The
kernel driver is semitek. The owner says this one is a GK64.

`gk68 semitek-identity` read it live on 2026-12-25, twice with the same result:
01 01 gave 1064209005010000 (firmware 90206410, version 1.05) and 01 08 gave
09002627ffff7c48 (model 656801801). GK6X lists that pair as "GK64 RGB". So the packet
format, both checksums and these two requests are confirmed. Many 64 and 68 key models share this USB identity.

Everything below except 01 01 and 01 08 is from other people's work and was not tried here:
[wgwoods' notes](https://gist.github.com/wgwoods/3b436da2097f17225cede02d7cfcb768)
and [GK6X](https://github.com/pixeltris/GK6X) (code MIT, its Build/Data proprietary).

Packets: command, subcommand, LE16 offset (in answers byte 2 is the result, 1 is
good), 0, payload size up to 56, LE16 CRC-16/CCITT-FALSE over all 64 bytes with the
CRC zero, payload from 8.

| Request | Meaning |
| --- | --- |
| 01 01 | LE32 firmware id, minor, major version |
| 01 08 | LE32 model, LE16 unknown, LE16 CRC of those 6 bytes |
| 01 09 | Two buffer sizes |
| 03 | Restart, 03 02 into the bootloader. Never send |
| 0b layer | Switch layer: 1 base, 2 to 4 saved layers, 5 driver |
| 0c | Ping. GK6X sends it after about 300 ms of silence |
| 15, 16, 17, 1a | Driver layer: macros, keys, config, live lighting |
| 21 layer type | Erase one kind of data of a layer |
| 22, 25, 26, 27, 31 | Then write its keys, macros, press lighting, lighting, Fn keys |

GK6X says the driver layer works only while software is connected. That it leaves the
saved layers alone is an assumption to test. No request to read a layer is known.

### Live lighting on the driver layer

Live on the owner's GK64 on 2026-12-25. Order: 0c, 0b 05, ten 1a 01, 1a 02, with a 0c at
least every 200 ms, and 0b 01 to go back.

- 1a 01: LE24 offset at 2, size at 5 (56, the last 24), data from 8. 132 lights of
  R G B and a fourth byte, sent as 100. 1a 02 ends the picture. Accepted answers
  have result 1 at byte 2. 0b and 0c echo the request with result 0.
- Whole pictures of 11 packets: 10.8 per second. Sending only the changed parts, then
  1a 02, works too: 56 per second when one key changes.
- Before that, three runs got no answer to 1a or 17 at all, while 0b and 0c were
  answered within 50 ms. Those sent 0b 05 first, without a 0c before it, and tried
  once. In one of them 17 01 had no answer either, nor in the probe that also read
  01 09 (0e08000000000000). Whether the 0c first or a keyboard that was awake made
  the difference is not known.
- The owner watched the last run: only Escape lit, so it is light 0 here. The saved
  reactive lighting did not react meanwhile and came back by itself after 0b 01.
  After a later run the last picture stayed on. Since then all lights are
  turned off before 0b 01, and the owner says that is good.
  The color was cyan, so R G B is right, and keys typed as usual on the driver layer.

### Reading back and saved lighting

All handlers in [wgwoods' disassembly](https://github.com/wgwoods/gk64-python) of an
older GK64 firmware (BBD8) were looked at on 2026-12-25. None returns stored keys, macros
or lighting, so a layer cannot be read there. In it 1f erases, and 04 copies RAM:

- 04 01 with LE16 offset at 2 and size at 5: 512 bytes, LE32 presses of 128 keys. Live
  here on 2026-12-25: 64 keys have counts. 04 02 clears them. Never send.
- 04 03: 128 bytes, up to 200 per key, probably faults. Not tried. 04 04 clears them.

Lighting of layer 3, live on 2026-12-25: 21 04 06 erases it (answer 21 00), then 27 04
with LE24 offset at 2 and size at 5, answered by 27 01. That firmware compares each
block with what it stored first. Then 0b 04 changes to it. Data: 32 slots of LE32 frames
offset, frames, rules offset, rules. A frame is 00, hold 01, LE16 528, and R G B ff for 132
lights. All slots point at one frame. The owner confirmed
the look on 2026-12-25, also after a replug. The keyboard starts on the last used layer.

Key numbers, by semitek-learn on 2026-12-25: in src/semitek/keys.rs. K was pressed for
Escape, which moved all from K on by one. Moved back, all 64 match the vendor's numbers for
this model, and the same 64 have counts.

Keys of layer 3, from GK6X and that firmware. The owner stored Caps Lock as Escape on
2026-12-25: all blocks were accepted and the layer typed. Caps Lock then sent
Escape there, and still Caps Lock on the base layer. 21 04 01 erases
them, then 22 04 with LE16 offset at 2 and size at 4 (not 5), 14 LE32 keys each, 112 in
all. 22 00 is the good answer, 02 and 03 are failures, and busy gets no answer. Values:
ffffffff built in, 0200UUMM a HID usage and modifier bits, 02000000 nothing, 030000MM media.

Fn combos of layer 3, confirmed by the owner on 2026-12-25 with Fn+M as mute: the same with 21 04 07 and 31 04. In that firmware
a combo left at ffffffff is the built-in one, and Fn+Q, W, E and R are such combos
(0a060001 to 4), so ours never replace those four.

Macros of layer 3, from GK6X and that firmware. The owner ran both of the example on 2026-12-25: 21 04 04 erases them,
then 25 04 like the keys, 512 bytes for each macro: aa 55, CRC of the steps, number of
steps, id, mode (1 play N times, 2 while held, 3 until pressed again), N. Steps of 4
bytes: usage, modifiers, 1 down or 2 up, 1 key. Or LE16 ms, 0, 3 for a wait. A key with
0a0100NN plays id NN. The firmware lets go of all keys when mode 1 ends. We use only that.

Live lighting, 2026-12-25: one 1a 01 went unanswered for 250 ms during a ripple in
the owner's run. 240 moving pictures and four more ripples after that had no such error. Why is
unknown. Parts are now sent up to 4 times.

Keys of the driver layer, confirmed by the owner on 2026-12-25: 16 01 keys and 16 02 Fn combos, LE16 offset
at 2, size at 5, good if byte 2 of the answer is 1. RAM only, and that firmware loads the
tables anew at each change of layer. Macro keys only tell the computer there: 18 01, id,
and 1 down or 0 up. It plays them with 15 02: modifiers at 8 and up to 4 usages at 9,
until the next 15 02. In that firmware these are kept apart from the keys that are really
down. Confirmed by the owner on 2026-12-25. 15 04 and 18 04 tell which keys are pressed and are never used.

Vendor shortcuts for this model, only Fn+R tried: Fn+Q driver layer, Fn+W, E, R layers 1
to 3, Fn+[ and ] effects, Fn+Esc+Q clears all settings.

Other people's findings, not confirmed here:
- [GK64-RGB](https://github.com/BrianLima/GK64-RGB) (GPL, facts only, do not copy), GK64
  model 655491084: the keyboard drops commands that overlap and can ignore the driver
  layer right after it wakes up, so it tries up to 8 times. The layer lapses about 2 s
  after the last ping. There Escape is light 22, not 0 as here.
- [signalrgb-skyloong-sk61](https://github.com/pablosuarez999/signalrgb-skyloong-sk61)
  (MIT): 17 01 with effect, sub effect, brightness 0 to 20, speed, direction, R G B, and
  a mask of what to change. f0 01 is live colors. 16 01 and 16 02 set the driver
  layer's keys and Fn keys, in RAM only.
- [GK61-RGB-Software](https://github.com/igoigoigoigo/GK61-RGB-Software) (MIT) documents
  the stored lighting of 27.

The keyboard can also send 0b (layer changed), 15 04 and 18 (keys pressed) by itself.
Those with keys are skipped and never shown.

## Keyhive UT47.2 (a103:0472), VIA 9

Observed on 2026-12-25 with `ut472-read`: interface 01 has the same report descriptor as
the IF68. 01 answers version 9. 02 04 (firmware version) is refused with ff, since QMK
has it from VIA 11 on (0.19). 11 says 4 layers, and 12 reads them, 4 rows of 12.

- Lighting: 08 with 80 brightness, 81 effect, 82 speed, 83 hue and saturation. The value
  starts at byte 2 (via.c of QMK 0.14.0). It answered 255, 7, 0 and 0/255.
- Keycodes are those of quantum_keycodes.h in QMK 0.13.0 to 0.17.0 with VIA_ENABLE, where
  MI_VEL_1 is the same as MI_VEL_0 and mouse keys start at f0. All special keys of the stock
  layout agree: 5102 and 5101 hold a layer, 5cc2 is light on/off, 5cd9 Shift/Enter, 5c00
  the bootloader. Versions up to 0.12.0 do not agree.
- By that list 5cde is EEPROM_RESET. Not seen on the board, so 5cda to 5cdf are all avoided.
- Writes, from via.c and rgblight.c of QMK 0.13.0, and working live on 2026-12-25: 05 layer row col
  code sets a key and stores it at once. 07 with 80, 81 or 83 sets lighting in RAM, 09 stores it.
- By that code a rainbow ignores a new hue and breathing a new brightness, and while the
  light is off only a second 81 sets the effect. So color is set while it shows solid (1).
- The speed is not in the 32 bits that are stored with the rest, so we never change it.

## Keychron K6, stock firmware (05ac:024f)

Seen on 2026-12-25: product "Keychron K6", bcdDevice 0108, no VIA interface. Interface 00
is the keyboard and also has a 64-byte feature report without an ID.

Tried on that one, which its owner believes has the white backlight: 04 05 and 04 02 were
sent in three runs. The keyboard took them, but every read of the answer had 0 bytes, for 2 s.
So this firmware seems not to have the protocol. It stayed connected. Nothing else was
sent. Keychron's updater files (looked at, never run) name the chips: SN32F260 for white,
file "K6-white-V1.08_200403", and SN32F240B for RGB, V1.12. This board's bcdDevice 0108 fits
the white one. The firmware inside is encrypted and was not opened. The document's
protocol was only seen on RGB boards. SonixQMK has a port for the white K6
(keyboards/keychron/k6/white, SN32F260). Not flashed yet.
By the SN32F260 manual (1.7): 32 KB of flash, of which 2 KB are its boot loader, and 2 KB of
RAM. With P3.5 low at power on it stays in the boot loader. The port's branch
sn32_master has a VIA keymap for it.

For flashing it, from sources only, nothing tried:

- Stock 1.08 without encryption: Keychron_K6_White_v1.0_260.bin of SonixQMK's
  Mechanical-Keyboard-Database, 30720 bytes, sha256 starts with a314d581cf054973. It has
  "Keychron K6", 05ac:024f and 0108 inside, like this board. The hot-swap file is the same,
  the optical one says 0109. The copy is third party, not from Keychron. A copy is in
  ~/.local/state/gk68/k6-stock, never in git.
- SonixFlasherC flashes this family on Linux. The chip's boot loader is 0c45:7010. The tool
  can ask stock firmware to start it with two words on the feature report. This stock file
  compares them with 5a8942aa cc6271ff, which the tool calls hfd, and not with its default
  5aa555aa cc3300ff (sonix). So never send either by accident.
- Source: branch sn32_master of SonixQMK/qmk_firmware (917a76c), keychron/k6/white/ansi. Its
  own via keymap does not compile, since it wants colored lights. A copy, via_white, answers
  VIA's rgblight commands for brightness, effect and speed from the LED matrix, with color as
  0. It built offline on 2026-12-25 with Debian's arm-none-eabi-gcc 12.2: 26916 bytes from
  0x200 to 0x6b24. Its emulated EEPROM starts at 0x7200, so 1756 bytes are free. The linker
  allows up to 0x7800 and would not notice an overlap, so check that for every build.
- The first 0x200 bytes are for a start program, SonixQMK/sonix-keyboard-bootloader v1.0.0,
  jumploader-keychron_k6_white.bin (sha256 starts with 45a9d6832e434476). It starts the
  boot loader if there is no valid firmware, P3.5 is low, "bldr" is in RAM at 0x20000780, or
  Backspace is held while plugging in. The released file reads P0.13 and drives P2.4, which
  is Backspace in the port's matrix. Our own compile of its source differs from the release.
- QMK's own bootloader_jump leaves its note at 0x200007fc, where the start program's stack
  overwrites it. via_white writes "bldr" at 0x20000780 instead, for the RESET key and for
  holding Esc. Built, not tried.
- By the manual (12.4.2) the chip checks P3.5 before it runs user code, so that should work
  whatever was flashed. Where P3.5 is on the K6 board is not known yet.
  It is pin 25 of the LQFP48 package. Under the spacebar of the owner's board are six unlabeled
  pads: two vertical, and a row of four that starts with a square one. The RGB K6 differs: a
  guide's photo bridges a single pad and the end of its row of four, not its vertical pair. So
  find BOOT with about 1 kOhm from the USB shell to one pad at a time while plugging in, until
  0c45:7010 shows up. Never bridge pads directly before they are known.
- Stock's jump to the boot loader (0x1fff0009, at 0xf8) follows that comparison directly. It
  first clears 256 bytes of USB memory (0x4005c040 window), no flash.
- k6-full.bin is the start program, via_white (26904 bytes, 1768 free), ff for the settings,
  and stock's last word aaaa5555, 30720 bytes in all. Written at offset 0 with -k, the tool
  checks the sum of the whole chip: 788d. What that last word does is not known.
- Live on 2026-12-25, run by the owner: sonixflasher 3.1.0 (e6ba5db) with -v 05ac/024f -i -r hfd
  started the boot loader and read SN32F26X, 30 KB, CS1, checksum 9122. It answered as
  05ac:024f in the same run. Nothing was written to flash.
- 9122 is what stock gives after its factory reset. The routine at 0x2da0 copies the defaults
  at 0x6000 to the settings at 0x6200 (512 bytes) and clears 256 bytes at 0x6400. The file
  as published gives fd02, with that applied 9122. The sum is the 16-bit words of all 30 KB,
  as in stock's own check at 0x52d0. So the file is very likely what is in the board. Changed
  settings change the sum. ~/.local/state/gk68/k6-qmk/stock-to-flash.bin has it applied.
- CS1 means the flash cannot be read out. By the manual (11.8.1), going to CS0 erases all
  of it, and the tool does that before the first write. So the first flash is one way
  for the original, and going back uses that file.
- Without -j, offset 0 becomes 0x200 on this chip, unless -k is given. So stock and
  k6-full.bin need -k. With another offset only the last 4 bytes are checked.
  The tool may pad the file it is given.
- To flash: sonixflasher -v 05ac/024f -r hfd -k -f k6-full.bin. If it stops halfway, leave the
  cable in and run it again without -r hfd, as 05ac/024f or 0c45/7010, whichever lsusb shows.
  Back to stock: hold Backspace while plugging in, then -v 0c45/7010 -k -f stock-to-flash.bin.
  The new firmware is 3434:fe0a.
- Tried once by the owner on 2026-12-25: the tool sent CS1 to CS0, waited about 0.5 s for the answer,
  gave up and sent no firmware. The loader then answered nothing (-i timed out five times).
  After a replug nothing showed up on USB, so an empty chip does not seem to start its
  loader by itself here. On a board with CS1, expect to need the boot pin after that step.

The rest is not from this board. Sources: "Game Keyboard Communication Protocol", a
translated document attached to OpenRGB issue 1790 and said to be from Keychron, recordings
of a K3 v2 in the same issue, and OpenRGB's KeychronKeyboardController (GPL, facts only).

- A command is 04 CMD, with the number of 64-byte pages at bytes 8 and 9. The answer is the
  same with 01 at byte 3. The pages follow, 10 ms apart. 04 02 ends it, and its answer has
  a checksum at bytes 4 to 7.
- Reads: 05 information (2 pages), 10 keys, 12 lighting, 14 macros, 16 game mode.
- Writes: 11 keys, 13 lighting, 15 macros, 17 game mode, 18 and 19 customization on and off,
  f0 start the effect, f1 to f3 live lighting. ab is a challenge for the checksum.
- The recordings show 19, ab, 13, 02 and f0 with these answers. They show no reads.
- Recorded lighting: 18 pages. 20 effects of 16 bytes, which are mode, R, G, B, 0 0 0 0,
  full color, brightness, speed, direction, 0 0, aa 55. Then 9 pages with 80 R G B for each
  key, and one with the active effect. This differs from the document.
- The issue says the software for another keyboard broke the K3's light key until a
  factory reset with Fn+Z+J.
