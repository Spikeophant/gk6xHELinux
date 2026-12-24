//! Macros stored on the keyboard, and the first live test of writing one.
//! Slot contents may be private. Messages name slots, never what is in them.
use crate::keymap::actions;
use crate::live::Port;
use crate::live_keymap::{STUCK, assign_macro, macro_spot, preflight, put_key_back};
use crate::live_options::everything;
use crate::{Page, Result, hex, packet};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(500);
/// The vendor counts 50, but on the real board reads from 32 on return stored
/// pictures. Nothing may be written there.
pub const SLOTS: u8 = 32;
/// Still read and compared, to notice a write that lands past the end.
const READABLE: u8 = 50;
/// As read back. The vendor can send 280 bytes for these 256.
const SLOT_BYTES: usize = 256;
const PAGE: usize = 56;
/// Whole pages that fit in a slot, so nothing can run into the next one.
const PAGES: usize = 4;
/// An unused slot is filled with this.
const BLANK: u8 = 0xff;

/// One key going down or up, then a wait in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// Keyboard usage number.
    pub key: u8,
    pub down: bool,
    pub wait: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Macro {
    repeat: u16,
    steps: Vec<Step>,
}

impl Macro {
    /// Every key that goes down must come up again, or it would stay held.
    pub fn new(repeat: u16, steps: &[Step]) -> Result<Self> {
        let bad = |why: &str| Err(Error::other(why.to_owned()));
        if repeat == 0 || steps.is_empty() {
            return bad("A macro needs at least one step and one repeat");
        }
        let mut held: Vec<u8> = vec![];
        for step in steps {
            let usage = u32::from(step.key) << 8;
            if step.key == 0 || !actions().any(|v| v == usage) {
                return bad("Macros take plain keys and modifiers only");
            }
            // The firmware format has no zero wait.
            if step.wait == 0 {
                return bad("Each step needs a wait of at least 1 ms");
            }
            let at = held.iter().position(|&k| k == step.key);
            match (step.down, at) {
                (true, None) => held.push(step.key),
                (false, Some(at)) => {
                    held.remove(at);
                }
                _ => return bad("A key goes down twice, or up without being down"),
            }
        }
        if !held.is_empty() {
            return bad("A key would stay held down at the end");
        }
        let out = Self { repeat, steps: steps.to_vec() };
        // Four zero bytes end a macro, so they must fit as well.
        if out.data().len() + 4 > PAGES * PAGE {
            return bad("This macro is too long for one slot");
        }
        Ok(out)
    }

    fn data(&self) -> Vec<u8> {
        let mut out = self.repeat.to_le_bytes().to_vec();
        for step in &self.steps {
            let down = if step.down { 128 } else { 0 };
            out.push(step.key);
            if step.wait <= 127 {
                out.push(down | step.wait as u8);
            } else {
                out.push(down);
                out.extend(step.wait.to_le_bytes());
            }
        }
        out
    }

    /// Zero-filled whole pages, with the end mark always inside.
    fn pages(&self) -> Vec<[u8; PAGE]> {
        let mut data = self.data();
        data.extend([0; 4]);
        data.resize(data.len().next_multiple_of(PAGE), 0);
        data.as_chunks().0.to_vec()
    }
}

/// A checked 0b request, one page of a whole macro or of a blank slot.
pub struct MacroFrame([u8; 64]);

impl MacroFrame {
    fn page(slot: u8, page: usize, last: bool, data: &[u8; PAGE]) -> Result<Self> {
        if slot >= SLOTS || page >= PAGES {
            return Err(Error::other("Macro slot or page out of range"));
        }
        let mut out = [0; 64];
        out[..5].copy_from_slice(&[0x0b, slot, page as u8, PAGE as u8, last.into()]);
        out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        out[8..].copy_from_slice(data);
        Ok(Self(out))
    }

    fn all(slot: u8, pages: &[[u8; PAGE]]) -> Result<Vec<Self>> {
        let last = pages.len().wrapping_sub(1);
        pages.iter().enumerate().map(|(n, data)| Self::page(slot, n, n == last, data)).collect()
    }

    fn store(slot: u8, what: &Macro) -> Result<Vec<Self>> {
        Self::all(slot, &what.pages())
    }

    fn blank(slot: u8, pages: usize) -> Result<Vec<Self>> {
        Self::all(slot, &vec![[BLANK; PAGE]; pages])
    }

    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

type Slots = Vec<Vec<u8>>;

/// All four pages of every slot, without stopping at the end mark.
fn read_slots(dev: &mut impl Port) -> Result<Slots> {
    let mut all = vec![];
    for slot in 0..READABLE {
        let mut data = vec![];
        for page in 0..4 {
            let header = [0x8b, slot, page, 0, 0];
            let reply: Page = dev.query(header)?;
            if reply[..] == packet(header)?[1..] {
                return Err(Error::other("Macro read returned its own request"));
            }
            data.extend_from_slice(&reply);
        }
        all.push(data);
    }
    Ok(all)
}

fn unused(slots: &Slots, slot: u8) -> bool {
    slots.get(usize::from(slot)).is_some_and(|data| data.iter().all(|&b| b == BLANK))
}

/// Whether any key or Fn combo on the board plays this slot.
fn on_a_key(all: &Value, slot: u8) -> bool {
    let wanted = format!("{slot:02x}");
    let groups = all.as_object().into_iter().flatten();
    groups.filter(|(name, _)| name.starts_with("layer") || name.starts_with("fn_")).any(|(_, pages)| {
        pages.as_array().into_iter().flatten().filter_map(Value::as_str).any(|page| {
            (0..page.len() / 8).any(|i| {
                let key = &page[i * 8..i * 8 + 8];
                key.starts_with("09") && key[4..6] == wanted
            })
        })
    })
}

/// Slots other than `slot` that are not as before.
fn others_changed(got: &Slots, before: &Slots, slot: u8) -> Result<()> {
    let changed: Vec<String> = (0..usize::from(READABLE))
        .filter(|&n| n != usize::from(slot) && got[n] != before[n])
        .map(|n| n.to_string())
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    Err(Error::other(format!("OTHER MACRO SLOTS CHANGED: {}", changed.join(", "))))
}

fn send(dev: &mut impl Port, frames: &[MacroFrame], pause: &impl Fn(Duration)) -> Result<()> {
    for frame in frames {
        dev.write_macro(frame)?;
        pause(SETTLE);
    }
    Ok(())
}

/// Stores the macro, checks it, and erases it whatever happened. The second
/// result is how many bytes at the end of the slot did not go blank again.
fn store_and_erase(
    dev: &mut impl Port,
    slot: u8,
    before: &Slots,
    what: &Macro,
    pause: &impl Fn(Duration),
    out: &mut impl Write,
) -> Result<(Result<()>, usize)> {
    let frames = MacroFrame::store(slot, what)?;
    let blanks = [MacroFrame::blank(slot, 1)?, MacroFrame::blank(slot, PAGES)?];
    let sent = &frames[0].bytes()[8..];
    let written = send(dev, &frames, pause).and_then(|()| read_slots(dev)).and_then(|got| {
        others_changed(&got, before, slot)?;
        let data = &got[usize::from(slot)];
        if data[..PAGE] != sent[..] {
            // Only the test's own tap can be here, so it is safe to show.
            return Err(Error::other(if unused(&got, slot) {
                "the slot is still blank, so the keyboard ignored the write".into()
            } else {
                format!("the slot starts with {}, not {}", hex(&data[..12]), hex(&sent[..12]))
            }));
        }
        let rest = &data[PAGE..];
        let rest = match rest[0] {
            _ if rest.iter().any(|&b| b != rest[0]) => "changed to mixed data",
            BLANK => "kept",
            0 => "cleared to zeros",
            _ => "filled with another value",
        };
        let _ = writeln!(out, "Verified   the macro is stored. The rest of the slot was {rest}");
        Ok(())
    });
    // One page is enough if the rest was never touched.
    let mut left = SLOT_BYTES;
    for frames in &blanks {
        send(dev, frames, pause)?;
        let got = read_slots(dev)?;
        others_changed(&got, before, slot)?;
        left = got[usize::from(slot)].iter().filter(|&&b| b != BLANK).count();
        if left == 0 {
            break;
        }
    }
    // A slot is longer than the pages sent, so its tail may stay cleared.
    if left > SLOT_BYTES - PAGES * PAGE {
        return Err(Error::other(format!("{left} bytes of the slot are not blank")));
    }
    Ok((written, left))
}

/// One tap of F24 goes to an unused slot and is erased. As in the vendor's
/// app, a key gets the macro first. Here that is an empty Mac Fn combo.
/// The slots next to it are unused too, so a write that is longer than expected
/// cannot reach anything. The vendor fills slots from the lowest, and so does this.
pub fn macro_test(
    dev: &mut impl Port,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    const F24: u8 = 115;
    let _ = writeln!(out, "Reading everything first. This takes about 35 seconds.");
    let (id, _, maps) = preflight(dev, out)?;
    let spot = macro_spot(&maps)?;
    let all = everything(dev)?;
    let before = read_slots(dev)?;
    if read_slots(dev)? != before {
        return Err(Error::other("Macro reads disagree. Nothing was written"));
    }
    let slot = (1..SLOTS - 1)
        .find(|&n| (n - 1..=n + 1).all(|n| unused(&before, n)) && !on_a_key(&all, n))
        .ok_or_else(|| Error::other("No unused macro slot. Nothing was written"))?;
    let tap = [true, false].map(|down| Step { key: F24, down, wait: 10 });
    let tap = Macro::new(1, &tap)?;
    save(&json!({"kind": "macro_test_original", "identity": id, "slot": slot,
        "data": hex(&before[usize::from(slot)])}))?;

    const KEY: &str = "Fn+A in the Mac map";
    let _ = writeln!(out, "Writing    slot {slot} on {KEY}, then one F24 tap in the slot");
    let assigned = assign_macro(dev, spot, slot, &maps, &pause);
    let stored = match assigned {
        Ok(()) => store_and_erase(dev, slot, &before, &tap, &pause, out),
        Err(e) => Ok((Err(e), 0)),
    };
    // The key goes back whatever happened to the slot.
    if let Err(e) = put_key_back(dev, spot, &maps, &pause) {
        let first = match &stored {
            Ok((Ok(()), _)) => String::new(),
            Ok((Err(e), _)) => format!(" Before that: {e}."),
            Err(e) => format!(" Slot {slot}: {e}."),
        };
        return Err(Error::other(format!("{STUCK} for {KEY}: {e}.{first}")));
    }
    let (written, left) = stored.map_err(|e| {
        Error::other(format!("{STUCK} for macro slot {slot}: {e}. No key plays this slot"))
    })?;
    let _ = writeln!(out, "Undone     slot {slot} and {KEY}");
    if left > 0 {
        let _ = writeln!(out, "Note       {left} bytes at the end of the slot did not go back to blank");
    }
    let _ = writeln!(out, "Reading everything again to compare.");
    let after = everything(dev)?;
    let own = format!("macro{slot}");
    let groups = all.as_object().into_iter().flatten();
    let differ: Vec<&str> = groups
        .filter(|(name, old)| after[name.as_str()] != **old && (left == 0 || **name != own))
        .map(|(name, _)| name.as_str())
        .collect();
    if !differ.is_empty() {
        return Err(Error::other(format!("CHANGED BY THE TEST: {}", differ.join(", "))));
    }
    written.map_err(|e| Error::other(format!("No macro was stored, and all is undone: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{FnFrame, KeyFrame};
    use crate::layout::MAC;
    use crate::live_debounce::DebounceFrame;
    use crate::live_switch::SwitchFrame;
    use crate::rgb::Frame;
    use crate::snapshot::{Header, tests::fixture};
    use crate::theme::PictureFrame;

    #[derive(Clone)]
    struct Sim {
        slots: Slots,
        /// The Mac Fn map. A macro is ignored unless a key here plays its slot.
        combos: Vec<u8>,
        key_writes: usize,
        keys_ignored: Vec<usize>,
        writes: Vec<[u8; 64]>,
        reads: usize,
        /// What a write does to the pages it does not mention.
        clears: Option<u8>,
        ignored: Vec<usize>,
        /// The first byte of a macro arrives changed.
        garbles: bool,
        /// This write also lands in the slot after.
        spills: Option<usize>,
        /// Layer 0 has a key that plays this slot.
        used: Option<u8>,
        wrong_model: bool,
        unstable: bool,
        rate: u8,
        hidden: bool,
    }

    /// Shaped like the real board: some old data, zeroed slots, the rest blank.
    fn sim() -> Sim {
        let mut slots = vec![vec![BLANK; SLOT_BYTES]; READABLE.into()];
        for (n, slot) in slots.iter_mut().enumerate().take(6) {
            slot.fill(0);
            slot[..4].fill(n as u8 / 2);
        }
        Sim {
            slots,
            combos: MAC.iter().flat_map(|v| v.to_be_bytes()).collect(),
            key_writes: 0,
            keys_ignored: vec![],
            writes: vec![],
            reads: 0,
            clears: None,
            ignored: vec![],
            garbles: false,
            spills: None,
            used: None,
            wrong_model: false,
            unstable: false,
            rate: 0,
            hidden: false,
        }
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            self.reads += 1;
            let mut out = fixture(h)?;
            match h[0] {
                0x8f if self.wrong_model => out[1] = 0x98,
                0x83 => out[2] = self.rate,
                0x84 => out = packet(h)?[1..].try_into().unwrap(),
                0x90 if h[1] == 1 => {
                    let at = usize::from(h[4]) * 64;
                    out.copy_from_slice(&self.combos[at..at + 64]);
                }
                0x8a | 0x90 => {
                    out[10..15].copy_from_slice(&h);
                    if let (Some(slot), [0x8a, 0, _, 0, 0]) = (self.used, h) {
                        out[36..40].copy_from_slice(&[9, 0, slot, 0]);
                    }
                }
                0x8b => {
                    let at = usize::from(h[2]) * 64;
                    out.copy_from_slice(&self.slots[usize::from(h[1])][at..at + 64]);
                    // Past the end mark, where only read_slots looks.
                    if self.unstable && h[1..3] == [0, 3] {
                        out[0] = self.reads as u8;
                    }
                }
                _ => (),
            }
            Ok(out)
        }
        fn write_macro(&mut self, frame: &MacroFrame) -> Result<()> {
            let b = *frame.bytes();
            assert_eq!(b[..8].iter().fold(0u8, |a, &x| a.wrapping_add(x)), 255);
            self.writes.push(b);
            let n = self.writes.len();
            let wanted = [9, 0, b[1], 0];
            if self.ignored.contains(&n) || !self.combos.chunks(4).any(|key| key == wanted) {
                return Ok(());
            }
            let (slot, at) = (usize::from(b[1]), usize::from(b[2]) * PAGE);
            if let (Some(fill), 0) = (self.clears, b[2]) {
                self.slots[slot].fill(fill);
            }
            self.slots[slot][at..at + PAGE].copy_from_slice(&b[8..]);
            if self.garbles && b[8] != BLANK {
                self.slots[slot][at] += 1;
            }
            if self.spills == Some(n) {
                self.slots[slot + 1][..8].fill(0);
            }
            if self.hidden {
                self.rate = 1;
            }
            Ok(())
        }
        fn write_key(&mut self, _: &KeyFrame) -> Result<()> {
            panic!("layers are not for testing")
        }
        fn write_fn(&mut self, frame: &FnFrame) -> Result<()> {
            let b = frame.bytes();
            assert_eq!(b[..4], [0x10, 1, 0, 9], "only Fn+A for Mac");
            self.key_writes += 1;
            if !self.keys_ignored.contains(&self.key_writes) {
                self.combos[36..40].copy_from_slice(&b[8..12]);
            }
            Ok(())
        }
        fn write_rgb(&mut self, _: &Frame) -> Result<()> {
            panic!()
        }
        fn write_picture(&mut self, _: &PictureFrame) -> Result<()> {
            panic!()
        }
        fn write_debounce(&mut self, _: &DebounceFrame) -> Result<()> {
            panic!()
        }
        fn write_switch(&mut self, _: &SwitchFrame) -> Result<()> {
            panic!()
        }
    }

    fn test(dev: &mut Sim) -> (Result<()>, String, Option<Value>) {
        let (mut out, mut saved) = (vec![], None);
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        let result = macro_test(dev, keep, |_| (), &mut out);
        (result, String::from_utf8(out).unwrap(), saved)
    }

    fn step(key: u8, down: bool, wait: u16) -> Step {
        Step { key, down, wait }
    }

    #[test]
    fn encodes_like_the_vendor() {
        let steps = [step(4, true, 10), step(4, false, 127), step(225, true, 128), step(225, false, 1000)];
        let data = Macro::new(258, &steps).unwrap().data();
        assert_eq!(data, [2, 1, 4, 0x8a, 4, 0x7f, 225, 0x80, 0x80, 0, 225, 0, 0xe8, 3]);
        let frames = MacroFrame::store(7, &Macro::new(1, &steps[..2]).unwrap()).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].bytes()[..16], [0x0b, 7, 0, 56, 1, 0, 0, 0xb4, 1, 0, 4, 0x8a, 4, 0x7f, 0, 0]);
        assert!(packet([0x0b, 7, 0, 56, 1]).is_err(), "the setter stays out of the read list");
        assert!(MacroFrame::blank(SLOTS, 1).is_err() && MacroFrame::blank(0, 5).is_err());
    }

    #[test]
    fn macros_go_only_on_empty_mac_combos() {
        assert_eq!(FnFrame::play(1, 9, 5).unwrap().bytes()[8..12], [9, 0, 5, 0]);
        assert!(FnFrame::play(1, 9, SLOTS).is_err() && FnFrame::play(0, 9, 5).is_err()
            && FnFrame::play(1, 82, 5).is_err());
        // Ordinary key writes still refuse macros.
        assert!(KeyFrame::new(3, 3, 0x0900_0500).is_err() && FnFrame::new(1, 9, 0x0900_0500).is_err());
    }

    #[test]
    fn long_macros_keep_their_end_mark_and_stay_inside_the_slot() {
        let taps = |n: usize| -> Vec<Step> {
            (0..n * 2).map(|i| step(4, i % 2 == 0, 5)).collect()
        };
        for n in 1..=54 {
            let made = Macro::new(1, &taps(n)).unwrap();
            let frames = MacroFrame::store(0, &made).unwrap();
            let body: Vec<u8> = frames.iter().flat_map(|f| f.bytes()[8..].to_vec()).collect();
            assert!(frames.len() <= 4 && body[made.data().len()..].iter().filter(|&&b| b == 0).count() >= 4);
            let last: Vec<u8> = frames.iter().map(|f| f.bytes()[4]).collect();
            assert_eq!(last.iter().rposition(|&l| l == 0).map_or(0, |i| i + 1), last.len() - 1);
            assert_eq!(last.last(), Some(&1));
        }
        assert!(Macro::new(1, &taps(55)).is_err());
    }

    #[test]
    fn refuses_macros_that_could_hold_a_key() {
        for steps in [
            &[][..],
            &[step(4, true, 1)],
            &[step(4, false, 1)],
            &[step(4, true, 1), step(4, true, 1), step(4, false, 1)],
            &[step(4, true, 0), step(4, false, 1)],
            &[step(0, true, 1), step(0, false, 1)],
            &[step(249, true, 1), step(249, false, 1)],
        ] {
            assert!(Macro::new(1, steps).is_err(), "{steps:?}");
        }
        assert!(Macro::new(0, &[step(4, true, 1), step(4, false, 1)]).is_err());
    }

    #[test]
    fn test_uses_a_blank_slot_and_leaves_no_trace() {
        let mut dev = sim();
        let (result, out, saved) = test(&mut dev);
        result.unwrap();
        assert!(dev.slots == sim().slots && out.contains("slot was kept"));
        assert_eq!((saved.unwrap()["slot"].as_u64(), dev.writes.len()), (Some(7), 2));
        assert!(dev.combos == sim().combos && dev.key_writes == 2);
        assert!(dev.writes.iter().all(|w| w[1] == 7));

        // A slot some key plays is passed over, and so are neighbors of data.
        let mut dev = Sim { used: Some(7), ..sim() };
        dev.slots[9][9] = 0;
        assert_eq!(test(&mut dev).2.unwrap()["slot"], 11);

        // The board clears the rest, and only 224 bytes can be made blank.
        let mut dev = Sim { clears: Some(0), ..sim() };
        let (result, out, _) = test(&mut dev);
        result.unwrap();
        assert!(out.contains("cleared to zeros") && out.contains("32 bytes"), "{out}");
        assert_eq!(dev.writes.len(), 6);

        // Erasing makes the rest blank by itself.
        let mut dev = Sim { clears: Some(BLANK), ..sim() };
        test(&mut dev).0.unwrap();
        assert!(dev.slots == sim().slots && dev.writes.len() == 2);
    }

    #[test]
    fn never_picks_a_slot_past_the_real_ones() {
        let mut dev = sim();
        dev.slots[..31].iter_mut().for_each(|slot| slot[0] = 0);
        let (result, _, saved) = test(&mut dev);
        assert!(result.unwrap_err().to_string().contains("No unused macro slot"));
        assert!(saved.is_none() && dev.writes.is_empty());
    }

    #[test]
    fn test_problems_are_reported() {
        let mut dev = Sim { ignored: (1..99).collect(), ..sim() };
        let error = test(&mut dev).0.unwrap_err().to_string();
        assert!(error.contains("still blank") && error.contains("all is undone"));
        assert!(dev.slots == sim().slots && dev.combos == sim().combos);

        // The key never takes the macro, so none is sent.
        let mut dev = Sim { keys_ignored: vec![1], ..sim() };
        assert!(test(&mut dev).0.unwrap_err().to_string().contains("did not take"));
        assert!(dev.writes.is_empty() && dev.combos == sim().combos);

        // The key does not come back.
        let mut dev = Sim { keys_ignored: vec![2, 3], ..sim() };
        let error = test(&mut dev).0.unwrap_err().to_string();
        assert!(error.contains(STUCK) && error.contains("Fn+A") && dev.key_writes == 3, "{error}");

        let mut dev = Sim { garbles: true, ..sim() };
        let error = test(&mut dev).0.unwrap_err().to_string();
        assert!(error.contains("starts with 0200738a730a0000") && error.contains("not 0100738a730a0000"), "{error}");

        let mut dev = Sim { ignored: (2..9).collect(), ..sim() };
        let error = test(&mut dev).0.unwrap_err().to_string();
        assert!(error.contains(STUCK) && error.contains("No key plays"), "{error}");
        assert!(dev.combos == sim().combos, "the key is back all the same");

        let mut dev = Sim { spills: Some(1), ..sim() };
        let error = test(&mut dev).0.unwrap_err().to_string();
        assert!(error.contains("SLOTS CHANGED: 8"), "{error}");

        let mut dev = Sim { hidden: true, ..sim() };
        assert!(test(&mut dev).0.unwrap_err().to_string().contains("CHANGED BY THE TEST: rate"));
    }

    #[test]
    fn test_refuses_before_any_write() {
        let mut full = sim();
        full.slots.iter_mut().step_by(2).for_each(|slot| slot[200] = 1);
        let mut taken = sim();
        taken.combos[9 * 4 + 2] = 4;
        for mut dev in [Sim { wrong_model: true, ..sim() }, Sim { unstable: true, ..sim() }, full, taken] {
            let (result, _, saved) = test(&mut dev);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty() && dev.key_writes == 0);
        }
        let error = test(&mut Sim { unstable: true, ..sim() }).0.unwrap_err().to_string();
        assert!(error.contains("Macro reads disagree"), "{error}");
        let mut dev = sim();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(macro_test(&mut dev, full, |_| (), &mut vec![]).is_err() && dev.writes.is_empty());
    }
}
