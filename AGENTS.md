# GK68

Rust is the primary CLI. Keep gk68.py as an independent Python hidapi reference.
Read PROTOCOL.md before changing transport or interpreting any field. Update it
with evidence, distinguishing vendor code from actual wired observations.

- Standing approval from the owner on 2026-12-23: a new setter needs no separate
  approval if all of this holds. Otherwise ask first.
  - It is an ordinary, reversible setting (lighting, keys, Fn, macros, switch
    settings, debounce, sleep, polling) and v4 for model 2967 or the vendor's
    Dynamic RGB app shows its exact format.
  - A typed frame checks every field, and only that type can be sent. The read
    allowlist stays free of setters.
  - It checks the model, reads twice, saves the old state, writes, then reads
    back the whole affected area and not only the changed field. A one-key 65
    write once changed every other key.
  - It undoes itself on a mismatch, and if it could stop typing, unless the owner
    confirms by typing.
  - The first live write of a new opcode goes to an unused layer or slot, or
    the smallest change possible, and is undone.
  - The handoff names the new opcode, what it can change and what is unknown.
- Agents may run our checked write commands on any supported board, since 2026-12-25, once
  the person at that board confirms the run. The reason: someone typing on a board while it
  is being written could break it, and that goes for every contributor. So a yes means hands
  off that board until the agent says it is done. Ask with the board, the exact command,
  what it changes and how it is undone, and ask them to use another keyboard meanwhile. If
  the yes was typed on that board, start with a 5 s wait. Say when it is done. One yes is for
  one run. On the owner's Semitek GK64 the older rule stays: say so before each run, while
  the owner keeps their hands off it. A phrase that confirms the typing layers is typed by
  that person, never by an agent. Agents do not flash, and the never list below still holds.
- Never flash, enter bootloader, reset, erase, pair, calibrate (1c, 1e), probe
  unknown opcodes or replay browser initialization. No raw command console.
- Write values come from typed arguments, choices from the GUI's fixed action
  list, theme files, vendor defaults, or
  intact files our own commands saved from a live read of this model and
  firmware. Snapshots never supply them.
- Current limits: 0c writes picture slot 4 only. 0a writes single keys on
  the layer of the active profile, never on an inactive one: that copies the whole
  active layer over it. The active profile is checked before every key frame.
  key-test wrote to an inactive layer and is retired. 10 writes single
  Fn combos in the Windows and Mac maps. fn-test passed live on 2026-12-24.
  Enter and Fn are never remapped. 65 writes only the
  switch type. switch-set is retired in favor of switch-all.
  0f (live colors) is ignored by the board and is not sent.
  gk68-notify alert (src/live_alert.rs) writes 07 twice per alert, only for named apps and
  at least 30 s apart. Do not animate with 07, its wear is unknown.
  03, 09 and 11 change one option at a time and passed option-test live on
  2026-12-24. 17 (OS detection) was ignored by the board and is never sent.
  The board has 32 macro slots, not 50. Never write slot 32 or up, it is
  picture storage. 0b so far only writes and erases the macro-test tap in an unused slot. Macros are
  parked: the board ignored three writes, so do not try other formats without
  asking. 04 switches profiles, and passed profile-test live on 2026-12-24. Slots
  that already hold data are not ours to overwrite without asking the owner.
- Approved exception, 2026-12-24: rgb-paint may replace the saved color of all
  effects, though only the one showing can be backed up. It must ask first.
- The Yunzii IF68 (src/via.rs, src/if68.rs) changes over VIA only, through
  src/live_via.rs. Approved by the owner on 2026-12-24 for lighting, keys and the
  knob under the GK68 rules: backup, full read back, undo, a typed phrase for
  the typing layers, Enter and Fn locked. They also approved experiments with
  the screen, at their own risk, but not flashing. Live writes as above.
  Never send VIA 0a (EEPROM reset), 0b (bootloader), 06 or 10 (resets), and never
  assign its LVGL_BOOT, RESET_BOOT, LVGL_OPEN or U_EE_CLR keys.
- Keyhive UT47.2 (src/ut472.rs): the owner approved key and lighting writes on 2026-12-25,
  under the IF68 rules and through src/live_via.rs. Shift/Enter and both layer keys are
  locked. Live writes as above, ut472-test first. Never assign 5c00 (bootloader) or
  5cda to 5cdf (the EEPROM reset is there) in its old numbering.
- Only keyboards that can be programmed are supported, as the owner decided on 2026-12-25. No
  remapping on the computer instead.
- Keychron K6 with white lights (SN32F260): its stock firmware cannot be programmed, so do
  not send it anything more. The owner wants to flash it, first with SonixQMK and VIA, maybe
  later with firmware of our own (2026-12-25). It is a spare, used by cable only. This is
  an exception to "never flash" for this one board. Agents only build and check files.
  The owner runs each flash, and dropped the condition of a tested way back that
  day, since it is a spare that can be opened.
- IF68 screen (src/screen.rs): aa e2 (ask) and aa e0 (open) worked live on
  2026-12-24. aa 10, 17 and 11 set its clock, which passed live too. The owner allowed
  replacing its pictures and GIFs without a backup on 2026-12-24, and does not
  mind wear. aa 12, 1b, 1d, 1e and 1a replace picture 1, which passed live.
  aa 14, 15, 16, 18 and 19 replace the GIFs (src/screen/live.rs), which passed live
  on 2026-12-24, also sending 19 while the GIF plays.
  Send 14 only at address 0, keep each erase under about 5 s, and never send 19
  after 1b: each of these froze a QK108.
- Semitek GK6X (1ea7:0907, src/semitek.rs), starting with the owner's old GK64. It
  is identified, and semitek-light-test (0b 01, 0b 05, 0c, 17, 1a) lights one key on the
  driver layer, accepted live on 2026-12-25. gk68-notify lights keeps a
  theme there with the same writes. semitek-save
  (21, 27, 0b 04) replaces the lighting of layer 3 only. semitek-counts reads 04 01.
  semitek-keys (21, 22, 0b 04) replaces the keys of layer 3 only, and undoes that unless
  a phrase is typed. semitek-fn (21, 31, 0b 04) does so for its Fn combos, never Fn
  with Q, W, E or R, which change the layer. semitek-layer FILE (also 25) replaces keys, Fn
  combos and macros of layer 3 together. Macros play once, and errors never show them.
  gk68-notify lights --keys FILE sends keys to the driver layer (16 01, 16 02), RAM only,
  and plays macros there (15 02) when 18 01 names one of ours. Other 15 and 18 are ignored.
  The window does the same through
  semitek::remap::save and semitek::saved::save. What layer 3 holds is only known from
  src/semitek/layer.rs, a private file with macros in it: never print it.
  Never send 04 02 or 04 04, they clear counters. Key press packets (15, 18) are never
  shown. The owner approved on 2026-12-25 writing the saved
  layers of the GK64 without a backup, since no way to read them is known. The
  other rules still apply: live writes as above, typed frames only, exact model
  and firmware, Enter and Fn locked. Try the driver layer first. Never send 03, it
  restarts the keyboard, also into its bootloader. Do not copy GK6X's Build/Data,
  it is proprietary.
- gk68-notify forwards every app unless some are named, as the owner decided. It
  never prints or logs message text. Our programs take turns on the IF68 through a lock file.
- Match the exact USB interface and feature descriptor. Confirm identity before
  settings reads. Never select by hidraw number alone.
- Keep original captures private, immutable by convention and outside git.
  The partial snapshot does not authorize edits. Before future writes, verify
  backup coverage and recovery for the affected state.
- Test offline first with cargo test --locked. Keep live tests separate. Close
  other configurators during captures. No concurrent device requests.
- Files in git say "the owner", never a name. No emails, machine names, home paths or
  personal circumstances either. That goes for docs, comments, fixtures and commit messages.
- Review and stage changes. The owner authors commits. The library holds
  everything that touches the keyboard. The CLI and gui/ (iced) are front ends
  that only call its checked functions. Keep raw sending private to it. Use the
  CyberPastel desktop palette. Test the GUI headless with iced_test. GUI writes
  start only inside an iced Task, so tests cannot reach the keyboard. The
  process must not exit during a write.
- Keep decode offline and support both unversioned Python/Rust files and
  schema 2. Keep the capture and validation plans in sync. Never use a
  snapshot to supply hardware command bytes.
- Treat macro pages as sensitive even for unassigned slots. Keep real
  payloads out of fixtures, logs, errors and git. Test with synthetic data.
- Resolve conflicts using model 2967's v4 driver and record the source.
  Preserve unknown values. Flag possible request echoes and never claim
  restore coverage on the strength of identical reads alone.
