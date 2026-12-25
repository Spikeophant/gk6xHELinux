//! Keeps a page on the GIF page of the screen up to date, for as long as wanted.
//! The page plays from the first blocks of the flash while more of it is written
//! behind. Once they are full, a still copy is shown from a block after them
//! while they are erased. An erase always begins at the first block, so those
//! after them are used once each, until all but the one showing are erased too.
use super::*;

const RATE: u8 = 2;
const FRAME: Duration = Duration::from_millis(1000 / RATE as u64);
/// How many frames are written ahead. This is also the delay of the page.
const LEAD: i64 = 5;
/// The QK108 reads about 3 frames ahead. Below this it may have read too much.
const LEAST: i64 = 2;
/// Written ahead of the time it takes to write a still copy, which is about 3 s.
const LONG_LEAD: i64 = 13;
/// Bytes per second. Measured were about 21000.
const SPEED: usize = 15000;

/// Which blocks are used. No more than one GIF of a few seconds would take.
#[derive(Clone, Copy)]
struct Plan {
    main: u8,
    total: u8,
}
const PLAN: Plan = Plan { main: 6, total: 18 };

pub enum Next {
    Show(Vec<Rgb>),
    Same,
    Stop,
}

#[derive(Debug, PartialEq)]
pub enum Ended {
    Stopped,
    /// Another program of ours waits for the keyboard.
    Wanted,
}

/// The file that is playing while it grows.
struct Tape {
    movie: Movie,
    bytes: usize,
    frames: i64,
    began: Duration,
}

impl Tape {
    /// Also returns what has to be in flash before it plays.
    fn new(size: Size, picture: &[Rgb]) -> Result<(Self, Vec<u8>)> {
        let mut movie = Movie::new(size.width, size.height)
            .ok_or_else(|| Error::other(format!("GIFs cannot have the size {size:?}")))?;
        // The most frames there can be. It is replaced long before its end.
        let mut start = movie.header(u16::MAX, RATE).to_vec();
        start.extend(movie.frame(picture));
        (1..LEAD).for_each(|_| start.extend(movie.same()));
        Ok((Self { movie, bytes: start.len(), frames: LEAD, began: Duration::ZERO }, start))
    }

    /// Frames written that are not showing yet.
    fn ahead(&self, clock: &impl Fn() -> Duration) -> i64 {
        self.frames - (clock().saturating_sub(self.began).as_millis() / FRAME.as_millis()) as i64
    }

    fn add(&mut self, panel: &mut impl Panel, clock: &impl Fn() -> Duration, record: &[u8]) -> Result<()> {
        write(panel, self.bytes, record)?;
        self.bytes += record.len();
        self.frames += 1;
        if self.ahead(clock) < LEAST {
            return Err(Error::other("The screen was not fed in time"));
        }
        Ok(())
    }

    fn hold(&mut self, panel: &mut impl Panel, clock: &impl Fn() -> Duration, ahead: i64) -> Result<()> {
        while self.ahead(clock) < ahead {
            let record = self.movie.same();
            self.add(panel, clock, &record)?;
        }
        Ok(())
    }

    fn show(&mut self, panel: &mut impl Panel, clock: &impl Fn() -> Duration, picture: &[Rgb]) -> Result<()> {
        let record = self.movie.frame(picture);
        // It must be whole before the screen reads it.
        let takes = (record.len() * usize::from(RATE)).div_ceil(SPEED) as i64;
        self.hold(panel, clock, LEAST + 1 + takes)?;
        self.add(panel, clock, &record)
    }

    /// Whether the largest frame and all that may have to go around it still fit.
    fn has_room(&self, plan: Plan) -> bool {
        let empty = self.movie.same().len();
        let most = empty * 65 + 2 * LONG_LEAD as usize * empty;
        self.bytes + most <= usize::from(plan.main) * BLOCK
    }
}

fn still(size: Size, picture: &[Rgb]) -> Result<Vec<u8>> {
    let mut movie = Movie::new(size.width, size.height)
        .ok_or_else(|| Error::other(format!("GIFs cannot have the size {size:?}")))?;
    let out = [movie.header(1, RATE).to_vec(), movie.frame(picture), movie.back()].concat();
    if out.len() > BLOCK {
        return Err(Error::other("A page does not fit in its block"));
    }
    Ok(out)
}

/// The still copy that this left on the screen the last time, if the list is
/// exactly as it was left, and there is room for others below it.
fn kept(list: &Page, gifs: u8, plan: Plan) -> Option<Spot> {
    let bytes = usize::from(list[13]) | usize::from(list[14]) << 8 | usize::from(list[15]) << 16;
    let spot = Spot { block: list[11], bytes };
    let [ours, ..] = Frame::table(gifs, plan.total, spot);
    let fits = (plan.main + 1..plan.total).contains(&spot.block) && (1..=BLOCK).contains(&bytes);
    (fits && list[8..] == ours.bytes()[8..]).then_some(spot)
}

fn run(
    panel: &mut impl Panel,
    size: Size,
    plan: Plan,
    next: &mut impl FnMut(Size) -> Next,
    wanted: &impl Fn() -> bool,
    now: &impl Fn() -> Result<Moment>,
    clock: &impl Fn() -> Duration,
    pause: &impl Fn(Duration),
) -> Result<Ended> {
    let Next::Show(mut picture) = next(size) else {
        return Ok(Ended::Stopped);
    };
    let list = send(panel, "Read list", &Frame::read_table())?;
    let gifs = gifs(&list)?;
    let mut kept = kept(&list, gifs, plan);
    let all = (gifs, plan.total);
    let main = Spot { block: 0, bytes: usize::from(plan.main) * BLOCK };
    loop {
        let (mut tape, start) = Tape::new(size, &picture)?;
        // The blocks for still copies that are empty.
        let mut free;
        if let Some(shown) = kept.take() {
            // The copy of the last time stays on the screen until this is ready.
            for blocks in steps(shown.block) {
                clear(panel, (gifs, blocks), shown, pause)?;
            }
            if wanted() {
                return Ok(Ended::Wanted);
            }
            write(panel, 0, &start)?;
            tape.began = clock();
            switch(panel, all, main)?;
            free = plan.main..shown.block;
        } else {
            // This flashes for some seconds, since nothing else is there to show.
            tape.began = load(panel, all, main, &[(0, &start)], now, clock, pause)?;
            free = plan.main..plan.total;
        }
        while !free.is_empty() {
            let ended = loop {
                if wanted() {
                    break Some(Ended::Wanted);
                }
                if !tape.has_room(plan) {
                    break None;
                }
                if tape.ahead(clock) >= LEAD {
                    pause(Duration::from_millis(50));
                    continue;
                }
                match next(size) {
                    Next::Show(new) => {
                        tape.show(panel, clock, &new)?;
                        picture = new;
                    }
                    Next::Same => tape.hold(panel, clock, LEAD)?,
                    Next::Stop => break Some(Ended::Stopped),
                }
            };
            // At the end from the top, so that the next start can use those below.
            let block = if ended.is_some() { free.next_back() } else { free.next() };
            let block = block.expect("checked above");
            tape.hold(panel, clock, LONG_LEAD)?;
            let copy = still(size, &picture)?;
            write(panel, usize::from(block) * BLOCK, &copy)?;
            let shown = Spot { block, bytes: copy.len() };
            switch(panel, all, shown)?;
            if let Some(ended) = ended {
                return Ok(ended);
            }
            // Until it surely has stopped reading the other one.
            pause(Duration::from_secs(2));
            // With the last block, all before it can be used again.
            let dirty = if free.is_empty() { block } else { plan.main };
            for blocks in steps(dirty) {
                clear(panel, (gifs, blocks), shown, pause)?;
            }
            if free.is_empty() {
                free = plan.main..block;
            }
            if wanted() {
                return Ok(Ended::Wanted);
            }
            if free.is_empty() {
                break;
            }
            let (fresh, start) = Tape::new(size, &picture)?;
            tape = fresh;
            write(panel, 0, &start)?;
            tape.began = clock();
            switch(panel, all, main)?;
        }
    }
}

unsafe extern "C" {
    fn clock_gettime(clock: c_int, out: *mut [c_long; 2]) -> c_int;
}

/// Since the computer started. Unlike Instant, it also counts while asleep, when
/// the screen may go on playing.
pub(crate) fn uptime() -> Duration {
    let mut out = [0; 2];
    // 7 is CLOCK_BOOTTIME, and timespec is two longs on 64-bit Linux.
    let failed = unsafe { clock_gettime(7, &mut out) };
    assert_eq!(failed, 0, "Linux has this clock");
    Duration::new(out[0] as u64, out[1] as u32)
}

/// Replaces all GIFs with what `next` gives, which is asked about twice a second
/// and has to be quick. Leaves a still copy on the screen when it ends.
pub fn stream(mut next: impl FnMut(Size) -> Next, out: &mut impl Out) -> Result<Ended> {
    let mut ended = Ended::Stopped;
    on_screen(out, |panel, _| {
        let size = read_size(panel)?;
        let pause = std::thread::sleep;
        ended = run(panel, size, PLAN, &mut next, &crate::is_wanted, &Moment::now, &uptime, &pause)?;
        Ok(())
    })?;
    Ok(ended)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    const SIZE: Size = Size { width: 200, height: 480 };
    const SMALL: Plan = Plan { main: 3, total: 5 };
    const TIME: Moment =
        Moment { year: 2026, month: 12, day: 24, weekday: 4, hour: 19, minute: 5, second: 38 };

    /// Plays like the screen of a QK108, and fails on what it would not survive.
    struct Player {
        time: Rc<Cell<Duration>>,
        flash: Vec<Option<u8>>,
        list: Page,
        session: bool,
        /// Where the file that is playing begins, and since when.
        playing: Option<(usize, Duration)>,
        /// Next byte to read, and how many frames were read.
        read: (usize, i64),
        tiles: Vec<[u8; 8]>,
        loads: usize,
        shows: Vec<u8>,
        slow: Duration,
        /// Shows garbage instead of failing.
        lenient: bool,
    }

    fn player() -> Player {
        Player {
            time: Rc::new(Cell::new(Duration::from_secs(99))),
            // Not erased.
            flash: vec![Some(0); 8 * BLOCK],
            list: [0; 64],
            session: false,
            playing: None,
            read: (0, 0),
            tiles: vec![[0; 8]; 6000],
            loads: 0,
            shows: vec![],
            slow: Duration::from_micros(2600),
            lenient: false,
        }
    }

    impl Player {
        fn take(&mut self, n: usize) -> Vec<u8> {
            let read = self.flash[self.read.0..self.read.0 + n].iter();
            let out = read.map(|b| {
                assert!(b.is_some() || self.lenient, "read before it was written");
                b.unwrap_or(0)
            });
            let out = out.collect();
            self.read.0 += n;
            out
        }

        /// Reads 3 frames ahead of the one that shows.
        fn play(&mut self) {
            let Some((start, since)) = self.playing else { return };
            let head = self.flash[start..start + 8].to_vec();
            let frames = i64::from(head[6].unwrap_or(0)) << 8 | i64::from(head[7].unwrap_or(0));
            let shown = ((self.time.get() - since).as_millis() / FRAME.as_millis()) as i64;
            while self.read.1 < (shown + 4).min(if frames == 1 { 1 } else { i64::MAX }) {
                let bitmap = self.take(750);
                for n in (0..6000).filter(|n| bitmap[n / 8] & 0x80 >> (n % 8) != 0) {
                    self.tiles[n] = self.take(8).try_into().unwrap();
                }
                self.read.1 += 1;
            }
        }
    }

    impl Panel for Player {
        fn send(&mut self, frame: &Frame) -> Result<Page> {
            let page = *frame.bytes();
            self.time.set(self.time.get() + self.slow);
            self.play();
            let at = usize::from(page[2]) | usize::from(page[3]) << 8 | usize::from(page[4]) << 16;
            match page[1] {
                0x10 => self.session = true,
                0x11 => self.session = false,
                0x14 => {
                    let mut reply = page;
                    if self.list[1] == 0 {
                        reply[8..11].copy_from_slice(&[0, 3, 9]);
                    } else {
                        reply[8..].copy_from_slice(&self.list[8..]);
                    }
                    return Ok(reply);
                }
                0x15 if at == 0 => self.list = page,
                0x18 => {
                    let blocks = self.list[10];
                    assert_eq!(page[8], blocks);
                    if self.session {
                        let (start, _) = self.playing.unwrap();
                        assert!(usize::from(blocks) * BLOCK <= start, "erased what is showing");
                    } else {
                        // The start of all, as in the web tool.
                        self.playing = None;
                    }
                    let end = usize::from(blocks) * BLOCK;
                    self.flash[..end].fill(None);
                    self.time.set(self.time.get() + Duration::from_millis(137) * blocks.into());
                }
                0x19 => {
                    let spot = &mut self.flash[at..at + usize::from(page[5])];
                    assert!(spot.iter().all(Option::is_none), "written twice");
                    spot.iter_mut().zip(&page[8..]).for_each(|(b, new)| *b = Some(*new));
                }
                0x1a => {
                    assert!(!self.session && self.list[10] == SMALL.total);
                    let start = usize::from(self.list[11]) * BLOCK;
                    self.loads += usize::from(self.playing.is_none());
                    self.playing = Some((start, self.time.get()));
                    self.read = (start, 0);
                    self.shows.push(self.list[11]);
                    assert_eq!(self.take(5), b"QGIF\0");
                    self.take(5);
                    self.play();
                }
                _ => (),
            }
            Ok(page)
        }
    }

    /// Every tile has two colors, so that a page is as large as can be.
    fn busy(seed: usize) -> Vec<Rgb> {
        (0..200 * 480).map(|i| [(seed * 40) as u8, (i % 4 * 60) as u8, (i / 800) as u8]).collect()
    }

    fn drive(mut player: Player, shows: usize, wanted_at: usize) -> (Result<Ended>, Player, Vec<Rgb>) {
        let (asked, shown) = (Cell::new(0), Cell::new(0));
        let mut next = |_| {
            asked.set(asked.get() + 1);
            // Quiet for a while, then a change of everything.
            if asked.get() % 5 != 1 {
                return Next::Same;
            }
            if shown.get() == shows {
                return Next::Stop;
            }
            shown.set(shown.get() + 1);
            Next::Show(busy(shown.get()))
        };
        let time = player.time.clone();
        let pause = |t| time.set(time.get() + t);
        let wanted = || shown.get() >= wanted_at;
        let clock = || time.get();
        let result = run(&mut player, SIZE, SMALL, &mut next, &wanted, &|| Ok(TIME), &clock, &pause);
        // Long enough to run off the end of what is there.
        time.set(time.get() + Duration::from_secs(600));
        if result.is_ok() {
            player.play();
        }
        (result, player, busy(shown.get()))
    }

    fn tiles(picture: &[Rgb]) -> Vec<[u8; 8]> {
        let record = Movie::new(200, 480).unwrap().frame(picture);
        record[750..].chunks(8).map(|tile| tile.try_into().unwrap()).collect()
    }

    #[test]
    fn it_goes_on_through_every_block_and_ends_on_a_still() {
        let (result, player, last) = drive(player(), 14, usize::MAX);
        assert_eq!(result.unwrap(), Ended::Stopped);
        // Main and still copies take turns. After the last block for them the
        // others are used again, and when none is left it starts over.
        assert_eq!(player.shows[..12], [0, 3, 0, 4, 0, 3].repeat(2), "{:?}", player.shows);
        assert!(player.loads == 3, "{} {:?}", player.loads, player.shows);
        assert_ne!(player.shows.last(), Some(&0));
        assert!(player.tiles == tiles(&last));
    }

    #[test]
    fn it_steps_aside_with_a_still() {
        let (result, player, last) = drive(player(), 99, 2);
        assert_eq!(result.unwrap(), Ended::Wanted);
        assert_eq!(player.shows, [0, 4]);
        assert!(player.tiles == tiles(&last));
    }

    #[test]
    fn a_later_start_keeps_the_last_copy_until_it_is_ready() {
        // The player fails if what is showing is erased, or if it reads too far.
        let (result, player, _) = drive(player(), 2, usize::MAX);
        assert_eq!((result.unwrap(), player.loads), (Ended::Stopped, 1));
        assert_eq!(player.shows, [0, 4]);
        let (result, player, last) = drive(player, 2, usize::MAX);
        assert_eq!((result.unwrap(), player.loads), (Ended::Stopped, 1), "{:?}", player.shows);
        assert_eq!(player.shows, [0, 4, 0, 3]);
        assert!(player.tiles == tiles(&last));
    }

    #[test]
    fn only_our_own_copy_is_kept() {
        let list = |block, bytes| *Frame::table(3, PLAN.total, Spot { block, bytes })[0].bytes();
        let ours = list(17, 49510);
        assert_eq!(kept(&ours, 3, PLAN).unwrap().block, 17);
        // The page itself, no room below, outside, empty, too long.
        for (block, bytes) in [(0, 393216), (6, 49510), (18, 49510), (17, 0), (17, 65537)] {
            assert!(kept(&list(block, bytes), 3, PLAN).is_none(), "{block} {bytes}");
        }
        // Another number of blocks, or GIFs that differ, are not from here.
        for at in [10, 16, 17, 40] {
            let mut other = ours;
            other[at] += 1;
            assert!(kept(&other, 3, PLAN).is_none(), "{at}");
        }
    }

    #[test]
    fn nothing_is_sent_if_there_is_nothing_to_show() {
        let (result, player, _) = drive(player(), 0, usize::MAX);
        assert_eq!(result.unwrap(), Ended::Stopped);
        assert!(player.shows.is_empty() && player.flash[0] == Some(0));
    }

    #[test]
    fn a_slow_screen_is_noticed() {
        // 7 KB per second instead of 21.
        let slow = Player { slow: Duration::from_millis(8), lenient: true, ..player() };
        // It cannot be prevented, but an error makes the caller start over.
        assert!(drive(slow, 14, usize::MAX).0.unwrap_err().to_string().contains("in time"));
    }

    #[test]
    fn erases_grow_in_small_steps() {
        assert_eq!(steps(3).collect::<Vec<_>>(), [3]);
        assert_eq!(steps(5).collect::<Vec<_>>(), [5]);
        assert_eq!(steps(17).collect::<Vec<_>>(), [5, 10, 15, 17]);
        assert!(PLAN.main >= 3 && PLAN.main < PLAN.total);
    }

    #[test]
    fn the_uptime_agrees_with_proc() {
        let proc = fs::read_to_string("/proc/uptime").unwrap();
        let proc: f64 = proc.split(' ').next().unwrap().parse().unwrap();
        assert!((uptime().as_secs_f64() - proc).abs() < 1.0);
    }
}
