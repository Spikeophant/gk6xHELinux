//! Runs one key write on its own thread and talks to the window by channel.
//! The library does the checking, saving and undoing.
use gk68::live::Port;
use gk68::live_keymap::{key_restore, key_set};
use gk68::{Device, Result, backup_path, discover, save};
use iced::futures::Stream;
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use std::io::{LineWriter, Write};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Seconds to type the phrase before the change is undone.
pub const SECONDS: u64 = 60;

#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Set(Vec<(usize, u32)>),
    /// Path of a backup that an earlier Set saved.
    Restore(String),
}

#[derive(Clone, Debug)]
pub enum Event {
    Line(String),
    Saved(String),
    /// The change is live. Type this phrase to keep it.
    Ask(&'static str),
    Left(u64),
    Done(std::result::Result<(), String>),
}

struct Lines(UnboundedSender<Event>);

impl Write for Lines {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        for line in String::from_utf8_lossy(data).lines() {
            let _ = self.0.unbounded_send(Event::Line(line.trim().into()));
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

/// True only for a yes in time. A closed window counts as no.
fn wait(events: &UnboundedSender<Event>, answers: &Receiver<bool>, tick: Duration) -> bool {
    for left in (1..=SECONDS).rev() {
        if events.unbounded_send(Event::Left(left)).is_err() {
            return false;
        }
        match answers.recv_timeout(tick) {
            Ok(answer) => return answer,
            Err(RecvTimeoutError::Disconnected) => return false,
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
    false
}

pub fn run<P: Port>(
    open: impl FnOnce() -> Result<P>,
    order: Order,
    path: impl FnOnce() -> Result<String>,
    events: &UnboundedSender<Event>,
    answers: &Receiver<bool>,
    pause: impl Fn(Duration),
    tick: Duration,
) {
    let mut out = LineWriter::new(Lines(events.clone()));
    let result = (|| match order {
        Order::Set(changes) => {
            let path = path()?;
            let keep = |v: &_| {
                save(&path, v)?;
                let _ = events.unbounded_send(Event::Saved(path.clone()));
                Ok(())
            };
            let confirm = |phrase| {
                let _ = events.unbounded_send(Event::Ask(phrase));
                Ok(wait(events, answers, tick))
            };
            key_set(&mut open()?, &changes, keep, confirm, pause, &mut out)
        }
        Order::Restore(path) => {
            let file = serde_json::from_slice(&std::fs::read(path)?)?;
            key_restore(&mut open()?, &file, pause, &mut out)
        }
    })();
    let _ = events.unbounded_send(Event::Done(result.map_err(|e| e.to_string())));
}

static WORKER: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// Starts writing to the real keyboard.
pub fn start(order: Order, answers: Receiver<bool>) -> impl Stream<Item = Event> {
    let (events, stream) = unbounded();
    let worker = std::thread::spawn(move || {
        let open = || Device::open(&discover()?);
        let path = || backup_path("keymap");
        let tick = Duration::from_secs(1);
        run(open, order, path, &events, &answers, std::thread::sleep, tick);
    });
    *WORKER.lock().unwrap() = Some(worker);
    stream
}

/// Called after the window is gone, so the process never ends mid-write.
pub fn finish() {
    let worker = WORKER.lock().unwrap().take();
    if let Some(worker) = worker {
        let _ = worker.join();
    }
}
