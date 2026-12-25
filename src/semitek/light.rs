//! Live lighting on the driver layer, which GK6X says works only while a
//! program is connected. Sends nothing that is known to change a saved layer.
use super::macros::Press;
use super::remap::{KeyBlock, LiveKeys, Map};
use super::saved::Block;
use super::{Link, identify, packet_crc};
use crate::{Page, Result, hex};
use std::io::{Error, Write as Out};
use std::time::{Duration, Instant};

/// the owner's GK64, model and firmware. Others are added once one was seen.
const KNOWN: &[(u32, u32)] = &[(656801801, 0x90206410)];

pub const LIGHTS: usize = 132;
/// Lights in one packet. The last one has 6.
const PART: usize = 14;
const PARTS: usize = LIGHTS.div_ceil(PART);
/// R G B of every light, black where there is no key.
pub type Picture = [[u8; 3]; LIGHTS];
pub const DARK: Picture = [[0; 3]; LIGHTS];
/// Turns live lighting on. Without it 1a gets no answer, seen on 2026-12-25.
/// Effect 240 and 1, brightness 20 of 20, speed 3, direction, R G B, on. As in
/// pablosuarez999/signalrgb-skyloong-sk61, MIT, for a sibling model.
const LIVE: [u8; 9] = [0xf0, 1, 20, 3, 0, 0, 0, 0, 0xff];
/// The fourth byte of a color, in percent.
const FULL: u8 = 100;
/// CyberPastel cyan-pop.
pub(super) const CYAN: [u8; 3] = [0x64, 0xe1, 0xd2];
/// Escape, seen on 2026-12-25.
const ESCAPE: usize = 0;
/// The base layer is 1.
const LAYER3: u8 = 4;
const FRAMES: u32 = 30;
/// Pictures of the moving test. The tests try an error at every packet of it.
const MOVES: u32 = if cfg!(test) { 12 } else { 240 };
/// Times that a part of a picture is sent at most.
const RESENDS: u32 = 4;
const TRIES: u32 = 8;

/// The only writes there are, each with every byte fixed or checked here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Write {
    Base,
    Driver,
    Ping,
    /// Turns live lighting on, on the driver layer.
    Live,
    /// One part of a picture.
    Light { part: u8, colors: [[u8; 3]; PART] },
    /// Ends the picture.
    Show,
    /// Changes to layer 3.
    Layer3,
    /// Erases the lighting of layer 3, not its keys.
    EraseLighting,
    StoreLighting(Block),
    /// Erases the keys, Fn combos or macros of layer 3, so they are the built-in ones.
    EraseKeys(Map),
    StoreKeys(KeyBlock),
    /// Keys of the driver layer, gone when that ends. Not stored.
    LiveKeys(KeyBlock),
    /// What a macro holds down now, besides the keys that are really down.
    Hold(Held),
}

/// A key, or 0 for none, and modifiers.
#[derive(Clone, Copy, PartialEq)]
pub struct Held(pub(super) Press);

/// Without the key, since errors show this and macros may be private.
impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("..")
    }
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
            Write::Layer3 => [0x0b, LAYER3],
            Write::EraseLighting => [0x21, LAYER3],
            Write::StoreLighting(_) => [0x27, LAYER3],
            Write::EraseKeys(_) => [0x21, LAYER3],
            Write::Hold(_) => [0x15, 2],
            Write::LiveKeys(KeyBlock { map: Map::Plain, .. }) => [0x16, 1],
            Write::LiveKeys(KeyBlock { map: Map::Fn, .. }) => [0x16, 2],
            Write::LiveKeys(_) => return Err(Error::other("The driver layer holds no macros")),
            Write::StoreKeys(KeyBlock { map: Map::Plain, .. }) => [0x22, LAYER3],
            Write::StoreKeys(KeyBlock { map: Map::Fn, .. }) => [0x31, LAYER3],
            Write::StoreKeys(KeyBlock { map: Map::Macros, .. }) => [0x25, LAYER3],
        };
        page[..2].copy_from_slice(&head);
        if self == Write::Live {
            page[5] = LIVE.len() as u8;
            page[8..][..LIVE.len()].copy_from_slice(&LIVE);
        }
        if self == Write::EraseLighting {
            // The kind of data.
            page[2] = 6;
        }
        if let Write::EraseKeys(map) = self {
            page[2] = match map {
                Map::Plain => 1,
                Map::Fn => 7,
                Map::Macros => 4,
            };
        }
        if let Write::StoreKeys(block) = self {
            page[2..4].copy_from_slice(&block.offset.to_le_bytes());
            // Not at 5, as it is for lighting.
            page[4] = block.size;
            page[8..].copy_from_slice(&block.data);
        }
        if let Write::Hold(Held((key, modifiers))) = self {
            page[8..10].copy_from_slice(&[modifiers, key]);
        }
        if let Write::LiveKeys(block) = self {
            page[2..4].copy_from_slice(&block.offset.to_le_bytes());
            page[5] = block.size;
            page[8..].copy_from_slice(&block.data);
        }
        if let Write::StoreLighting(block) = self {
            page[2..4].copy_from_slice(&block.offset.to_le_bytes());
            page[5] = block.size;
            page[8..].copy_from_slice(&block.data);
        }
        if let Write::Light { part, colors } = self {
            let start = usize::from(part) * PART;
            if start >= LIGHTS {
                return Err(Error::other("No such light"));
            }
            let count = PART.min(LIGHTS - start);
            page[2..4].copy_from_slice(&(start as u16 * 4).to_le_bytes());
            page[5] = count as u8 * 4;
            for (out, color) in page[8..].chunks_exact_mut(4).zip(&colors[..count]) {
                out[..3].copy_from_slice(color);
                out[3] = FULL;
            }
        }
        let sum = packet_crc(&page);
        page[6..8].copy_from_slice(&sum);
        Ok(page)
    }

    /// Answers took up to 48 ms. Lighting goes unanswered while the keyboard is not
    /// ready for it, and is tried again, so that waits less.
    pub(super) fn patience(self) -> Duration {
        Duration::from_millis(match self {
            Write::EraseLighting | Write::EraseKeys(_) => 5000,
            Write::Base | Write::Driver | Write::Layer3 | Write::Ping | Write::StoreLighting(_) | Write::StoreKeys(_) => 1000,
            Write::Live | Write::LiveKeys(_) | Write::Hold(_) => 250,
            Write::Light { .. } | Write::Show => 120,
        })
    }

    /// None for a packet about something else, such as a key press. Those are
    /// skipped and never shown, since they can tell what is typed.
    pub(super) fn answer(self, page: &Page) -> Result<Option<Page>> {
        if page[6..8] != packet_crc(page) {
            return Err(Error::other(format!("{self:?}: answer with a wrong checksum")));
        }
        let want = self.request()?;
        // The keyboard also reports changes of the layer (0b) and keys (15) by itself,
        // so there both must match.
        let same = page[0] == want[0] && (![0x0b, 0x15].contains(&page[0]) || page[1] == want[1]);
        Ok(same.then_some(*page))
    }
}

pub trait Port: Link {
    /// Sends it and waits for its answer.
    fn write(&mut self, what: Write) -> Result<Page>;

    /// Number of a macro whose key went down, if that happens within `wait`.
    fn macro_key(&mut self, wait: Duration) -> Result<Option<u8>>;
}

/// Which macro key went down, if the packet says so. Says nothing about other keys.
pub(super) fn macro_down(page: &Page) -> Option<u8> {
    (page[..2] == [0x18, 1] && page[3] == 1 && page[6..8] == packet_crc(page)).then_some(page[2])
}

/// The driver layer while it is on. Made only by `with_lights`, which leaves it again.
pub struct Lights<'a, P> {
    dev: &'a mut P,
    pause: &'a dyn Fn(Duration),
    shown: Option<Picture>,
    pinged: Instant,
    /// Times that a part of a picture went unanswered.
    missed: u32,
}

impl<P: Port> Lights<'_, P> {
    /// A part of a picture, or its end. On 2026-12-25 the keyboard left one of them
    /// unanswered now and then while it moved. Sending the same again changes nothing.
    fn paint(&mut self, what: Write) -> Result<()> {
        for _ in 1..RESENDS {
            match self.dev.write(what) {
                Ok(page) => return accepted(page),
                Err(_) => self.missed += 1,
            }
            self.ping()?;
        }
        accepted(self.dev.write(what)?)
    }

    fn ping(&mut self) -> Result<()> {
        self.dev.write(Write::Ping)?;
        self.pinged = Instant::now();
        Ok(())
    }

    /// Sends only the parts that changed, and nothing if none did.
    pub fn show(&mut self, picture: &Picture) -> Result<()> {
        if self.pinged.elapsed() > Duration::from_millis(200) {
            self.ping()?;
        }
        let part_of = |all: &Picture, part: usize| {
            let mut colors = [[0; 3]; PART];
            let from = &all[part * PART..LIGHTS.min((part + 1) * PART)];
            colors[..from.len()].copy_from_slice(from);
            colors
        };
        // Not known until everything has arrived.
        let old = self.shown.take();
        let mut changed = false;
        for part in 0..PARTS {
            let colors = part_of(picture, part);
            if old.as_ref().is_none_or(|old| part_of(old, part) != colors) {
                self.paint(Write::Light { part: part as u8, colors })?;
                changed = true;
            }
        }
        if changed {
            self.paint(Write::Show)?;
        }
        self.shown = Some(*picture);
        Ok(())
    }

    /// Types a macro. All its keys are up again at the end, also after an error.
    fn play(&mut self, presses: &[Press]) -> Result<()> {
        for &press in presses {
            if self.pinged.elapsed() > Duration::from_millis(200) {
                self.ping()?;
            }
            let down = self.paint(Write::Hold(Held(press)));
            (self.pause)(STEP);
            let up = self.paint(Write::Hold(Held((0, 0))));
            down.and(up)?;
            (self.pause)(STEP);
        }
        Ok(())
    }

    /// Waits and keeps the driver layer meanwhile. It lapses without pings.
    pub fn hold(&mut self, time: Duration) -> Result<()> {
        let step = Duration::from_millis(200);
        for _ in 0..time.as_millis() / step.as_millis() {
            (self.pause)(step);
            self.ping()?;
        }
        Ok(())
    }

    /// Presses of every key. Keeps the driver layer.
    pub(super) fn counts(&mut self) -> Result<[u32; super::counts::KEYS]> {
        if self.pinged.elapsed() > Duration::from_millis(200) {
            self.ping()?;
        }
        super::counts::read(self.dev)
    }

    /// A short wait between pictures.
    pub(super) fn rest(&self, time: Duration) {
        (self.pause)(time);
    }

    /// The keyboard can ignore the driver layer at first, right after it wakes up,
    /// as BrianLima/GK64-RGB found on another GK64. So this tries until a picture is
    /// taken. The later tries also turn live lighting on, which a sibling needs.
    fn enter(&mut self, out: &mut impl Out) -> Result<()> {
        for attempt in 1.. {
            let mut once = || {
                self.ping()?;
                self.dev.write(Write::Driver)?;
                if attempt > TRIES / 2 {
                    // Went unanswered here so far. The picture shows if it worked.
                    let _ = self.dev.write(Write::Live);
                }
                self.show(&DARK)
            };
            match once() {
                Ok(()) => break,
                Err(error) if attempt == TRIES => return Err(error),
                Err(error) => writeln!(out, "Try {attempt}: {error}")?,
            }
            (self.pause)(Duration::from_millis(100));
        }
        Ok(())
    }
}

fn accepted(page: Page) -> Result<()> {
    if page[2] != 1 {
        return Err(Error::other(format!("The keyboard refused a picture: {}", hex(&page[..8]))));
    }
    Ok(())
}

/// Checks the model, runs `body` on the driver layer, and always goes back.
pub fn with_lights<P: Port, O: Out>(
    dev: &mut P,
    pause: impl Fn(Duration),
    out: &mut O,
    body: impl FnOnce(&mut Lights<P>, &mut O) -> Result<()>,
) -> Result<()> {
    known(dev)?;
    writeln!(out, "Hands off the keyboard for 3 seconds")?;
    // A key that is down during the switch could stay down, also the Enter that started this.
    pause(Duration::from_secs(3));
    let mut lights = Lights { dev, pause: &pause, shown: None, pinged: Instant::now(), missed: 0 };
    // Dark at the end: the owner saw the last picture stay on, and a reactive effect
    // may only redraw the keys that are pressed.
    let shown = lights.enter(out).and_then(|()| body(&mut lights, out)).and_then(|()| lights.show(&DARK));
    finish(dev, &pause, shown, out)
}

/// Lights Escape for a few seconds and measures the speed.
pub fn test(dev: &mut impl Port, pause: impl Fn(Duration), out: &mut impl Out) -> Result<()> {
    with_lights(dev, pause, out, |lights, out| {
        let mut one = DARK;
        one[ESCAPE] = CYAN;
        lights.show(&one)?;
        writeln!(out, "Now only Escape should be lit, in cyan")?;
        lights.hold(Duration::from_secs(5))?;
        for (name, other) in [("one key", DARK), ("all keys", [CYAN; LIGHTS])] {
            lights.show(&other)?;
            let start = Instant::now();
            for frame in 0..FRAMES {
                // All differ from the one before, and all keys only between dim colors.
                let level = 40 + frame as u8 % 2 * 20;
                let mut next = other;
                if other == DARK {
                    next[ESCAPE] = [level; 3];
                } else {
                    next = [[level; 3]; LIGHTS];
                }
                lights.show(&next)?;
            }
            let rate = f64::from(FRAMES) / start.elapsed().as_secs_f64().max(1e-6);
            writeln!(out, "Changing {name}: {rate:.1} pictures per second")?;
        }
        // A bar that wanders, with rests like those of gk68-notify.
        lights.show(&DARK)?;
        let before = lights.missed;
        for frame in 0..MOVES {
            let mut next = DARK;
            next[frame as usize * 3 % LIGHTS..].iter_mut().take(20).for_each(|light| *light = CYAN);
            lights.show(&next)?;
            lights.rest(MOVING);
        }
        writeln!(out, "Moving: {} pictures, {} parts sent again", MOVES, lights.missed - before)?;
        Ok(())
    })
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

/// What a program that goes on lighting the keyboard wants next.
pub enum Next {
    Same,
    Show(Picture),
    Stop,
}

/// Why it ended. The keyboard is on its saved lighting again each time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ended {
    Stopped,
    /// Another program of ours waits for the keyboard.
    Wanted,
    /// Nothing was sent for a while, as after sleep, so the driver layer is gone.
    Lapsed,
}

/// How often `next` is asked and the keyboard hears from us.
const TICK: Duration = Duration::from_millis(200);
/// The same while the picture moves. Leaves the keyboard some time for typing.
const MOVING: Duration = Duration::from_millis(20);
/// Between a key of a macro going down, up, and the next.
const STEP: Duration = Duration::from_millis(10);
/// The driver layer is said to last about 2 s without a ping.
const LAPSE: Duration = Duration::from_millis(1500);

/// `clock` has to go on during sleep.
fn stream_to(
    dev: &mut impl Port,
    pause: impl Fn(Duration),
    clock: impl Fn() -> Duration,
    wanted: impl Fn() -> bool,
    keys: &LiveKeys,
    mut next: impl FnMut() -> Next,
) -> Result<Ended> {
    let mut ended = Ended::Stopped;
    with_lights(dev, pause, &mut std::io::sink(), |lights, _| {
        for &block in &keys.blocks {
            lights.paint(Write::LiveKeys(block))?;
        }
        let mut last = clock();
        ended = loop {
            if wanted() {
                break Ended::Wanted;
            }
            let wait = match next() {
                Next::Same => {
                    lights.ping()?;
                    TICK
                }
                // The next one may follow at once.
                Next::Show(picture) => {
                    lights.show(&picture)?;
                    MOVING
                }
                Next::Stop => break Ended::Stopped,
            };
            if keys.macros.is_empty() {
                lights.rest(wait);
            } else if let Some(id) = lights.dev.macro_key(wait)?
                && let Some(presses) = keys.macros.get(usize::from(id))
            {
                lights.play(presses)?;
                // That can take a second, which is no sleep.
                last = clock();
            }
            let now = clock();
            if now.saturating_sub(last) > LAPSE {
                break Ended::Lapsed;
            }
            last = now;
        };
        Ok(())
    })?;
    Ok(ended)
}

/// Lights the keyboard with what `next` gives, which has to be quick. `keys` work
/// meanwhile, since the driver layer does not have those of the other layers.
pub fn stream(keys: &LiveKeys, next: impl FnMut() -> Next) -> Result<Ended> {
    let mut dev = super::Device::open()?;
    let uptime = crate::screen::uptime;
    stream_to(&mut dev, std::thread::sleep, uptime, super::is_wanted, keys, next)
}

pub(super) fn known(dev: &mut impl Port) -> Result<()> {
    let id = identify(dev)?;
    if !KNOWN.contains(&(id.model, id.firmware)) {
        return Err(Error::other(format!(
            "Model {} with firmware {:08x} is not known, nothing was changed", id.model, id.firmware
        )));
    }
    Ok(())
}

/// Also after an error, since the switch may have worked anyway.
pub(super) fn finish(dev: &mut impl Port, pause: &impl Fn(Duration), shown: Result<()>, out: &mut impl Out) -> Result<()> {
    if let Err(error) = back(dev, pause) {
        let first = shown.err().map(|e| format!(" First error: {e}")).unwrap_or_default();
        return Err(Error::other(format!(
            "Could not go back to the base layer: {error}. Unplug the keyboard and plug it in again.{first}"
        )));
    }
    writeln!(out, "Back on the base layer")?;
    shown
}

/// A simulated keyboard.
#[cfg(test)]
pub(super) mod fake {
    use super::super::Read;
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct Board {
        pub model: u8,
        pub sent: Vec<Write>,
        /// Writes that fail, by position.
        pub fail: Vec<usize>,
        pub refuse: bool,
        pub waited: std::rc::Rc<Cell<Duration>>,
        pub first_write: Option<Duration>,
        /// Macro keys that go down, one at each look.
        pub keys: Vec<Option<u8>>,
    }

    pub fn sealed(mut page: Page) -> Page {
        let sum = packet_crc(&page);
        page[6..8].copy_from_slice(&sum);
        page
    }

    impl Link for Board {
        fn read(&mut self, what: Read) -> Result<Page> {
            let mut page = what.request();
            page[2] = 1;
            let mut data = match what {
                Read::Counts { .. } => return Ok(sealed(page)),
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
            let mut page = what.request()?;
            match page[0] {
                0x1a | 0x16 | 0x15 => page[2] = u8::from(!self.refuse),
                0x21 => page[1] = 0,
                0x27 => page[1] = u8::from(!self.refuse),
                0x22 | 0x25 | 0x31 => page[1] = u8::from(self.refuse),
                _ => (),
            }
            Ok(sealed(page))
        }

        fn macro_key(&mut self, _: Duration) -> Result<Option<u8>> {
            Ok(if self.keys.is_empty() { None } else { self.keys.remove(0) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{Board, sealed};
    use super::*;
    use std::cell::Cell;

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
        assert_eq!(board.sent.iter().filter(|w| **w == Write::Show).count(), 2 + 30 + 2 + 30 + 1 + MOVES as usize + 1);
        assert!(out.contains("Back on the base layer") && out.contains("per second"));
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
            let what = board.sent[at];
            if at < 2 {
                result.unwrap();
                assert!(out.contains("Try 1") && !out.contains("Try 2"), "{out}");
            } else if matches!(what, Write::Light { .. } | Write::Show) {
                // The same again after a ping, and nothing is lost.
                result.unwrap();
                assert_eq!(board.sent[at + 1..at + 3], [Write::Ping, what], "{at}");
                assert_eq!(board.sent.len(), all + 2, "{at}");
            } else {
                assert!(result.is_err() && board.sent.len() == at + 2, "{at}: stops at once");
            }
            assert_eq!(board.sent.last(), Some(&Write::Base), "{at}");
        }
        // A keyboard that answers pings but no pictures any more.
        for at in [enter, enter + 1, all - 2] {
            let again = (0..RESENDS as usize).map(|n| at + n * 2).collect();
            let mut board = Board { model: 9, fail: again, ..Default::default() };
            assert!(run(&mut board).0.is_err(), "{at}");
            assert_eq!(board.sent.len(), at + 2 * RESENDS as usize, "{at}");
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
    fn sends_only_what_changed() {
        let mut board = Board { model: 9, ..Default::default() };
        let mut last = DARK;
        last[131] = CYAN;
        with_lights(&mut board, |_| (), &mut vec![], |lights, _| {
            lights.dev.sent.clear();
            lights.show(&DARK)?;
            assert!(lights.dev.sent.is_empty(), "the same again");
            lights.show(&last)?;
            let mut colors = [[0; 3]; PART];
            colors[5] = CYAN;
            assert_eq!(lights.dev.sent, [Write::Light { part: 9, colors }, Write::Show]);
            // After an error the next picture is sent whole.
            lights.dev.fail = (2..99).collect();
            assert!(lights.show(&DARK).is_err());
            lights.dev.sent.clear();
            lights.dev.fail.clear();
            lights.show(&DARK)?;
            assert_eq!(lights.dev.sent.len(), PARTS + 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_refused_picture_is_an_error() {
        let mut board = Board { model: 9, refuse: true, ..Default::default() };
        assert!(run(&mut board).0.unwrap_err().to_string().contains("refused"));
        assert_eq!(board.sent.last(), Some(&Write::Base));
        assert_eq!(board.sent.iter().filter(|w| **w == Write::Driver).count(), 8);
        assert_eq!(board.sent.iter().filter(|w| **w == Write::Live).count(), 4);
    }

    /// Runs with a clock that `jump` moves on once more at that tick.
    fn streamed(board: &mut Board, jump: Option<u32>, want: u32, stop: u32) -> Result<Ended> {
        let (time, ticks) = (Cell::new(Duration::ZERO), Cell::new(0));
        let keys = super::super::remap::Change::keys(false, &["caps=esc".into()]).unwrap().live();
        let pause = |step| time.set(time.get() + step);
        let clock = || {
            let sleep = if jump.is_some_and(|at| ticks.get() >= at) { 60 } else { 0 };
            time.get() + Duration::from_secs(sleep)
        };
        stream_to(board, pause, clock, || ticks.get() == want, &keys, || {
            ticks.set(ticks.get() + 1);
            match ticks.get() {
                1 => Next::Show([CYAN; LIGHTS]),
                n if n == stop => Next::Stop,
                _ => Next::Same,
            }
        })
    }

    #[test]
    fn a_stream_ends_for_the_right_reason() {
        for (jump, want, stop, ended) in [
            (None, 99, 5, Ended::Stopped), (None, 3, 5, Ended::Wanted), (Some(3), 99, 5, Ended::Lapsed),
        ] {
            let mut board = Board { model: 9, ..Default::default() };
            assert_eq!(streamed(&mut board, jump, want, stop).unwrap(), ended);
            assert_eq!(board.sent.last(), Some(&Write::Base), "{ended:?}");
            // All keys at once, on the driver layer and before the first picture.
            let keys: Vec<_> = (0..board.sent.len()).filter(|&n| matches!(board.sent[n], Write::LiveKeys(_))).collect();
            assert!(keys == (13..21).collect::<Vec<_>>() && board.sent[1] == Write::Driver, "{keys:?}");
            // Dark at the start, the picture, dark at the end.
            assert_eq!(board.sent.iter().filter(|w| **w == Write::Show).count(), 3);
        }
        // Pulled out: every write fails from then on.
        let mut board = Board { model: 9, fail: (26..999).collect(), ..Default::default() };
        assert!(streamed(&mut board, None, 99, 50).is_err());
    }

    #[test]
    fn macros_play_on_the_driver_layer() {
        let file = r#"{"fn": {"h": "macro:x"}, "macros": {"x": {"type": "Hi"}}}"#;
        let live = || super::super::remap::Change::layer(&serde_json::from_str(file).unwrap()).unwrap().live();
        let play = |board: &mut Board| {
            let mut ticks = 0;
            stream_to(board, |_| (), || Duration::ZERO, || false, &live(), || {
                ticks += 1;
                if ticks == 6 { Next::Stop } else { Next::Same }
            })
        };
        let held = |board: &Board| -> Vec<Press> {
            board.sent.iter().filter_map(|w| if let Write::Hold(Held(p)) = w { Some(*p) } else { None }).collect()
        };
        // Macro 5 does not exist.
        let mut board = Board { model: 9, keys: vec![None, Some(5), Some(0)], ..Default::default() };
        play(&mut board).unwrap();
        assert_eq!(held(&board), [(0x0b, 2), (0, 0), (0x0c, 0), (0, 0)]);
        let first = board.sent.iter().position(|w| matches!(w, Write::Hold(_))).unwrap();
        let page = board.sent[first].request().unwrap();
        assert_eq!((page[..6].to_vec(), &page[8..11]), (vec![0x15, 2, 0, 0, 0, 0], &[2, 0x0b, 0][..]));
        assert_eq!(format!("{:?}", board.sent[first]), "Hold(..)");

        // A key that cannot be pressed is let go of all the same.
        let fail = (0..RESENDS as usize).map(|n| first + n * 2).collect();
        let mut board = Board { model: 9, keys: vec![None, None, Some(0)], fail, ..Default::default() };
        assert!(play(&mut board).is_err());
        assert_eq!(held(&board).last(), Some(&(0, 0)));
        assert_eq!(board.sent.last(), Some(&Write::Base));
    }

    #[test]
    fn only_macro_keys_going_down_are_seen() {
        let packet = |head: [u8; 4]| {
            let mut page = [0; 64];
            page[..4].copy_from_slice(&head);
            sealed(page)
        };
        assert_eq!(macro_down(&packet([0x18, 1, 7, 1])), Some(7));
        // Up, a key that is not a macro, and a report of all keys.
        for other in [[0x18, 1, 7, 0], [0x18, 4, 7, 1], [0x15, 4, 7, 1]] {
            assert_eq!(macro_down(&packet(other)), None);
        }
        let mut broken = packet([0x18, 1, 7, 1]);
        broken[2] = 8;
        assert_eq!(macro_down(&broken), None);
        // A report of keys is no answer to a macro either.
        assert_eq!(Write::Hold(Held((4, 0))).answer(&packet([0x15, 4, 0, 0])).unwrap(), None);
    }

    #[test]
    fn saving_touches_only_the_lighting_of_layer_3() {
        let save = |board: &mut Board| super::super::saved::save(board, &[CYAN; LIGHTS], |_| (), &mut vec![]);
        let mut board = Board { model: 9, ..Default::default() };
        save(&mut board).unwrap();
        assert_eq!(board.sent.len(), 1 + 1 + 19 + 2);
        assert_eq!(board.sent[board.sent.len() - 2..], [Write::Layer3, Write::Base]);
        for what in &board.sent {
            let page = what.request().unwrap();
            assert!(match page[0] {
                0x21 => page[1..6] == [4, 6, 0, 0, 0],
                0x27 => page[1] == 4,
                other => [0x0b, 0x0c].contains(&other),
            });
        }
        // Stops at the first refused block, and always ends on the base layer.
        let mut board = Board { model: 9, refuse: true, ..Default::default() };
        assert!(save(&mut board).unwrap_err().to_string().contains("Block 1 of 19"));
        assert_eq!((board.sent.len(), board.sent.last()), (4, Some(&Write::Base)));
        let mut board = Board { model: 10, ..Default::default() };
        assert!(save(&mut board).is_err() && board.sent.is_empty());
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
        let mut colors = [[0; 3]; PART];
        colors[1] = CYAN;
        let part = |part| Write::Light { part, colors }.request();
        let page = part(1).unwrap();
        assert_eq!(page[..6], [0x1a, 1, 56, 0, 0, 56]);
        assert_eq!(page[8..20], [0, 0, 0, 100, 0x64, 0xe1, 0xd2, 100, 0, 0, 0, 100]);
        let page = part(9).unwrap();
        assert_eq!(page[..6], [0x1a, 1, 0xf8, 1, 0, 24]);
        assert!(page[32..].iter().all(|&b| b == 0));
        assert!(part(10).is_err());
        let page = Write::Live.request().unwrap();
        assert_eq!(page[..6], [0x17, 1, 0, 0, 0, 9]);
        assert_eq!(page[8..18], [0xf0, 1, 20, 3, 0, 0, 0, 0, 0xff, 0]);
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
