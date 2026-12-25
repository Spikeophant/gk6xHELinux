//! Opens the USB connection of the IF68's screen and sets its clock.
//! Source: getScreenMode, openScreenMode and syncTime in Yunzii's web tool,
//! 2026-12-24. The tool has no request to close the screen again.
use crate::live_via::{differs, record};
use crate::via::{self, Board, Report, State};
use crate::{Page, Result, Usb, hex};
use serde_json::Value;
use std::collections::BTreeSet;
use std::ffi::{c_char, c_int, c_long};
use std::fs;
use std::io::{Error, Write as Out};
use std::path::Path;
use std::time::Duration;

/// The web tool repeats the request at this pace until the screen is there.
const PACE: Duration = Duration::from_millis(400);
const TRIES: usize = 25;
const SETTLE: Duration = Duration::from_secs(2);

/// As it showed up on 2026-12-24. Its other interface is a mouse.
pub(crate) const LCD: Usb = Usb {
    name: "IF68 screen",
    vendor: "1919",
    id: "1919",
    product: "IF68 Gaming Keyboard LCD",
    interface: "01",
    descriptor: &[
        6, 255, 0, 9, 1, 161, 1, 21, 0, 38, 255, 0, 117, 8, 149, 64, 9, 2, 129, 2, 9, 3, 145, 2, 192,
    ],
};

/// A local date and time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    /// 0 is Sunday.
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// `struct tm` of glibc.
#[repr(C)]
struct Tm {
    /// Seconds, minutes, hours, day, month from 0, years since 1900, weekday,
    /// day of the year, daylight saving.
    parts: [c_int; 9],
    offset: c_long,
    zone: *const c_char,
}

unsafe extern "C" {
    fn localtime_r(time: *const i64, out: *mut Tm) -> *mut Tm;
}

impl Moment {
    pub fn now() -> Result<Self> {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Self::local(since.map_err(Error::other)?.as_secs() as i64)
    }

    fn local(seconds: i64) -> Result<Self> {
        let mut tm = Tm { parts: [0; 9], offset: 0, zone: std::ptr::null() };
        // Both pointers are valid for the call, and Tm has the layout of glibc.
        if unsafe { localtime_r(&seconds, &mut tm) }.is_null() {
            return Err(Error::other("The local time is not known"));
        }
        let [second, minute, hour, day, month, year, weekday, ..] = tm.parts;
        Ok(Self {
            year: (year + 1900) as u16,
            month: month as u8 + 1,
            day: day as u8,
            weekday: weekday as u8,
            hour: hour as u8,
            minute: minute as u8,
            // 60 in a leap second.
            second: second.min(59) as u8,
        })
    }
}

/// A checked report for the screen. Only begin, set the clock, and end exist.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame(Page);

impl Frame {
    fn new(command: u8) -> Self {
        let mut out = [0; 64];
        (out[0], out[1]) = (0xaa, command);
        Self(out)
    }

    fn begin() -> Self {
        Self::new(0x10)
    }

    fn end() -> Self {
        Self::new(0x11)
    }

    fn clock(at: Moment) -> Result<Self> {
        let Moment { year, month, day, weekday, hour, minute, second } = at;
        if !(2024..=2099).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
            || weekday > 6
            || hour > 23
            || minute > 59
            || second > 59
        {
            return Err(Error::other(format!("Not a usable time: {at:?}. Is the system clock right?")));
        }
        let mut out = Self::new(0x17);
        out.0[5] = 56;
        let two = |n: u8| [n / 10, n % 10];
        let digits = [
            &two((year / 100) as u8)[..],
            &two((year % 100) as u8),
            &two(month),
            &[weekday],
            &two(day),
            &two(hour),
            &two(minute),
            &two(second),
        ]
        .concat();
        out.0[8..23].copy_from_slice(&digits);
        Ok(out)
    }

    pub fn bytes(&self) -> &Page {
        &self.0
    }

    /// Expected to begin like the request, as the keyboard's replies do.
    pub fn answer(&self, reply: &Page) -> Option<Result<Page>> {
        match reply[..2] {
            [0xd1 | 0xd2, _] => None,
            _ if reply[..2] == self.0[..2] => Some(Ok(*reply)),
            _ => Some(Err(Error::other(format!("Unexpected reply {}", hex(reply))))),
        }
    }
}

pub trait Panel {
    fn send(&mut self, frame: &Frame) -> Result<Page>;
}

/// One of the two requests to the keyboard. Nothing outside this file can make another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ask(u8);

impl Ask {
    /// Whether the screen is open. Changes nothing.
    const MODE: Self = Self(0xe2);
    const OPEN: Self = Self(0xe0);

    pub fn request(self) -> Report {
        let mut out = [0; 32];
        (out[0], out[1]) = (0xaa, self.0);
        out
    }

    /// The tool takes any reply. This wants the request repeated, and shows
    /// anything else, since no real reply has been seen yet.
    pub fn answer(self, reply: &Report) -> Option<Result<Report>> {
        match reply[..2] {
            // Status messages, which the tool also sets apart.
            [0xd1 | 0xd2, _] => None,
            [0xaa, what] if what == self.0 => Some(Ok(*reply)),
            [0xff, what] if what == self.0 => {
                Some(Err(Error::other("The keyboard does not know this screen request")))
            }
            _ => Some(Err(Error::other(format!("Unexpected reply {}", hex(reply))))),
        }
    }
}

pub trait Port: via::Link {
    fn ask(&mut self, what: Ask) -> Result<Report>;
}

/// Every USB interface, one line each. Only looks at /sys, sends nothing.
pub fn interfaces(root: &Path) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Interfaces are named after their device, such as 3-6.3:1.0.
        let Some((device, _)) = name.split_once(':') else {
            continue;
        };
        let get = |path: &Path| fs::read_to_string(path).unwrap_or_default().trim().to_string();
        let usb = |key: &str| get(&root.join(device).join(key));
        let mut line = format!(
            "{}:{} \"{}\" interface {} class {}",
            usb("idVendor"),
            usb("idProduct"),
            usb("product"),
            get(&path.join("bInterfaceNumber")),
            get(&path.join("bInterfaceClass")),
        );
        // A device can go away while this looks at it.
        for child in fs::read_dir(&path).into_iter().flatten().flatten() {
            if let Ok(descriptor) = fs::read(child.path().join("report_descriptor")) {
                line += &format!(" descriptor {}", hex(&descriptor));
            }
        }
        out.insert(line);
    }
    Ok(out)
}

/// Usage page 00ff and usage 1, which the web tool looks for.
fn like_screen(line: &str) -> bool {
    ["descriptor 06ff000901", "descriptor 05ff0901"].iter().any(|start| line.contains(start))
}

fn show(out: &mut impl Out, title: &str, lines: &BTreeSet<String>) {
    for line in lines {
        let mark = if like_screen(line) { "  <- looks like the screen" } else { "" };
        let _ = writeln!(out, "{title:<10} {line}{mark}");
    }
}

fn is_open<P: Port>(dev: &mut P, out: &mut impl Out) -> Result<bool> {
    let reply = dev.ask(Ask::MODE)?;
    let open = reply[8] == 1;
    let _ = writeln!(out, "Screen     {}, reply {}", if open { "open" } else { "not open" }, hex(&reply));
    Ok(open)
}

/// The keyboard may have dropped off USB for a moment.
fn read_again<P: Port>(
    connect: &mut impl FnMut() -> Result<P>,
    board: &Board,
    pause: &impl Fn(Duration),
) -> Result<(P, State)> {
    let mut tries = 0;
    loop {
        let result = connect().and_then(|mut dev| {
            let state = via::read(&mut dev, board)?;
            Ok((dev, state))
        });
        tries += 1;
        if result.is_ok() || tries == 10 {
            return result;
        }
        pause(PACE);
    }
}

pub fn open<P: Port>(
    mut connect: impl FnMut() -> Result<P>,
    board: &Board,
    mut usb: impl FnMut() -> Result<BTreeSet<String>>,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    let before = usb()?;
    let mut dev = connect()?;
    let old = via::read(&mut dev, board)?;
    if is_open(&mut dev, out)? {
        let _ = writeln!(out, "It is open already. Nothing was sent to open it.");
        show(out, "Found", &before.into_iter().filter(|line| like_screen(line)).collect());
        return Ok(());
    }
    save(&record(board, &old))?;
    let _ = writeln!(out, "Opening the screen. The keyboard may drop out for a moment.");
    let mut now = before.clone();
    let mut sending = true;
    for _ in 0..TRIES {
        if sending && let Err(e) = dev.ask(Ask::OPEN) {
            let _ = writeln!(out, "Stopped sending: {e}");
            sending = false;
        }
        pause(PACE);
        now = usb()?;
        if now != before {
            // Give the rest of it time to appear.
            pause(SETTLE);
            now = usb()?;
            if now.difference(&before).next().is_some() {
                break;
            }
            // The keyboard went away and came back, or is still away.
            sending = false;
        }
    }
    drop(dev);
    let new: BTreeSet<_> = now.difference(&before).cloned().collect();
    show(out, "New", &new);
    show(out, "Gone", &before.difference(&now).cloned().collect());
    let (mut dev, state) = read_again(&mut connect, board, &pause)
        .map_err(|e| Error::other(format!("The keyboard cannot be read any more: {e}. Plug it in again")))?;
    if let Some(what) = differs(&state, &old) {
        return Err(Error::other(format!("Opening the screen changed {what}. Restore the saved settings")));
    }
    let _ = writeln!(out, "Verified   keys, knob and lighting are as before");
    if let Err(e) = is_open(&mut dev, out) {
        let _ = writeln!(out, "Screen     no answer about it: {e}");
    }
    if new.is_empty() {
        return Err(Error::other("No new USB device appeared"));
    }
    Ok(())
}

/// Opens the screen if needed. It goes away by itself, so use it at once.
fn reach<P: Port, L>(
    dev: &mut P,
    panel: &mut impl FnMut() -> Result<Option<L>>,
    pause: &impl Fn(Duration),
    out: &mut impl Out,
) -> Result<L> {
    if !is_open(dev, out)? {
        let _ = writeln!(out, "Opening the screen");
    }
    let mut last = Error::other("The screen did not appear");
    for _ in 0..TRIES {
        match panel() {
            Ok(Some(panel)) => return Ok(panel),
            Ok(None) => _ = dev.ask(Ask::OPEN)?,
            // It is there, but udev may need a moment to allow access.
            Err(e) => last = e,
        }
        pause(PACE);
    }
    Err(last)
}

/// Sets the clock of the screen. It cannot be read back, or the old time saved.
pub fn clock<P: Port, L: Panel>(
    mut connect: impl FnMut() -> Result<P>,
    mut panel: impl FnMut() -> Result<Option<L>>,
    board: &Board,
    now: impl Fn() -> Result<Moment>,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    Frame::clock(now()?)?;
    let mut dev = connect()?;
    let old = via::read(&mut dev, board)?;
    let result = reach(&mut dev, &mut panel, &pause, out).and_then(|mut panel| {
        let mut send = |name: &str, frame: &Frame| {
            let reply = panel.send(frame).map_err(|e| Error::other(format!("{name}: {e}")))?;
            let _ = writeln!(out, "{name:<10} accepted, reply {}", hex(&reply));
            Ok(())
        };
        let set = send("Begin", &Frame::begin()).and_then(|()| send("Clock", &Frame::clock(now()?)?));
        // Whatever happened, do not leave the screen waiting.
        let end = send("End", &Frame::end());
        set.and(end)
    });
    drop(dev);
    let (_, state) = read_again(&mut connect, board, &pause)?;
    if let Some(what) = differs(&state, &old) {
        save(&record(board, &old))?;
        return Err(Error::other(format!("This changed {what}. Restore the saved settings")));
    }
    result?;
    let _ = writeln!(out, "Verified   keys, knob and lighting are as before");
    let _ = writeln!(out, "Sent. The clock cannot be read back, so check it on the screen.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::if68::IF68;
    use crate::live_via::Write;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Board1 {
        sent: RefCell<Vec<u8>>,
        /// The screen shows up after this many requests to open it.
        opens_after: Option<usize>,
        open: Cell<bool>,
        refuses: bool,
        /// The keyboard leaves USB when it opens, for this many connects.
        away: Cell<usize>,
        /// Opening also changes a key.
        spill: bool,
        effect: Cell<u8>,
    }

    struct Handle<'a>(&'a Board1);

    impl via::Link for Handle<'_> {
        fn read(&mut self, what: via::Read) -> Result<Report> {
            let mut b = what.request();
            match b[0] {
                0x01 => b[2] = 12,
                0x11 => b[1] = 4,
                0x08 if b[2] == 2 => b[3] = self.0.effect.get(),
                _ => (),
            }
            Ok(b)
        }
        fn write(&mut self, _: &Write) -> Result<()> {
            panic!("opening the screen writes no settings")
        }
    }

    impl Port for Handle<'_> {
        fn ask(&mut self, what: Ask) -> Result<Report> {
            let mut reply = what.request();
            assert!(reply[0] == 0xaa && reply[2..] == [0; 30]);
            self.0.sent.borrow_mut().push(reply[1]);
            match reply[1] {
                0xe2 => reply[8] = self.0.open.get().into(),
                0xe0 if self.0.refuses => reply[0] = 0xff,
                0xe0 => {
                    let opens = self.0.sent.borrow().iter().filter(|&&b| b == 0xe0).count();
                    if self.0.opens_after == Some(opens) {
                        self.0.open.set(true);
                        self.0.effect.set(self.0.spill.into());
                    }
                }
                other => panic!("{other:#x} must never be sent"),
            }
            what.answer(&reply).unwrap()
        }
    }

    const SCREEN: &str = "1234:062e \"Screen\" interface 00 class 03 descriptor 06ff000901a1";

    fn run(board: &Board1) -> (std::result::Result<(), String>, String, bool) {
        let (mut out, mut saved) = (vec![], false);
        let connect = || {
            if board.open.get() && board.away.get() > 0 {
                board.away.set(board.away.get() - 1);
                return Err(Error::other("not found"));
            }
            Ok(Handle(board))
        };
        let usb = || {
            let mut lines = BTreeSet::from(["36b0:30ee keyboard".to_string()]);
            if board.open.get() {
                lines.insert(SCREEN.into());
            }
            Ok(lines)
        };
        let keep = |_: &Value| {
            saved = true;
            Ok(())
        };
        let result = open(connect, &IF68, usb, keep, |_| (), &mut out).map_err(|e| e.to_string());
        (result, String::from_utf8(out).unwrap(), saved)
    }

    #[test]
    fn stops_asking_once_the_screen_is_there() {
        let board = Board1 { opens_after: Some(3), away: Cell::new(4), ..Board1::default() };
        let (result, out, saved) = run(&board);
        result.unwrap();
        assert!(saved && out.contains(&format!("New        {SCREEN}  <- looks like the screen")), "{out}");
        assert_eq!(*board.sent.borrow(), [0xe2, 0xe0, 0xe0, 0xe0, 0xe2]);
        // A second run only asks.
        let (result, out, saved) = run(&board);
        result.unwrap();
        assert!(!saved && out.contains("open already") && out.contains("Found"), "{out}");
        assert_eq!(board.sent.borrow().len(), 6);
    }

    #[test]
    fn gives_up_and_says_so() {
        let board = Board1::default();
        assert_eq!(run(&board).0.unwrap_err(), "No new USB device appeared");
        assert_eq!(board.sent.borrow().iter().filter(|&&b| b == 0xe0).count(), TRIES);
        // A refusal is not repeated.
        let board = Board1 { refuses: true, ..Board1::default() };
        let (result, out, _) = run(&board);
        assert!(result.is_err() && out.contains("does not know"), "{out}");
        assert_eq!(*board.sent.borrow(), [0xe2, 0xe0, 0xe2]);
        // Never comes back.
        let board = Board1 { opens_after: Some(1), away: Cell::new(99), ..Board1::default() };
        assert!(run(&board).0.unwrap_err().contains("Plug it in again"));
    }

    #[test]
    fn a_changed_setting_is_reported() {
        let board = Board1 { opens_after: Some(1), spill: true, ..Board1::default() };
        assert!(run(&board).0.unwrap_err().contains("changed the lighting"));
    }

    #[test]
    fn nothing_is_sent_without_a_backup() {
        let board = Board1::default();
        let full = |_: &Value| Err(Error::other("disk full"));
        let usb = || Ok(BTreeSet::new());
        assert!(open(|| Ok(Handle(&board)), &IF68, usb, full, |_| (), &mut vec![]).is_err());
        assert_eq!(*board.sent.borrow(), [0xe2]);
    }

    const TIME: Moment =
        Moment { year: 2026, month: 12, day: 24, weekday: 4, hour: 19, minute: 5, second: 38 };

    /// The commands it got, and one it does not answer.
    struct FakePanel<'a>(&'a RefCell<Vec<Page>>, Option<u8>);

    impl Panel for FakePanel<'_> {
        fn send(&mut self, frame: &Frame) -> Result<Page> {
            let page = *frame.bytes();
            self.0.borrow_mut().push(page);
            if self.1 == Some(page[1]) {
                return Err(Error::other("no answer"));
            }
            frame.answer(&page).unwrap()
        }
    }

    fn set_clock(board: &Board1, fails: Option<u8>, denied: usize) -> (std::result::Result<(), String>, Vec<u8>, bool) {
        let (got, denied, mut saved) = (RefCell::new(vec![]), Cell::new(denied), false);
        let panel = || {
            if board.open.get() && denied.get() > 0 {
                denied.set(denied.get() - 1);
                return Err(Error::other("Cannot open"));
            }
            Ok(board.open.get().then_some(FakePanel(&got, fails)))
        };
        let keep = |_: &Value| {
            saved = true;
            Ok(())
        };
        let result = clock(|| Ok(Handle(board)), panel, &IF68, || Ok(TIME), keep, |_| (), &mut vec![]);
        let commands = got.borrow().iter().map(|page| page[1]).collect();
        (result.map_err(|e| e.to_string()), commands, saved)
    }

    #[test]
    fn the_clock_frame_matches_the_web_tool() {
        let bytes = *Frame::clock(TIME).unwrap().bytes();
        assert_eq!(bytes[..8], [0xaa, 0x17, 0, 0, 0, 56, 0, 0]);
        assert_eq!(bytes[8..23], [2, 0, 2, 6, 1, 2, 4, 2, 4, 1, 9, 0, 5, 3, 8]);
        assert_eq!(bytes[23..], [0; 41]);
        for bad in [
            Moment { year: 1970, ..TIME },
            Moment { month: 0, ..TIME },
            Moment { month: 13, ..TIME },
            Moment { day: 0, ..TIME },
            Moment { day: 32, ..TIME },
            Moment { weekday: 7, ..TIME },
            Moment { hour: 24, ..TIME },
            Moment { minute: 60, ..TIME },
            Moment { second: 60, ..TIME },
        ] {
            assert!(Frame::clock(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_local_time_agrees_with_date() {
        for seconds in [1_798_168_235, 1_782_000_000, 1_709_164_800] {
            let date = std::process::Command::new("date")
                .args([format!("-d@{seconds}"), "+%Y %-m %-d %w %-H %-M %-S".into()])
                .output()
                .unwrap();
            let at = Moment::local(seconds).unwrap();
            let Moment { year, month, day, weekday, hour, minute, second } = at;
            let ours = format!("{year} {month} {day} {weekday} {hour} {minute} {second}");
            assert_eq!(String::from_utf8(date.stdout).unwrap().trim(), ours);
        }
    }

    #[test]
    fn the_clock_opens_the_screen_first() {
        let board = Board1 { opens_after: Some(2), ..Board1::default() };
        // Access takes a moment, during which it is not opened again.
        assert_eq!(set_clock(&board, None, 3), (Ok(()), vec![0x10, 0x17, 0x11], false));
        assert_eq!(*board.sent.borrow(), [0xe2, 0xe0, 0xe0]);
        // Now it is open.
        assert_eq!(set_clock(&board, None, 0).1, [0x10, 0x17, 0x11]);
        assert_eq!(board.sent.borrow().len(), 4);
    }

    #[test]
    fn a_failed_clock_still_ends_and_reports() {
        let open = || Board1 { open: Cell::new(true), ..Board1::default() };
        let (result, commands, _) = set_clock(&open(), Some(0x17), 0);
        assert!(result.unwrap_err().contains("Clock: no answer") && commands == [0x10, 0x17, 0x11]);
        let (result, commands, _) = set_clock(&open(), Some(0x10), 0);
        assert!(result.unwrap_err().contains("Begin") && commands == [0x10, 0x11]);
        assert!(set_clock(&open(), Some(0x11), 0).0.unwrap_err().contains("End"));
        assert_eq!(set_clock(&open(), None, 99), (Err("Cannot open".into()), vec![], false));
        assert!(set_clock(&Board1::default(), None, 0).0.unwrap_err().contains("did not appear"));
        let board = Board1 { opens_after: Some(1), spill: true, ..Board1::default() };
        let (result, _, saved) = set_clock(&board, None, 0);
        assert!(saved && result.unwrap_err().contains("changed the lighting"));
    }

    #[test]
    fn odd_replies_are_shown() {
        let mut reply = Ask::MODE.request();
        assert!(Ask::MODE.answer(&reply).unwrap().is_ok());
        assert!(Ask::OPEN.answer(&reply).unwrap().unwrap_err().to_string().contains("aae2"));
        reply[0] = 0xd1;
        assert!(Ask::MODE.answer(&reply).is_none());
    }

    #[test]
    fn interfaces_are_listed_from_sys() {
        let root = std::env::temp_dir().join(format!("gk68-usb-{}", std::process::id()));
        let hid = root.join("3-1:1.0/0003:1234:062E.0001");
        fs::create_dir_all(&hid).unwrap();
        fs::create_dir_all(root.join("3-1")).unwrap();
        for (file, text) in [("idVendor", "1234\n"), ("idProduct", "062e\n"), ("product", "Screen\n")] {
            fs::write(root.join("3-1").join(file), text).unwrap();
        }
        fs::write(root.join("3-1:1.0/bInterfaceNumber"), "00\n").unwrap();
        fs::write(root.join("3-1:1.0/bInterfaceClass"), "03\n").unwrap();
        fs::write(hid.join("report_descriptor"), [6, 0xff, 0, 9, 1, 0xa1]).unwrap();
        let lines = interfaces(&root);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(lines.unwrap(), BTreeSet::from([SCREEN.to_string()]));
    }
}
