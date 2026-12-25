//! Runs one write on its own thread and talks to the window by channel.
//! The library does the checking, saving and undoing.
use gk68::live::{Port, paint_effects, read_lights, rgb_restore, rgb_set};
use gk68::live_debounce::{debounce_restore, debounce_set};
use gk68::live_keymap::{fn_restore, fn_set, key_restore, key_set};
use gk68::live_options::{Change, option_restore, option_set};
use gk68::live_profile::{profile_restore, profile_set, read_profile};
use gk68::live_switch::{PHRASE, Switches, switches_restore, switches_set};
use gk68::live_theme::{theme_restore, theme_set};
use gk68::rgb::{self, Lights, Paint};
use gk68::theme::{Picture, show_args};
use gk68::if68::IF68;
use gk68::semitek::{self, layer::{Layer, Memory}, remap};
use gk68::screen::{self, Moment};
use gk68::{live_via, via};
use gk68::{Device, Result, backup_path, discover, save};
use crate::Keyboard;
use crate::settings::{self, Settings};
use iced::futures::Stream;
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use std::io::{Error, LineWriter, Write};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Seconds to type the phrase before the change is undone.
pub const SECONDS: u64 = 60;

/// What a change touches, and so which backup can undo it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Keys,
    Fn,
    Lights,
    /// Every effect. A backup covers only the one that was showing.
    Paint,
    Theme,
    Debounce,
    Switches,
    Option,
    Profile,
    /// Keys and the knob of a VIA keyboard. Its backups always hold everything.
    ViaKeys(Keyboard),
    ViaLights(Keyboard),
    /// The clock on the screen of the IF68. Has a backup only if it went wrong.
    Clock,
    /// Keys, Fn combos and macros of layer 3 of the GK64. Has a backup only if this
    /// computer knew what was there.
    Gk64Layer,
    /// Never has a backup.
    Gk64Lights,
}

impl Kind {
    pub fn keyboard(self) -> Keyboard {
        match self {
            Kind::ViaKeys(keyboard) | Kind::ViaLights(keyboard) => keyboard,
            Kind::Clock => Keyboard::If68,
            Kind::Gk64Layer | Kind::Gk64Lights => Keyboard::Gk64,
            _ => Keyboard::Gk68,
        }
    }

    pub fn lighting(self) -> bool {
        matches!(self, Kind::Lights | Kind::Paint | Kind::Theme)
    }
}

/// A backup saved by an earlier order.
#[derive(Clone, Debug, PartialEq)]
pub struct Backup {
    pub kind: Kind,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// The profile they were planned for, and the changes.
    Keys(u8, Vec<(usize, u32)>),
    /// Which Fn map, and its changes.
    Fn(u8, Vec<(usize, u32)>),
    /// The same flags as rgb-set.
    Lights(Vec<String>),
    Paint(Paint),
    /// A theme for slot 4 and the brightness to show it at.
    Theme(Box<Picture>, u8),
    Debounce(u8),
    Switches(Switches),
    Option(Change),
    /// Switch to this one, 0 to 3.
    Profile(u8),
    /// For a VIA keyboard.
    ViaKeys(Keyboard, live_via::Change),
    ViaLights(Keyboard, live_via::Change),
    /// Set the screen to the time of this computer.
    Clock,
    Gk64Layer(Layer),
    Gk64Lights(Box<semitek::light::Picture>),
    Restore(Backup),
}

impl Order {
    pub fn kind(&self) -> Kind {
        match self {
            Order::Keys(..) => Kind::Keys,
            Order::Fn(..) => Kind::Fn,
            Order::Lights(_) => Kind::Lights,
            Order::Paint(_) => Kind::Paint,
            Order::Theme(..) => Kind::Theme,
            Order::Debounce(_) => Kind::Debounce,
            Order::Switches(_) => Kind::Switches,
            Order::Option(_) => Kind::Option,
            Order::Profile(_) => Kind::Profile,
            Order::ViaKeys(keyboard, _) => Kind::ViaKeys(*keyboard),
            Order::ViaLights(keyboard, _) => Kind::ViaLights(*keyboard),
            Order::Clock => Kind::Clock,
            Order::Gk64Layer(_) => Kind::Gk64Layer,
            Order::Gk64Lights(_) => Kind::Gk64Lights,
            Order::Restore(backup) => backup.kind,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Line(String),
    Saved(String),
    /// The change is live. Type this phrase to keep it.
    Ask(&'static str),
    Left(u64),
    /// The lighting after an order that may have changed it.
    Lights(Lights),
    /// Debounce and switch types after an order that may have changed them.
    Settings(Settings),
    /// The active profile after an order that may have switched it.
    Profile(u8),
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
    path: impl FnOnce(&str) -> Result<String>,
    events: &UnboundedSender<Event>,
    answers: &Receiver<bool>,
    pause: impl Fn(Duration),
    tick: Duration,
) {
    let mut out = LineWriter::new(Lines(events.clone()));
    let kind = order.kind();
    let result = open().and_then(|mut dev| {
        let result = carry_out(&mut dev, order, path, events, answers, pause, tick, &mut out);
        // Also after a failure, so the window shows what is really there.
        if kind.lighting()
            && let Ok(lights) = read_lights(&mut dev)
        {
            let _ = events.unbounded_send(Event::Lights(lights));
        }
        if matches!(kind, Kind::Debounce | Kind::Switches | Kind::Option) {
            let _ = events.unbounded_send(Event::Settings(settings::read(&mut dev)));
        }
        if kind == Kind::Profile
            && let Ok(profile) = read_profile(&mut dev)
        {
            let _ = events.unbounded_send(Event::Profile(profile));
        }
        result
    });
    let _ = events.unbounded_send(Event::Done(result.map_err(|e| e.to_string())));
}

/// The same for a VIA keyboard. The window reads it again afterwards by itself.
pub fn run_via<L: via::Link>(
    board: &via::Board,
    open: impl FnOnce() -> Result<L>,
    order: Order,
    path: impl FnOnce(&str) -> Result<String>,
    events: &UnboundedSender<Event>,
    answers: &Receiver<bool>,
    pause: impl Fn(Duration),
    tick: Duration,
) {
    let out = &mut LineWriter::new(Lines(events.clone()));
    let kind = order.kind();
    let keep = |v: &_| {
        let path = path(if kind.keyboard() == Keyboard::Ut472 { "ut472" } else { "if68" })?;
        save(&path, v)?;
        let _ = events.unbounded_send(Event::Saved(path));
        Ok(())
    };
    let confirm = |phrase| {
        let _ = events.unbounded_send(Event::Ask(phrase));
        Ok(wait(events, answers, tick))
    };
    // The order names its keyboard, so it can only go there.
    let right = kind.keyboard().via().is_some_and(|own| own.usb.name == board.usb.name);
    let open = || if right { open() } else { Err(wrong_keyboard()) };
    let result = open().and_then(|mut dev| match order {
        Order::ViaKeys(_, change) | Order::ViaLights(_, change) => {
            live_via::set(&mut dev, board, &change, keep, confirm, pause, out)
        }
        Order::Restore(Backup { path, .. }) => {
            let file = serde_json::from_slice(&std::fs::read(path)?)?;
            live_via::restore(&mut dev, board, &file, pause, out)
        }
        _ => Err(wrong_keyboard()),
    });
    let _ = events.unbounded_send(Event::Done(result.map_err(|e| e.to_string())));
}

/// Sets the clock on the screen, which is a USB device of its own.
pub fn run_clock<P: screen::Port, L: screen::Panel>(
    connect: impl FnMut() -> Result<P>,
    panel: impl FnMut() -> Result<Option<L>>,
    now: impl Fn() -> Result<Moment>,
    path: impl FnOnce(&str) -> Result<String>,
    events: &UnboundedSender<Event>,
    pause: impl Fn(Duration),
) {
    let out = &mut LineWriter::new(Lines(events.clone()));
    let keep = |v: &_| {
        let path = path("if68")?;
        save(&path, v)?;
        let _ = events.unbounded_send(Event::Saved(path));
        Ok(())
    };
    let result = screen::clock(connect, panel, &IF68, now, keep, pause, out);
    let _ = events.unbounded_send(Event::Done(result.map_err(|e| e.to_string())));
}

/// The same for the GK64, whose layer 3 cannot be read, only remembered.
#[allow(clippy::too_many_arguments)]
pub fn run_gk64<P: semitek::light::Port>(
    open: impl FnOnce() -> Result<P>,
    memory: &Memory,
    order: Order,
    path: impl FnOnce(&str) -> Result<String>,
    events: &UnboundedSender<Event>,
    answers: &Receiver<bool>,
    pause: impl Fn(Duration),
    tick: Duration,
) {
    let out = &mut LineWriter::new(Lines(events.clone()));
    let confirm = |phrase: &'static str| {
        let _ = events.unbounded_send(Event::Ask(phrase));
        Ok(wait(events, answers, tick))
    };
    let result = open().and_then(|mut dev| match order {
        Order::Gk64Layer(layer) => {
            let change = remap::Change::of(&layer)?;
            if let Some(old) = memory.layer() {
                let path = path("gk64")?;
                save(&path, &old.json())?;
                let _ = events.unbounded_send(Event::Saved(path));
            }
            remap::save(&mut dev, &change, memory, confirm, pause, out)
        }
        Order::Restore(Backup { kind: Kind::Gk64Layer, path }) => {
            let change = remap::Change::layer(&serde_json::from_slice(&std::fs::read(path)?)?)?;
            remap::save(&mut dev, &change, memory, confirm, pause, out)
        }
        Order::Gk64Lights(picture) => semitek::saved::save(&mut dev, &picture, pause, out),
        _ => Err(wrong_keyboard()),
    });
    let _ = events.unbounded_send(Event::Done(result.map_err(|e| e.to_string())));
}

fn wrong_keyboard() -> Error {
    Error::other("This change is for the other keyboard. Nothing was written")
}

#[allow(clippy::too_many_arguments)]
fn carry_out(
    dev: &mut impl Port,
    order: Order,
    path: impl FnOnce(&str) -> Result<String>,
    events: &UnboundedSender<Event>,
    answers: &Receiver<bool>,
    pause: impl Fn(Duration),
    tick: Duration,
    out: &mut impl Write,
) -> Result<()> {
    let keep = |prefix: &str, v: &_| {
        let path = path(prefix)?;
        save(&path, v)?;
        let _ = events.unbounded_send(Event::Saved(path));
        Ok(())
    };
    let confirm = |phrase| {
        let _ = events.unbounded_send(Event::Ask(phrase));
        Ok(wait(events, answers, tick))
    };
    match order {
        Order::Keys(profile, changes) => {
            key_set(dev, Some(profile), &changes, |v| keep("keymap", v), confirm, pause, out)
        }
        Order::Fn(os, changes) => fn_set(dev, os, &changes, |v| keep("keymap", v), pause, out),
        Order::Lights(args) => rgb_set(dev, &rgb::parse(&args)?, |v| keep("rgb", v), pause, out),
        Order::Paint(paint) => paint_effects(dev, paint, |v| keep("rgb", v), pause, out),
        Order::Theme(picture, level) => {
            let show = rgb::parse(&show_args(Some(&level.to_string())))?;
            theme_set(dev, &picture, &show, |v| keep("theme", v), pause, out)
        }
        Order::Debounce(value) => debounce_set(dev, value, |v| keep("debounce", v), pause, out),
        Order::Switches(to) => {
            switches_set(dev, to, |v| keep("switch-all", v), || confirm(PHRASE), pause, out)
        }
        Order::Option(change) => {
            option_set(dev, change, |v| keep("option", v), confirm, pause, out)
        }
        Order::Profile(n) => {
            profile_set(dev, n, |v| keep("profile", v), confirm, pause, out)
        }
        Order::ViaKeys(..) | Order::ViaLights(..) | Order::Clock | Order::Gk64Layer(_) | Order::Gk64Lights(_) => Err(wrong_keyboard()),
        Order::Restore(Backup { kind, path }) => {
            let file = serde_json::from_slice(&std::fs::read(path)?)?;
            match kind {
                Kind::Keys => key_restore(dev, &file, pause, out),
                Kind::Fn => fn_restore(dev, &file, pause, out),
                Kind::Lights | Kind::Paint => rgb_restore(dev, &file, pause, out),
                Kind::Theme => theme_restore(dev, &file, pause, out),
                Kind::Debounce => debounce_restore(dev, &file, pause, out),
                Kind::Option => option_restore(dev, &file, pause, out),
                Kind::Profile => profile_restore(dev, &file, confirm, pause, out),
                Kind::Switches => switches_restore(dev, &file, || confirm(PHRASE), pause, out),
                Kind::ViaKeys(_) | Kind::ViaLights(_) | Kind::Clock | Kind::Gk64Layer | Kind::Gk64Lights => Err(wrong_keyboard()),
            }
        }
    }
}

static WORKER: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// Starts writing to the real keyboard.
pub fn start(order: Order, answers: Receiver<bool>) -> impl Stream<Item = Event> {
    let (events, stream) = unbounded();
    let worker = std::thread::spawn(move || {
        let path = |prefix: &str| backup_path(prefix);
        let (pause, tick) = (std::thread::sleep, Duration::from_secs(1));
        if order == Order::Clock {
            let connect = || via::Device::open(&IF68);
            return run_clock(connect, via::Lcd::open, Moment::now, path, &events, pause);
        }
        match order.kind().keyboard() {
            Keyboard::Gk68 => {
                let open = || Device::open(&discover()?);
                run(open, order, path, &events, &answers, pause, tick);
            }
            keyboard @ (Keyboard::If68 | Keyboard::Ut472) => {
                let board = keyboard.via().expect("a VIA keyboard");
                let open = || via::Device::open(board);
                run_via(board, open, order, path, &events, &answers, pause, tick);
            }
            Keyboard::Gk64 => match Memory::here() {
                Ok(memory) => {
                    run_gk64(semitek::Device::open, &memory, order, path, &events, &answers, pause, tick);
                }
                Err(e) => _ = events.unbounded_send(Event::Done(Err(e.to_string()))),
            },
        }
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
