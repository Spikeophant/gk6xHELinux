//! Turns the GK68 one solid color while a message of a chosen app is unread. It
//! writes the lighting twice for that, however many more come meanwhile.
use crate::page::Notes;
use crate::watch::{Event, wanted};
use gk68::live_alert::{Begun, Ended, begin, end};
use gk68::screen::Moment;
use gk68::{Device, discover};
use std::io::{Error, Result, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

pub const USAGE: &str = "alert APP... | alert-test --write";
/// CyberPastel's green, as Escape has it on the GK64.
const COLOR: &str = "#50dc78";
/// At least this long from one alert to the next, to write less.
const APART: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(5);

pub trait Board {
    fn light(&mut self) -> Result<Begun>;
    fn back(&mut self) -> Result<Ended>;
    /// Whether something is saved that was not put back.
    fn pending(&self) -> bool;
}

/// Opens the keyboard only for as long as it takes, so other programs can use it.
pub struct Gk68(PathBuf);

impl Gk68 {
    pub fn new() -> Result<Self> {
        Ok(Self(gk68::alert_file()?))
    }
}

impl Board for Gk68 {
    fn light(&mut self) -> Result<Begun> {
        let path = self.0.to_str().ok_or_else(|| Error::other("State directory is not valid UTF-8"))?;
        let mut dev = Device::open(&discover()?)?;
        begin(&mut dev, COLOR, |v| gk68::save(path, v), std::thread::sleep)
    }

    fn back(&mut self) -> Result<Ended> {
        let mut dev = Device::open(&discover()?)?;
        let result = (|| end(&mut dev, &serde_json::from_slice(&std::fs::read(&self.0)?)?, std::thread::sleep))();
        let ended = result.map_err(|e| Error::other(format!("{} is not back yet: {e}", self.0.display())))?;
        std::fs::remove_file(&self.0)?;
        Ok(ended)
    }

    fn pending(&self) -> bool {
        self.0.exists()
    }
}

pub struct Alerts<'a> {
    apps: &'a [&'a str],
    messages: Receiver<Event>,
    notes: Notes,
    /// A message came that no alert was shown for.
    fresh: bool,
    /// Put the lighting back even with messages unread: left from the last time, or a failure.
    undo: bool,
    lit: Option<Instant>,
    again: Option<Instant>,
    said: String,
    over: bool,
}

impl<'a> Alerts<'a> {
    pub fn new(apps: &'a [&'a str], messages: Receiver<Event>) -> Self {
        let notes = Notes::default();
        Self { apps, messages, notes, fresh: false, undo: true, lit: None, again: None, said: String::new(), over: false }
    }

    /// Whether the listener has ended.
    pub fn over(&self) -> bool {
        self.over
    }

    fn hear(&mut self, now: Instant) {
        loop {
            match self.messages.try_recv() {
                Ok(event) => {
                    if let Event::New(_, message) = &event {
                        if !wanted(self.apps, &message.app) {
                            continue;
                        }
                        self.fresh = true;
                    }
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
        self.fresh &= !self.notes.is_empty();
    }

    /// Does at most one thing with the keyboard.
    pub fn step(&mut self, board: &mut impl Board, now: Instant, out: &mut impl Write) {
        self.hear(now);
        if self.again.is_some_and(|again| now < again) {
            return;
        }
        let soon = self.lit.is_some_and(|lit| now.saturating_duration_since(lit) < APART);
        let pending = board.pending();
        // Nothing is left from the last time, so what follows is an ordinary alert.
        self.undo &= pending;
        let done = if pending {
            if !self.undo && !self.notes.is_empty() {
                // It is lit already.
                self.fresh = false;
                return;
            }
            board.back().map(|ended| match ended {
                Ended::Back => "The lighting from before is back",
                Ended::Changed => "The lighting was changed meanwhile, so it stays",
            })
        } else if self.fresh && !soon {
            // The output may end up in a log, so it says nothing about the message.
            board.light().map(|begun| match begun {
                Begun::Lit => "A message. The keyboard is green until it is dismissed",
                Begun::Off => "A message, but the lighting is off and stays off",
                Begun::Same => "A message, but the keyboard is green already",
            })
        } else {
            return;
        };
        match done {
            Ok(what) => {
                let _ = writeln!(out, "{what}");
                if board.pending() {
                    self.lit = Some(now);
                }
                // What is still unread after an undo may be shown again.
                self.fresh &= self.undo;
                self.undo = false;
                self.again = None;
                self.said.clear();
            }
            Err(e) => {
                // Without anything saved nothing was written, so it is only tried again.
                self.undo = board.pending() && (self.undo || self.fresh);
                self.fresh &= !self.undo;
                self.again = Some(now + RETRY);
                // The same again and again would fill the log.
                if e.to_string() != self.said {
                    self.said = e.to_string();
                    let _ = writeln!(out, "Trying again every 5 seconds: {}", self.said);
                }
            }
        }
    }
}

/// Before the program ends. What cannot be put back now is at the next start.
pub fn leave(board: &mut impl Board, sleep: impl Fn(Duration), out: &mut impl Write) -> Result<()> {
    let mut last = Ok(());
    for wait in [0, 1, 2] {
        if !board.pending() {
            return Ok(());
        }
        sleep(Duration::from_secs(wait));
        last = board.back().map(|_| ());
    }
    if last.is_err() {
        let _ = writeln!(out, "The next start of alert puts the lighting back.");
    }
    last
}

/// Green for 5 seconds, once.
pub fn test(board: &mut impl Board, sleep: impl Fn(Duration), out: &mut impl Write) -> Result<()> {
    if board.pending() {
        board.back()?;
        let _ = writeln!(out, "Put back the lighting of an earlier alert first");
    }
    let begun = board.light();
    if let Ok(Begun::Lit) = begun {
        let _ = writeln!(out, "Green and verified. Back in 5 seconds.");
        sleep(Duration::from_secs(5));
    }
    leave(board, sleep, out)?;
    match begun? {
        Begun::Lit => Ok(()),
        Begun::Off => Err(Error::other("The lighting is off. Turn it on first. Nothing was written")),
        Begun::Same => Err(Error::other("The keyboard is this green already. Nothing was written")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Message;
    use std::sync::mpsc::{Sender, channel};

    #[derive(Default)]
    struct Fake {
        saved: bool,
        lights: usize,
        backs: usize,
        /// Not plugged in.
        away: bool,
        /// Lighting fails after the backup was saved.
        breaks: bool,
        off: bool,
    }

    impl Board for Fake {
        fn light(&mut self) -> Result<Begun> {
            if self.away {
                return Err(Error::other("not found"));
            }
            if self.off {
                return Ok(Begun::Off);
            }
            assert!(!self.saved, "a backup would be lost");
            self.lights += 1;
            self.saved = true;
            if self.breaks { Err(Error::other("read back")) } else { Ok(Begun::Lit) }
        }
        fn back(&mut self) -> Result<Ended> {
            if self.away {
                return Err(Error::other("not found"));
            }
            assert!(self.saved);
            self.saved = false;
            self.backs += 1;
            Ok(Ended::Back)
        }
        fn pending(&self) -> bool {
            self.saved
        }
    }

    fn send(to: &Sender<Event>, app: &str, number: u32) {
        let call = (":1".to_string(), u64::from(number));
        let message = Message { app: app.into(), title: "secret".into(), body: "words".into() };
        to.send(Event::New(call.clone(), message)).unwrap();
        to.send(Event::Numbered(call, number)).unwrap();
    }

    struct Run<'a> {
        alerts: Alerts<'a>,
        start: Instant,
        out: Vec<u8>,
    }

    impl Run<'_> {
        /// Steps at this second. Returns how often it was lit and put back so far.
        fn at(&mut self, board: &mut Fake, second: u64) -> (usize, usize) {
            self.alerts.step(board, self.start + Duration::from_secs(second), &mut self.out);
            (board.lights, board.backs)
        }
    }

    fn run() -> (Sender<Event>, Run<'static>) {
        let (to, messages) = channel();
        (to, Run { alerts: Alerts::new(&["Signal"], messages), start: Instant::now(), out: vec![] })
    }

    #[test]
    fn green_from_the_first_message_until_all_are_dismissed() {
        let (to, mut run) = run();
        let mut board = Fake::default();
        send(&to, "Other", 1);
        assert_eq!(run.at(&mut board, 0), (0, 0));
        send(&to, "signal", 2);
        assert_eq!(run.at(&mut board, 1), (1, 0));
        for n in 3..20 {
            send(&to, "Signal", n);
            assert_eq!(run.at(&mut board, 2), (1, 0));
        }
        for n in 2..19 {
            to.send(Event::Closed(n)).unwrap();
        }
        assert_eq!(run.at(&mut board, 3), (1, 0));
        to.send(Event::Closed(19)).unwrap();
        assert_eq!(run.at(&mut board, 4), (1, 1));
        // The next one waits until 30 s after the last.
        send(&to, "Signal", 20);
        assert_eq!(run.at(&mut board, 5), (1, 1));
        assert_eq!(run.at(&mut board, 30), (1, 1));
        assert_eq!(run.at(&mut board, 31), (2, 1));
        // And goes away after 15 minutes.
        assert_eq!(run.at(&mut board, 5 + 14 * 60), (2, 1));
        assert_eq!(run.at(&mut board, 6 + 15 * 60), (2, 2));
        assert_eq!(run.at(&mut board, 7 + 15 * 60), (2, 2));
        let out = String::from_utf8(run.out).unwrap();
        assert!(!out.contains("secret") && !out.contains("words"));
    }

    #[test]
    fn a_message_dismissed_at_once_writes_nothing() {
        let (to, mut run) = run();
        send(&to, "Signal", 1);
        to.send(Event::Closed(1)).unwrap();
        assert_eq!(run.at(&mut Fake::default(), 0), (0, 0));
    }

    #[test]
    fn what_was_left_lit_is_put_back_first() {
        let (to, mut run) = run();
        let mut board = Fake { saved: true, ..Fake::default() };
        send(&to, "Signal", 1);
        assert_eq!(run.at(&mut board, 0), (0, 1));
        assert_eq!(run.at(&mut board, 1), (1, 1));
        assert_eq!(run.at(&mut board, 2), (1, 1));
    }

    #[test]
    fn waits_for_a_keyboard_that_is_away() {
        let (to, mut run) = run();
        let mut board = Fake { away: true, ..Fake::default() };
        send(&to, "Signal", 1);
        run.at(&mut board, 0);
        run.at(&mut board, 6);
        board.away = false;
        assert_eq!(run.at(&mut board, 7), (0, 0));
        assert_eq!(run.at(&mut board, 12), (1, 0));
        // Unplugged while it is lit.
        board.away = true;
        to.send(Event::Closed(1)).unwrap();
        run.at(&mut board, 13);
        board.away = false;
        assert_eq!(run.at(&mut board, 19), (1, 1));
        assert_eq!(String::from_utf8(run.out).unwrap().matches("not found").count(), 2);
    }

    #[test]
    fn a_failed_alert_is_undone_and_not_repeated() {
        let (to, mut run) = run();
        let mut board = Fake { breaks: true, ..Fake::default() };
        send(&to, "Signal", 1);
        assert_eq!(run.at(&mut board, 0), (1, 0));
        assert_eq!(run.at(&mut board, 5), (1, 1));
        assert_eq!(run.at(&mut board, 100), (1, 1));
    }

    #[test]
    fn nothing_when_the_lighting_is_off() {
        let (to, mut run) = run();
        let mut board = Fake { off: true, ..Fake::default() };
        send(&to, "Signal", 1);
        run.at(&mut board, 0);
        board.off = false;
        assert_eq!(run.at(&mut board, 100), (0, 0));
    }

    #[test]
    fn the_first_alert_counts_for_the_time_between_two() {
        let (to, mut run) = run();
        let mut board = Fake::default();
        send(&to, "Signal", 1);
        assert_eq!(run.at(&mut board, 0), (1, 0));
        to.send(Event::Closed(1)).unwrap();
        assert_eq!(run.at(&mut board, 1), (1, 1));
        send(&to, "Signal", 2);
        assert_eq!(run.at(&mut board, 29), (1, 1));
        assert_eq!(run.at(&mut board, 30), (2, 1));
    }

    #[test]
    fn leaving_and_testing_put_it_back() {
        let mut board = Fake { saved: true, ..Fake::default() };
        leave(&mut board, |_| (), &mut vec![]).unwrap();
        assert_eq!((board.saved, board.backs), (false, 1));
        test(&mut board, |_| (), &mut vec![]).unwrap();
        assert_eq!((board.saved, board.lights, board.backs), (false, 1, 2));
        let mut away = Fake { saved: true, away: true, ..Fake::default() };
        assert!(leave(&mut away, |_| (), &mut vec![]).is_err() && away.saved);
        let mut broken = Fake { breaks: true, ..Fake::default() };
        assert!(test(&mut broken, |_| (), &mut vec![]).is_err() && !broken.saved);
        let mut off = Fake { off: true, ..Fake::default() };
        assert!(test(&mut off, |_| (), &mut vec![]).is_err());
    }
}
