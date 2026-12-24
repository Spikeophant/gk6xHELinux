//! Polling rate, sleep timers, Windows/Mac mode and WASD swap. Each lives in one
//! of three registers. A write changes one field, keeps the rest of its
//! register, and must leave the other registers and keymaps alone.
use crate::live::Port;
use crate::live_keymap::STUCK;
use crate::snapshot::{Header, capture, parse_page};
use crate::{Page, Result, hex, identity, packet};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::ops::Range;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(500);
const UNDO_ATTEMPTS: usize = 2;
/// The vendor's limit for this model is 18 hours.
const MAX_MINUTES: u16 = 18 * 60;
/// Has no W, A, S or D, so it can be typed while those send arrows.
pub const PHRASE: &str = "one more time";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Register {
    Rate,
    Options,
    Sleep,
    /// Only watched. The board ignored its setter on 2026-12-24.
    AutoOs,
}

const REGISTERS: [Register; 4] =
    [Register::Rate, Register::Options, Register::Sleep, Register::AutoOs];

impl Register {
    fn name(self) -> &'static str {
        ["rate", "options", "sleep", "auto_os"][self as usize]
    }

    /// The vendor's setter is the same number without the top bit.
    fn read(self) -> Header {
        [[0x83, 0x89, 0x91, 0x97][self as usize], 0, 0, 0, 0]
    }

    /// Where the fields are, the same in the reply and in the setter.
    fn fields(self) -> Range<usize> {
        [2..3, 1..6, 8..16, 1..2][self as usize].clone()
    }

    /// Only a reply in the documented form, with every field understood.
    fn check(self, page: &Page) -> Result<()> {
        let mut plain: Page = packet(self.read())?[1..].try_into().unwrap();
        plain[self.fields()].copy_from_slice(&page[self.fields()]);
        let known = match self {
            Self::Rate => page[2] <= 6,
            // OS, Fn index, mistouch, stability code, WASD swap.
            Self::Options => (1..6).all(|i| page[i] <= [1, 0, 1, 5, 1][i - 1]),
            Self::Sleep => (0..4).all(|i| seconds(page, i) <= MAX_MINUTES * 60),
            Self::AutoOs => page[1] <= 1,
        };
        if plain != *page || !known {
            return Err(Error::other(format!("Unexpected {} reply", self.name())));
        }
        Ok(())
    }
}

fn seconds(page: &Page, timer: usize) -> u16 {
    u16::from_le_bytes([page[8 + timer * 2], page[9 + timer * 2]])
}

/// A checked 03, 09 or 11 request. `new` is the only source.
pub struct OptionFrame([u8; 64]);

impl OptionFrame {
    fn new(register: Register, wanted: &Page) -> Result<Self> {
        register.check(wanted)?;
        if register == Register::AutoOs {
            return Err(Error::other("This keyboard ignores the OS detection setting"));
        }
        let mut out = *wanted;
        out[0] &= 0x7f;
        out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        Ok(Self(out))
    }

    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

/// Order as in the sleep register. The fourth, 2.4 GHz deep sleep, is not
/// offered by the vendor for this model and is only ever kept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timer {
    Bluetooth,
    Wireless,
    BluetoothDeep,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// 0 is 8000 Hz, and each step halves it down to 125.
    Rate(u8),
    Mac(bool),
    WasdSwap(bool),
    Sleep(Timer, u16),
}

impl Change {
    pub fn parse(name: &str, value: &str) -> Result<Self> {
        let switch = || match value {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(Error::other(format!("{name} takes on or off"))),
        };
        let minutes = || {
            let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
            let n = value.parse().ok().filter(|n| digits && (1..=MAX_MINUTES).contains(n));
            n.ok_or_else(|| Error::other(format!("{name} takes 1 to {MAX_MINUTES} minutes")))
        };
        Ok(match name {
            "polling" => {
                let code = (0..=6).find(|code| (8000 >> code).to_string() == value);
                Self::Rate(code.ok_or_else(|| {
                    Error::other("polling takes 125, 250, 500, 1000, 2000, 4000 or 8000")
                })?)
            }
            "os" => Self::Mac(match value {
                "windows" => false,
                "mac" => true,
                _ => return Err(Error::other("os takes windows or mac")),
            }),
            "wasd-swap" => Self::WasdSwap(switch()?),
            "sleep-bluetooth" => Self::Sleep(Timer::Bluetooth, minutes()?),
            "sleep-wireless" => Self::Sleep(Timer::Wireless, minutes()?),
            "deep-sleep-bluetooth" => Self::Sleep(Timer::BluetoothDeep, minutes()?),
            _ => {
                return Err(Error::other(
                    "Options: polling, os, wasd-swap, sleep-bluetooth, \
                     sleep-wireless, deep-sleep-bluetooth",
                ));
            }
        })
    }

    fn register(self) -> Register {
        match self {
            Self::Rate(_) => Register::Rate,
            Self::Mac(_) | Self::WasdSwap(_) => Register::Options,
            Self::Sleep(..) => Register::Sleep,
        }
    }

    /// Kept only when the phrase is typed.
    fn may_stop_typing(self) -> bool {
        matches!(self, Self::Rate(_) | Self::WasdSwap(true))
    }

    fn apply(self, now: &Page) -> Result<Page> {
        let mut out = *now;
        match self {
            Self::Rate(code) => out[2] = code,
            Self::Mac(on) => out[1] = on.into(),
            Self::WasdSwap(on) => out[5] = on.into(),
            Self::Sleep(timer, minutes) => {
                if !(1..=MAX_MINUTES).contains(&minutes) {
                    return Err(Error::other("Sleep time out of range"));
                }
                let at = 8 + timer as usize * 2;
                out[at..at + 2].copy_from_slice(&(minutes * 60).to_le_bytes());
                if seconds(&out, 2) < seconds(&out, 0) {
                    return Err(Error::other(
                        "Bluetooth deep sleep cannot come before Bluetooth sleep",
                    ));
                }
            }
        }
        self.register().check(&out)?;
        Ok(out)
    }

    /// This setting's value in its register, in words.
    fn describe(self, page: &Page) -> String {
        let on = |b| if b == 1 { "on" } else { "off" };
        match self {
            Self::Rate(_) => format!("Polling {} Hz", 8000 >> page[2]),
            Self::Mac(_) => format!("OS {}", if page[1] == 1 { "Mac" } else { "Windows" }),
            Self::WasdSwap(_) => format!("WASD swap {}", on(page[5])),
            Self::Sleep(timer, _) => {
                let s = seconds(page, timer as usize);
                let name = ["Bluetooth sleep", "2.4 GHz sleep", "Bluetooth deep sleep"];
                let rest = if s % 60 == 0 { String::new() } else { format!(" {} s", s % 60) };
                format!("{} {} min{rest}", name[timer as usize], s / 60)
            }
        }
    }
}

/// What the settings are now, for showing.
#[derive(Clone, Debug, PartialEq)]
pub struct Options([Page; 4]);

impl Options {
    fn page(&self, change: Change) -> &Page {
        &self.0[change.register() as usize]
    }

    pub fn has(&self, change: Change) -> bool {
        change.apply(self.page(change)).is_ok_and(|page| page == *self.page(change))
    }

    /// The setting in words, now and after the change.
    pub fn preview(&self, change: Change) -> Result<(String, String)> {
        let now = self.page(change);
        Ok((change.describe(now), change.describe(&change.apply(now)?)))
    }

    /// Whole minutes, or None for a value this program does not write.
    pub fn minutes(&self, timer: Timer) -> Option<u16> {
        let s = seconds(&self.0[Register::Sleep as usize], timer as usize);
        (s >= 60 && s % 60 == 0).then_some(s / 60)
    }
}

/// Read only, and only the settings, so it is quick.
pub fn read_options(dev: &mut impl Port) -> Result<Options> {
    identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    let first = read_registers(dev)?;
    if read_registers(dev)? != first {
        return Err(Error::other("Settings reads disagree"));
    }
    Ok(Options(first))
}

fn read_registers(dev: &mut impl Port) -> Result<[Page; 4]> {
    let mut registers = [[0; 64]; 4];
    for register in REGISTERS {
        let page = dev.query(register.read())?;
        register.check(&page)?;
        registers[register as usize] = page;
    }
    Ok(registers)
}

/// The four registers, and everything else a write here must not touch.
#[derive(Clone, PartialEq)]
struct State {
    registers: [Page; 4],
    others: Vec<(&'static str, Page)>,
}

impl State {
    fn read(dev: &mut impl Port) -> Result<Self> {
        let registers = read_registers(dev)?;
        let mut others = vec![];
        for (name, op) in
            [("profile", 0x84), ("power", 0x85), ("debounce", 0x86), ("rgb", 0x87), ("side_rgb", 0x88)]
        {
            others.push((name, dev.query([op, 0, 0, 0, 0])?));
        }
        for p in 0..8 {
            others.push(("main keys", dev.query([0x8a, 0, 255, p, 0])?));
            others.push(("Windows Fn", dev.query([0x90, 0, 0, 255, p])?));
            others.push(("Mac Fn", dev.query([0x90, 1, 0, 255, p])?));
        }
        Ok(Self { registers, others })
    }

    fn with(&self, register: Register, page: Page) -> Self {
        let mut out = self.clone();
        out.registers[register as usize] = page;
        out
    }

    fn expect(&self, dev: &mut impl Port) -> Result<()> {
        let got = Self::read(dev)?;
        let mut wrong: Vec<&str> = REGISTERS
            .into_iter()
            .filter(|&r| got.registers[r as usize] != self.registers[r as usize])
            .map(Register::name)
            .collect();
        let others = got.others.iter().zip(&self.others);
        wrong.extend(others.filter(|(a, b)| a != b).map(|(a, _)| a.0));
        wrong.dedup();
        if wrong.is_empty() {
            return Ok(());
        }
        Err(Error::other(format!("unexpected values in {}", wrong.join(", "))))
    }
}

fn preflight(dev: &mut impl Port) -> Result<(Value, State)> {
    let id = identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    let state = State::read(dev)?;
    if State::read(dev)? != state {
        return Err(Error::other("Settings reads disagree. Nothing was written"));
    }
    Ok((id, state))
}

fn write_checked(
    dev: &mut impl Port,
    register: Register,
    expected: &State,
    pause: &impl Fn(Duration),
) -> Result<()> {
    dev.write_option(&OptionFrame::new(register, &expected.registers[register as usize])?)?;
    pause(SETTLE);
    expected.expect(dev)
}

/// Rewrites the changed register, and any other that moved along with it.
fn put_back(
    dev: &mut impl Port,
    changed: Register,
    before: &State,
    pause: &impl Fn(Duration),
) -> Result<()> {
    let mut result = Ok(());
    for _ in 0..UNDO_ATTEMPTS {
        result = write_checked(dev, changed, before, pause);
        if result.is_ok() {
            return Ok(());
        }
        for register in REGISTERS.into_iter().filter(|&r| r != changed && r != Register::AutoOs) {
            let old = &before.registers[register as usize];
            if dev.query(register.read()).is_ok_and(|now| now != *old) {
                dev.write_option(&OptionFrame::new(register, old)?)?;
                pause(SETTLE);
            }
        }
        if before.expect(dev).is_ok() {
            return Ok(());
        }
    }
    result
}

fn undone(problem: &str, undo: Result<()>) -> Error {
    Error::other(match undo {
        Ok(()) => format!("{problem}. The old settings are back and verified"),
        Err(e) => format!(
            "{problem}. {STUCK} ({e}). Unplug the keyboard, plug it back in, \
             then use option-restore with the saved file"
        ),
    })
}

/// What a backup from the test puts back.
const ALL: &str = "all";

fn record(id: &Value, setting: &str, state: &State) -> Value {
    let pages: serde_json::Map<String, Value> = REGISTERS
        .into_iter()
        .map(|r| (r.name().into(), hex(&state.registers[r as usize]).into()))
        .collect();
    json!({"kind": "option_original", "identity": id, "setting": setting, "registers": pages})
}

pub fn option_set(
    dev: &mut impl Port,
    change: Change,
    save: impl FnOnce(&Value) -> Result<()>,
    confirm: impl FnOnce(&'static str) -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, before) = preflight(dev)?;
    let register = change.register();
    let now = &before.registers[register as usize];
    let _ = writeln!(out, "Current    {}", change.describe(now));
    let wanted = change.apply(now)?;
    if wanted == *now {
        let _ = writeln!(out, "Already set. Nothing was written.");
        return Ok(());
    }
    save(&record(&id, register.name(), &before))?;
    let written = write_checked(dev, register, &before.with(register, wanted), &pause);
    if let Err(e) = written {
        let undo = put_back(dev, register, &before, &pause);
        return Err(undone(&format!("Write not verified: {e}"), undo));
    }
    let _ = writeln!(out, "Reports    {}", change.describe(&wanted));
    if change.may_stop_typing() && !matches!(confirm(PHRASE), Ok(true)) {
        let undo = put_back(dev, register, &before, &pause);
        return Err(undone("The phrase was not confirmed", undo));
    }
    Ok(())
}

/// Accepts only an intact file from option_set, and writes only the register
/// that was changed then, or all four for a file from option_test.
pub fn option_restore(
    dev: &mut impl Port,
    file: &Value,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, now) = preflight(dev)?;
    let bad = |why: &str| Error::other(format!("Not a usable settings backup: {why}"));
    if file["identity"] != id {
        return Err(bad("saved from a different model or firmware"));
    }
    let mut saved = now.clone();
    for register in REGISTERS {
        let page = parse_page(&file["registers"][register.name()])?;
        register.check(&page)?;
        saved.registers[register as usize] = page;
    }
    let matches = |setting: &str| *file == record(&id, setting, &saved);
    let all = matches(ALL);
    if !all && !REGISTERS.into_iter().any(|r| matches(r.name())) {
        return Err(bad("unexpected contents"));
    }
    let mut expected = now;
    let mut wrote = false;
    for register in REGISTERS.into_iter().filter(|r| all || matches(r.name())) {
        let old = saved.registers[register as usize];
        if expected.registers[register as usize] == old {
            continue;
        }
        expected = expected.with(register, old);
        write_checked(dev, register, &expected, &pause)
            .map_err(|e| Error::other(format!("Restore not verified: {e}")))?;
        let _ = writeln!(out, "Restored   {}", register.name());
        wrote = true;
    }
    if !wrote {
        let _ = writeln!(out, "Already matches the saved value. Nothing was written.");
    }
    Ok(())
}

/// Everything a snapshot covers, without the one byte that drifts by itself.
pub(crate) fn everything(dev: &mut impl Port) -> Result<Value> {
    let mut all = capture(|h| {
        let mut page = dev.query(h)?;
        if h == [0xe5, 251, 1, 1, 0] {
            page[126 - 64] = 0;
        }
        Ok(page)
    })?;
    Ok(all["reports"].take())
}

/// The first use of each setter: the smallest change, checked and undone.
/// Polling is last because it is the one that might drop the connection.
pub fn option_test(
    dev: &mut impl Port,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let _ = writeln!(out, "Reading everything first. This takes about 20 seconds.");
    let (id, before) = preflight(dev)?;
    let all = everything(dev)?;
    let [rate, options, sleep, _] = &before.registers;
    let minutes = seconds(sleep, 0) / 60;
    let changes = [
        Change::Sleep(Timer::Bluetooth, if minutes > 1 { minutes - 1 } else { minutes + 1 }),
        Change::Mac(options[1] == 0),
        Change::WasdSwap(options[5] == 0),
        Change::Rate(if rate[2] < 6 { rate[2] + 1 } else { 5 }),
    ];
    // Every step must be valid before the first write.
    let mut steps = vec![];
    for change in changes {
        let register = change.register();
        let now = &before.registers[register as usize];
        let wanted = change.apply(now)?;
        OptionFrame::new(register, &wanted)?;
        OptionFrame::new(register, now)?;
        steps.push((change, register, wanted));
    }
    save(&record(&id, ALL, &before))?;
    let mut failed = vec![];
    for (change, register, wanted) in steps {
        let now = &before.registers[register as usize];
        let (old, new) = (change.describe(now), change.describe(&wanted));
        let _ = writeln!(out, "Trying     {old} -> {new}");
        let written = write_checked(dev, register, &before.with(register, wanted), &pause);
        let undo = put_back(dev, register, &before, &pause);
        let problem = written.err().map(|e| format!("{new}: {e}"));
        if undo.is_err() {
            return Err(undone(&problem.unwrap_or(new), undo));
        }
        let _ = match problem {
            None => writeln!(out, "Passed     and back to {old}"),
            Some(problem) => {
                let shown = writeln!(out, "FAILED     {problem}. Back to {old}");
                failed.push(problem);
                shown
            }
        };
    }
    let _ = writeln!(out, "Reading everything again to compare.");
    let after = everything(dev)?;
    let groups = all.as_object().into_iter().flatten();
    let differ: Vec<&str> =
        groups.filter(|(name, old)| after[name.as_str()] != **old).map(|(name, _)| name.as_str()).collect();
    if !differ.is_empty() {
        return Err(Error::other(format!("CHANGED BY THE TEST: {}", differ.join(", "))));
    }
    if !failed.is_empty() {
        return Err(Error::other(format!(
            "{} of 4 did not work, and all are undone: {}",
            failed.len(),
            failed.join("; ")
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_debounce::DebounceFrame;
    use crate::live_switch::SwitchFrame;
    use crate::rgb::Frame;
    use crate::snapshot::tests::fixture;
    use crate::theme::PictureFrame;

    #[derive(Clone, Default)]
    struct Sim {
        registers: Vec<Page>,
        debounce: u8,
        macro_byte: u8,
        reads: usize,
        writes: Vec<[u8; 64]>,
        wrong_model: bool,
        unstable: bool,
        /// 1-based numbers of writes that do nothing.
        ignored: Vec<usize>,
        /// This write also changes something else.
        side_effect: Option<usize>,
        /// A polling write also selects Mac.
        drags_os: bool,
        /// Gone from the bus after this many writes.
        unplugged_after: Option<usize>,
        /// This write also changes something only a full read shows.
        hidden: Option<usize>,
    }

    fn page(register: Register, at: usize, bytes: &[u8]) -> Page {
        let mut page: Page = packet(register.read()).unwrap()[1..].try_into().unwrap();
        page[at..at + bytes.len()].copy_from_slice(bytes);
        page
    }

    /// What the owner's board reported on 2026-12-24.
    fn sim() -> Sim {
        let sleep = [0x78, 0, 0x78, 0, 0x90, 6, 0x90, 6];
        let registers = vec![
            page(Register::Rate, 2, &[0]),
            page(Register::Options, 1, &[0]),
            page(Register::Sleep, 8, &sleep),
            page(Register::AutoOs, 1, &[0]),
        ];
        Sim { registers, debounce: 10, ..Sim::default() }
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            if self.unplugged_after.is_some_and(|n| self.writes.len() > n) {
                return Err(Error::other("no such device"));
            }
            self.reads += 1;
            let mut out = fixture(h)?;
            match h[0] {
                0x8f if self.wrong_model => out[1] = 0x98,
                0x86 => out[1] = self.debounce,
                // Pages must differ for the snapshot checks.
                0x8a | 0x90 => out[10..15].copy_from_slice(&h),
                0x8b => out[4..8].copy_from_slice(&[self.macro_byte; 4]),
                0xe5 if h[1] == 251 && h[3] == 1 => out[62] = self.reads as u8,
                _ => (),
            }
            if let Some(r) = REGISTERS.into_iter().find(|r| r.read() == h) {
                out = self.registers[r as usize];
                if self.unstable && r == Register::Rate {
                    self.registers[0][2] ^= 1;
                }
            }
            Ok(out)
        }
        fn write_option(&mut self, frame: &OptionFrame) -> Result<()> {
            let b = *frame.bytes();
            assert_eq!(b[..8].iter().fold(0u8, |a, &x| a.wrapping_add(x)), 255);
            self.writes.push(b);
            let n = self.writes.len();
            if self.ignored.contains(&n) {
                return Ok(());
            }
            let r = REGISTERS.into_iter().find(|r| r.read()[0] == b[0] | 0x80).unwrap();
            self.registers[r as usize][r.fields()].copy_from_slice(&b[r.fields()]);
            if self.drags_os && r == Register::Rate && b[2] == 1 {
                self.registers[1][1] = 1;
            }
            if self.side_effect == Some(n) {
                self.debounce = 3;
            }
            if self.hidden == Some(n) {
                self.macro_byte = 1;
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

    fn set(dev: &mut Sim, change: Change, answer: Option<bool>) -> (Result<()>, Option<Value>) {
        let mut saved = None;
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        let confirm = |phrase: &str| {
            assert_eq!(phrase, PHRASE);
            Ok(answer.expect("asked for a phrase"))
        };
        let result = option_set(dev, change, keep, confirm, |_| (), &mut vec![]);
        (result, saved)
    }

    fn test(dev: &mut Sim) -> (Result<()>, String) {
        let mut out = vec![];
        let result = option_test(dev, |_| Ok(()), |_| (), &mut out);
        (result, String::from_utf8(out).unwrap())
    }

    #[test]
    fn frames_match_the_vendor_layout() {
        for (args, op, at, bytes) in [
            (["polling", "4000"], 3, 2, &[1][..]),
            (["polling", "125"], 3, 2, &[6]),
            (["os", "mac"], 9, 1, &[1]),
            (["wasd-swap", "on"], 9, 5, &[1]),
            (["sleep-bluetooth", "5"], 0x11, 8, &[0x2c, 1]),
            (["sleep-wireless", "1080"], 0x11, 10, &[0x20, 0xfd]),
            (["deep-sleep-bluetooth", "30"], 0x11, 12, &[8, 7]),
        ] {
            let mut dev = sim();
            let before = dev.registers.clone();
            let change = Change::parse(args[0], args[1]).unwrap();
            let (result, saved) = set(&mut dev, change, change.may_stop_typing().then_some(true));
            result.unwrap();
            let frame = dev.writes[0];
            assert_eq!((dev.writes.len(), frame[0], &frame[at..at + bytes.len()]), (1, op, bytes));
            // Fields not asked for keep what the board had.
            let r = change.register();
            let mut rest = frame;
            rest[at..at + bytes.len()].copy_from_slice(&before[r as usize][at..at + bytes.len()]);
            assert_eq!(rest[r.fields()], before[r as usize][r.fields()]);
            assert!(set(&mut dev, change, None).1.is_none(), "already set");
            option_restore(&mut dev, &saved.unwrap(), |_| (), &mut vec![]).unwrap();
            assert_eq!((dev.registers, dev.writes.len()), (before, 2));
        }
        for op in [3, 9, 0x11, 0x17] {
            assert!(packet([op, 0, 0, 0, 0]).is_err(), "setters stay out of the read list");
        }
    }

    #[test]
    fn options_show_what_the_board_has() {
        let mut dev = sim();
        let now = read_options(&mut dev).unwrap();
        assert!(now.has(Change::Rate(0)) && !now.has(Change::Rate(1)));
        assert!(now.has(Change::Mac(false)) && now.has(Change::Sleep(Timer::BluetoothDeep, 28)));
        assert_eq!(now.minutes(Timer::Wireless), Some(2));
        let (old, new) = now.preview(Change::Rate(3)).unwrap();
        assert_eq!((old.as_str(), new.as_str()), ("Polling 8000 Hz", "Polling 1000 Hz"));
        assert!(now.preview(Change::Sleep(Timer::Bluetooth, 29)).is_err());
        dev.registers[2][8] = 0x79;
        assert_eq!(read_options(&mut dev).unwrap().minutes(Timer::Bluetooth), None);
        assert!(read_options(&mut Sim { unstable: true, ..sim() }).is_err());
        // The one the board ignored can no longer be sent.
        assert!(OptionFrame::new(Register::AutoOs, &dev.registers[3]).is_err());
    }

    #[test]
    fn odd_arguments_and_values_are_refused() {
        for (name, value) in [
            ("polling", "3000"),
            ("polling", "+125"),
            ("polling", "0"),
            ("os", "linux"),
            ("wasd-swap", "1"),
            ("auto-os", "on"),
            ("sleep-bluetooth", "0"),
            ("sleep-bluetooth", "1081"),
            ("sleep-wireless", "+5"),
            ("deep-sleep-wireless", "30"),
        ] {
            assert!(Change::parse(name, value).is_err(), "{name} {value}");
        }
        // 28 minutes is the deep timer now, so light sleep cannot be later.
        let mut dev = sim();
        assert!(set(&mut dev, Change::Sleep(Timer::Bluetooth, 29), None).0.is_err());
        assert!(dev.writes.is_empty());
        for (r, at, value) in [(0, 2, 7), (1, 1, 2), (1, 2, 1), (1, 4, 6), (2, 15, 255), (3, 1, 2), (3, 9, 1)] {
            let mut dev = sim();
            dev.registers[r][at] = value;
            let (result, saved) = set(&mut dev, Change::Mac(true), None);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty(), "{r} {at}");
        }
        for mut dev in [Sim { wrong_model: true, ..sim() }, Sim { unstable: true, ..sim() }] {
            let (result, saved) = set(&mut dev, Change::Mac(true), None);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty());
        }
        let mut dev = sim();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(option_set(&mut dev, Change::Mac(true), full, |_| Ok(true), |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }

    #[test]
    fn risky_changes_need_the_phrase() {
        assert!(!PHRASE.contains(['w', 'a', 's', 'd']));
        for change in [Change::Rate(3), Change::WasdSwap(true)] {
            let mut dev = sim();
            let error = set(&mut dev, change, Some(false)).0.unwrap_err().to_string();
            assert!(error.contains("not confirmed") && error.contains("back and verified"));
            assert_eq!(dev.registers, sim().registers);
        }
        let mut dev = sim();
        dev.registers[1][5] = 1;
        set(&mut dev, Change::WasdSwap(false), None).0.unwrap();
    }

    #[test]
    fn problems_are_undone_or_loud() {
        let mut dev = Sim { ignored: vec![1], ..sim() };
        let error = set(&mut dev, Change::Mac(true), None).0.unwrap_err().to_string();
        assert!(error.contains("options") && error.contains("back and verified"));

        let mut dev = Sim { side_effect: Some(1), ..sim() };
        let error = set(&mut dev, Change::Mac(true), None).0.unwrap_err().to_string();
        assert!(error.contains("debounce") && error.contains(STUCK), "{error}");

        // The OS moved too. Both must come back.
        let mut dev = Sim { drags_os: true, ..sim() };
        let error = set(&mut dev, Change::Rate(1), None).0.unwrap_err().to_string();
        assert!(error.contains("options") && error.contains("back and verified"), "{error}");
        assert_eq!(dev.registers, sim().registers);

        let mut dev = Sim { unplugged_after: Some(0), ..sim() };
        let error = set(&mut dev, Change::Rate(1), Some(true)).0.unwrap_err().to_string();
        assert!(error.contains(STUCK) && error.contains("plug it back in"));
    }

    #[test]
    fn restore_takes_only_intact_files_and_one_register() {
        let mut dev = sim();
        let good = set(&mut dev, Change::Mac(true), None).1.unwrap();
        // A later change to another register survives the restore.
        set(&mut dev, Change::Sleep(Timer::Bluetooth, 5), None).0.unwrap();
        for (key, value) in [
            ("kind", json!("rgb_original")),
            ("identity", json!(null)),
            ("setting", json!("profile")),
            ("registers", json!({})),
            ("extra", json!(1)),
        ] {
            let mut file = good.clone();
            file[key] = value;
            assert!(option_restore(&mut dev, &file, |_| (), &mut vec![]).is_err(), "{key}");
        }
        let mut file = good.clone();
        file["registers"]["rate"] = json!(hex(&page(Register::Rate, 2, &[9])));
        assert!(option_restore(&mut dev, &file, |_| (), &mut vec![]).is_err());
        assert_eq!(dev.writes.len(), 2);
        option_restore(&mut dev, &good, |_| (), &mut vec![]).unwrap();
        assert_eq!((dev.registers[1][1], dev.registers[2][8]), (0, 0x2c));
    }

    #[test]
    fn test_tries_four_and_leaves_no_trace() {
        let mut dev = sim();
        let (result, out) = test(&mut dev);
        result.unwrap();
        assert_eq!((dev.registers.clone(), out.matches("Passed").count()), (sim().registers, 4));
        let ops: Vec<_> = dev.writes.iter().map(|w| w[0]).collect();
        assert_eq!(ops, [0x11, 0x11, 9, 9, 9, 9, 3, 3]);

        // One that is ignored is named, and the rest still run.
        let mut dev = Sim { ignored: vec![5], ..sim() };
        let (result, out) = test(&mut dev);
        assert!(result.unwrap_err().to_string().contains("1 of 4"));
        assert_eq!((dev.registers.clone(), out.matches("Passed").count()), (sim().registers, 3));

        // An undo that fails stops at once, and the saved file can finish it,
        // whichever setting it was.
        for stuck in [2, 4, 6, 8] {
            let mut dev = Sim { ignored: vec![stuck, stuck + 1], ..sim() };
            let mut saved = Value::Null;
            let keep = |v: &Value| {
                saved = v.clone();
                Ok(())
            };
            let error = option_test(&mut dev, keep, |_| (), &mut vec![]).unwrap_err();
            assert!(error.to_string().contains(STUCK));
            assert_eq!(dev.writes.len(), stuck + 1);
            assert!(dev.registers != sim().registers);
            option_restore(&mut dev, &saved, |_| (), &mut vec![]).unwrap();
            assert_eq!(dev.registers, sim().registers);
        }

        // Something outside the watched settings is still noticed.
        let mut dev = Sim { hidden: Some(4), ..sim() };
        let error = test(&mut dev).0.unwrap_err().to_string();
        assert!(error.contains("CHANGED BY THE TEST") && error.contains("macro0"), "{error}");
    }
}
