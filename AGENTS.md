# GK68

Rust is the primary CLI. Keep gk68.py as an independent Python hidapi reference.
Read PROTOCOL.md before changing transport or interpreting any field. Update it
with evidence, distinguishing vendor code from actual wired observations.

- Keep hardware operations read-only. Never flash, enter bootloader, reset, pair,
  probe unknown opcodes or replay browser initialization. No raw command console.
- Match the exact USB interface and feature descriptor. Confirm identity before
  settings reads. Never select by hidraw number alone.
- Keep original captures private, immutable by convention and outside git.
  The partial snapshot does not authorize edits. Before future writes, verify
  backup coverage and recovery for the affected state and get explicit approval.
- Test offline first with cargo test --locked. Keep live tests separate. Close
  other configurators during captures. No concurrent device requests.
- Review and stage changes. The owner authors commits. Keep future GUI separate
  from transport and use the CyberPastel desktop palette.
