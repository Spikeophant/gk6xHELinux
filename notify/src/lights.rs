//! Keeps a theme on the lights of a Semitek keyboard, such as the GK64, and shows
//! on it that a message came. What a message says is not used.
use crate::music::Music;
use crate::page::Notes;
use crate::watch::Event;
use gk68::rgb::for_leds;
use gk68::screen::Moment;
use gk68::semitek::keys::{places, themed};
use gk68::semitek::light::{Ended, Next, Picture};
use gk68::semitek::remap::{Change, LiveKeys};
use gk68::theme::{Rgb, Theme};
use std::io::{Result, Write};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

const CYBERPASTEL: &str = include_str!("../../themes/cyberpastel.json");

pub fn theme(file: Option<&str>) -> Result<Theme> {
    let text = file.map_or(Ok(CYBERPASTEL.into()), std::fs::read_to_string)?;
    Theme::parse(&serde_json::from_str(&text)?)
}

/// What follows `lights`.
#[derive(Debug, Default, PartialEq)]
pub struct Options<'a> {
    pub theme: Option<&'a str>,
    pub keys: Option<&'a str>,
    pub music: bool,
}

pub const USAGE: &str = "lights [THEME_FILE] [--keys LAYER_FILE] [--music]";

pub fn options<'a>(args: &[&'a str]) -> Option<Options<'a>> {
    let mut out = Options::default();
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        match arg {
            "--keys" if out.keys.is_none() => out.keys = Some(args.next()?),
            "--music" if !out.music => out.music = true,
            file if out.theme.is_none() && !file.starts_with('-') => out.theme = Some(file),
            _ => return None,
        }
    }
    Some(out)
}

/// The keys of a layer file, to use while the lights are on.
pub fn keys(file: Option<&str>) -> Result<LiveKeys> {
    let Some(file) = file else {
        return Ok(LiveKeys::default());
    };
    Ok(Change::layer(&serde_json::from_str(&std::fs::read_to_string(file)?)?)?.live())
}

/// By then a ripple has left the keyboard.
const RIPPLE: Duration = Duration::from_millis(1700);
/// Keys per second, and how wide the ring is in keys.
const SPEED: f32 = 6.0;
const RING: f32 = 1.8;
/// Middle of the keyboard.
const MIDDLE: (f32, f32) = (7.5, 2.5);
// CyberPastel.
const ORCHID: Rgb = [0xf0, 0x91, 0xeb];
const GREEN: Rgb = [0x50, 0xdc, 0x78];
const ESCAPE: usize = 0;

/// A theme, a ripple for each message, and a green Escape until all are dismissed.
pub struct Lights {
    theme: Picture,
    messages: Receiver<Event>,
    notes: Notes,
    music: Option<Music>,
    /// When the newest message came.
    ripple: Option<Instant>,
    /// What the keyboard shows, if it was told already.
    shown: Option<Picture>,
    over: bool,
}

/// How bright the theme is when a ripple starts. Purple and orchid are close.
const DIM: f32 = 0.08;

/// An orchid ring over the dimmed theme, which comes back meanwhile.
fn ripple(picture: &mut Picture, age: Duration) {
    let radius = age.as_secs_f32() * SPEED;
    let color = for_leds(ORCHID);
    let part = (age.as_secs_f32() / RIPPLE.as_secs_f32()).min(1.0);
    let level = DIM + (1.0 - DIM) * part.powi(3);
    for (light, x, y) in places() {
        let off = ((x - MIDDLE.0).hypot(y - MIDDLE.1) - radius).abs();
        let much = (1.0 - off / RING).max(0.0);
        for (now, new) in picture[light].iter_mut().zip(color) {
            let old = f32::from(*now) * level;
            *now = (old + (f32::from(new) - old) * much).round() as u8;
        }
    }
}

impl Lights {
    pub fn new(theme: &Theme, messages: Receiver<Event>, music: Option<Music>) -> Self {
        let notes = Notes::default();
        Self { theme: themed(theme), messages, notes, music, ripple: None, shown: None, over: false }
    }

    /// Whether the listener has ended.
    pub fn over(&self) -> bool {
        self.over
    }

    /// For a new connection, where the keyboard shows nothing yet.
    pub fn again(&mut self) {
        self.shown = None;
    }

    fn hear(&mut self, now: Instant) {
        loop {
            match self.messages.try_recv() {
                Ok(event) => {
                    if let Event::New(_, message) = &event {
                        self.ripple = Some(now);
                        // Only the app. The text stays out of the output, which may end up in a log.
                        println!("A message from {}", message.app);
                    }
                    // The time of day is only for the page of the IF68.
                    if let Ok(at) = Moment::now() {
                        self.notes.take(event, at, now);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.over = true;
                    break;
                }
            }
        }
        self.notes.expire(now);
    }

    pub fn next(&mut self, now: Instant) -> Next {
        self.hear(now);
        if self.over {
            return Next::Stop;
        }
        let mut picture = self.theme;
        if let Some(music) = &mut self.music {
            music.play(&mut picture, now);
        }
        if !self.notes.is_empty() {
            picture[ESCAPE] = for_leds(GREEN);
        }
        if let Some(start) = self.ripple {
            let age = now.saturating_duration_since(start);
            if age < RIPPLE {
                ripple(&mut picture, age);
            } else {
                self.ripple = None;
            }
        }
        if self.shown == Some(picture) {
            return Next::Same;
        }
        self.shown = Some(picture);
        Next::Show(picture)
    }
}

/// Connects again and again until it is stopped.
pub fn run(
    mut connect: impl FnMut() -> Result<Ended>,
    stop: &impl Fn() -> bool,
    sleep: impl Fn(Duration),
    out: &mut impl Write,
) {
    let mut last = String::new();
    while !stop() {
        let wait = match connect() {
            Ok(Ended::Stopped) => break,
            Ok(Ended::Lapsed) => 0,
            // Long enough for the other program to begin.
            Ok(Ended::Wanted) => 3,
            Err(e) => {
                // The same again and again would fill the log.
                if e.to_string() != last {
                    last = e.to_string();
                    let _ = writeln!(out, "Trying again every 5 seconds: {last}");
                }
                5
            }
        };
        // In steps, so a stop does not have to wait for it.
        for _ in 0..wait * 5 {
            if stop() {
                break;
            }
            sleep(Duration::from_millis(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Message;
    use std::cell::Cell;
    use std::io::Error;
    use std::sync::mpsc::channel;

    fn event(number: u64) -> Event {
        let message = Message { app: "test".into(), title: "hi".into(), body: String::new() };
        Event::New((":1".into(), number), message)
    }

    fn shown(next: Next) -> Picture {
        match next {
            Next::Show(picture) => picture,
            _ => panic!("nothing to show"),
        }
    }

    #[test]
    fn a_message_ripples_and_stays_on_escape() {
        let theme = theme(None).unwrap();
        let plain = themed(&theme);
        let (send, messages) = channel();
        let mut lights = Lights::new(&theme, messages, None);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(shown(lights.next(start)) == plain);
        assert!(matches!(lights.next(at(200)), Next::Same));

        send.send(event(1)).unwrap();
        send.send(Event::Numbered((":1".into(), 1), 7)).unwrap();
        let first = shown(lights.next(at(1000)));
        // It begins in the middle, near H, and the corners are only dim until later.
        let ring = |picture: &Picture, light: usize| picture[light][0] > 200;
        assert!(ring(&first, 51) && !ring(&first, 14) && first[14][2] < 30);
        let mut now = first;
        let (mut corner, mut moves) = (false, 0);
        for ms in (1050..2800).step_by(50) {
            if let Next::Show(picture) = lights.next(at(ms)) {
                now = picture;
                moves += 1;
                corner |= ring(&now, 14);
            }
        }
        assert!(corner && moves > 20, "{moves}");

        // Then only Escape is left, until the message is dismissed.
        let mut unread = plain;
        unread[ESCAPE] = for_leds(GREEN);
        assert!(now == unread && unread != plain);
        assert!(matches!(lights.next(at(2900)), Next::Same));
        lights.again();
        assert!(shown(lights.next(at(3000))) == unread);
        send.send(Event::Closed(7)).unwrap();
        assert!(shown(lights.next(at(3200))) == plain);

        drop(send);
        assert!(matches!(lights.next(at(3400)), Next::Stop) && lights.over());
    }

    #[test]
    fn connects_again_until_stopped() {
        let (calls, slept) = (Cell::new(0), Cell::new(Duration::ZERO));
        let connect = || {
            calls.set(calls.get() + 1);
            match calls.get() {
                1 | 2 => Err(Error::other("unplugged")),
                3 => Ok(Ended::Lapsed),
                4 => Ok(Ended::Wanted),
                _ => Ok(Ended::Stopped),
            }
        };
        let mut out = vec![];
        run(connect, &|| false, |time| slept.set(slept.get() + time), &mut out);
        assert_eq!((calls.get(), slept.get()), (5, Duration::from_secs(13)));
        assert_eq!(String::from_utf8(out).unwrap().matches("unplugged").count(), 1);
    }

    #[test]
    fn options_of_lights() {
        let all = Options { theme: Some("a"), keys: Some("b"), music: true };
        assert_eq!(options(&[]), Some(Options::default()));
        assert_eq!(options(&["a", "--keys", "b", "--music"]), Some(all));
        assert_eq!(options(&["--music"]), Some(Options { music: true, ..Default::default() }));
        for bad in [&["--keys"][..], &["a", "b"], &["--key", "b"], &["a", "--keys"], &["--music", "--music"]] {
            assert_eq!(options(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_stop_does_not_wait() {
        let steps = Cell::new(0);
        let sleep = |_| steps.set(steps.get() + 1);
        run(|| Err(Error::other("unplugged")), &|| steps.get() == 2, sleep, &mut vec![]);
        assert_eq!(steps.get(), 2);
    }
}
