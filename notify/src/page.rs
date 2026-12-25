//! A page with the time, the load of the computer and the latest message.
use crate::card::{Canvas, INK, MARGIN, Message, PURPLE, tidy};
use crate::watch::wanted;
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

fn draw(fonts: &mut FontSystem, at: Moment, load: &Load, message: Option<&(Moment, Message)>, size: Size) -> Vec<Rgb> {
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
        canvas.text(fonts, "No messages yet", 312, 18.0, false, MUTED);
        return canvas.pixels;
    };
    let line = format!("{}  {}", time(*came), tidy(&message.app).replace('\n', " "));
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
    Ok(draw(fonts, at, &load, Some(&(at, message.clone())), size))
}

pub struct Page<'a> {
    fonts: FontSystem,
    messages: Receiver<Message>,
    apps: &'a [&'a str],
    latest: Option<(Moment, Message)>,
    busy: Busy,
    load: Load,
    sampled: Option<Instant>,
    minute: Option<u8>,
    over: bool,
}

impl<'a> Page<'a> {
    pub fn new(fonts: FontSystem, messages: Receiver<Message>, apps: &'a [&'a str]) -> Self {
        Self {
            fonts,
            messages,
            apps,
            latest: None,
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

    fn keep(&mut self, message: Message, at: Moment) {
        if wanted(self.apps, &message.app) {
            self.latest = Some((at, message));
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
        Next::Show(draw(&mut self.fonts, at, &self.load, self.latest.as_ref(), size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::fonts;
    use std::sync::mpsc::channel;

    const SIZE: Size = Size { width: 200, height: 480 };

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
        for m in [message("Signal", "One"), message("Bank", "Secret")] {
            send.send(m).unwrap();
        }
        let second = shows(page.next(SIZE)).unwrap();
        assert_eq!(page.latest.as_ref().unwrap().1.title, "One");
        assert!(first[310 * 200..] != second[310 * 200..]);
        drop(send);
        assert!(!page.over() && matches!(page.next(SIZE), Next::Stop) && page.over());
    }

    #[test]
    fn messages_are_kept_while_waiting_and_the_end_is_noticed() {
        let (send, messages) = channel();
        let mut page = Page::new(fonts(), messages, &[]);
        send.send(message("Any", "Waited")).unwrap();
        page.wait(Duration::from_millis(5));
        assert!(!page.over() && page.latest.as_ref().unwrap().1.title == "Waited");
        drop(send);
        page.wait(Duration::from_secs(60));
        assert!(page.over());
    }

    #[test]
    fn long_messages_stay_below_the_graphs() {
        let mut fonts = fonts();
        let at = Moment::now().unwrap();
        let mut both = [message("A", "B"), message(&"app\n".repeat(99), &"word ".repeat(200))]
            .map(|m| draw(&mut fonts, at, &Load::default(), Some(&(at, m)), SIZE));
        assert!(both[0][..310 * 200] == both[1][..310 * 200]);
        let last = both[1].split_off(468 * 200);
        assert!(last.iter().all(|&pixel| pixel == INK), "outside the margin");
    }
}
