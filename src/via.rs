//! Reads keyboards that speak VIA, QMK's configuration protocol. `Read` has no
//! variant that changes anything. Changes need a `live_via::Write`.
//! Source: quantum/via.c and quantum/keycodes.h in qmk_firmware, 2026-12-24.
use crate::decode::usage;
use crate::live_via::Write;
use crate::screen::{Frame, LCD};
use crate::{Page, Result, Usb, find, state_dir, take_turn};
use std::ffi::{CString, c_int, c_void};
use std::io::Error;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The raw HID interface of QMK: usage ff60:61, 32 bytes each way, no report ID.
pub const DESC: &[u8] = &[
    6, 0x60, 0xff, 9, 0x61, 161, 1, 9, 0x62, 21, 0, 38, 255, 0, 149, 32, 117, 8, 129, 2, 9, 0x63,
    21, 0, 38, 255, 0, 149, 32, 117, 8, 145, 2, 192,
];
pub type Report = [u8; 32];
/// Most keymap bytes that fit in one reply.
const CHUNK: u16 = 28;
const TIMEOUT: Duration = Duration::from_millis(1000);

/// What differs between VIA keyboards.
pub struct Board {
    pub usb: Usb,
    /// File name for taking turns on it.
    pub lock: &'static str,
    pub rows: u8,
    pub cols: u8,
    /// Matrix places in the order they sit on the board, row by row.
    pub keys: &'static [&'static [(u8, u8)]],
    /// Width and the space in front, in key units, where not 1 and 0.
    pub shapes: &'static [((u8, u8), f32, f32)],
    /// The knob press, one of the keys.
    pub knob: Option<(u8, u8)>,
    /// Has VIA 9 of QMK 0.13 to 0.17, which numbers special keys differently, and
    /// QMK's rgblight. Others have VIA 11 or later and rgb_matrix.
    pub old: bool,
    pub layers: &'static [&'static str],
    /// How many of them, from the first, are for typing.
    pub typing_layers: u8,
    /// Enter and Fn, which stay as they are on every layer.
    pub locked: &'static [(u8, u8)],
    /// Does nothing special on the last layer, so live_via::test uses it.
    pub spare: (u8, u8),
    /// Wipes all settings, or starts the bootloader. Can be taken off a key, but not
    /// put on one. An undo may put it back, if `reset_at` is set only there.
    pub reset: u16,
    /// Layer, row and column.
    pub reset_at: Option<(u8, u8, u8)>,
    /// Locked keys of the first layer that show how special keys are numbered. Nothing
    /// is written if they hold anything else.
    pub proof: &'static [((u8, u8), u16)],
    /// Never assigned at all.
    pub never: &'static [u16],
    /// Names of the maker's own keycodes, from 7e00 up.
    pub custom: &'static [&'static str],
    pub effects: &'static [&'static str],
}

impl Board {
    pub fn shape(&self, at: (u8, u8)) -> (f32, f32) {
        let found = self.shapes.iter().find(|shape| shape.0 == at);
        found.map_or((1.0, 0.0), |&(_, width, gap)| (width, gap))
    }

    /// A keycode of this keyboard in words.
    pub fn name(&self, code: u16) -> String {
        match if self.old { modern(code) } else { Some(code) } {
            Some(code) => keycode(code, self.custom),
            None => format!("0x{code:04x}"),
        }
    }
}

/// Whether it is plugged in. Sends nothing.
pub fn attached(board: &Board) -> bool {
    find(&board.usb).is_ok()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Light {
    Brightness = 1,
    Effect = 2,
    Speed = 3,
    Color = 4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Read(Kind);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Protocol,
    Firmware,
    Layers,
    Keys { offset: u16, len: u8 },
    Knob { layer: u8, clockwise: bool },
    Light(Light),
    /// The same before VIA 11, for rgblight.
    OldLight(Light),
}

impl Read {
    /// The request, and how many of its bytes the reply repeats.
    fn bytes(self) -> (Report, usize) {
        let (head, echoed): ([u8; 4], usize) = match self.0 {
            Kind::Protocol => ([0x01, 0, 0, 0], 1),
            Kind::Firmware => ([0x02, 4, 0, 0], 2),
            Kind::Light(light) => ([0x08, 3, light as u8, 0], 3),
            Kind::OldLight(light) => ([0x08, 0x7f + light as u8, 0, 0], 2),
            Kind::Layers => ([0x11, 0, 0, 0], 1),
            Kind::Keys { offset, len } => {
                let [high, low] = offset.to_be_bytes();
                ([0x12, high, low, len], 4)
            }
            Kind::Knob { layer, clockwise } => ([0x14, layer, 0, clockwise.into()], 4),
        };
        let mut out = [0; 32];
        out[..4].copy_from_slice(&head);
        (out, echoed)
    }

    pub fn request(self) -> Report {
        self.bytes().0
    }

    /// None if the report answers something else, such as a status message.
    fn answer(self, reply: &Report) -> Option<Result<Report>> {
        let (request, echoed) = self.bytes();
        if reply[1..echoed] != request[1..echoed] {
            return None;
        }
        if reply[0] == request[0] {
            return Some(Ok(*reply));
        }
        // Only this one repeats the rest of a refused request unchanged.
        (reply[0] == 0xff && reply[1..] == request[1..])
            .then(|| Err(Error::other(format!("The keyboard does not support {:?}", self.0))))
    }
}

pub trait Link {
    fn read(&mut self, what: Read) -> Result<Report>;
    fn write(&mut self, what: &Write) -> Result<()>;
}

#[link(name = "libhidapi-hidraw.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn hid_write(dev: *mut c_void, buf: *const u8, len: usize) -> c_int;
    fn hid_read_timeout(dev: *mut c_void, buf: *mut u8, len: usize, ms: c_int) -> c_int;
}

pub struct Device {
    ptr: *mut c_void,
    /// Held while the keyboard is in use, so our programs take turns.
    _turn: Option<std::fs::File>,
}

impl Drop for Device {
    fn drop(&mut self) {
        // Sole owner of a non-null handle from hid_open_path.
        unsafe { crate::hid_close(self.ptr) }
    }
}

impl Device {
    pub fn open(board: &Board) -> Result<Self> {
        // A message on the screen takes up to about 12 seconds.
        let turn = take_turn(&state_dir()?.join(board.lock), Duration::from_secs(15))?;
        Self::open_usb(&board.usb, Some(turn))
    }

    fn open_usb(usb: &Usb, turn: Option<std::fs::File>) -> Result<Self> {
        let found: (String, PathBuf) = find(usb)?;
        let path = CString::new(found.0.as_bytes())?;
        // The path remains NUL-terminated for the duration of the call.
        let ptr = unsafe { crate::hid_open_path(path.as_ptr()) };
        if ptr.is_null() {
            return Err(Error::other(format!(
                "Cannot open {}. Install its udev rule and plug the {} in again",
                found.0, usb.name
            )));
        }
        let dev = Self { ptr, _turn: turn };
        if find(usb)? != found {
            return Err(Error::other("Device changed during open"));
        }
        Ok(dev)
    }

    fn next<const N: usize>(&self, wait: Duration) -> Result<Option<[u8; N]>> {
        let mut out = [0; N];
        // Handle stays open and the buffer spans the full transfer.
        let got = unsafe { hid_read_timeout(self.ptr, out.as_mut_ptr(), N, wait.as_millis() as c_int) };
        match got {
            0 => Ok(None),
            n if n == N as c_int => Ok(Some(out)),
            _ => Err(Error::other("Reading from the keyboard failed")),
        }
    }
}

impl Link for Device {
    fn read(&mut self, what: Read) -> Result<Report> {
        self.exchange(&what.request(), TIMEOUT, |reply| what.answer(reply))
    }

    fn write(&mut self, what: &Write) -> Result<()> {
        self.exchange(what.bytes(), TIMEOUT, |reply| what.answer(reply))
    }
}

impl crate::screen::Port for Device {
    fn ask(&mut self, what: crate::screen::Ask) -> Result<Report> {
        self.exchange(&what.request(), TIMEOUT, |reply| what.answer(reply))
    }
}

impl Device {
    /// Private to those above and below. Callers never supply raw bytes.
    fn exchange<const N: usize, T>(
        &self,
        bytes: &[u8; N],
        wait: Duration,
        answer: impl Fn(&[u8; N]) -> Option<Result<T>>,
    ) -> Result<T> {
        // Drop reports from before this request.
        for _ in 0..64 {
            if self.next::<N>(Duration::ZERO)?.is_none() {
                break;
            }
        }
        // The report ID, which is 0, comes first.
        let request = [&[0], &bytes[..]].concat();
        // Handle stays open and the buffer spans the full transfer.
        if unsafe { hid_write(self.ptr, request.as_ptr(), N + 1) } != N as c_int + 1 {
            return Err(Error::other("Sending the request failed"));
        }
        let end = Instant::now() + wait;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::other("The keyboard did not answer. Is it switched to wired?"));
            }
            if let Some(answer) = self.next(left)?.and_then(|reply| answer(&reply)) {
                return answer;
            }
        }
    }
}

/// The screen of the IF68, which is a USB device of its own.
pub struct Lcd(Device);

impl Lcd {
    /// None if it is not plugged in, or not opened by the keyboard.
    pub fn open() -> Result<Option<Self>> {
        if find(&LCD).is_err() {
            return Ok(None);
        }
        // Whoever opens this holds the keyboard already.
        Device::open_usb(&LCD, None).map(|dev| Some(Self(dev)))
    }
}

impl crate::screen::Panel for Lcd {
    fn send(&mut self, frame: &Frame) -> Result<Page> {
        // Erasing may take a while to answer.
        self.0.exchange(frame.bytes(), 5 * TIMEOUT, |reply| frame.answer(reply))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lighting {
    pub brightness: u8,
    pub effect: u8,
    pub speed: u8,
    pub hue: u8,
    pub saturation: u8,
}

/// Keycodes by layer, then by row and column.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub protocol: u16,
    pub firmware: u32,
    pub layers: Vec<Vec<u16>>,
    /// Per layer, turning left and right. Not every firmware can tell.
    pub knob: std::result::Result<Vec<[u16; 2]>, String>,
    pub lighting: std::result::Result<Lighting, String>,
}

fn layers(dev: &mut impl Link, board: &Board, count: u8) -> Result<Vec<Vec<u16>>> {
    let size = usize::from(board.rows) * usize::from(board.cols) * 2;
    let total = (size * usize::from(count)) as u16;
    let mut data = vec![];
    for offset in (0..total).step_by(CHUNK.into()) {
        let len = CHUNK.min(total - offset) as u8;
        let reply = dev.read(Read(Kind::Keys { offset, len }))?;
        data.extend_from_slice(&reply[4..4 + usize::from(len)]);
    }
    let words = |layer: &[u8]| layer.chunks(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect();
    Ok(data.chunks(size).map(words).collect())
}

fn knob(dev: &mut impl Link, count: u8) -> Result<Vec<[u16; 2]>> {
    let mut turn = |layer, clockwise| -> Result<u16> {
        let reply = dev.read(Read(Kind::Knob { layer, clockwise }))?;
        Ok(u16::from_be_bytes([reply[4], reply[5]]))
    };
    (0..count).map(|layer| Ok([turn(layer, false)?, turn(layer, true)?])).collect()
}

pub(crate) fn read_lighting(dev: &mut impl Link, board: &Board) -> Result<Lighting> {
    if board.old {
        return read_old_lighting(dev);
    }
    lighting(|light| {
        let reply = dev.read(Read(Kind::Light(light)))?;
        Ok([reply[3], reply[4]])
    })
}

fn read_old_lighting(dev: &mut impl Link) -> Result<Lighting> {
    lighting(|light| {
        let reply = dev.read(Read(Kind::OldLight(light)))?;
        Ok([reply[2], reply[3]])
    })
}

fn lighting(mut get: impl FnMut(Light) -> Result<[u8; 2]>) -> Result<Lighting> {
    let [hue, saturation] = get(Light::Color)?;
    Ok(Lighting {
        brightness: get(Light::Brightness)?[0],
        effect: get(Light::Effect)?[0],
        speed: get(Light::Speed)?[0],
        hue,
        saturation,
    })
}

/// Everything this knows how to read. Keys are read twice and must agree.
pub fn read(dev: &mut impl Link, board: &Board) -> Result<State> {
    let reply = dev.read(Read(Kind::Protocol))?;
    let protocol = u16::from_be_bytes([reply[1], reply[2]]);
    // Lighting by channel came with version 11.
    if !(9..=13).contains(&protocol) {
        return Err(Error::other(format!("Unknown VIA protocol version {protocol}")));
    }
    if board.old && protocol != 9 {
        return Err(Error::other(format!(
            "This {} has VIA {protocol} and not 9, so its keys may be numbered differently", board.usb.name
        )));
    }
    // Older ones do not know the question.
    let firmware = if protocol < 11 {
        0
    } else {
        let reply = dev.read(Read(Kind::Firmware))?;
        u32::from_be_bytes([reply[2], reply[3], reply[4], reply[5]])
    };
    let count = dev.read(Read(Kind::Layers))?[1];
    if !(1..=32).contains(&count) {
        return Err(Error::other(format!("Unexpected number of layers: {count}")));
    }
    let keys = layers(dev, board, count)?;
    if layers(dev, board, count)? != keys {
        return Err(Error::other("Two reads of the keys disagree. Is VIA open in a browser?"));
    }
    Ok(State {
        protocol,
        firmware,
        layers: keys,
        knob: match board.knob {
            Some(_) => knob(dev, count).map_err(|e| e.to_string()),
            None => Err("There is no knob".into()),
        },
        lighting: if protocol < 11 && !board.old {
            Err("This firmware is too old to tell".into())
        } else {
            read_lighting(dev, board).map_err(|e| e.to_string())
        },
    })
}

/// The number a key of QMK 0.13 to 0.17 with VIA has today. None if not known here.
/// From quantum_keycodes.h and keycode.h of 0.13.0. The stock keys of a UT47.2 agree.
fn modern(old: u16) -> Option<u16> {
    let n = old & 0xff;
    Some(match old {
        // Up, down, left, right. Five buttons. The wheel.
        0xf0..=0xf3 => 0xcd + (old - 0xf0),
        0xf4..=0xf8 => 0xd1 + (old - 0xf4),
        0xf9..=0xfc => 0xd9 + (old - 0xf9),
        // Between them are Fn keys that are gone today.
        0..=0xbe | 0xe0..=0xe7 | 0x0100..=0x1fff | 0x4000..=0x4fff => old,
        0x5010..=0x501f => 0x5200 + (n & 15),
        0x5100..=0x511f => 0x5220 + n,
        0x5200..=0x521f => 0x5240 + n,
        0x5300..=0x531f => 0x5260 + n,
        0x5400..=0x541f => 0x5280 + n,
        0x5800..=0x581f => 0x52c0 + n,
        0x5c00 => 0x7c00,
        0x5c14 => 0x7013,
        0x5c16 => 0x7c16,
        0x5cc2..=0x5ccc => 0x7820 + (old - 0x5cc2),
        0x5cd9 => 0x7c1e,
        _ => return None,
    })
}

/// A QMK keycode in words. Anything not known by name is shown as its number.
pub fn keycode(code: u16, custom: &[&str]) -> String {
    let low = code as u8;
    let n = low & 0x1f;
    match code {
        0 => "None".into(),
        1 => "(below)".into(),
        4..=82 | 101 | 104..=115 | 224..=231 => usage(low),
        0xa5..=0xc2 => [
            "Power", "Sleep", "Wake", "Mute", "Volume up", "Volume down", "Next", "Previous",
            "Stop", "Play/pause", "Media player", "Eject", "Mail", "Calculator", "Computer",
            "Search", "Browser home", "Back", "Forward", "Browser stop", "Refresh", "Favorites",
            "Fast forward", "Rewind", "Screen brighter", "Screen dimmer", "Control panel",
            "Assistant", "Mission Control", "Launchpad",
        ][usize::from(low - 0xa5)]
        .into(),
        0xcd..=0xdc => [
            "Mouse up", "Mouse down", "Mouse left", "Mouse right", "Left click", "Right click",
            "Middle click", "Mouse 4", "Mouse 5", "Mouse 6", "Mouse 7", "Mouse 8", "Wheel up",
            "Wheel down", "Wheel left", "Wheel right",
        ][usize::from(low - 0xcd)]
        .into(),
        0x0100..=0x1fff => {
            let names = ["Ctrl", "Shift", "Alt", "Super"];
            let held = (0..4).filter(|i| code >> (8 + i) & 1 == 1).map(|i| names[i]);
            let side = if code & 0x1000 != 0 { "Right " } else { "" };
            let held: Vec<_> = held.collect();
            format!("{side}{}+{}", held.join("+"), keycode(low.into(), custom))
        }
        0x4000..=0x4fff => {
            format!("Layer {} / {}", code >> 8 & 15, keycode(low.into(), custom))
        }
        0x5200..=0x521f => format!("Go to layer {n}"),
        0x5220..=0x523f => format!("Hold layer {n}"),
        0x5240..=0x525f => format!("Default layer {n}"),
        0x5260..=0x527f => format!("Toggle layer {n}"),
        0x5280..=0x529f => format!("Layer {n} once"),
        0x52c0..=0x52df => format!("Tap-toggle layer {n}"),
        0x52e0..=0x52ff => format!("Save default layer {n}"),
        0x7013 => "Toggle NKRO".into(),
        0x7700..=0x777f => format!("Macro {}", low),
        0x7820..=0x782a => [
            "Light on/off", "Next effect", "Previous effect", "Hue up", "Hue down",
            "Saturation up", "Saturation down", "Light brighter", "Light dimmer", "Effect faster",
            "Effect slower",
        ][usize::from(low - 0x20)]
        .into(),
        0x7840..=0x784c => [
            "Light on", "Light off", "Light on/off", "Next effect", "Previous effect", "Hue up",
            "Hue down", "Saturation up", "Saturation down", "Light brighter", "Light dimmer",
            "Effect faster", "Effect slower",
        ][usize::from(low - 0x40)]
        .into(),
        0x7c00 => "BOOTLOADER".into(),
        0x7c03 => "CLEAR EEPROM".into(),
        0x7c16 => "Esc/Grave".into(),
        0x7c1e => "Shift / Enter".into(),
        0x7e00..=0x7e3f if usize::from(low) < custom.len() => custom[usize::from(low)].into(),
        _ => format!("0x{code:04x}"),
    }
}

pub fn render(state: &State, board: &Board) -> String {
    let State { protocol, firmware, .. } = state;
    let mut out = format!("{}, VIA protocol {protocol}, firmware {firmware:08x}\n", board.usb.name);
    match &state.lighting {
        Ok(l) => {
            let name = board.effects.get(usize::from(l.effect)).copied().unwrap_or("unknown");
            out += &format!(
                "Lighting: {name} (effect {}), brightness {}, speed {}, hue {}, saturation {}\n",
                l.effect, l.brightness, l.speed, l.hue, l.saturation
            );
        }
        Err(e) => out += &format!("Lighting: {e}\n"),
    }
    if *protocol < 12 && !board.old {
        out += "This firmware may number other keys than letters differently, so their names here may be wrong\n";
    }
    if let (Err(e), Some(_)) = (&state.knob, board.knob) {
        out += &format!("Knob turning: {e}\n");
    }
    for (n, layer) in state.layers.iter().enumerate() {
        out += &format!("\nLayer {n} {}\n", board.layers.get(n).unwrap_or(&""));
        let at = |&(row, col): &(u8, u8)| layer[usize::from(row) * usize::from(board.cols) + usize::from(col)];
        let turns = state.knob.as_ref().ok().map(|knob| knob[n]);
        if board.keys.iter().flat_map(|row| row.iter()).all(|key| at(key) <= 1)
            && turns.is_none_or(|t| t.iter().all(|&code| code <= 1))
        {
            out += "  nothing assigned\n";
            continue;
        }
        for row in board.keys {
            let names: Vec<_> = row.iter().map(|key| board.name(at(key))).collect();
            out += &format!("  {}\n", names.join(" | "));
        }
        if let Some([left, right]) = turns.map(|t| t.map(|code| board.name(code))) {
            out += &format!("  Knob left: {left}, right: {right}\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::if68::IF68;

    /// A keyboard as via.c describes it, with made-up keys.
    struct Sim {
        memory: Vec<u8>,
        layers: u8,
        protocol: u16,
        knob: bool,
        /// Changes a key after this many reads.
        drifts: Option<usize>,
        reads: usize,
    }

    const SIZE: usize = 5 * 16 * 2;

    fn sim() -> Sim {
        let mut memory = vec![0; SIZE * 4];
        // Q on layer 0, a lighting key at the very last place of layer 3.
        memory[(16 + 1) * 2 + 1] = 20;
        memory[SIZE * 4 - 2..].copy_from_slice(&[0x78, 0x42]);
        Sim { memory, layers: 4, protocol: 12, knob: true, drifts: None, reads: 0 }
    }

    impl Link for Sim {
        fn write(&mut self, _: &Write) -> Result<()> {
            panic!("reading must not write")
        }
        fn read(&mut self, what: Read) -> Result<Report> {
            self.reads += 1;
            if self.drifts == Some(self.reads) {
                self.memory[0] ^= 1;
            }
            let (mut b, _) = what.bytes();
            match b[0] {
                0x01 => b[1..3].copy_from_slice(&self.protocol.to_be_bytes()),
                0x02 => b[2..6].copy_from_slice(&[0, 0, 1, 2]),
                // One less than what follows, to tell them from the others.
                0x08 if b[1] >= 0x80 => {
                    let value = [[79, 0], [5, 0], [2, 0], [6, 8]][usize::from(b[1]) - 0x80];
                    b[2..4].copy_from_slice(&value);
                }
                0x08 => {
                    let value = [[80, 0], [24, 0], [128, 0], [7, 9]][usize::from(b[2]) - 1];
                    b[3..5].copy_from_slice(&value);
                }
                0x11 => b[1] = self.layers,
                0x12 => {
                    let at = usize::from(u16::from_be_bytes([b[1], b[2]]));
                    let len = usize::from(b[3]);
                    assert!(len <= 28);
                    b[4..4 + len].copy_from_slice(&self.memory[at..at + len]);
                }
                0x14 if self.knob => b[5] = 0xaa - b[3],
                0x14 => b[0] = 0xff,
                other => panic!("{other:#x} is not a read"),
            }
            // The first report on the wire is not for us.
            let mut stray = [0; 32];
            stray[0] = 0xd1;
            assert!(what.answer(&stray).is_none());
            what.answer(&b).expect("the answer belongs to this request")
        }
    }

    #[test]
    fn reads_every_layer_the_knob_and_the_lighting() {
        let state = read(&mut sim(), &IF68).unwrap();
        assert_eq!((state.protocol, state.firmware, state.layers.len()), (12, 0x102, 4));
        assert!(state.layers.iter().all(|layer| layer.len() == 80));
        assert_eq!((state.layers[0][17], state.layers[3][79]), (20, 0x7842));
        assert_eq!(state.knob, Ok(vec![[0xaa, 0xa9]; 4]));
        let lighting = Lighting { brightness: 80, effect: 24, speed: 128, hue: 7, saturation: 9 };
        assert_eq!(state.lighting, Ok(lighting));
        let text = render(&state, &IF68);
        assert!(text.contains("raindrops (effect 24)") && text.contains("None | Q | None"));
        assert!(text.contains("Knob left: Volume down, right: Volume up"), "{text}");
    }

    #[test]
    fn an_old_keyboard() {
        use crate::ut472::UT472;
        let state = read(&mut Sim { protocol: 9, ..sim() }, &UT472).unwrap();
        // The simulated one would have told about a knob.
        assert!(state.knob.is_err() && state.firmware == 0);
        assert!(state.layers.len() == 4 && state.layers.iter().all(|layer| layer.len() == 48));
        let lighting = Lighting { brightness: 79, effect: 5, speed: 2, hue: 6, saturation: 8 };
        assert_eq!(state.lighting, Ok(lighting));
        assert!(!render(&state, &UT472).contains("Knob"));
        // Another firmware may have other numbers.
        assert!(read(&mut sim(), &UT472).is_err());
    }

    #[test]
    fn old_keycodes() {
        use crate::ut472::UT472;
        // What a stock UT47.2 held on 2026-12-25, and what QMK's layout has there.
        for (code, name) in [
            (0x0014, "Q"), (0x432b, "Layer 3 / Tab"), (0x0235, "Shift+Grave"), (0x5cd9, "Shift / Enter"),
            (0x5102, "Hold layer 2"), (0x5cc2, "Light on/off"), (0x5cc3, "Next effect"),
            (0x5cc9, "Light brighter"), (0x5cca, "Light dimmer"), (0x5c00, "BOOTLOADER"),
            (0xf0, "Mouse up"), (0xf1, "Mouse down"), (0xf2, "Mouse left"), (0xf3, "Mouse right"),
        ] {
            assert_eq!(UT472.name(code), name);
        }
        // Today's numbers mean something else there, or nothing.
        for code in [0x5220, 0x5cde, 0x7820, 0x7c00] {
            assert_eq!(UT472.name(code), format!("0x{code:04x}"));
        }
        assert_eq!((IF68.name(0x7c00), IF68.name(0x5102)), ("BOOTLOADER".into(), "0x5102".into()));
    }

    #[test]
    fn a_missing_part_does_not_hide_the_rest() {
        let state = read(&mut Sim { knob: false, protocol: 10, ..sim() }, &IF68).unwrap();
        assert!(state.knob.as_ref().unwrap_err().contains("does not support"));
        assert!(state.lighting.as_ref().unwrap_err().contains("too old"));
        let text = render(&state, &IF68);
        assert!(text.contains(" | Q | ") && text.contains("Layer 1 Mac\n  nothing assigned"), "{text}");
    }

    #[test]
    fn odd_replies_are_errors() {
        for mut dev in [
            Sim { protocol: 0, ..sim() },
            Sim { protocol: 99, ..sim() },
            Sim { layers: 0, ..sim() },
            Sim { layers: 200, ..sim() },
            Sim { drifts: Some(10), ..sim() },
        ] {
            assert!(read(&mut dev, &IF68).is_err());
        }
    }

    #[test]
    fn requests_only_read_and_answers_must_match() {
        let keys = Read(Kind::Keys { offset: 0x0123, len: 28 });
        assert_eq!(keys.bytes().0[..5], [0x12, 1, 0x23, 28, 0]);
        let knob = |clockwise| Read(Kind::Knob { layer: 2, clockwise });
        assert_eq!(knob(true).bytes().0[..5], [0x14, 2, 0, 1, 0]);
        // An answer to another page or direction is not ours.
        let other = Read(Kind::Keys { offset: 0x0140, len: 28 }).bytes().0;
        assert!(keys.answer(&other).is_none());
        assert!(knob(true).answer(&knob(false).bytes().0).is_none());
        let mut refused = keys.bytes().0;
        refused[0] = 0xff;
        assert!(keys.answer(&refused).unwrap().is_err());
    }

    #[test]
    fn keycodes_have_names() {
        for (code, name) in [
            (0x0004, "A"),
            (0x00ae, "Play/pause"),
            (0x00c2, "Launchpad"),
            (0x0206, "Shift+C"),
            (0x1106, "Right Ctrl+C"),
            (0x412c, "Layer 1 / Space"),
            (0x5221, "Hold layer 1"),
            (0x782a, "Effect slower"),
            (0x784c, "Effect slower"),
            (0x7e00, "2.4 GHz"),
            (0x7e16, "Screen restart"),
            (0x7e1d, "Knob mode"),
            (0x7e1e, "0x7e1e"),
            (0x7c00, "BOOTLOADER"),
            (0x5600, "0x5600"),
        ] {
            assert_eq!(keycode(code, IF68.custom), name, "{code:#x}");
        }
        // No code may panic, whatever the keyboard holds.
        for code in 0..=u16::MAX {
            assert!(!keycode(code, IF68.custom).is_empty());
        }
    }
}
