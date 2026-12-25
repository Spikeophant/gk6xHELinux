//! Opens the USB connection of the IF68's screen, sets its clock and replaces
//! its first picture.
//! Source: getScreenMode, openScreenMode and syncTime in Yunzii's web tool,
//! 2026-12-24. The tool has no request to close the screen again.
use crate::if68::IF68;
use crate::live_via::{differs, record};
use crate::theme::Rgb;
use crate::via::{self, Board, Report, State};
use crate::{Page, Result, Usb, hex};
use serde_json::Value;
use std::collections::BTreeSet;
use std::ffi::{c_char, c_int, c_long};
use std::fs;
use std::io::{Error, Write as Out};
use std::path::Path;
use std::time::Duration;

mod live;
pub(crate) use live::uptime;
pub use live::{Ended, Next, erase_test, live_test, stream, switch_test};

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

/// A checked report for the screen. Only what is made below exists.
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

    /// Asks for the size of the screen.
    fn size() -> Self {
        Self::with_length(0x12, 56)
    }

    fn with_length(command: u8, length: u8) -> Self {
        let mut out = Self::new(command);
        out.0[5] = length;
        out
    }

    /// Begins with the pictures. GIFs have their own, which is not here.
    fn pictures() -> Self {
        Self::with_length(0x1b, 56)
    }

    /// Erases pictures from the first one on.
    fn erase(blocks: u8) -> Self {
        let mut out = Self::with_length(0x1d, 1);
        out.0[8] = blocks;
        out
    }

    fn data(at: usize, chunk: &[u8]) -> Self {
        let mut out = Self::with_length(0x1e, chunk.len() as u8);
        out.0[2..5].copy_from_slice(&(at as u32).to_le_bytes()[..3]);
        out.0[8..8 + chunk.len()].copy_from_slice(chunk);
        out
    }

    fn leave() -> Self {
        Self::new(0x1a)
    }

    pub fn bytes(&self) -> &Page {
        &self.0
    }

    /// The screen repeats the start of the request.
    pub fn answer(&self, reply: &Page) -> Option<Result<Page>> {
        match reply[..2] {
            [0xd1 | 0xd2, _] => None,
            // Seen on a QK108 for a request that it does not know.
            _ if reply[..2] == self.0[..2] && reply[7] == 0x0f => {
                Some(Err(Error::other("The screen refused this")))
            }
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

    /// The keyboard repeats the request. Anything else is shown as an error.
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
    let _ = writeln!(out, "Screen     {}", if open { "open" } else { "not open" });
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

/// Reaches the screen, does something with it, and checks that the settings of
/// the keyboard stayed as they were.
fn visit<P: Port, L: Panel, T, O: Out>(
    mut connect: impl FnMut() -> Result<P>,
    mut panel: impl FnMut() -> Result<Option<L>>,
    board: &Board,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: &impl Fn(Duration),
    out: &mut O,
    work: impl FnOnce(&mut L, &mut O) -> Result<T>,
) -> Result<T> {
    let mut dev = connect()?;
    let old = via::read(&mut dev, board)?;
    let result = reach(&mut dev, &mut panel, pause, out).and_then(|mut panel| work(&mut panel, out));
    // Without letting go, so that no other program changes something in between.
    let state = match via::read(&mut dev, board) {
        Ok(state) => state,
        Err(_) => {
            drop(dev);
            read_again(&mut connect, board, pause)?.1
        }
    };
    if let Some(what) = differs(&state, &old) {
        save(&record(board, &old))?;
        return Err(Error::other(format!("This changed {what}. Restore the saved settings")));
    }
    let done = result?;
    let _ = writeln!(out, "Verified   keys, knob and lighting are as before");
    Ok(done)
}

fn send(panel: &mut impl Panel, name: &str, frame: &Frame) -> Result<Page> {
    panel.send(frame).map_err(|e| Error::other(format!("{name}: {e}")))
}

fn set_clock(panel: &mut impl Panel, now: &impl Fn() -> Result<Moment>) -> Result<()> {
    let set = send(panel, "Begin", &Frame::begin())
        .and_then(|_| send(panel, "Clock", &Frame::clock(now()?)?));
    // Whatever happened, do not leave the screen waiting.
    let end = send(panel, "End", &Frame::end());
    set.and(end).map(|_| ())
}

/// Sets the clock of the screen. It cannot be read back, or the old time saved.
pub fn clock<P: Port, L: Panel>(
    connect: impl FnMut() -> Result<P>,
    panel: impl FnMut() -> Result<Option<L>>,
    board: &Board,
    now: impl Fn() -> Result<Moment>,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    Frame::clock(now()?)?;
    visit(connect, panel, board, save, &pause, out, |panel, _| set_clock(panel, &now))?;
    let _ = writeln!(out, "Sent. The clock cannot be read back, so check it on the screen.");
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: u16,
    pub height: u16,
}

/// Flash is erased in blocks of this many bytes.
const BLOCK: usize = 65536;
/// Bytes of a picture in one report.
const CHUNK: usize = 56;

impl Size {
    fn parse(reply: &Page) -> Result<Self> {
        let at = |i: usize| u16::from_le_bytes([reply[i], reply[i + 1]]);
        let size = Self { width: at(20), height: at(22) };
        let sides = [size.width, size.height];
        if sides.iter().any(|side| !(32..=480).contains(side)) || size.blocks() > 4 {
            return Err(Error::other(format!("Unexpected screen size in {}", hex(reply))));
        }
        Ok(size)
    }

    fn pixels(self) -> usize {
        usize::from(self.width) * usize::from(self.height)
    }

    fn blocks(self) -> usize {
        (4 + self.pixels() * 2).div_ceil(BLOCK)
    }
}

/// Four zero bytes, then RGB565 with the high byte first, row by row.
fn encode(size: Size, color: impl Fn(u16, u16) -> Rgb) -> Vec<u8> {
    let mut out = vec![0; 4];
    for y in 0..size.height {
        for x in 0..size.width {
            let [r, g, b] = color(x, y).map(u16::from);
            out.extend((r >> 3 << 11 | g >> 2 << 5 | b >> 3).to_be_bytes());
        }
    }
    out
}

/// A different color in each corner, so a turned or mirrored picture shows.
pub fn corners(size: Size) -> Vec<Rgb> {
    let Size { width, height } = size;
    let side = width.min(height) / 3;
    let color = |x, y| match (x < side, x >= width - side, y < side, y >= height - side) {
        (true, _, true, _) => [255, 0, 0],
        (_, true, true, _) => [0, 255, 0],
        (true, _, _, true) => [0, 0, 255],
        (_, true, _, true) => [255, 255, 255],
        // purple-main of CyberPastel.
        _ => [0x78, 0x50, 0xdc],
    };
    (0..height).flat_map(|y| (0..width).map(move |x| color(x, y))).collect()
}

fn read_size(panel: &mut impl Panel) -> Result<Size> {
    let reply = send(panel, "Begin", &Frame::begin()).and_then(|_| send(panel, "Size", &Frame::size()));
    let end = send(panel, "End", &Frame::end());
    let size = Size::parse(&reply?);
    end.and(size)
}

/// Replaces the first picture. What was there is gone.
fn upload(
    panel: &mut impl Panel,
    size: Size,
    data: &[u8],
    now: &impl Fn() -> Result<Moment>,
    pause: &impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    if data.len() != 4 + size.pixels() * 2 {
        return Err(Error::other("The picture does not fit the screen"));
    }
    let mut fill = || {
        let blocks = size.blocks() as u8;
        send(panel, "Begin", &Frame::pictures())?;
        send(panel, "Erase", &Frame::erase(blocks))?;
        pause(Duration::from_millis(500) * blocks.into());
        // Erased flash is all ones, which is white, so white need not be sent.
        let inked = data.chunks(CHUNK).enumerate().filter(|(_, chunk)| chunk.iter().any(|&b| b != 0xff));
        let mut sent = 0;
        for (n, chunk) in inked {
            let frame = Frame::data(n * CHUNK, chunk);
            if send(panel, "Picture", &frame)? != *frame.bytes() {
                return Err(Error::other("The screen repeated a part of the picture wrongly"));
            }
            sent += 1;
        }
        let _ = writeln!(out, "Picture    {sent} of {} parts sent, the rest is white", data.len().div_ceil(CHUNK));
        Ok(())
    };
    let filled = fill();
    // The web tool leaves this way too, also when it only wants to get out.
    let left = send(panel, "Leave", &Frame::leave()).and_then(|_| set_clock(panel, now));
    let end = send(panel, "End", &Frame::end());
    filled.and(left).and(end).map(|_| ())
}

/// Replaces the first picture, and says how long it took. `paint` gives one
/// color per pixel, row by row. White is quick, everything else is slow.
pub fn picture<P: Port, L: Panel>(
    connect: impl FnMut() -> Result<P>,
    panel: impl FnMut() -> Result<Option<L>>,
    board: &Board,
    paint: impl FnOnce(Size) -> Vec<Rgb>,
    now: impl Fn() -> Result<Moment>,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    Frame::clock(now()?)?;
    visit(connect, panel, board, save, &pause, out, |panel, out| {
        let size = read_size(panel)?;
        let _ = writeln!(out, "Size       {} by {}", size.width, size.height);
        let start = std::time::Instant::now();
        let pixels = paint(size);
        if pixels.len() != size.pixels() {
            return Err(Error::other("The picture does not fit the screen"));
        }
        let color = |x, y| pixels[usize::from(y) * usize::from(size.width) + usize::from(x)];
        upload(panel, size, &encode(size, color), &now, &pause, out)?;
        let _ = writeln!(out, "Uploaded   in {:.1} seconds", start.elapsed().as_secs_f32());
        Ok(())
    })
}

/// `picture` on the real keyboard.
pub fn show_picture(paint: impl FnOnce(Size) -> Vec<Rgb>, out: &mut impl Out) -> Result<()> {
    let keep = |v: &Value| {
        let path = crate::backup_path("if68")?;
        crate::save(&path, v)?;
        eprintln!("Restore with  gk68 if68-restore {path}");
        Ok(())
    };
    let connect = || via::Device::open(&IF68);
    picture(connect, via::Lcd::open, &IF68, paint, Moment::now, keep, std::thread::sleep, out)
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let mut reply = page;
            if page[1] == 0x12 {
                reply[20..24].copy_from_slice(&[200, 0, 0xe0, 1]);
            }
            frame.answer(&reply).unwrap()
        }
    }

    const SIZE: Size = Size { width: 200, height: 480 };

    fn try_picture(fails: Option<u8>) -> (std::result::Result<(), String>, Vec<Page>, String) {
        try_paint(corners, fails)
    }

    fn try_paint(paint: fn(Size) -> Vec<Rgb>, fails: Option<u8>) -> (std::result::Result<(), String>, Vec<Page>, String) {
        let board = Board1 { open: Cell::new(true), ..Board1::default() };
        let (got, mut out) = (RefCell::new(vec![]), vec![]);
        let panel = || Ok(Some(FakePanel(&got, fails)));
        let keep = |_: &Value| panic!("nothing to save");
        let result = picture(|| Ok(Handle(&board)), panel, &IF68, paint, || Ok(TIME), keep, |_| (), &mut out);
        (result.map_err(|e| e.to_string()), got.into_inner(), String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_picture_arrives_whole_and_in_the_order_of_the_web_tool() {
        let (result, sent, out) = try_picture(None);
        result.unwrap();
        assert!(out.contains("200 by 480") && out.contains("of 3429 parts"), "{out}");
        let mut commands: Vec<u8> = sent.iter().map(|page| page[1]).collect();
        commands.dedup();
        assert_eq!(commands, [0x10, 0x12, 0x11, 0x1b, 0x1d, 0x1e, 0x1a, 0x10, 0x17, 0x11]);
        let erase = sent.iter().find(|page| page[1] == 0x1d).unwrap();
        assert_eq!(erase[..10], [0xaa, 0x1d, 0, 0, 0, 1, 0, 0, 3, 0]);
        let mut flash = vec![0xff; 3 * BLOCK];
        for page in sent.iter().filter(|page| page[1] == 0x1e) {
            let at = usize::from(page[2]) | usize::from(page[3]) << 8 | usize::from(page[4]) << 16;
            let len = usize::from(page[5]);
            assert!(len <= 56 && page[6..8] == [0, 0]);
            assert!(flash[at..at + len].iter().all(|&b| b == 0xff), "written twice");
            flash[at..at + len].copy_from_slice(&page[8..8 + len]);
        }
        let end = 4 + 200 * 480 * 2;
        assert!(flash[end..].iter().all(|&b| b == 0xff));
        let pixel = |x: usize, y: usize| &flash[4 + (y * 200 + x) * 2..][..2];
        assert_eq!([pixel(0, 0), pixel(199, 0)], [[0xf8, 0], [0x07, 0xe0]]);
        assert_eq!([pixel(0, 479), pixel(199, 479)], [[0, 0x1f], [0xff, 0xff]]);
        assert_eq!((flash[..4].to_vec(), pixel(100, 240)), (vec![0; 4], &[0x7a, 0x9b][..]));
        // Every pixel, also those that were left out because they are white.
        let colors = corners(SIZE);
        let expected = encode(SIZE, |x, y| colors[usize::from(y) * 200 + usize::from(x)]);
        assert_eq!(flash[..end], expected);
    }

    #[test]
    fn white_is_left_out() {
        let (result, sent, out) = try_paint(|size| vec![[255; 3]; size.pixels()], None);
        result.unwrap();
        // The first part has the four zero bytes in front.
        assert!(out.contains("1 of 3429 parts"), "{out}");
        assert_eq!(sent.iter().filter(|page| page[1] == 0x1e).count(), 1);
        let (result, sent, _) = try_paint(|_| vec![[0; 3]; 7], None);
        assert!(result.unwrap_err().contains("does not fit"));
        assert!(sent.iter().all(|page| page[1] != 0x1d), "nothing was erased");
    }

    #[test]
    fn a_failed_picture_stops_and_leaves() {
        let commands = |sent: &[Page]| sent.iter().map(|page| page[1]).collect::<Vec<_>>();
        let (result, sent, _) = try_picture(Some(0x1d));
        assert!(result.unwrap_err().contains("Erase"));
        assert_eq!(commands(&sent), [0x10, 0x12, 0x11, 0x1b, 0x1d, 0x1a, 0x10, 0x17, 0x11, 0x11]);
        let (result, sent, _) = try_picture(Some(0x1e));
        assert!(result.unwrap_err().contains("Picture"));
        assert_eq!(sent.iter().filter(|page| page[1] == 0x1e).count(), 1);
        // Without a size, nothing is erased.
        let (result, sent, _) = try_picture(Some(0x12));
        assert!(result.unwrap_err().contains("Size") && commands(&sent) == [0x10, 0x12, 0x11]);
    }

    #[test]
    fn odd_sizes_are_refused() {
        for [width, height] in [[0, 0], [172, 0], [16, 320], [481, 100], [480, 480]] {
            let mut reply = [0; 64];
            reply[20..22].copy_from_slice(&u16::to_le_bytes(width));
            reply[22..24].copy_from_slice(&u16::to_le_bytes(height));
            assert!(Size::parse(&reply).is_err(), "{width} {height}");
        }
    }

    fn try_clock(board: &Board1, fails: Option<u8>, denied: usize) -> (std::result::Result<(), String>, Vec<u8>, bool) {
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
        assert_eq!(try_clock(&board, None, 3), (Ok(()), vec![0x10, 0x17, 0x11], false));
        assert_eq!(*board.sent.borrow(), [0xe2, 0xe0, 0xe0]);
        // Now it is open.
        assert_eq!(try_clock(&board, None, 0).1, [0x10, 0x17, 0x11]);
        assert_eq!(board.sent.borrow().len(), 4);
    }

    #[test]
    fn a_failed_clock_still_ends_and_reports() {
        let open = || Board1 { open: Cell::new(true), ..Board1::default() };
        let (result, commands, _) = try_clock(&open(), Some(0x17), 0);
        assert!(result.unwrap_err().contains("Clock: no answer") && commands == [0x10, 0x17, 0x11]);
        let (result, commands, _) = try_clock(&open(), Some(0x10), 0);
        assert!(result.unwrap_err().contains("Begin") && commands == [0x10, 0x11]);
        assert!(try_clock(&open(), Some(0x11), 0).0.unwrap_err().contains("End"));
        assert_eq!(try_clock(&open(), None, 99), (Err("Cannot open".into()), vec![], false));
        assert!(try_clock(&Board1::default(), None, 0).0.unwrap_err().contains("did not appear"));
        let board = Board1 { opens_after: Some(1), spill: true, ..Board1::default() };
        let (result, _, saved) = try_clock(&board, None, 0);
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
