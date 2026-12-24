# GK68

Rust is the primary CLI. Keep gk68.py as an independent Python hidapi reference.
Read PROTOCOL.md before changing transport or interpreting any field. Update it
with evidence, distinguishing vendor code from actual wired observations.

- Keep hardware operations read-only, with one exception approved by the owner
  on 2026-12-23: opcode 07 (main RGB), sent only by rgb-test, rgb-set and
  rgb-restore as a range-checked rgb::Frame. rgb-test must restore the original
  from a fresh read. rgb-set must save the old setting before one write.
  rgb-restore accepts only intact files those commands saved from a live read,
  for the same model and firmware. Snapshots never supply write values.
  The owner runs live writes. Agents do not. Any other setter, or wider use of
  07, needs new explicit approval. Leave the read allowlist free of setters.
- The owner approved opcode 0c (custom picture) on 2026-12-23 for slot 4 only, sent
  by theme-set and theme-restore as theme::PictureFrame. Both read all pictures
  twice first and verify all five after. theme-set saves them before writing.
  Both may also send 07 to show slot 4 or to return to the saved lighting.
  Slots 0 to 3 are never written. The owner runs these too. Agents do not.
- The owner approved opcode 06 (debounce) on 2026-12-23, values 0 to 10 only, sent
  by debounce-set and debounce-restore as a DebounceFrame. debounce-set saves
  the old value before one write. The owner runs these too. Agents do not.
- The owner approved opcode 65 on 2026-12-23 for the switch type (fc) of the I key
  only, slot 50, values 0 and 7, sent by switch-set and switch-restore as a
  SwitchFrame. switch-set saves all per-key switch settings first, checks them
  all after, and undoes the change unless an i is typed. Any other
  single key or parameter needs new approval. The owner runs these too. Agents
  do not.
- The owner approved the all-keys form of 65 fc on 2026-12-23, sent only by
  switch-all. The 67 real keys get 7 or 0 and every other slot, with the knob
  and slot 85, gets 0. It saves first, checks all per-key switch settings after
  and returns to all zeros unless a phrase is typed. The owner runs it.
- The owner approved the 94 read (dynamic-light command) on 2026-12-23. Its
  setter 14 and the color stream 0f are not approved.
- Never flash, enter bootloader, reset, pair,
  calibrate (1c, 1e), probe unknown opcodes or replay browser initialization. No raw command console.
- Match the exact USB interface and feature descriptor. Confirm identity before
  settings reads. Never select by hidraw number alone.
- Keep original captures private, immutable by convention and outside git.
  The partial snapshot does not authorize edits. Before future writes, verify
  backup coverage and recovery for the affected state and get explicit approval.
- Test offline first with cargo test --locked. Keep live tests separate. Close
  other configurators during captures. No concurrent device requests.
- Review and stage changes. The owner authors commits. Keep future GUI separate
  from transport and use the CyberPastel desktop palette.
- Keep decode offline and support both unversioned Python/Rust files and
  schema 2. Keep the capture and validation plans in sync. Never use a
  snapshot to supply hardware command bytes.
- Treat macro pages as sensitive even for unassigned slots. Keep real
  payloads out of fixtures, logs, errors and git. Test with synthetic data.
- Resolve conflicts using model 2967's v4 driver and record the source.
  Preserve unknown values. Flag possible request echoes and never claim
  restore coverage on the strength of identical reads alone.
