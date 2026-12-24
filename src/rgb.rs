//! Encoding of the vendor's main RGB write, and an offline text preview of it.
//! This module does no I/O. Only the live module sends a Frame.
use crate::decode::lights;
use crate::hex;
use crate::snapshot::Snapshot;
use std::fmt::Write;
use std::io::{Error, ErrorKind, Result};

const CUSTOM: u8 = 7;
const DAZZLE: u8 = 8;
/// COMMONCOLOR in the v4 common driver, indexed by the low nibble of byte 4.
const PRESETS: [[u8; 3]; 7] = [
    [255, 0, 0],
    [255, 128, 0],
    [255, 255, 0],
    [0, 255, 0],
    [0, 255, 255],
    [0, 0, 255],
    [255, 0, 255],
];

#[derive(Debug, PartialEq)]
pub struct Mode {
    pub id: u8,
    pub name: &'static str,
    pub speed: bool,
    pub color: bool,
    /// Number of variants. 1 means there is no choice.
    pub options: u8,
}

const fn mode(id: u8, name: &'static str, speed: bool, color: bool, options: u8) -> Mode {
    Mode {
        id,
        name,
        speed,
        color,
        options,
    }
}

/// lightLayout for model 2967. Music (22) and screen color (21) are listed
/// by the vendor but fed by the host, so they are left out.
pub static MODES: [Mode; 20] = [
    mode(0, "off", false, false, 1),
    mode(1, "steady", false, true, 1),
    mode(2, "breathing", true, true, 1),
    mode(3, "neon", true, false, 1),
    mode(4, "wave", true, true, 4),
    mode(5, "ripple", true, true, 1),
    mode(6, "raindrop", true, true, 1),
    mode(7, "snake", true, true, 2),
    mode(8, "key-press", true, true, 1),
    mode(9, "converge", true, true, 1),
    mode(10, "sine-wave", true, true, 1),
    mode(11, "kaleidoscope", true, true, 2),
    mode(12, "line-wave", true, true, 2),
    mode(13, "picture", false, false, 5),
    mode(14, "laser", true, true, 1),
    mode(15, "circle-wave", true, true, 2),
    mode(16, "dazzling", true, true, 1),
    mode(17, "rain-down", true, true, 1),
    mode(18, "meteor", true, true, 1),
    mode(19, "key-release", true, true, 1),
];

/// The main lighting as read from the keyboard.
#[derive(Clone, Debug, PartialEq)]
pub struct Lights {
    pub values: [u8; 7],
    pub mode: &'static Mode,
}

impl Lights {
    /// 0 to 4, slow to fast, as the flags count it.
    pub fn speed(&self) -> u8 {
        4 - self.values[1]
    }
    pub fn brightness(&self) -> u8 {
        self.values[2]
    }
    pub fn option(&self) -> u8 {
        self.values[3] >> 4
    }
    pub fn dazzle(&self) -> bool {
        self.mode.color && self.values[3] & 15 == DAZZLE
    }
    /// Whether these flags are valid here and would change anything.
    pub fn would_change(&self, args: &[String]) -> Result<bool> {
        Ok(apply(self.values, self.mode, &parse(args)?)? != self.values)
    }
}

#[derive(Default)]
pub struct Changes {
    mode: Option<&'static Mode>,
    speed: Option<u8>,
    brightness: Option<u8>,
    option: Option<u8>,
    color: Option<[u8; 3]>,
    /// The screen color behind `color`, when it was converted.
    screen: Option<[u8; 3]>,
    dazzle: bool,
}

impl Changes {
    pub fn color_note(&self) -> Option<String> {
        let (screen, sent) = (self.screen?, self.color?);
        Some(format!(
            "Color      screen #{} sent as #{} for the LEDs",
            hex(&screen),
            hex(&sent)
        ))
    }
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidInput, msg.into())
}

fn level(flag: &str, text: &str) -> Result<u8> {
    match text.as_bytes() {
        [n @ b'0'..=b'4'] => Ok(n - b'0'),
        _ => Err(invalid(format!("{flag} takes 0 to 4"))),
    }
}

pub fn parse_color(text: &str) -> Result<[u8; 3]> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("Colors are RRGGBB"));
    }
    let n = u32::from_str_radix(digits, 16).map_err(|_| invalid("Colors are RRGGBB"))?;
    let [_, rgb @ ..] = n.to_be_bytes();
    Ok(rgb)
}

/// The LEDs look linear, so sRGB values wash out. Undo the sRGB curve and
/// scale the strongest channel to 255. This keeps hue and saturation and
/// leaves intensity to --brightness.
pub fn for_leds(screen: [u8; 3]) -> [u8; 3] {
    let linear = screen.map(|c| {
        let c = f64::from(c) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    let peak = linear.into_iter().fold(0., f64::max);
    if peak == 0. {
        return [0; 3];
    }
    linear.map(|c| (255. * c / peak).round() as u8)
}

/// The vendor UI never sends pure white.
fn vendor_white(rgb: [u8; 3]) -> [u8; 3] {
    if rgb == [255; 3] { [250, 255, 250] } else { rgb }
}

pub fn parse(args: &[String]) -> Result<Changes> {
    let mut out = Changes::default();
    let mut seen = vec![];
    let mut raw = false;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        if seen.contains(&flag) {
            return Err(invalid(format!("{flag} given twice")));
        }
        seen.push(flag);
        if flag == "--dazzle" {
            out.dazzle = true;
            continue;
        }
        let value = args
            .next()
            .ok_or_else(|| invalid(format!("{flag}: unknown flag or missing value")))?;
        match flag.as_str() {
            "--mode" => {
                out.mode = Some(MODES.iter().find(|m| m.name == value).ok_or_else(|| {
                    let names: Vec<_> = MODES.iter().map(|m| m.name).collect();
                    invalid(format!("Unknown mode. Use one of: {}", names.join(", ")))
                })?);
            }
            "--speed" => out.speed = Some(level(flag, value)?),
            "--brightness" => out.brightness = Some(level(flag, value)?),
            "--option" => out.option = Some(level(flag, value)?),
            "--color" => {
                let screen = parse_color(value)?;
                out.screen = Some(screen);
                out.color = Some(vendor_white(for_leds(screen)));
            }
            "--raw-color" => {
                raw = true;
                out.color = Some(vendor_white(parse_color(value)?));
            }
            _ => return Err(invalid(format!("Unknown flag {flag}"))),
        }
    }
    if out.dazzle && out.color.is_some() {
        return Err(invalid("--dazzle cannot be combined with a color"));
    }
    if raw && out.screen.is_some() {
        return Err(invalid("--color and --raw-color are exclusive"));
    }
    Ok(out)
}

/// Seven setting bytes from a validated reply, refusing anything undocumented.
pub fn current(reply: &[u8], ambiguous: bool) -> Result<([u8; 7], &'static Mode)> {
    let v: [u8; 7] = reply[1..8].try_into().unwrap();
    if ambiguous {
        return Err(invalid("RGB reply matches its request, state unknown"));
    }
    if reply[8..].iter().any(|&b| b != 0) {
        return Err(invalid("RGB reply has undocumented data after byte 7"));
    }
    Ok((v, check(&v)?))
}

/// The documented range for model 2967.
fn check(v: &[u8; 7]) -> Result<&'static Mode> {
    let mode = MODES
        .iter()
        .find(|m| m.id == v[0])
        .ok_or_else(|| invalid(format!("RGB mode {} is not supported", v[0])))?;
    if v[1] > 4 || v[2] > 4 || v[3] & 15 > DAZZLE || v[3] >> 4 >= mode.options {
        return Err(invalid("RGB fields are outside the documented range"));
    }
    Ok(mode)
}

/// Mirrors setLightSetting, starting from the current values.
pub fn apply(now: [u8; 7], was: &'static Mode, c: &Changes) -> Result<[u8; 7]> {
    let mode = c.mode.unwrap_or(was);
    let reject = |bad: bool, flag: &str| match bad {
        true => Err(invalid(format!("Mode {} does not take {flag}", mode.name))),
        false => Ok(()),
    };
    reject(c.speed.is_some() && !mode.speed, "--speed")?;
    reject(c.brightness.is_some() && mode.id == 0, "--brightness")?;
    reject(c.color.is_some() && !mode.color, "a color")?;
    reject(c.dazzle && !mode.color, "--dazzle")?;
    reject(
        c.option.is_some_and(|n| n >= mode.options || mode.options == 1),
        "that --option",
    )?;

    let [_, wire_speed, bright, flags, rgb @ ..] = now;
    let option = c
        .option
        .unwrap_or(if mode.id == was.id { flags >> 4 } else { 0 });
    let speed = c.speed.map_or(wire_speed, |n| 4 - n);
    let bright = c.brightness.unwrap_or(bright);
    if mode.id == 0 {
        // Off is sent with brightness 0 and UI speed 0.
        return Ok([0, 4, 0, CUSTOM, rgb[0], rgb[1], rgb[2]]);
    }
    if bright == 0 && was.id == 0 && c.brightness.is_none() {
        return Err(invalid("Lighting is off. Add --brightness 1 to 4"));
    }
    if mode.name == "picture" {
        return Ok([mode.id, speed, bright, option << 4, 0, 200, 200]);
    }
    let low = flags & 15;
    let preset = PRESETS.get(usize::from(low)).copied();
    // Low nibble 0 in picture mode is not a preset.
    let kept = if was.name == "picture" {
        rgb
    } else {
        preset.unwrap_or(rgb)
    };
    let [r, g, b] = c.color.unwrap_or(kept);
    let dazzle = mode.color && c.color.is_none() && (c.dazzle || low == DAZZLE);
    let kind = if dazzle { DAZZLE } else { CUSTOM };
    Ok([mode.id, speed, bright, option << 4 | kind, r, g, b])
}

/// What to store in every effect that takes a color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    CyberPastel,
    /// The firmware's own multicolor cycle, as from the factory.
    Dazzle,
}

/// Purple, lilac, cyan, blue, orchid, in turn over the effects.
const PALETTE: [[u8; 3]; 5] = [
    [0x78, 0x50, 0xdc],
    [0xc8, 0xa5, 0xff],
    [0x64, 0xe1, 0xd2],
    [0x78, 0xaa, 0xff],
    [0xf0, 0x91, 0xeb],
];

impl Paint {
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "cyberpastel" => Ok(Self::CyberPastel),
            "dazzle" => Ok(Self::Dazzle),
            _ => Err(invalid("Paint with cyberpastel or dazzle")),
        }
    }

    /// Settings to write in order. The last one is the effect showing now, so
    /// the board ends where it started. Speed and brightness stay as they are.
    pub fn steps(self, now: [u8; 7], was: &'static Mode) -> Result<Vec<([u8; 7], &'static Mode)>> {
        if was.id == 0 || now[2] == 0 {
            return Err(invalid("Turn the lighting on first. Nothing was written"));
        }
        let effects = MODES.iter().filter(|m| m.color).enumerate();
        let mut steps = vec![];
        for (n, mode) in effects {
            let changes = Changes {
                mode: Some(mode),
                color: (self == Self::CyberPastel).then(|| for_leds(PALETTE[n % PALETTE.len()])),
                dazzle: self == Self::Dazzle,
                ..Changes::default()
            };
            steps.push((apply(now, was, &changes)?, mode));
        }
        // Stable, so the others keep their order.
        steps.sort_by_key(|(_, mode)| mode.id == was.id);
        if !was.color {
            steps.push((now, was));
        }
        Ok(steps)
    }
}

/// A range-checked 07 request. The private field makes `new` the only way to
/// build one, so the device write path cannot be handed arbitrary bytes.
pub struct Frame([u8; 64]);

impl Frame {
    /// Vendor Bit8 framing: the checksum follows blue at byte 8.
    pub fn new(fields: [u8; 7]) -> Result<Self> {
        check(&fields)?;
        let mut out = [0; 64];
        out[0] = 7;
        out[1..8].copy_from_slice(&fields);
        out[8] = !out[..8].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        Ok(Self(out))
    }

    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

pub fn preview(s: &Snapshot, args: &[String]) -> Result<String> {
    let changes = parse(args)?;
    let ambiguous = s.ambiguous.iter().any(|name| name == "rgb");
    let (now, mode) = current(&s.reports["rgb"], ambiguous)?;
    let mut out = String::from(
        "PREVIEW ONLY. Nothing is sent. Only brightness changes are confirmed on hardware.\n",
    );
    let mut show = |title: &str, fields: [u8; 7]| -> Result<()> {
        let f = *Frame::new(fields)?.bytes();
        let head: Vec<_> = f[..9].iter().map(|b| format!("{b:02x}")).collect();
        writeln!(out, "\n{title}\n  {}", lights(&f, false)).unwrap();
        writeln!(out, "  {}  then 55 zero bytes", head.join(" ")).unwrap();
        Ok(())
    };
    show("Snapshot setting, as a restore frame", now)?;
    if args.is_empty() {
        out.push_str("\nNo changes requested.\n");
        return Ok(out);
    }
    let next = apply(now, mode, &changes)?;
    show("Requested setting", next)?;
    if let Some(note) = changes.color_note() {
        writeln!(out, "  {note}").unwrap();
    }
    if next == now {
        out.push_str("\nIdentical to the snapshot. No write needed.\n");
    }
    out.push_str("\nA live write must take its restore values from a fresh read, not this file.\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(fields: [u8; 7]) -> [u8; 64] {
        *Frame::new(fields).unwrap().bytes()
    }

    // Observed setting: raindrop, wire speed 2, brightness 4, dazzle, 969696.
    const NOW: [u8; 7] = [6, 2, 4, 8, 150, 150, 150];

    fn run(now: [u8; 7], line: &str) -> Result<[u8; 7]> {
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        let mut reply = [0; 64];
        reply[0] = 0x87;
        reply[1..8].copy_from_slice(&now);
        let (now, mode) = current(&reply, false)?;
        apply(now, mode, &parse(&args)?)
    }

    #[test]
    fn paint_covers_each_color_effect_once_and_ends_where_it_started() {
        let by_id = |id: u8| MODES.iter().find(|m| m.id == id).unwrap();
        for id in (1..20).filter(|&id| MODES.iter().any(|m| m.id == id)) {
            let start = [id, 1, 3, 7, 9, 9, 9];
            let steps = Paint::CyberPastel.steps(start, by_id(id)).unwrap();
            let mut ids: Vec<_> = steps.iter().map(|(v, _)| v[0]).collect();
            assert_eq!(ids.last(), Some(&id));
            if !by_id(id).color {
                assert_eq!(steps.last().unwrap().0, start, "picture and neon come back as they were");
                ids.pop();
            }
            ids.sort();
            let wanted: Vec<_> = MODES.iter().filter(|m| m.color).map(|m| m.id).collect();
            assert_eq!((ids.len(), ids), (17, wanted));
            for (v, mode) in steps.iter().filter(|(_, m)| m.color) {
                assert_eq!((v[0], v[1], v[2], v[3] & 15), (mode.id, 1, 3, CUSTOM));
                Frame::new(*v).unwrap();
            }
        }
        // Raindrop is orchid, as the owner has it.
        let steps = Paint::CyberPastel.steps(NOW, by_id(6)).unwrap();
        assert_eq!(steps.last().unwrap().0, [6, 2, 4, 7, 0xff, 0x53, 0xf3]);
        let steps = Paint::Dazzle.steps(NOW, by_id(6)).unwrap();
        assert!(steps.iter().all(|(v, _)| v[3] & 15 == DAZZLE));
        // The effect on display keeps its variant.
        let steps = Paint::Dazzle.steps([4, 2, 4, 0x27, 1, 2, 3], by_id(4)).unwrap();
        assert_eq!(steps.last().unwrap().0[3], 0x28);
        assert!(Paint::Dazzle.steps([0, 4, 0, 7, 0, 0, 0], by_id(0)).is_err());
        assert!(Paint::Dazzle.steps([6, 2, 0, 7, 0, 0, 0], by_id(6)).is_err());
        assert!(Paint::parse("CyberPastel ").is_err());
    }

    #[test]
    fn frame_puts_checksum_after_blue() {
        let f = frame(NOW);
        assert_eq!(f[..9], [7, 6, 2, 4, 8, 150, 150, 150, 0x22]);
        assert!(f[9..].iter().all(|&b| b == 0));
        // Sum of bytes 0 through 8 is always ff.
        for blue in 0..=255 {
            let f = frame([1, 0, 4, 7, 1, 2, blue]);
            assert_eq!(f[7], blue);
            assert_eq!(f[..9].iter().fold(0u8, |a, &b| a.wrapping_add(b)), 255);
        }
    }

    #[test]
    fn mirrors_vendor_encoding() {
        for (line, expected) in [
            ("--brightness 1", [6, 2, 1, 8, 150, 150, 150]),
            ("--speed 4", [6, 0, 4, 8, 150, 150, 150]),
            ("--color 7850dc", [6, 2, 4, 7, 0x43, 0x1d, 0xff]),
            ("--raw-color 7850dc", [6, 2, 4, 7, 0x78, 0x50, 0xdc]),
            ("--raw-color ffffff", [6, 2, 4, 7, 250, 255, 250]),
            ("--color #FFFFFF", [6, 2, 4, 7, 250, 255, 250]),
            ("--mode wave --option 3", [4, 2, 4, 0x38, 150, 150, 150]),
            ("--mode picture --option 4", [13, 2, 4, 0x40, 0, 200, 200]),
            ("--mode neon", [3, 2, 4, 7, 150, 150, 150]),
            ("--mode off", [0, 4, 0, 7, 150, 150, 150]),
        ] {
            assert_eq!(run(NOW, line).unwrap(), expected, "{line}");
        }
        // Off stores brightness 0, so turning on must say how bright.
        let off = [0, 4, 0, 7, 1, 2, 3];
        assert!(run(off, "--mode steady").is_err());
        assert_eq!(
            run(off, "--mode steady --brightness 3").unwrap(),
            [1, 4, 3, 7, 1, 2, 3]
        );
        // Presets become the same color in custom mode.
        assert_eq!(
            run([1, 2, 4, 5, 9, 9, 9], "--brightness 2").unwrap(),
            [1, 2, 2, 7, 0, 0, 255]
        );
        // An option survives edits to its own mode, but not a mode change.
        let wave = [4, 2, 4, 0x38, 1, 2, 3];
        assert_eq!(run(wave, "--speed 2").unwrap()[3], 0x38);
        assert_eq!(run(wave, "--mode snake").unwrap()[3], 0x08);
        let picture = [13, 2, 4, 0x20, 0, 200, 200];
        assert_eq!(
            run(picture, "--mode steady").unwrap(),
            [1, 2, 4, 7, 0, 200, 200]
        );
    }

    #[test]
    fn screen_colors_are_corrected_for_leds() {
        // 7850dc and its result were compared by eye on the keyboard. The
        // others were computed separately and are unconfirmed on hardware.
        for (screen, sent) in [
            (0x7850dc, 0x431dff),
            (0x64e1d2, 0x2bffda),
            (0xf091eb, 0xff53f3),
            (0x50dc78, 0x1dff43),
            (0xf06478, 0xff2537),
            (0x808080, 0xffffff),
            (0x0a0000, 0xff0000),
            (0x000000, 0x000000),
        ] {
            let bytes = |n: u32| -> [u8; 3] { n.to_be_bytes()[1..].try_into().unwrap() };
            assert_eq!(for_leds(bytes(screen)), bytes(sent), "{screen:06x}");
        }
        let note = |line: &str| {
            let args: Vec<String> = line.split_whitespace().map(String::from).collect();
            parse(&args).unwrap().color_note()
        };
        assert!(note("--color 7850DC").unwrap().contains("#7850dc sent as #431dff"));
        assert!(note("--raw-color 7850DC").is_none());
    }

    #[test]
    fn rejects_bad_requests() {
        for line in [
            "--brightness 5",
            "--speed -1",
            "--speed",
            "--color 12345",
            "--color +12345",
            "--color 123456 --dazzle",
            "--raw-color 123456 --dazzle",
            "--raw-color 123456 --color 123456",
            "--color 123456 --raw-color 123456",
            "--mode neon --raw-color 123456",
            "--speed 1 --speed 2",
            "--mode fireworks",
            "--mode steady --speed 1",
            "--mode neon --color 123456",
            "--mode off --brightness 1",
            "--mode snake --option 2",
            "--option 0",
            "--send now",
            "--send",
        ] {
            assert!(run(NOW, line).is_err(), "{line}");
        }
    }

    #[test]
    fn rejects_unknown_current_state() {
        for bad in [
            [22, 2, 4, 8, 0, 0, 0],
            [25, 2, 4, 8, 0, 0, 0],
            [6, 5, 4, 8, 0, 0, 0],
            [6, 2, 5, 8, 0, 0, 0],
            [6, 2, 4, 9, 0, 0, 0],
            [6, 2, 4, 0x18, 0, 0, 0],
        ] {
            assert!(run(bad, "--mode steady").is_err(), "{bad:?}");
            assert!(Frame::new(bad).is_err(), "{bad:?}");
        }
        let mut reply = [0; 64];
        reply[1..8].copy_from_slice(&NOW);
        assert!(current(&reply, false).is_ok());
        assert!(current(&reply, true).is_err());
        reply[8] = 1;
        assert!(current(&reply, false).is_err());
    }

    #[test]
    fn read_allowlist_refuses_every_rgb_frame() {
        for m in &MODES {
            let f = frame([m.id, 2, 4, 7, 1, 2, 3]);
            assert!(crate::packet(f[..5].try_into().unwrap()).is_err());
        }
    }
}
