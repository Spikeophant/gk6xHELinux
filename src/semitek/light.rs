//! Live lighting on the driver layer, which GK6X says works only while a
//! program is connected. Sends nothing that is known to change a saved layer.
use super::{Link, identify, packet_crc};
use crate::{Page, Result, hex};
use std::io::{Error, Write as Out};
use std::time::{Duration, Instant};

/// the owner's GK64, model and firmware. Others are added once one was seen.
const KNOWN: &[(u32, u32)] = &[(656801801, 0x90206410)];

const LIGHTS: usize = 132;
const CHUNK: usize = 56;
const CHUNKS: usize = (LIGHTS * 4).div_ceil(CHUNK);
/// Turns live lighting on. Without it 1a gets no answer, seen on 2026-12-25.
/// Effect 240 and 1, brightness 20 of 20, speed 3, direction, R G B, on. As in
/// pablosuarez999/signalrgb-skyloong-sk61, MIT, for a sibling model.
const LIVE: [u8; 9] = [0xf0, 1, 20, 3, 0, 0, 0, 0, 0xff];
/// The fourth byte of a color, in percent.
const FULL: u8 = 100;
/// CyberPastel cyan-pop.
const CYAN: [u8; 3] = [0x64, 0xe1, 0xd2];
/// Expected to be Escape.
const TEST_LIGHT: usize = 0;
const FRAMES: u32 = 30;
const TRIES: u32 = 8;

/// The only writes there are, each with every byte fixed or checked here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Write {
    Base,
    Driver,
    Ping,
    /// Turns live lighting on, on the driver layer.
    Live,
    /// One part of a picture with a single light on.
    Light { light: u8, color: [u8; 3], part: u8 },
    /// Ends the picture.
    Show,
}

impl Write {
    pub(super) fn request(self) -> Result<Page> {
        let mut page = [0; 64];
        let head = match self {
            Write::Base => [0x0b, 1],
            Write::Driver => [0x0b, 5],
            Write::Ping => [0x0c, 0],
            Write::Live => [0x17, 1],
            Write::Light { .. } => [0x1a, 1],
            Write::Show => [0x1a, 2],
        };
        page[..2].copy_from_slice(&head);
        if self == Write::Live {
            page[5] = LIVE.len() as u8;
            page[8..][..LIVE.len()].copy_from_slice(&LIVE);
        }
        if let Write::Light { light, color, part } = self {
            let (light, part) = (usize::from(light), usize::from(part));
            if light >= LIGHTS || part >= CHUNKS {
                return Err(Error::other("No such light"));
            }
            let mut colors = [0; LIGHTS * 4];
            colors[light * 4..][..3].copy_from_slice(&color);
            colors[light * 4 + 3] = FULL;
            let start = part * CHUNK;
            let data = &colors[start..colors.len().min(start + CHUNK)];
            page[2..4].copy_from_slice(&(start as u16).to_le_bytes());
            page[5] = data.len() as u8;
            page[8..][..data.len()].copy_from_slice(data);
        }
        let sum = packet_crc(&page);
        page[6..8].copy_from_slice(&sum);
        Ok(page)
    }

    /// Answers took up to 48 ms. Lighting goes unanswered while the keyboard is not
    /// ready for it, and is tried again, so that waits less.
    pub(super) fn patience(self) -> Duration {
        Duration::from_millis(match self {
            Write::Base | Write::Driver | Write::Ping => 1000,
            Write::Live | Write::Light { .. } | Write::Show => 250,
        })
    }

    /// None for a packet about something else, such as a key press. Those are
    /// skipped and never shown, since they can tell what is typed.
    pub(super) fn answer(self, page: &Page) -> Result<Option<Page>> {
        if page[6..8] != packet_crc(page) {
            return Err(Error::other(format!("{self:?}: answer with a wrong checksum")));
        }
        let want = self.request()?;
        // The keyboard also reports changes of the layer, so there both must match.
        let same = page[0] == want[0] && (page[0] != 0x0b || page[1] == want[1]);
        Ok(same.then_some(*page))
    }
}

pub trait Port: Link {
    /// Sends it and waits for its answer.
    fn write(&mut self, what: Write) -> Result<Page>;
}

fn picture(dev: &mut impl Port) -> Result<[Page; 2]> {
    let mut first = [0; 64];
    for part in 0..CHUNKS as u8 {
        let page = dev.write(Write::Light { light: TEST_LIGHT as u8, color: CYAN, part })?;
        if part == 0 {
            first = page;
        }
    }
    Ok([first, dev.write(Write::Show)?])
}

/// Goes to the driver layer until a picture is taken. The keyboard can ignore it
/// at first, right after it wakes up, as BrianLima/GK64-RGB found on another GK64.
/// The later tries also turn live lighting on, which a sibling model needs.
fn enter(dev: &mut impl Port, pause: &impl Fn(Duration), out: &mut impl Out) -> Result<[Page; 2]> {
    let mut once = |live: bool| {
        dev.write(Write::Ping)?;
        dev.write(Write::Driver)?;
        let live = if live { Some(dev.write(Write::Live)) } else { None };
        picture(dev).map(|pages| (pages, live))
    };
    let mut attempt = 1;
    loop {
        match once(attempt > TRIES / 2) {
            Ok((pages, live)) => {
                let live = live.map(|l| l.map_or("no answer".into(), |page| hex(&page[..17])));
                writeln!(out, "Accepted on try {attempt}, live {}", live.unwrap_or("not sent".into()))?;
                return Ok(pages);
            }
            Err(error) if attempt == TRIES => return Err(error),
            Err(error) => writeln!(out, "Try {attempt}: {error}")?,
        }
        attempt += 1;
        pause(Duration::from_millis(100));
    }
}

fn hold(dev: &mut impl Port, pause: &impl Fn(Duration)) -> Result<()> {
    // 5 s, with a ping every 200 ms. GK6X pings after 300.
    for _ in 0..25 {
        pause(Duration::from_millis(200));
        dev.write(Write::Ping)?;
    }
    Ok(())
}

fn show(dev: &mut impl Port, pause: &impl Fn(Duration), out: &mut impl Out) -> Result<()> {
    let head = |page: &Page| hex(&page[..8]);
    let light = enter(dev, pause, out)?;
    writeln!(out, "Light    {}  show {}", head(&light[0]), head(&light[1]))?;
    writeln!(out, "Now only Escape should be lit, in cyan. Try a few letters, not Enter")?;
    hold(dev, pause)?;
    let start = Instant::now();
    for _ in 0..FRAMES {
        picture(dev)?;
    }
    let rate = f64::from(FRAMES) / start.elapsed().as_secs_f64().max(1e-6);
    writeln!(out, "Speed    {rate:.1} pictures per second")
}

fn back(dev: &mut impl Port, pause: &impl Fn(Duration)) -> Result<()> {
    let mut result = Ok(());
    for _ in 0..3 {
        result = dev.write(Write::Base).map(|_| ());
        if result.is_ok() {
            break;
        }
        pause(Duration::from_millis(200));
    }
    result
}

/// Lights one key for a few seconds, then always goes back to the base layer.
pub fn test(dev: &mut impl Port, pause: impl Fn(Duration), out: &mut impl Out) -> Result<()> {
    known(dev)?;
    writeln!(out, "Hands off the keyboard. It starts in 3 seconds and takes about 10")?;
    // A key that is down during the switch could stay down, also the Enter that started this.
    pause(Duration::from_secs(3));
    let shown = show(dev, &pause, out);
    finish(dev, &pause, shown, out)
}

fn known(dev: &mut impl Port) -> Result<()> {
    let id = identify(dev)?;
    if !KNOWN.contains(&(id.model, id.firmware)) {
        return Err(Error::other(format!(
            "Model {} with firmware {:08x} is not known, nothing was changed", id.model, id.firmware
        )));
    }
    Ok(())
}

/// Also after an error, since the switch may have worked anyway.
fn finish(dev: &mut impl Port, pause: &impl Fn(Duration), shown: Result<()>, out: &mut impl Out) -> Result<()> {
    if let Err(error) = back(dev, pause) {
        let first = shown.err().map(|e| format!(" First error: {e}")).unwrap_or_default();
        return Err(Error::other(format!(
            "Could not go back to the base layer: {error}. Unplug the keyboard and plug it in again.{first}"
        )));
    }
    writeln!(out, "Back on the base layer")?;
    shown
}

#[cfg(test)]
mod tests {
    use super::super::Read;
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct Board {
        model: u8,
        sent: Vec<Write>,
        /// Writes that fail, by position.
        fail: Vec<usize>,
        waited: std::rc::Rc<Cell<Duration>>,
        first_write: Option<Duration>,
    }

    fn sealed(mut page: Page) -> Page {
        let sum = packet_crc(&page);
        page[6..8].copy_from_slice(&sum);
        page
    }

    impl Link for Board {
        fn read(&mut self, what: Read) -> Result<Page> {
            let mut page = what.request();
            page[2] = 1;
            let mut data = match what {
                Read::Firmware => [0x10, 0x64, 0x20, 0x90, 5, 1, 0, 0],
                Read::Model => [self.model, 0, 0x26, 0x27, 0xff, 0xff, 0, 0],
            };
            if what == Read::Model {
                let sum = super::super::crc(&data[..6]).to_le_bytes();
                data[6..].copy_from_slice(&sum);
            }
            page[8..16].copy_from_slice(&data);
            Ok(sealed(page))
        }
    }

    impl Port for Board {
        fn write(&mut self, what: Write) -> Result<Page> {
            self.first_write.get_or_insert(self.waited.get());
            self.sent.push(what);
            if self.fail.contains(&(self.sent.len() - 1)) {
                return Err(Error::other("broken"));
            }
            what.request()
        }
    }

    fn run(board: &mut Board) -> (Result<()>, String) {
        let waited = board.waited.clone();
        let mut out = vec![];
        let result = test(board, |time| waited.set(waited.get() + time), &mut out);
        (result, String::from_utf8(out).unwrap())
    }

    #[test]
    fn lights_one_key_and_goes_back() {
        let mut board = Board { model: 9, ..Default::default() };
        let (result, out) = run(&mut board);
        result.unwrap();
        assert_eq!(board.first_write, Some(Duration::from_secs(3)), "hands off first");
        assert_eq!(board.sent[..2], [Write::Ping, Write::Driver]);
        assert_eq!(board.sent.last(), Some(&Write::Base));
        assert_eq!(board.sent.iter().filter(|w| **w == Write::Base).count(), 1);
        assert_eq!(board.sent.iter().filter(|w| **w == Write::Show).count(), 31);
        assert!(out.contains("Back on the base layer") && out.contains("Speed"));
    }

    #[test]
    fn another_model_is_left_alone() {
        let mut board = Board { model: 10, ..Default::default() };
        assert!(run(&mut board).0.unwrap_err().to_string().contains("not known"));
        assert!(board.sent.is_empty());
    }

    #[test]
    fn any_error_still_goes_back() {
        let mut board = Board { model: 9, ..Default::default() };
        run(&mut board).0.unwrap();
        let all = board.sent.len();
        // Ping, layer, 10 parts and the end. Errors in there are tried again.
        let enter = 13;
        for at in 0..all - 1 {
            let mut board = Board { model: 9, fail: vec![at], ..Default::default() };
            let (result, out) = run(&mut board);
            assert_eq!(result.is_ok(), at < enter, "{at}");
            if at < enter {
                assert!(out.contains("Accepted on try 2, live not sent"), "{out}");
            } else {
                assert_eq!(board.sent.len(), at + 2, "stops at once");
            }
            assert_eq!(board.sent.last(), Some(&Write::Base), "{at}");
        }
        // The way back itself fails once, then for good.
        let mut board = Board { model: 9, fail: vec![all - 1], ..Default::default() };
        run(&mut board).0.unwrap();
        let mut board = Board { model: 9, fail: (0..999).collect(), ..Default::default() };
        let error = run(&mut board).0.unwrap_err().to_string();
        assert!(error.contains("Unplug") && error.contains("First error"));
        assert_eq!(board.sent[..8], [Write::Ping; 8]);
        assert_eq!(board.sent[8..], [Write::Base; 3]);
    }

    #[test]
    fn requests_are_exact() {
        for (what, head) in [
            (Write::Base, [0x0b, 1]), (Write::Driver, [0x0b, 5]), (Write::Ping, [0x0c, 0]), (Write::Show, [0x1a, 2]),
        ] {
            let page = what.request().unwrap();
            assert_eq!(page[..2], head);
            assert!(page[2..6].iter().chain(&page[8..]).all(|&b| b == 0));
            assert_eq!(page[6..8], packet_crc(&page));
        }
        // Light 15 is at byte 60, the 4th byte of part 1.
        let part = |part| Write::Light { light: 15, color: CYAN, part }.request();
        let page = part(1).unwrap();
        assert_eq!(page[..6], [0x1a, 1, 56, 0, 0, 56]);
        assert_eq!(page[8..16], [0, 0, 0, 0, 0x64, 0xe1, 0xd2, 100]);
        assert_eq!(part(9).unwrap()[..6], [0x1a, 1, 0xf8, 1, 0, 24]);
        let page = Write::Live.request().unwrap();
        assert_eq!(page[..6], [0x17, 1, 0, 0, 0, 9]);
        assert_eq!(page[8..18], [0xf0, 1, 20, 3, 0, 0, 0, 0, 0xff, 0]);
        assert!(part(0).unwrap()[8..].iter().all(|&b| b == 0));
        assert!(part(10).is_err());
        assert!(Write::Light { light: 132, color: CYAN, part: 0 }.request().is_err());
    }

    #[test]
    fn other_packets_are_skipped() {
        let mut key = [0; 64];
        key[0] = 0x18;
        assert_eq!(Write::Ping.answer(&sealed(key)).unwrap(), None);
        let driver = Write::Driver.request().unwrap();
        assert_eq!(Write::Base.answer(&driver).unwrap(), None);
        assert_eq!(Write::Driver.answer(&driver).unwrap(), Some(driver));
        key[9] = 1;
        assert!(Write::Ping.answer(&key).is_err());
    }
}
