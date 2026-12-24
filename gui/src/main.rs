//! Shows the keys the board really holds and plans remaps.
//! This window only reads. It gives you the key-set command to run.
mod board;

use gk68::decode::{binding, position};
use gk68::keymap::{actions, command, is_target, phrase};
use gk68::layout::{BASE, MAC, WIN};
use gk68::live_keymap::{Keys, read_keys};
use iced::widget::{button, column, combo_box, container, row, scrollable, space, text};
use iced::{Background, Border, Center, Color, Element, Fill, Task, Theme, border, clipboard, theme};
use std::collections::BTreeMap;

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

struct App {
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
}

fn read_board() -> Result<Keys, String> {
    let read = || read_keys(&mut gk68::Device::open(&gk68::discover()?)?);
    read().map_err(|e: std::io::Error| e.to_string())
}

impl App {
    fn new(status: Status) -> Self {
        Self {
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

    fn update(&mut self, message: Message) -> Task<Message> {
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
        }
        Task::none()
    }

    fn command(&self) -> String {
        let changes: Vec<_> = self.planned.iter().map(|(&i, &value)| (i, value)).collect();
        command(&changes)
    }

    fn view(&self) -> Element<'_, Message> {
        let (dot, state) = match &self.status {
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
            plain("Read again", (!reading).then_some(Message::Read)),
        ]
        .spacing(10)
        .align_y(Center);
        let body = match &self.status {
            Status::Reading => note("This takes a few seconds. Nothing is written.", MUTED),
            Status::Failed(e) => note(
                format!("{e}\n\nPlug the keyboard in by USB, close qmk.top, then read again."),
                ERROR,
            ),
            Status::Ready(keys) => self.keys(keys),
        };
        container(column![header, body].spacing(18)).padding(24).width(Fill).height(Fill).into()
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
        scrollable(column![tabs, board, legend, below].spacing(14)).into()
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
            return card(out.push(hint("None yet. Nothing is written from this window.")));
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
            .push(hint("Run this in a terminal, in the project folder. Then read again."))
            .push(
                container(text(self.command()).size(13).color(CYAN))
                    .padding(10)
                    .width(Fill)
                    .style(|_| panel(BG)),
            )
            .push(
                row![
                    button(text(copy).size(14).color(TEXT))
                        .padding([7, 16])
                        .style(|_, _| face(PURPLE, PURPLE, 1.0, TEXT))
                        .on_press(Message::Copy),
                    plain("Clear all", Some(Message::Clear)),
                ]
                .spacing(8),
            );
        card(out)
    }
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
    iced::application(App::start, App::update, App::view)
        .title("GK68")
        .theme(|_: &App| cyberpastel())
        .window_size((1130.0, 800.0))
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_test::Simulator;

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
    }
}
