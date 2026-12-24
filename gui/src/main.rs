//! Shows the keys the board really holds, plans remaps and writes them.
//! Writing goes through the library's key_set and key_restore only.
mod board;
mod writer;

use gk68::decode::{binding, position};
use gk68::keymap::{actions, command, is_target, phrase};
use gk68::layout::{BASE, MAC, WIN};
use gk68::live_keymap::{Keys, STUCK, read_keys};
use gk68::live_switch::same_typed;
use iced::widget::{button, column, combo_box, container, row, scrollable, space, text, text_input};
use iced::{Background, Border, Center, Color, Element, Fill, Task, Theme, border, clipboard, theme, window};
use std::collections::BTreeMap;
use std::sync::mpsc::{Sender, channel};
use writer::{Event, Order};

// CyberPastel, desktop surfaces.
const BG: Color = iced::color!(0x1A1A2E);
const RAISED: Color = iced::color!(0x24243A);
const PANEL: Color = iced::color!(0x2C2C46);
const EDGE: Color = iced::color!(0x36364E);
const TEXT: Color = iced::color!(0xEBEBFF);
const MUTED: Color = iced::color!(0x8C8CB4);
const PURPLE: Color = iced::color!(0x7850DC);
const LILAC: Color = iced::color!(0xC8A5FF);
const ORCHID: Color = iced::color!(0xF091EB);
const CYAN: Color = iced::color!(0x64E1D2);
const SUCCESS: Color = iced::color!(0x50DC78);
const ERROR: Color = iced::color!(0xF06478);

const SCALE: f32 = 1.3;
const PHRASE_BOX: &str = "phrase";

#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Main,
    FnWin,
    FnMac,
}

/// An assignable action, shown by name in the search box.
#[derive(Clone, Debug, PartialEq)]
struct Choice(u32);

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("None (turn the key off)"),
            value => f.write_str(&binding(value)),
        }
    }
}

enum Status {
    Reading,
    Ready(Keys),
    Failed(String),
}

/// A write in progress. Dropping `answer` undoes the change.
struct Job {
    restoring: bool,
    answer: Sender<bool>,
    lines: Vec<String>,
    saved: Option<String>,
    ask: Option<&'static str>,
    left: u64,
    typed: String,
    wrong: bool,
    answered: bool,
    closing: bool,
}

struct App {
    job: Option<Job>,
    /// How the last write ended.
    outcome: Option<Result<&'static str, String>>,
    /// Backup from before the last change that may still be on the board.
    undo: Option<String>,
    status: Status,
    view: View,
    selected: Option<usize>,
    planned: BTreeMap<usize, u32>,
    choices: combo_box::State<Choice>,
    copied: bool,
}

#[derive(Clone, Debug)]
enum Message {
    Read,
    Loaded(Result<Keys, String>),
    Show(View),
    Select(usize),
    Assign(Choice),
    Unplan(usize),
    Clear,
    Copy,
    Apply,
    Undo,
    Writer(Event),
    /// The writer's channel ended. Only news if it never said Done.
    WriterGone,
    Typed(String),
    Confirm,
    Cancel,
    Close,
}

fn read_board() -> Result<Keys, String> {
    let read = || read_keys(&mut gk68::Device::open(&gk68::discover()?)?);
    read().map_err(|e: std::io::Error| e.to_string())
}

impl App {
    fn new(status: Status) -> Self {
        Self {
            job: None,
            outcome: None,
            undo: None,
            status,
            view: View::Main,
            selected: None,
            planned: BTreeMap::new(),
            choices: combo_box::State::new(actions().map(Choice).collect()),
            copied: false,
        }
    }

    fn start() -> (Self, Task<Message>) {
        (Self::new(Status::Reading), Task::done(Message::Read))
    }

    fn write(&mut self, order: Order) -> Task<Message> {
        let (answer, answers) = channel();
        self.outcome = None;
        self.job = Some(Job {
            restoring: matches!(order, Order::Restore(_)),
            answer,
            lines: vec![],
            saved: None,
            ask: None,
            left: writer::SECONDS,
            typed: String::new(),
            wrong: false,
            answered: false,
            closing: false,
        });
        // The thread starts only when iced runs the task, so tests never write.
        Task::future(async move { writer::start(order, answers) })
            .then(|events| Task::run(events, Message::Writer))
            .chain(Task::done(Message::WriterGone))
    }

    fn done(&mut self, result: Result<(), String>) -> Task<Message> {
        let Some(job) = self.job.take() else {
            return Task::none();
        };
        let stuck = result.as_ref().is_err_and(|e| e.contains(STUCK));
        match &result {
            Ok(()) if job.restoring => self.undo = None,
            // No backup means nothing was written, so an older one still counts.
            Ok(()) => self.undo = job.saved.or(self.undo.take()),
            Err(_) if stuck => self.undo = job.saved.or(self.undo.take()),
            Err(_) => (),
        }
        let failed_restore = job.restoring && result.is_err();
        self.outcome = Some(result.map(|()| match job.restoring {
            true => "Undone. The earlier keys are back and verified.",
            false => "Done. The new keys are on the keyboard and verified.",
        }));
        // Stay open for anything that still needs attention.
        if job.closing && !stuck && !failed_restore {
            return iced::exit();
        }
        self.update(Message::Read)
    }

    fn answer(&mut self, keep: bool) {
        if let Some(job) = &mut self.job
            && !job.answered
        {
            job.answered = true;
            let _ = job.answer.send(keep);
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // During a write, only messages about that write count.
        let about_write = matches!(
            message,
            Message::Writer(_)
                | Message::WriterGone
                | Message::Typed(_)
                | Message::Confirm
                | Message::Cancel
                | Message::Close
        );
        if self.job.is_some() && !about_write {
            return Task::none();
        }
        if !matches!(message, Message::Copy) {
            self.copied = false;
        }
        match message {
            Message::Read => {
                self.status = Status::Reading;
                return Task::perform(async { read_board() }, Message::Loaded);
            }
            Message::Loaded(Ok(keys)) => {
                // Drop plans the board already has, such as after key-set ran.
                self.planned.retain(|&i, value| keys.main[i] != *value);
                self.status = Status::Ready(keys);
            }
            Message::Loaded(Err(e)) => self.status = Status::Failed(e),
            Message::Show(view) => {
                self.view = view;
                self.selected = None;
            }
            Message::Select(i) => self.selected = Some(i),
            Message::Assign(Choice(value)) => {
                if let (Some(i), Status::Ready(keys)) = (self.selected, &self.status)
                    && self.view == View::Main
                    && is_target(i)
                {
                    if keys.main[i] == value {
                        self.planned.remove(&i);
                    } else {
                        self.planned.insert(i, value);
                    }
                }
            }
            Message::Unplan(i) => {
                self.planned.remove(&i);
            }
            Message::Clear => self.planned.clear(),
            Message::Copy => {
                self.copied = true;
                return clipboard::write(self.command());
            }
            Message::Apply => {
                let changes = self.changes();
                if matches!(self.status, Status::Ready(_)) && !changes.is_empty() {
                    return self.write(Order::Set(changes));
                }
            }
            Message::Undo => {
                // Never while a read is using the keyboard.
                if let Some(path) = self.undo.clone()
                    && !matches!(self.status, Status::Reading)
                {
                    return self.write(Order::Restore(path));
                }
            }
            Message::Writer(Event::Done(result)) => return self.done(result),
            Message::Writer(event) => {
                let Some(job) = &mut self.job else {
                    return Task::none();
                };
                match event {
                    Event::Line(line) => job.lines.push(line),
                    Event::Saved(path) => job.saved = Some(path),
                    Event::Left(left) => job.left = left,
                    Event::Ask(phrase) => {
                        job.ask = Some(phrase);
                        return iced::widget::operation::focus(PHRASE_BOX);
                    }
                    Event::Done(_) => unreachable!("handled above"),
                }
            }
            Message::WriterGone => {
                if self.job.is_some() {
                    return self.done(Err(format!("The writer stopped early. {STUCK}")));
                }
            }
            Message::Typed(typed) => {
                if let Some(job) = &mut self.job {
                    job.typed = typed;
                    job.wrong = false;
                }
            }
            Message::Confirm => {
                if let Some(job) = &mut self.job
                    && let Some(phrase) = job.ask
                {
                    if same_typed(&job.typed, phrase) {
                        self.answer(true);
                    } else {
                        job.wrong = true;
                    }
                }
            }
            Message::Cancel => self.answer(false),
            Message::Close => {
                let Some(job) = &mut self.job else {
                    return iced::exit();
                };
                job.closing = true;
                self.answer(false);
            }
        }
        Task::none()
    }

    fn changes(&self) -> Vec<(usize, u32)> {
        self.planned.iter().map(|(&i, &value)| (i, value)).collect()
    }

    fn command(&self) -> String {
        command(&self.changes())
    }

    fn view(&self) -> Element<'_, Message> {
        let (dot, state) = match &self.status {
            _ if self.job.is_some() => (ORCHID, "Writing to the keyboard"),
            Status::Reading => (LILAC, "Reading the keyboard..."),
            Status::Ready(_) => (SUCCESS, "Connected, showing what the board holds"),
            Status::Failed(_) => (ERROR, "Not connected"),
        };
        let reading = matches!(self.status, Status::Reading);
        let header = row![
            text("GK68").size(26).color(LILAC),
            text("●").size(14).color(dot),
            text(state).size(14).color(MUTED),
            space::horizontal(),
            plain("Read again", (!reading && self.job.is_none()).then_some(Message::Read)),
        ]
        .spacing(10)
        .align_y(Center);
        let body = match &self.status {
            _ if let Some(job) = &self.job => writing(job),
            Status::Reading => note("This takes a few seconds. Nothing is written.", MUTED),
            Status::Failed(e) => note(
                format!("{e}\n\nPlug the keyboard in by USB, close qmk.top, then read again."),
                ERROR,
            ),
            Status::Ready(keys) => self.keys(keys),
        };
        let mut page = column![header].spacing(18);
        if let (Some(result), None) = (&self.outcome, &self.job) {
            page = page.push(self.result(result, reading));
        }
        container(page.push(body)).padding(24).width(Fill).height(Fill).into()
    }

    fn result<'a>(&'a self, result: &'a Result<&str, String>, reading: bool) -> Element<'a, Message> {
        let (color, words) = match result {
            Ok(words) => (SUCCESS, *words),
            Err(e) => (ERROR, e.as_str()),
        };
        let mut out = column![text(words).size(14).color(color)];
        if let Some(path) = &self.undo {
            out = out.push(
                row![
                    plain("Undo last change", (!reading).then_some(Message::Undo)),
                    text(format!("Old keys saved in {path}")).size(12).color(MUTED),
                ]
                .spacing(12)
                .align_y(Center),
            );
        }
        card(out)
    }

    fn keys<'a>(&'a self, keys: &'a Keys) -> Element<'a, Message> {
        let tab = |label, view| {
            let on = self.view == view;
            let color = if on { TEXT } else { MUTED };
            button(text(label).size(14).color(color))
                .padding([7, 16])
                .style(move |_, _| face(if on { PURPLE } else { RAISED }, EDGE, 1.0, TEXT))
                .on_press(Message::Show(view))
        };
        let tabs = row![
            tab("Keys", View::Main),
            tab("Fn (Windows)", View::FnWin),
            tab("Fn (Mac)", View::FnMac),
        ]
        .spacing(8);
        let (map, default): (_, &[u32; 128]) = match self.view {
            View::Main => (&keys.main, &BASE),
            View::FnWin => (&keys.fn_win, &WIN),
            View::FnMac => (&keys.fn_mac, &MAC),
        };
        let lines = board::rows().into_iter().map(|line| {
            let caps = line.into_iter().map(|cap| self.cap(cap, map, default));
            row(caps).spacing(board::GAP * SCALE).into()
        });
        let board = container(column(lines).spacing(board::GAP * SCALE))
            .padding(16)
            .style(|_| panel(RAISED));
        let legend = row![
            swatch(CYAN, "Changed from factory"),
            swatch(ORCHID, "Planned"),
            swatch(MUTED, "Protected"),
        ]
        .spacing(20);
        let below = row![self.editor(map, default), self.plan()].spacing(16);
        let page = column![tabs, board, legend, below].spacing(14);
        // Keep clear of the scrollbar.
        scrollable(page.padding(iced::Padding::ZERO.right(16))).into()
    }

    fn cap<'a>(&self, cap: board::Cap, map: &[u32], default: &[u32; 128]) -> Element<'a, Message> {
        let i = cap.slot;
        let main = self.view == View::Main;
        let plan = self.planned.get(&i).filter(|_| main);
        let value = plan.copied().unwrap_or(map[i]);
        // The Fn maps leave most keys alone. Show those dimly as the plain key.
        let idle = !main && value == 0;
        let label = if idle { position(i) } else { binding(value) };
        let edge = if self.selected == Some(i) {
            (PURPLE, 2.5)
        } else if plan.is_some() {
            (ORCHID, 2.0)
        } else if map[i] != default[i] {
            (CYAN, 2.0)
        } else {
            (EDGE, 1.0)
        };
        let ink = if idle || (main && !is_target(i)) { MUTED } else { TEXT };
        let round = position(i).starts_with("Knob");
        button(text(board::short(&label)).size(12).color(ink).center().width(Fill).height(Fill))
            .padding(1)
            .width(cap.width * SCALE)
            .height(board::KEY * SCALE)
            .style(move |_, status| {
                let hover = matches!(status, button::Status::Hovered);
                let mut style = face(if hover { EDGE } else { PANEL }, edge.0, edge.1, ink);
                if round {
                    style.border.radius = border::radius(board::KEY * SCALE / 2.0);
                }
                style
            })
            .on_press(Message::Select(i))
            .into()
    }

    fn editor<'a>(&'a self, map: &[u32], default: &[u32; 128]) -> Element<'a, Message> {
        let Some(i) = self.selected else {
            return card(column![heading("Key"), hint("Click a key to see or change it.")]);
        };
        let line = |name, value: String| {
            row![text(name).size(14).color(MUTED).width(80), text(value).size(14)]
        };
        let mut out = column![
            heading(position(i)),
            line("Now", binding(map[i])),
            line("Factory", binding(default[i])),
        ]
        .spacing(8);
        if self.view != View::Main {
            out = out.push(hint("Fn combos are view only for now."));
        } else if !is_target(i) {
            out = out.push(hint("Protected, so you can always fix the keyboard."));
        } else {
            let current = self.planned.get(&i).copied().unwrap_or(map[i]);
            out = out.push(
                combo_box(&self.choices, "Search for an action", Some(&Choice(current)), Message::Assign)
                    .size(14.0)
                    .width(Fill),
            );
            if current != default[i] {
                out = out.push(plain("Back to factory", Some(Message::Assign(Choice(default[i])))));
            }
        }
        card(out)
    }

    fn plan(&self) -> Element<'_, Message> {
        let mut out = column![heading("Planned changes")].spacing(8);
        if self.planned.is_empty() {
            return card(out.push(hint("None yet. Click a key and pick an action.")));
        }
        for (&i, &value) in &self.planned {
            let label = format!("{}  →  {}", position(i), Choice(value));
            out = out.push(
                row![
                    text(label).size(14).width(Fill),
                    plain("Remove", Some(Message::Unplan(i))),
                ]
                .align_y(Center),
            );
        }
        let slots: Vec<_> = self.planned.keys().copied().collect();
        if let Err(e) = phrase(&slots) {
            return card(out.push(text(e.to_string()).size(13).color(ERROR)));
        }
        let copy = if self.copied { "Copied" } else { "Copy command" };
        out = out
            .push(hint(
                "Apply saves the old keys, writes, checks every key, then asks you to type a phrase. \
                 Without it, the old keys come back.",
            ))
            .push(
                row![primary("Apply to keyboard", Message::Apply), plain("Clear all", Some(Message::Clear))]
                    .spacing(8),
            )
            .push(hint("Or run this in a terminal, in the project folder:"))
            .push(
                container(text(self.command()).size(13).color(CYAN))
                    .padding(10)
                    .width(Fill)
                    .style(|_| panel(BG)),
            )
            .push(plain(copy, Some(Message::Copy)));
        card(out)
    }
}

fn writing(job: &Job) -> Element<'_, Message> {
    let title = if job.restoring { "Putting the old keys back" } else { "Applying your changes" };
    let mut out = column![heading(title)];
    for line in &job.lines {
        out = out.push(text(line).size(14).color(MUTED));
    }
    let busy = "Working. Leave the keyboard plugged in.";
    let Some(phrase) = job.ask.filter(|_| !job.answered) else {
        return card(out.push(hint(busy)));
    };
    let say = if job.wrong { "That does not match. Try again." } else { "" };
    card(
        out.push(text("The new keys are live. To keep them, type this on the GK68, then Enter:").size(15))
            .push(text(phrase).size(24).color(CYAN))
            .push(
                text_input("Type it here", &job.typed)
                    .id(PHRASE_BOX)
                    .size(18)
                    .on_input(Message::Typed)
                    .on_submit(Message::Confirm),
            )
            .push(text(say).size(13).color(ERROR))
            .push(
                row![
                    plain("Undo now", Some(Message::Cancel)),
                    text(format!("Undoes itself in {} seconds, or if you close this window.", job.left))
                        .size(13)
                        .color(MUTED),
                ]
                .spacing(12)
                .align_y(Center),
            ),
    )
}

fn primary<'a>(label: &'a str, message: Message) -> Element<'a, Message> {
    button(text(label).size(14).color(TEXT))
        .padding([7, 16])
        .style(|_, _| face(PURPLE, PURPLE, 1.0, TEXT))
        .on_press(message)
        .into()
}

fn face(fill: Color, edge: Color, width: f32, ink: Color) -> button::Style {
    button::Style {
        background: Some(Background::Color(fill)),
        text_color: ink,
        border: Border { color: edge, width, radius: border::radius(7) },
        ..button::Style::default()
    }
}

fn panel(fill: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(fill)),
        border: Border { color: EDGE, width: 1.0, radius: border::radius(12) },
        ..container::Style::default()
    }
}

fn plain<'a>(label: &'a str, message: Option<Message>) -> Element<'a, Message> {
    let ink = if message.is_some() { TEXT } else { MUTED };
    button(text(label).size(13).color(ink))
        .padding([6, 12])
        .style(move |_, _| face(PANEL, EDGE, 1.0, ink))
        .on_press_maybe(message)
        .into()
}

fn card<'a>(content: iced::widget::Column<'a, Message>) -> Element<'a, Message> {
    container(content.spacing(10)).padding(16).width(Fill).style(|_| panel(RAISED)).into()
}

fn heading<'a>(label: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(label).size(17).color(LILAC).into()
}

fn hint<'a>(label: &'a str) -> Element<'a, Message> {
    text(label).size(13).color(MUTED).into()
}

fn note<'a>(label: impl text::IntoFragment<'a>, color: Color) -> Element<'a, Message> {
    card(column![text(label).size(15).color(color)])
}

fn swatch<'a>(color: Color, label: &'a str) -> Element<'a, Message> {
    row![text("■").size(13).color(color), text(label).size(13).color(MUTED)].spacing(6).into()
}

fn cyberpastel() -> Theme {
    let palette = theme::Palette {
        background: BG,
        text: TEXT,
        primary: PURPLE,
        success: SUCCESS,
        warning: LILAC,
        danger: ERROR,
    };
    Theme::custom("CyberPastel", palette)
}

fn main() -> iced::Result {
    let result = iced::application(App::start, App::update, App::view)
        .title("GK68")
        .theme(|_: &App| cyberpastel())
        .window_size((1130.0, 860.0))
        // Closing goes through update, so a pending change is undone first.
        .exit_on_close_request(false)
        .subscription(|_: &App| window::close_requests().map(|_| Message::Close))
        .run();
    writer::finish();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use gk68::Page;
    use gk68::keymap::KeyFrame;
    use gk68::live::Port;
    use iced::futures::channel::mpsc::unbounded;
    use iced::futures::executor::block_on_stream;
    use iced_test::Simulator;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const CAPS: usize = 3;

    /// Synthetic: factory keys, with Caps Lock already sending Esc.
    fn ready() -> App {
        let mut main = BASE.to_vec();
        main[CAPS] = 0x2900;
        let mut app = App::new(Status::Reading);
        let keys = Keys { main, fn_win: WIN.to_vec(), fn_mac: MAC.to_vec() };
        let _ = app.update(Message::Loaded(Ok(keys)));
        app
    }

    fn ui(app: &App) -> Simulator<'_, Message> {
        Simulator::with_size(iced::Settings::default(), (1130.0, 800.0), app.view())
    }

    fn click(app: &mut App, label: &str) {
        let mut ui = ui(app);
        ui.click(label).unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let messages: Vec<_> = ui.into_messages().collect();
        assert!(!messages.is_empty(), "{label} does nothing");
        for message in messages {
            let _ = app.update(message);
        }
    }

    #[test]
    fn plan_a_remap_by_clicking() {
        let mut app = ready();
        click(&mut app, "A");
        assert_eq!(app.selected, Some(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        assert_eq!(app.command(), "target/debug/gk68 key-set \"A=B\"");
        assert!(ui(&app).find("A  →  B").is_ok());
        click(&mut app, "Remove");
        assert!(app.planned.is_empty());
        // Assigning what the board already holds is not a change.
        let _ = app.update(Message::Assign(Choice(0x0400)));
        assert!(app.planned.is_empty());
    }

    #[test]
    fn protected_keys_and_fn_maps_cannot_be_planned() {
        let mut app = ready();
        for label in ["Enter", "Fn"] {
            click(&mut app, label);
            let _ = app.update(Message::Assign(Choice(0x0500)));
            assert!(app.planned.is_empty(), "{label}");
            assert!(ui(&app).find("Protected, so you can always fix the keyboard.").is_ok());
        }
        click(&mut app, "Fn (Windows)");
        let _ = app.update(Message::Select(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        assert!(app.planned.is_empty());
    }

    #[test]
    fn reading_again_drops_plans_the_board_now_has() {
        let mut app = ready();
        let _ = app.update(Message::Select(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        let _ = app.update(Message::Select(CAPS));
        let _ = app.update(Message::Assign(Choice(0x3900)));
        assert_eq!(app.planned.len(), 2);
        let mut main = BASE.to_vec();
        main[9] = 0x0500;
        main[CAPS] = 0x2900;
        let keys = Keys { main, fn_win: WIN.to_vec(), fn_mac: MAC.to_vec() };
        let _ = app.update(Message::Loaded(Ok(keys)));
        assert_eq!(app.planned.keys().collect::<Vec<_>>(), [&CAPS]);
    }

    #[test]
    fn a_failed_read_says_why() {
        let mut app = App::new(Status::Reading);
        assert!(ui(&app).click("Read again").is_ok());
        let _ = app.update(Message::Loaded(Err("Expected one GK68 candidate, got 0".into())));
        assert!(ui(&app).find("Not connected").is_ok());
        click(&mut app, "Read again");
        assert!(matches!(app.status, Status::Reading));
    }

    /// A simulated keyboard that outlives the writer thread.
    #[derive(Clone)]
    struct Fake {
        maps: Arc<Mutex<Vec<Vec<u8>>>>,
        writes: Arc<Mutex<usize>>,
        /// Ignore writes after this many, so an undo can fail.
        accept: usize,
    }

    fn fake() -> Fake {
        let bytes = |map: &[u32]| map.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let mut maps = vec![bytes(&BASE); 16];
        maps.extend([bytes(&WIN), bytes(&MAC)]);
        Fake { maps: Arc::new(Mutex::new(maps)), writes: Arc::default(), accept: usize::MAX }
    }

    impl Fake {
        fn main(&self) -> Vec<u32> {
            let map = &self.maps.lock().unwrap()[0];
            map.chunks(4).map(|b| u32::from_be_bytes(b.try_into().unwrap())).collect()
        }
        fn writes(&self) -> usize {
            *self.writes.lock().unwrap()
        }
    }

    impl Port for Fake {
        fn query(&mut self, h: [u8; 5]) -> gk68::Result<Page> {
            let mut page = [0; 64];
            let (n, p) = match h[0] {
                0x8f => {
                    page[..9].copy_from_slice(&[0x8f, 0x97, 11, 0, 0, 0, 0, 5, 4]);
                    return Ok(page);
                }
                0x84 => {
                    page[0] = 0x84;
                    return Ok(page);
                }
                0x8a => (h[1] * 4 + h[4], h[3]),
                _ => (16 + h[1], h[4]),
            };
            let start = usize::from(p) * 64;
            page.copy_from_slice(&self.maps.lock().unwrap()[usize::from(n)][start..start + 64]);
            Ok(page)
        }
        fn write_key(&mut self, frame: &KeyFrame) -> gk68::Result<()> {
            let b = frame.bytes();
            let mut writes = self.writes.lock().unwrap();
            *writes += 1;
            if *writes <= self.accept {
                let at = usize::from(b[2]) * 4;
                self.maps.lock().unwrap()[usize::from(b[1]) * 4][at..at + 4]
                    .copy_from_slice(&b[8..12]);
            }
            Ok(())
        }
        fn write_rgb(&mut self, _: &gk68::rgb::Frame) -> gk68::Result<()> {
            panic!("not a key write")
        }
        fn write_picture(&mut self, _: &gk68::theme::PictureFrame) -> gk68::Result<()> {
            panic!("not a key write")
        }
        fn write_debounce(&mut self, _: &gk68::live_debounce::DebounceFrame) -> gk68::Result<()> {
            panic!("not a key write")
        }
        fn write_switch(&mut self, _: &gk68::live_switch::SwitchFrame) -> gk68::Result<()> {
            panic!("not a key write")
        }
    }

    fn temp_path() -> String {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("gk68-gui-{}-{n}.json", std::process::id());
        std::env::temp_dir().join(name).to_str().unwrap().into()
    }

    /// Runs the job the window just started, but against the fake.
    fn drive(app: &mut App, dev: &Fake, order: Order, mut at_ask: impl FnMut(&mut App)) {
        let (answer, answers) = channel();
        app.job.as_mut().expect("no job started").answer = answer;
        let (events, stream) = unbounded();
        let (dev, path) = (dev.clone(), temp_path());
        let backup = path.clone();
        let worker = std::thread::spawn(move || {
            let tick = Duration::from_millis(20);
            writer::run(|| Ok(dev), order, || Ok(backup), &events, &answers, |_| (), tick);
        });
        for event in block_on_stream(stream) {
            let ask = matches!(event, Event::Ask(_));
            let _ = app.update(Message::Writer(event));
            if ask {
                at_ask(app);
            }
        }
        worker.join().unwrap();
        let _ = app.update(Message::WriterGone);
        assert!(app.job.is_none());
        if app.undo.as_ref() != Some(&path) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The window with A planned to send B, after clicking Apply.
    fn applying() -> (App, Order) {
        let mut app = ready();
        let keys = Keys { main: BASE.to_vec(), fn_win: WIN.to_vec(), fn_mac: MAC.to_vec() };
        let _ = app.update(Message::Loaded(Ok(keys)));
        let _ = app.update(Message::Select(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        click(&mut app, "Apply to keyboard");
        (app, Order::Set(vec![(9, 0x0500)]))
    }

    #[test]
    fn apply_keep_then_undo() {
        let dev = fake();
        let (mut app, order) = applying();
        drive(&mut app, &dev, order, |app| {
            // The change is live but not settled until the phrase is typed.
            assert_eq!(dev.main()[9], 0x0500);
            let phrase = app.job.as_ref().unwrap().ask.unwrap();
            assert!(ui(app).find(phrase).is_ok());
            let _ = app.update(Message::Typed("something else".into()));
            let _ = app.update(Message::Confirm);
            assert!(!app.job.as_ref().unwrap().answered);
            assert!(ui(app).find("That does not match. Try again.").is_ok());
            let mut ui = ui(app);
            ui.click(iced::widget::Id::new(PHRASE_BOX)).unwrap();
            ui.typewrite("x");
            let typed: Vec<_> = ui.into_messages().collect();
            assert!(matches!(&typed[..], [Message::Typed(_)]), "{typed:?}");
            let _ = app.update(Message::Typed(phrase.into()));
            let _ = app.update(Message::Confirm);
        });
        assert_eq!((dev.main()[9], dev.writes()), (0x0500, 1));
        assert!(matches!(app.outcome, Some(Ok(_))));
        let path = app.undo.clone().unwrap();
        // Undo waits until the new read is over.
        assert!(matches!(app.status, Status::Reading));
        let _ = app.update(Message::Undo);
        assert!(app.job.is_none());
        let keys = read_keys(&mut dev.clone()).unwrap();
        let _ = app.update(Message::Loaded(Ok(keys)));
        assert!(app.planned.is_empty());
        click(&mut app, "Undo last change");
        drive(&mut app, &dev, Order::Restore(path.clone()), |_| panic!("undo needs no phrase"));
        assert_eq!((dev.main(), dev.writes()), (BASE.to_vec(), 2));
        assert!(app.undo.is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn anything_but_the_phrase_puts_the_keys_back() {
        let time_out = |_: &mut App| ();
        let cancel = |app: &mut App| click(app, "Undo now");
        let close = |app: &mut App| {
            let _ = app.update(Message::Close);
            assert!(app.job.as_ref().unwrap().answered, "must not wait for the timer");
        };
        let late = |app: &mut App| {
            let phrase = app.job.as_ref().unwrap().ask.unwrap();
            let _ = app.update(Message::Cancel);
            let _ = app.update(Message::Typed(phrase.into()));
            let _ = app.update(Message::Confirm);
        };
        let cases: [(&str, fn(&mut App)); 4] =
            [("time out", time_out), ("cancel", cancel), ("close", close), ("late", late)];
        for (name, act) in cases {
            let dev = fake();
            let (mut app, order) = applying();
            drive(&mut app, &dev, order, act);
            assert_eq!((dev.main(), dev.writes()), (BASE.to_vec(), 2), "{name}");
            let Some(Err(e)) = &app.outcome else { panic!("{name}") };
            assert!(e.contains("back and verified"), "{name}: {e}");
            assert!(app.undo.is_none() && app.planned.len() == 1, "{name}");
            // Closing exits instead of reading again.
            assert_eq!(matches!(app.status, Status::Reading), name != "close", "{name}");
        }
    }

    #[test]
    fn a_vanished_window_puts_the_keys_back() {
        // With and without someone still listening for events.
        for listening in [false, true] {
            let dev = fake();
            let (events, stream) = unbounded();
            let (answer, answers) = channel::<bool>();
            drop(answer);
            let stream = listening.then_some(stream);
            let order = Order::Set(vec![(9, 0x0500)]);
            let (port, path) = (dev.clone(), temp_path());
            let tick = Duration::from_secs(1);
            writer::run(|| Ok(port), order, || Ok(path.clone()), &events, &answers, |_| (), tick);
            drop(stream);
            std::fs::remove_file(path).unwrap();
            assert_eq!((dev.main(), dev.writes()), (BASE.to_vec(), 2));
        }
    }

    #[test]
    fn a_failed_undo_stays_open_and_offers_the_backup() {
        let dev = Fake { accept: 1, ..fake() };
        let (mut app, order) = applying();
        drive(&mut app, &dev, order, |app| {
            let _ = app.update(Message::Close);
        });
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains(STUCK)));
        assert!(matches!(app.status, Status::Reading), "must not exit");
        let path = app.undo.clone().unwrap();
        // Still offered when the keyboard cannot be read.
        let _ = app.update(Message::Loaded(Err("gone".into())));
        click(&mut app, "Undo last change");
        let dev = Fake { accept: usize::MAX, ..dev };
        drive(&mut app, &dev, Order::Restore(path.clone()), |_| panic!());
        assert_eq!(dev.main(), BASE);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn nothing_else_runs_during_a_write() {
        let (mut app, _) = applying();
        for message in [
            Message::Read,
            Message::Undo,
            Message::Clear,
            Message::Select(3),
            Message::Assign(Choice(0x0600)),
            Message::Loaded(Err("late".into())),
        ] {
            let _ = app.update(message);
        }
        assert!(app.job.is_some() && matches!(app.status, Status::Ready(_)));
        assert_eq!(app.changes(), [(9, 0x0500)]);
        // A writer that dies without a word is a loud failure.
        let _ = app.update(Message::WriterGone);
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains(STUCK)));
    }

    /// Reads the real keyboard, and only reads. Run with --ignored.
    #[test]
    #[ignore]
    fn live_read() {
        let keys = read_board().unwrap();
        for (i, (&now, &factory)) in keys.main.iter().zip(&BASE).enumerate() {
            if now != factory {
                println!("{}: {} -> {}", position(i), binding(factory), binding(now));
            }
        }
    }

    /// Writes pictures for a person to look at. Run with --ignored.
    #[test]
    #[ignore]
    fn render() {
        let dir = std::env::var("GK68_RENDER_DIR").expect("GK68_RENDER_DIR");
        let mut app = ready();
        let _ = app.update(Message::Select(92));
        let _ = app.update(Message::Assign(Choice(0x0300_cd00)));
        let draw = |app: &App, name: &str| {
            let shot = ui(app).snapshot(&cyberpastel()).unwrap();
            assert!(shot.matches_image(format!("{dir}/{name}.png")).unwrap());
        };
        draw(&app, "keys");
        let _ = app.update(Message::Show(View::FnWin));
        draw(&app, "fn");
        let _ = app.update(Message::Show(View::Main));
        let _ = app.update(Message::Apply);
        for line in ["Reading all keymaps twice", "Knob press     Mute -> Play/pause"] {
            let _ = app.update(Message::Writer(Event::Line(line.into())));
        }
        let _ = app.update(Message::Writer(Event::Saved("/home/you/.local/state/gk68/keymap-1.json".into())));
        let _ = app.update(Message::Writer(Event::Ask("quick brown fox")));
        draw(&app, "confirm");
        let _ = app.update(Message::Writer(Event::Done(Ok(()))));
        let keys = Keys { main: BASE.to_vec(), fn_win: WIN.to_vec(), fn_mac: MAC.to_vec() };
        let _ = app.update(Message::Loaded(Ok(keys)));
        draw(&app, "done");
    }
}
