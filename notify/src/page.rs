//! A page with the time, the load of the computer and the latest message.
use crate::card::{Canvas, INK, MARGIN, Message, PURPLE, tidy};
use crate::watch::{Call, Event, wanted};
use cosmic_text::FontSystem;
use gk68::screen::{Moment, Next, Size};
use gk68::theme::Rgb;
use std::collections::VecDeque;
use std::io::{Error, Result};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

// CyberPastel, desktop surfaces.
const TEXT: Rgb = [0xeb, 0xeb, 0xff];
const MUTED: Rgb = [0x8c, 0x8c, 0xb4];
const PANEL: Rgb = [0x24, 0x24, 0x3a];
const CYAN: Rgb = [0x64, 0xe1, 0xd2];
const LILAC: Rgb = [0xc8, 0xa5, 0xff];
const ORCHID: Rgb = [0xf0, 0x91, 0xeb];

/// The screen stores tiles of 4 by 4, so bars of 4 change the fewest of them.
const BAR: i32 = 4;
const BARS: usize = 44;
const HIGH: i32 = 48;
const EVERY: Duration = Duration::from_secs(2);
/// After this, a message goes away even if it was not dismissed.
const KEEP: Duration = Duration::from_secs(15 * 60);
/// More are not of interest.
const MOST: usize = 50;

/// Percent of the time that all processors were busy, since the last reading.
#[derive(Default)]
struct Busy(Option<[u64; 2]>);

impl Busy {
    fn read(&mut self, stat: &str) -> Option<u8> {
        let first = stat.lines().next()?.strip_prefix("cpu ")?;
        // User, nice, system, idle, waiting for disks, and more. Guests are in user already.
        let times: Vec<u64> = first.split_whitespace().take(8).map_while(|n| n.parse().ok()).collect();
        let idle = times.get(3)? + times.get(4)?;
        let new = [times.iter().sum(), idle];
        let [all, idle] = std::array::from_fn(|i| new[i].saturating_sub(self.0.unwrap_or(new)[i]));
        self.0 = Some(new);
        Some((all.saturating_sub(idle) * 100).checked_div(all).unwrap_or(0) as u8)
    }
}

/// Percent of the memory that is not available.
fn memory(info: &str) -> Option<u8> {
    let get = |name: &str| -> Option<u64> {
        info.lines().find_map(|line| line.strip_prefix(name))?.split_whitespace().next()?.parse().ok()
    };
    let (all, free) = (get("MemTotal:")?, get("MemAvailable:")?);
    (all.saturating_sub(free) * 100).checked_div(all).map(|n| n as u8)
}

#[derive(Default)]
struct Load {
    cpu: VecDeque<u8>,
    memory: VecDeque<u8>,
}

fn push(list: &mut VecDeque<u8>, value: u8) {
    if list.len() == BARS {
        list.pop_front();
    }
    list.push_back(value.min(100));
}

fn fill(canvas: &mut Canvas, [x, y, wide, high]: [i32; 4], color: Rgb) {
    for (x, y) in (y..y + high).flat_map(|y| (x..x + wide).map(move |x| (x, y))) {
        canvas.dot(x, y, color, 255);
    }
}

fn graph(canvas: &mut Canvas, fonts: &mut FontSystem, top: i32, name: &str, list: &VecDeque<u8>, color: Rgb) {
    let now = list.back().copied().unwrap_or(0);
    canvas.text(fonts, &format!("{name}  {now}%"), top, 18.0, true, color);
    let top = top + 28;
    fill(canvas, [MARGIN, top, BAR * BARS as i32, HIGH], PANEL);
    // The newest is on the right.
    for (n, &value) in list.iter().rev().enumerate() {
        let high = (i32::from(value) * HIGH / 100).max(1);
        fill(canvas, [MARGIN + BAR * (BARS - 1 - n) as i32, top + HIGH - high, BAR, high], color);
    }
}

fn draw(fonts: &mut FontSystem, at: Moment, load: &Load, message: Option<(Moment, &Message)>, size: Size) -> Vec<Rgb> {
    let pixels = vec![INK; usize::from(size.width) * usize::from(size.height)];
    let mut canvas = Canvas { size, pixels };
    let time = |at: Moment| format!("{:02}:{:02}", at.hour, at.minute);
    canvas.text(fonts, &time(at), MARGIN, 64.0, true, TEXT);
    let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let name = |names: &[&'static str], n: u8| names.get(usize::from(n)).copied().unwrap_or("?");
    let date = format!("{} {} {}", name(&days, at.weekday), name(&months, at.month.wrapping_sub(1)), at.day);
    canvas.text(fonts, &date, 92, 20.0, false, LILAC);
    graph(&mut canvas, fonts, 128, "CPU", &load.cpu, CYAN);
    graph(&mut canvas, fonts, 212, "RAM", &load.memory, ORCHID);
    fill(&mut canvas, [MARGIN, 300, BAR * BARS as i32, 4], PURPLE);
    let Some((came, message)) = message else {
        canvas.text(fonts, "No messages", 312, 18.0, false, MUTED);
        return canvas.pixels;
    };
    let line = format!("{}  {}", time(came), tidy(&message.app).replace('\n', " "));
    // One line only, or a long name would take the room of the message.
    let line: String = line.chars().take(18).collect();
    canvas.text(fonts, &line, 312, 16.0, true, LILAC);
    let top = canvas.text(fonts, &tidy(&message.title), 334, 20.0, true, TEXT) + 4;
    canvas.text(fonts, &tidy(&message.body), top, 18.0, false, TEXT);
    canvas.pixels
}

/// To look at without the keyboard.
pub fn sample(fonts: &mut FontSystem, message: &Message, size: Size) -> Result<Vec<Rgb>> {
    let mut load = Load::default();
    for n in 0..BARS as i32 {
        push(&mut load.cpu, (50 - (n % 23 - 11).abs() * 4 + n % 5 * 6) as u8);
        push(&mut load.memory, (38 + n / 4) as u8);
    }
    let at = Moment::now()?;
    Ok(draw(fonts, at, &load, Some((at, message)), size))
}

/// A message that is still in the tray.
pub struct Note {
    call: Call,
    number: Option<u32>,
    came: Moment,
    since: Instant,
    message: Message,
}

/// From old to new. The newest is the one that shows.
#[derive(Default)]
pub struct Notes(Vec<Note>);

impl Notes {
    pub fn take(&mut self, event: Event, came: Moment, since: Instant) {
        match event {
            Event::New(call, message) => {
                self.0.push(Note { call, number: None, came, since, message });
                if self.0.len() > MOST {
                    self.0.remove(0);
                }
            }
            Event::Numbered(call, number) => {
                // One that replaces another gets the same number.
                self.0.retain(|note| note.number != Some(number) || note.call == call);
                if let Some(note) = self.0.iter_mut().rfind(|note| note.call == call) {
                    note.number = Some(number);
                }
            }
            Event::Closed(number) => self.0.retain(|note| note.number != Some(number)),
        }
    }

    /// Returns whether any went away.
    pub fn expire(&mut self, now: Instant) -> bool {
        let before = self.0.len();
        self.0.retain(|note| now.saturating_duration_since(note.since) < KEEP);
        self.0.len() != before
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn newest(&self) -> Option<(Moment, &Message)> {
        self.0.last().map(|note| (note.came, &note.message))
    }
}

pub struct Page<'a> {
    fonts: FontSystem,
    messages: Receiver<Event>,
    apps: &'a [&'a str],
    notes: Notes,
    busy: Busy,
    load: Load,
    sampled: Option<Instant>,
    minute: Option<u8>,
    over: bool,
}

impl<'a> Page<'a> {
    pub fn new(fonts: FontSystem, messages: Receiver<Event>, apps: &'a [&'a str]) -> Self {
        Self {
            fonts,
            messages,
            apps,
            notes: Notes::default(),
            busy: Busy::default(),
            load: Load::default(),
            sampled: None,
            minute: None,
            over: false,
        }
    }

    /// Whether the listener has ended, which is how this is stopped.
    pub fn over(&self) -> bool {
        self.over
    }

    fn keep(&mut self, event: Event, at: Moment) {
        if !matches!(&event, Event::New(_, message) if !wanted(self.apps, &message.app)) {
            self.notes.take(event, at, Instant::now());
        }
    }

    /// Between two connections. The whole page is new after it.
    pub fn wait(&mut self, time: Duration) {
        let end = Instant::now() + time;
        loop {
            match self.messages.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(message) => {
                    if let Ok(at) = Moment::now() {
                        self.keep(message, at);
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    self.over = true;
                    break;
                }
            }
        }
        self.sampled = None;
    }

    pub fn next(&mut self, size: Size) -> Next {
        let Ok(at) = Moment::now() else {
            return Next::Same;
        };
        let mut new = self.minute != Some(at.minute);
        loop {
            match self.messages.try_recv() {
                Ok(message) => {
                    self.keep(message, at);
                    new = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.over = true;
                    return Next::Stop;
                }
            }
        }
        new |= self.notes.expire(Instant::now());
        if self.sampled.is_none_or(|last| last.elapsed() >= EVERY) {
            self.sampled = Some(Instant::now());
            let read = |path| std::fs::read_to_string(path).map_err(Error::other).unwrap_or_default();
            push(&mut self.load.cpu, self.busy.read(&read("/proc/stat")).unwrap_or(0));
            push(&mut self.load.memory, memory(&read("/proc/meminfo")).unwrap_or(0));
            new = true;
        }
        if !new {
            return Next::Same;
        }
        self.minute = Some(at.minute);
        Next::Show(draw(&mut self.fonts, at, &self.load, self.notes.newest(), size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::fonts;
    use std::sync::mpsc::channel;

    const SIZE: Size = Size { width: 200, height: 480 };

    fn new(call: u64, app: &str, title: &str) -> Event {
        Event::New((":1.5".into(), call), message(app, title))
    }

    fn title<'a>(notes: &'a Notes) -> Option<&'a str> {
        notes.newest().map(|(_, message)| message.title.as_str())
    }

    #[test]
    fn dismissing_brings_back_the_one_before() {
        let (mut notes, start) = (Notes::default(), Instant::now());
        let at = Moment::now().unwrap();
        let take = |notes: &mut Notes, event| notes.take(event, at, start);
        let number = |call, number| Event::Numbered((":1.5".into(), call), number);
        for event in [new(1, "A", "One"), number(1, 7), new(2, "A", "Two"), number(2, 8)] {
            take(&mut notes, event);
        }
        // Those that are not known, or were from an app that is not wanted.
        for event in [number(9, 99), Event::Closed(99), Event::Closed(0)] {
            take(&mut notes, event);
        }
        assert_eq!(title(&notes), Some("Two"));
        take(&mut notes, Event::Closed(8));
        assert_eq!(title(&notes), Some("One"));
        // A replacement takes the place of the old one, so closing it leaves none.
        for event in [new(3, "A", "One, again"), number(3, 7)] {
            take(&mut notes, event);
        }
        assert_eq!((title(&notes), notes.0.len()), (Some("One, again"), 1));
        take(&mut notes, Event::Closed(7));
        assert_eq!(title(&notes), None);
    }

    #[test]
    fn old_ones_go_away_and_there_are_never_too_many() {
        let (mut notes, start) = (Notes::default(), Instant::now());
        let at = Moment::now().unwrap();
        notes.take(new(1, "A", "Old"), at, start);
        notes.take(new(2, "A", "New"), at, start + Duration::from_secs(60));
        assert!(!notes.expire(start + KEEP - Duration::from_secs(1)));
        assert!(notes.expire(start + KEEP) && title(&notes) == Some("New"));
        assert!(notes.expire(start + KEEP + Duration::from_secs(60)) && title(&notes).is_none());
        (0..200).for_each(|n| notes.take(new(n, "A", "Many"), at, start));
        assert_eq!(notes.0.len(), MOST);
    }

    fn message(app: &str, title: &str) -> Message {
        Message { app: app.into(), title: title.into(), body: "Body".into() }
    }

    #[test]
    fn load_comes_from_the_difference() {
        let mut busy = Busy::default();
        assert_eq!(busy.read("cpu  100 0 100 700 100 0 0 0 50 0\ncpu0 1 1 1 1"), Some(0));
        // 100 more, of which 60 idle and 15 waiting.
        assert_eq!(busy.read("cpu  115 0 110 760 115 0 0 0 99 0\n"), Some(25));
        assert_eq!(busy.read("cpu  115 0 110 760 115 0 0 0 99 0\n"), Some(0));
        assert_eq!((busy.read(""), busy.read("cpu 1 2")), (None, None));
        assert_eq!(memory("MemTotal:  1000 kB\nMemFree: 1 kB\nMemAvailable:  250 kB\n"), Some(75));
        assert_eq!((memory(""), memory("MemTotal: 0 kB\nMemAvailable: 0 kB")), (None, None));
    }

    #[test]
    fn only_changes_are_drawn_and_only_wanted_apps() {
        let (send, messages) = channel();
        let mut page = Page::new(fonts(), messages, &["Signal"]);
        let shows = |next| match next {
            Next::Show(pixels) => Some(pixels),
            _ => None,
        };
        let first = shows(page.next(SIZE)).unwrap();
        assert_eq!(first.len(), 200 * 480);
        page.minute = Moment::now().ok().map(|at| at.minute);
        assert!(shows(page.next(SIZE)).is_none());
        for m in [new(1, "Signal", "One"), new(2, "Bank", "Secret")] {
            send.send(m).unwrap();
        }
        let second = shows(page.next(SIZE)).unwrap();
        assert_eq!(title(&page.notes), Some("One"));
        assert!(first[310 * 200..] != second[310 * 200..]);
        // Dismissed in the tray: the page is as it was before.
        send.send(Event::Numbered((":1.5".into(), 1), 7)).unwrap();
        send.send(Event::Closed(7)).unwrap();
        let third = shows(page.next(SIZE)).unwrap();
        assert!(first[310 * 200..] == third[310 * 200..]);
        drop(send);
        assert!(!page.over() && matches!(page.next(SIZE), Next::Stop) && page.over());
    }

    #[test]
    fn messages_are_kept_while_waiting_and_the_end_is_noticed() {
        let (send, messages) = channel();
        let mut page = Page::new(fonts(), messages, &[]);
        send.send(new(1, "Any", "Waited")).unwrap();
        page.wait(Duration::from_millis(5));
        assert!(!page.over() && title(&page.notes) == Some("Waited"));
        drop(send);
        page.wait(Duration::from_secs(60));
        assert!(page.over());
    }

    #[test]
    fn long_messages_stay_below_the_graphs() {
        let mut fonts = fonts();
        let at = Moment::now().unwrap();
        let mut both = [message("A", "B"), message(&"app\n".repeat(99), &"word ".repeat(200))]
            .map(|m| draw(&mut fonts, at, &Load::default(), Some((at, &m)), SIZE));
        assert!(both[0][..310 * 200] == both[1][..310 * 200]);
        let last = both[1].split_off(468 * 200);
        assert!(last.iter().all(|&pixel| pixel == INK), "outside the margin");
    }
}
