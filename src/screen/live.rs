//! Shows moving pictures on the GIF page while they are still being sent.
//! The order up to the first picture is that of Yunzii's web tool for the IF68.
//! Sending the rest while it plays comes from wyattades/keyscreen (QK108).
use super::*;
use crate::qgif::Movie;

mod stream;
pub(crate) use stream::uptime;
pub use stream::{Ended, Next, stream};

const PER_SECOND: u8 = 10;
const FRAME: Duration = Duration::from_millis(1000 / PER_SECOND as u64);
/// Frames are sent this long before they show. The QK108 reads about 3 ahead.
const AHEAD: usize = 10;
const SECONDS: u16 = 20;
/// Odd, so that the test ends on page 2.
const SWITCHES: usize = 7;
/// How often the erase test replaces the first page.
const ERASES: u16 = 3;
/// An erase of more than about 5 seconds froze the QK108. Yunzii allows half a
/// second for each block.
const MOST_BLOCKS: usize = 8;
/// How many blocks with data are erased at once. The live tests had up to 5.
const STEP: u8 = 5;

/// Erases always begin at the first block, so these grow up to all of them.
fn steps(blocks: u8) -> impl Iterator<Item = u8> {
    (1..=blocks.div_ceil(STEP)).map(move |n| (n * STEP).min(blocks))
}

/// The wait of Yunzii's tool for each block that may have had data.
fn erase_time(blocks: u8) -> Duration {
    Duration::from_millis(500) * blocks.min(STEP).into()
}

/// Where a file is in the flash.
#[derive(Clone, Copy, Debug)]
struct Spot {
    block: u8,
    bytes: usize,
}

impl Frame {
    /// Asks where the GIFs are. Only from the start, elsewhere it froze a QK108.
    fn read_table() -> Self {
        Self::with_length(0x14, 56)
    }

    /// Lets each GIF there is show the same file. `blocks` is what an erase covers.
    fn table(gifs: u8, blocks: u8, file: Spot) -> [Self; 4] {
        let mut first = Self::with_length(0x15, 56);
        (first.0[9], first.0[10]) = (gifs, blocks);
        let [low, middle, high, _] = (file.bytes as u32).to_le_bytes();
        for entry in first.0[11..].chunks_exact_mut(5).take(gifs.into()) {
            entry.copy_from_slice(&[file.block, 0, low, middle, high]);
        }
        let mut second = Self::with_length(0x15, 56);
        second.0[2] = 56;
        let mut third = Self::with_length(0x15, 16);
        third.0[2] = 112;
        [first, second, third, Self::with_length(0x16, 56)]
    }

    /// Erases what the table covers.
    fn erase_gifs(blocks: u8) -> Self {
        let mut out = Self::with_length(0x18, 1);
        out.0[8] = blocks;
        out
    }

    fn gif_data(at: usize, chunk: &[u8]) -> Self {
        let mut out = Self::data(at, chunk);
        out.0[1] = 0x19;
        out
    }
}

/// How many GIFs there are, 1 if none.
fn gifs(reply: &Page) -> Result<u8> {
    match reply[8..10] {
        // More do not fit in the first part of the table.
        [0, gifs @ 0..=9] => Ok(gifs.max(1)),
        _ => Err(Error::other(format!("Unexpected list of GIFs {}. Nothing was changed", hex(reply)))),
    }
}

fn write(panel: &mut impl Panel, at: usize, data: &[u8]) -> Result<()> {
    for (n, chunk) in data.chunks(CHUNK).enumerate() {
        send(panel, "GIF", &Frame::gif_data(at + n * CHUNK, chunk))?;
    }
    Ok(())
}

/// Segments of a digit: top, upper left, upper right, middle, lower left,
/// lower right, bottom.
const DIGITS: [u8; 10] = [
    0b1110111, 0b0010010, 0b1011101, 0b1011011, 0b0111010, 0b1101011, 0b1101111, 0b1010010, 0b1111111, 0b1111011,
];

/// A large number, a bar that grows, and the corners of the picture test.
fn counter(size: Size, now: u16, last: u16) -> Vec<Rgb> {
    let (width, height) = (usize::from(size.width), usize::from(size.height));
    let mut out: Vec<Rgb> =
        corners(size).into_iter().map(|c| if c == [0x78, 0x50, 0xdc] { [0x1a, 0x1a, 0x2e] } else { c }).collect();
    let mut fill = |x: usize, y: usize, wide: usize, high: usize, color: Rgb| {
        for row in out.chunks_exact_mut(width).skip(y).take(high) {
            row[x..x + wide].fill(color);
        }
    };
    let text = now.to_string();
    let (x, y) = (width / 2 - text.len() * 36, height / 2 - 60);
    for (n, digit) in text.bytes().enumerate() {
        let x = x + n * 72 + 8;
        let parts = [
            (0, 0, 56, 12),
            (0, 0, 12, 64),
            (44, 0, 12, 64),
            (0, 52, 56, 12),
            (0, 52, 12, 64),
            (44, 52, 12, 64),
            (0, 104, 56, 12),
        ];
        for (n, (dx, dy, wide, high)) in parts.into_iter().enumerate() {
            if DIGITS[usize::from(digit - b'0')] & 0b1000000 >> n != 0 {
                fill(x + dx, y + dy, wide, high, [0x64, 0xe1, 0xd2]);
            }
        }
    }
    let long = width - 40;
    fill(20, height / 2 + 80, long, 12, [0x36, 0x36, 0x4e]);
    fill(20, height / 2 + 80, long * usize::from(now) / usize::from(last), 12, [0x78, 0x50, 0xdc]);
    out
}

/// A counter, in the pieces in which it is sent: the start, then one per frame.
fn count(size: Size) -> Result<Vec<Vec<u8>>> {
    let mut movie = Movie::new(size.width, size.height)
        .ok_or_else(|| Error::other(format!("GIFs cannot have the size {size:?}")))?;
    let mut out = vec![movie.header(SECONDS * u16::from(PER_SECOND), PER_SECOND).to_vec()];
    for second in 1..=SECONDS {
        out.push(movie.frame(&counter(size, second, SECONDS)));
        out.extend((1..PER_SECOND).map(|_| movie.same()));
    }
    out.push(movie.back());
    let start = out.drain(..=AHEAD).flatten().collect();
    out.insert(0, start);
    Ok(out)
}

/// Erases the first blocks and puts files there, in the order of the web tool.
/// Shows the first file. Returns when that may have begun to play.
fn load(
    panel: &mut impl Panel,
    (gifs, blocks): (u8, u8),
    shown: Spot,
    files: &[(u8, &[u8])],
    now: &impl Fn() -> Result<Moment>,
    clock: &impl Fn() -> Duration,
    pause: &impl Fn(Duration),
) -> Result<Duration> {
    let mut fill = || {
        for blocks in steps(blocks) {
            for frame in Frame::table(gifs, blocks, shown) {
                send(panel, "List", &frame)?;
            }
            send(panel, "Erase", &Frame::erase_gifs(blocks))?;
            pause(erase_time(blocks));
        }
        files.iter().try_for_each(|&(block, data)| write(panel, usize::from(block) * BLOCK, data))
    };
    let filled = fill();
    let began = clock();
    // As the web tool does it, also after a failure.
    let left = send(panel, "Leave", &Frame::leave()).and_then(|_| set_clock(panel, now));
    let end = send(panel, "End", &Frame::end());
    filled.and(left).and(end).map(|_| began)
}

/// Shows another file that is in the flash already. Without `1b`, so there
/// should be no download page. Seen on a QK108.
fn switch(panel: &mut impl Panel, (gifs, blocks): (u8, u8), shown: Spot) -> Result<()> {
    let listed = send(panel, "Begin", &Frame::begin()).and_then(|_| {
        Frame::table(gifs, blocks, shown).iter().try_for_each(|frame| send(panel, "List", frame).map(|_| ()))
    });
    // Whatever happened, do not leave the screen waiting.
    let end = send(panel, "End", &Frame::end());
    listed.and(end)?;
    send(panel, "Show", &Frame::leave()).map(|_| ())
}

/// Erases the first blocks while a file after them is showing. The list then
/// covers only those blocks, since a QK108 erases all that the list covers.
fn clear(
    panel: &mut impl Panel,
    (gifs, blocks): (u8, u8),
    shown: Spot,
    pause: &impl Fn(Duration),
) -> Result<()> {
    if blocks == 0 || blocks > shown.block {
        return Err(Error::other("This would erase what is showing"));
    }
    let erased = send(panel, "Begin", &Frame::begin()).and_then(|_| {
        for frame in Frame::table(gifs, blocks, shown) {
            send(panel, "List", &frame)?;
        }
        // Outside of begin and end this froze a QK108.
        send(panel, "Erase", &Frame::erase_gifs(blocks))?;
        pause(erase_time(blocks));
        Ok(())
    });
    let end = send(panel, "End", &Frame::end());
    erased.and(end).map(|_| ())
}

/// Shows page 1, then replaces it again and again while page 2 is showing.
fn replace(
    panel: &mut impl Panel,
    pages: &[Vec<u8>],
    now: &impl Fn() -> Result<Moment>,
    clock: &impl Fn() -> Duration,
    pause: &impl Fn(Duration),
) -> Result<()> {
    let [first, still, others @ ..] = pages else {
        return Err(Error::other("Nothing to show"));
    };
    if pages.iter().any(|page| page.len() > BLOCK) {
        return Err(Error::other("A page does not fit in its block"));
    }
    let gifs = gifs(&send(panel, "Read list", &Frame::read_table())?)?;
    let at = |block, page: &Vec<u8>| Spot { block, bytes: page.len() };
    load(panel, (gifs, 2), at(0, first), &[(0, first), (1, still)], now, clock, pause)?;
    let look = Duration::from_secs(2);
    pause(look);
    for page in others {
        switch(panel, (gifs, 2), at(1, still))?;
        // Until it surely has stopped reading the other one.
        pause(look);
        clear(panel, (gifs, 1), at(1, still), pause)?;
        write(panel, 0, page)?;
        switch(panel, (gifs, 2), at(0, page))?;
        pause(look);
    }
    Ok(())
}

/// Puts two still pages in the flash and switches between them. Then reads the
/// list back. Returns the longest time a switch took.
fn alternate(
    panel: &mut impl Panel,
    pages: &[Vec<u8>; 2],
    now: &impl Fn() -> Result<Moment>,
    clock: &impl Fn() -> Duration,
    pause: &impl Fn(Duration),
) -> Result<Duration> {
    if pages.iter().any(|page| page.len() > BLOCK) {
        return Err(Error::other("A page does not fit in its block"));
    }
    let room = (gifs(&send(panel, "Read list", &Frame::read_table())?)?, 2);
    let spots = [0, 1].map(|block| Spot { block, bytes: pages[usize::from(block)].len() });
    load(panel, room, spots[0], &[(0, &pages[0]), (1, &pages[1])], now, clock, pause)?;
    let mut longest = Duration::ZERO;
    for n in 1..=SWITCHES {
        // Short enough that the screen does not leave USB.
        pause(Duration::from_secs(2));
        let start = clock();
        switch(panel, room, spots[n % 2])?;
        longest = longest.max(clock() - start);
    }
    let reply = send(panel, "Read list", &Frame::read_table())?;
    let [wanted, ..] = Frame::table(room.0, room.1, spots[SWITCHES % 2]);
    if reply[8..] != wanted.bytes()[8..] {
        return Err(Error::other(format!("The list of GIFs is not what was sent: {}", hex(&reply))));
    }
    Ok(longest)
}

/// Replaces all GIFs. Returns by how much the closest frame was early, which is
/// negative if it was late. `clock` is the time since any fixed moment.
fn play(
    panel: &mut impl Panel,
    pieces: &[Vec<u8>],
    now: &impl Fn() -> Result<Moment>,
    clock: &impl Fn() -> Duration,
    pause: &impl Fn(Duration),
) -> Result<i64> {
    let bytes = pieces.iter().map(Vec::len).sum::<usize>();
    let blocks = bytes.div_ceil(BLOCK);
    if blocks > MOST_BLOCKS {
        return Err(Error::other("This is too long for the screen"));
    }
    let [start, rest @ ..] = pieces else {
        return Err(Error::other("Nothing to play"));
    };
    let gifs = gifs(&send(panel, "Read list", &Frame::read_table())?)?;
    let file = Spot { block: 0, bytes };
    let began = load(panel, (gifs, blocks as u8), file, &[(0, start)], now, clock, pause)?;
    let (mut at, mut closest) = (start.len(), i64::MAX);
    for (n, piece) in rest.iter().enumerate() {
        pause((began + FRAME * n as u32).saturating_sub(clock()));
        write(panel, at, piece)?;
        at += piece.len();
        let shows = began + FRAME * (n + AHEAD) as u32;
        closest = closest.min(shows.as_millis() as i64 - clock().as_millis() as i64);
    }
    Ok(closest)
}

/// A still page with a number.
fn page(size: Size, number: u16, last: u16) -> Result<Vec<u8>> {
    let mut movie = Movie::new(size.width, size.height)
        .ok_or_else(|| Error::other(format!("GIFs cannot have the size {size:?}")))?;
    let start = movie.header(1, PER_SECOND).to_vec();
    Ok([start, movie.frame(&counter(size, number, last)), movie.back()].concat())
}

fn two_pages(size: Size) -> Result<[Vec<u8>; 2]> {
    Ok([page(size, 1, 2)?, page(size, 2, 2)?])
}

/// Replaces all GIFs, then replaces one of them while the other is showing.
pub fn erase_test(out: &mut impl Out) -> Result<()> {
    on_screen(out, |panel, out| {
        let size = read_size(panel)?;
        let last = 2 + ERASES;
        let pages = (1..=last).map(|number| page(size, number, last)).collect::<Result<Vec<_>>>()?;
        let _ = writeln!(out, "Sending    two pages, then replacing the first {ERASES} times");
        let start = std::time::Instant::now();
        replace(panel, &pages, &Moment::now, &|| start.elapsed(), &std::thread::sleep)?;
        let _ = writeln!(out, "Replaced   {ERASES} times, in {:.1} seconds overall", start.elapsed().as_secs_f32());
        Ok(())
    })
}

/// Opens the screen for one of the tests below.
fn on_screen<O: Out>(out: &mut O, work: impl FnOnce(&mut via::Lcd, &mut O) -> Result<()>) -> Result<()> {
    Frame::clock(Moment::now()?)?;
    let keep = |v: &Value| {
        let path = crate::backup_path("if68")?;
        crate::save(&path, v)?;
        eprintln!("Restore with  gk68 if68-restore {path}");
        Ok(())
    };
    let pause = std::thread::sleep;
    let connect = || via::Device::open(&IF68);
    visit(connect, via::Lcd::open, &IF68, keep, &pause, out, |panel, out| {
        work(panel, out).map_err(|e| {
            Error::other(format!("{e}. If the screen hangs, unplug USB and switch the battery off for 10 seconds"))
        })
    })
}

/// Replaces all GIFs with two pages and switches between them.
pub fn switch_test(out: &mut impl Out) -> Result<()> {
    on_screen(out, |panel, out| {
        let pages = two_pages(read_size(panel)?)?;
        let _ = writeln!(out, "Sending    two pages, then switching {SWITCHES} times, every 2 seconds");
        let start = std::time::Instant::now();
        let longest = alternate(panel, &pages, &Moment::now, &|| start.elapsed(), &std::thread::sleep)?;
        let _ = writeln!(out, "Switched   {SWITCHES} times, each in at most {} ms", longest.as_millis());
        let _ = writeln!(out, "Read back  the list of GIFs is as sent");
        Ok(())
    })
}

/// Replaces all GIFs with a counter, most of which is sent while it plays.
pub fn live_test(out: &mut impl Out) -> Result<()> {
    on_screen(out, |panel, out| {
        let pieces = count(read_size(panel)?)?;
        let _ = writeln!(out, "Sending    the start, then the rest while it plays, {SECONDS} seconds");
        let start = std::time::Instant::now();
        let closest = play(panel, &pieces, &Moment::now, &|| start.elapsed(), &std::thread::sleep)?;
        let _ = writeln!(out, "Sent       every frame at least {closest} ms before its time");
        if closest < 400 {
            let _ = writeln!(out, "That is too close. Some of it may have looked broken.");
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    const SIZE: Size = Size { width: 200, height: 480 };
    const TIME: Moment =
        Moment { year: 2026, month: 12, day: 24, weekday: 4, hour: 19, minute: 5, second: 38 };

    /// Made once, since it takes a while.
    fn pieces() -> &'static [Vec<u8>] {
        static PIECES: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
        PIECES.get_or_init(|| count(SIZE).unwrap())
    }

    #[derive(Default)]
    struct Fake {
        time: Cell<Duration>,
        sent: RefCell<Vec<(Duration, Page)>>,
        /// Fails from this command on, after so many of them.
        fails: Option<(u8, usize)>,
        /// How long each command takes.
        slow: Duration,
        list: [u8; 3],
        /// The last list that was sent, and whether it is forgotten.
        kept: RefCell<Option<Page>>,
        forgets: bool,
    }

    impl Panel for &Fake {
        fn send(&mut self, frame: &Frame) -> Result<Page> {
            let page = *frame.bytes();
            self.time.set(self.time.get() + self.slow);
            self.sent.borrow_mut().push((self.time.get(), page));
            let same = self.sent.borrow().iter().filter(|(_, p)| p[1] == page[1]).count();
            if self.fails.is_some_and(|(command, after)| command == page[1] && same > after) {
                return Err(Error::other("no answer"));
            }
            let mut reply = page;
            if page[1] == 0x14 {
                match *self.kept.borrow() {
                    Some(kept) if !self.forgets => reply[8..].copy_from_slice(&kept[8..]),
                    _ => reply[8..11].copy_from_slice(&self.list),
                }
            }
            if page[1] == 0x15 && page[2] == 0 {
                *self.kept.borrow_mut() = Some(page);
            }
            frame.answer(&reply).unwrap()
        }
    }

    fn fake() -> Fake {
        Fake { slow: Duration::from_millis(3), list: [0, 3, 17], ..Fake::default() }
    }

    fn run(fake: &Fake) -> Result<i64> {
        let pause = |time| fake.time.set(fake.time.get() + time);
        let mut panel = fake;
        play(&mut panel, pieces(), &|| Ok(TIME), &|| fake.time.get(), &pause)
    }

    fn commands(fake: &Fake) -> Vec<u8> {
        fake.sent.borrow().iter().map(|(_, page)| page[1]).collect()
    }

    /// The flash at some moment.
    fn flash(fake: &Fake, until: Duration) -> Vec<u8> {
        let mut flash = vec![0xff; MOST_BLOCKS * BLOCK];
        for (_, page) in fake.sent.borrow().iter().filter(|(at, page)| *at <= until && page[1] == 0x19) {
            let at = usize::from(page[2]) | usize::from(page[3]) << 8 | usize::from(page[4]) << 16;
            let spot = &mut flash[at..at + usize::from(page[5])];
            assert!(page[6..8] == [0, 0] && spot.iter().all(|&b| b == 0xff), "written twice");
            spot.copy_from_slice(&page[8..8 + usize::from(page[5])]);
        }
        flash
    }

    #[test]
    fn the_start_is_that_of_the_web_tool() {
        let fake = fake();
        run(&fake).unwrap();
        let mut order = commands(&fake);
        order.dedup();
        assert_eq!(order, [0x14, 0x15, 0x16, 0x18, 0x19, 0x1a, 0x10, 0x17, 0x11, 0x19]);
        let bytes = pieces().concat().len();
        let [low, middle, high, _] = (bytes as u32).to_le_bytes();
        let blocks = bytes.div_ceil(BLOCK) as u8;
        let sent = fake.sent.borrow();
        let mut list = [0; 64];
        list[..11].copy_from_slice(&[0xaa, 0x15, 0, 0, 0, 56, 0, 0, 0, 3, blocks]);
        list[11..26].copy_from_slice(&[0, 0, low, middle, high].repeat(3));
        assert_eq!(sent[1].1, list);
        assert_eq!(sent[2].1[..9], [0xaa, 0x15, 56, 0, 0, 56, 0, 0, 0]);
        assert_eq!(sent[3].1[..9], [0xaa, 0x15, 112, 0, 0, 16, 0, 0, 0]);
        assert_eq!(sent[4].1[..9], [0xaa, 0x16, 0, 0, 0, 56, 0, 0, 0]);
        assert_eq!(sent[5].1[..10], [0xaa, 0x18, 0, 0, 0, 1, 0, 0, blocks, 0]);
        // The wait of the web tool after the erase.
        assert!(sent[6].0 - sent[5].0 >= Duration::from_millis(500) * blocks.into());
    }

    #[test]
    fn it_counts_and_every_frame_is_there_in_time() {
        let fake = fake();
        let closest = run(&fake).unwrap();
        assert!(closest >= 400, "{closest}");
        let end = fake.time.get();
        let whole = flash(&fake, end);
        let (frames, used) = crate::qgif::tests::play(&whole);
        assert_eq!(used, pieces().concat().len());
        assert_eq!(frames.len(), 201);
        // Each second shows its own number, and then it starts over.
        assert!((0..200).all(|n| frames[n] == frames[n / 10 * 10]));
        assert!((1..20).all(|n| frames[n * 10] != frames[n * 10 - 1]) && frames[200] == frames[0]);
        // At any moment, all up to 3 frames ahead of the one showing is in flash.
        let leave = fake.sent.borrow().iter().find(|(_, page)| page[1] == 0x1a).unwrap().0;
                for shown in (0..200).step_by(7) {
            let needed: usize = pieces().iter().take((shown + 4_usize).saturating_sub(AHEAD) + 1).map(Vec::len).sum();
            assert!(flash(&fake, leave + FRAME * shown as u32)[..needed] == whole[..needed], "frame {shown}");
        }
        // And it really is sent while it plays.
        assert!(end - leave > Duration::from_secs(18));
    }

    #[test]
    fn a_slow_screen_is_noticed() {
        let fake = Fake { slow: Duration::from_millis(12), ..fake() };
        assert!(run(&fake).unwrap() < 400);
    }

    #[test]
    fn failures_stop_it() {
        // An odd list: nothing is changed.
        for list in [[1, 3, 17], [0, 10, 17], [0xff; 3]] {
            let fake = Fake { list, ..fake() };
            assert!(run(&fake).unwrap_err().to_string().contains("Nothing was changed"));
            assert_eq!(commands(&fake), [0x14]);
        }
        let after = [0x1a, 0x10, 0x17, 0x11, 0x11];
        let refused = Fake { fails: Some((0x15, 1)), ..fake() };
        assert!(run(&refused).unwrap_err().to_string().contains("List"));
        assert_eq!(commands(&refused), [&[0x14, 0x15, 0x15][..], &after].concat());
        let erase = Fake { fails: Some((0x18, 0)), ..fake() };
        assert!(run(&erase).unwrap_err().to_string().contains("Erase"));
        assert!(commands(&erase).ends_with(&after) && !commands(&erase).contains(&0x19));
        // While it plays: no more is sent.
        let begun = pieces()[0].len().div_ceil(CHUNK);
        let playing = Fake { fails: Some((0x19, begun + 5)), ..fake() };
        assert!(run(&playing).unwrap_err().to_string().contains("GIF"));
        assert_eq!(commands(&playing).iter().filter(|&&c| c == 0x19).count(), begun + 6);
    }

    fn turn(fake: &Fake) -> Result<Duration> {
        static PAGES: std::sync::OnceLock<[Vec<u8>; 2]> = std::sync::OnceLock::new();
        let pages = PAGES.get_or_init(|| two_pages(SIZE).unwrap());
        let pause = |time| fake.time.set(fake.time.get() + time);
        let mut panel = fake;
        alternate(&mut panel, pages, &|| Ok(TIME), &|| fake.time.get(), &pause)
    }

    #[test]
    fn switching_only_changes_the_list() {
        let fake = fake();
        assert_eq!(turn(&fake).unwrap(), fake.slow * 7);
        let sent = commands(&fake);
        let mut start = sent.clone();
        start.dedup();
        assert_eq!(start[..10], [0x14, 0x15, 0x16, 0x18, 0x19, 0x1a, 0x10, 0x17, 0x11, 0x10]);
        let one = [0x10, 0x15, 0x15, 0x15, 0x16, 0x11, 0x1a];
        assert!(sent.ends_with(&[&one.repeat(SWITCHES)[..], &[0x14]].concat()));
        assert_eq!(sent.iter().filter(|&&c| c == 0x18).count(), 1);
        // Each list points at the page that is to be shown, and both are whole.
        let whole = flash(&fake, fake.time.get());
        let mut numbers = vec![];
        for (_, page) in fake.sent.borrow().iter().filter(|(_, p)| p[1] == 0x15 && p[2] == 0) {
            assert_eq!(page[8..11], [0, 3, 2]);
            let at = usize::from(page[11]) * BLOCK;
            let bytes = usize::from(page[13]) | usize::from(page[14]) << 8 | usize::from(page[15]) << 16;
            let (frames, used) = crate::qgif::tests::play(&whole[at..at + BLOCK]);
            assert!(used == bytes && frames.len() == 2 && frames[0] == frames[1]);
            numbers.push((page[11], frames[0].clone()));
        }
        // One list for the upload, then one per switch.
        assert_eq!(numbers.iter().map(|n| n.0).collect::<Vec<_>>(), [0, 1, 0, 1, 0, 1, 0, 1]);
        assert!(numbers[0].1 != numbers[1].1);
        // Never quiet for the 4 seconds after which a QK108 leaves USB.
        let sent = fake.sent.borrow();
        assert!(sent.windows(2).all(|two| two[1].0 - two[0].0 < Duration::from_secs(3)));
    }

    #[test]
    fn a_failed_switch_ends_its_session_and_stops() {
        // The upload sends three parts, so this is the first switch.
        let fake = Fake { fails: Some((0x15, 3)), ..fake() };
        assert!(turn(&fake).unwrap_err().to_string().contains("List"));
        assert!(commands(&fake).ends_with(&[0x11, 0x11, 0x10, 0x15, 0x11]));
        let fake = Fake { forgets: true, ..self::fake() };
        assert!(turn(&fake).unwrap_err().to_string().contains("not what was sent"));
    }

    fn swap(fake: &Fake) -> Result<()> {
        static PAGES: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
        let pages = PAGES.get_or_init(|| (1..=5).map(|n| page(SIZE, n, 5).unwrap()).collect());
        let pause = |time| fake.time.set(fake.time.get() + time);
        let mut panel = fake;
        replace(&mut panel, pages, &|| Ok(TIME), &|| fake.time.get(), &pause)
    }

    #[test]
    fn only_what_is_not_showing_is_erased() {
        let fake = fake();
        swap(&fake).unwrap();
        // Acts like a QK108: erases what the list covers, needs a session for it
        // after the upload, and refuses to write twice.
        let mut flash = vec![0xff; 2 * BLOCK];
        let (mut list, mut showing, mut session, mut loaded) = ([0; 64], 0, false, false);
        let (mut seen, mut erases) = (vec![], 0);
        for (_, page) in fake.sent.borrow().iter() {
            match page[1] {
                0x10 => session = true,
                0x11 => session = false,
                0x15 if page[2] == 0 => list = *page,
                0x18 => {
                    let covered = usize::from(list[10]);
                    assert_eq!(page[8], list[10]);
                    if loaded {
                        assert!(session && covered <= showing, "erased what is showing");
                        erases += 1;
                    }
                    flash[..covered * BLOCK].fill(0xff);
                }
                0x19 => {
                    let at = usize::from(page[2]) | usize::from(page[3]) << 8 | usize::from(page[4]) << 16;
                    assert!(!loaded || (!session && at / BLOCK != showing));
                    let spot = &mut flash[at..at + usize::from(page[5])];
                    assert!(spot.iter().all(|&b| b == 0xff), "written twice");
                    spot.copy_from_slice(&page[8..8 + usize::from(page[5])]);
                }
                0x1a => {
                    loaded = true;
                    showing = list[11].into();
                    seen.push(crate::qgif::tests::play(&flash[showing * BLOCK..]).0[0].clone());
                }
                _ => (),
            }
        }
        assert_eq!(erases, ERASES);
        let wanted = [1, 2, 3, 2, 4, 2, 5].map(|n| crate::qgif::tests::play(&page(SIZE, n, 5).unwrap()).0[0].clone());
        assert!(seen == wanted);
        let sent = fake.sent.borrow();
        assert!(sent.windows(2).all(|two| two[1].0 - two[0].0 < Duration::from_secs(3)));
    }

    #[test]
    fn a_failed_erase_ends_its_session_and_writes_nothing() {
        // The first erase is that of the upload.
        let fake = Fake { fails: Some((0x18, 1)), ..fake() };
        assert!(swap(&fake).unwrap_err().to_string().contains("Erase"));
        assert!(commands(&fake).ends_with(&[0x16, 0x18, 0x11]));
        // Never what is showing, whatever is asked for.
        for blocks in [0, 2, 200] {
            let fake = self::fake();
            assert!(clear(&mut &fake, (3, blocks), Spot { block: 1, bytes: 9 }, &|_| ()).is_err());
            assert!(commands(&fake).is_empty());
        }
    }

    #[test]
    fn a_refusal_is_an_error() {
        let frame = Frame::erase_gifs(3);
        let mut reply = *frame.bytes();
        reply[7] = 0x0f;
        assert!(frame.answer(&reply).unwrap().unwrap_err().to_string().contains("refused"));
    }

    #[test]
    fn no_gifs_at_all_become_one() {
        let mut reply = [0; 64];
        assert_eq!(gifs(&reply).unwrap(), 1);
        reply[9] = 9;
        assert_eq!(gifs(&reply).unwrap(), 9);
        // The largest list stays inside its report.
        assert_eq!(Frame::table(9, 4, Spot { block: 0, bytes: 5 })[0].bytes()[51..], [0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][..]);
    }
}
