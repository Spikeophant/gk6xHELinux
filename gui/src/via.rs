//! Shows a VIA keyboard. Nothing here changes one.
use crate::{App, CYAN, ERROR, Keyboard, MUTED, Message, PANEL, PURPLE, EDGE, RAISED, SCALE, TEXT};
use crate::{board, card, chip_button, face, heading, hint, note, panel};
use gk68::if68::IF68;
use gk68::via::{self, Board, State, keycode};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Element, Fill, border};

pub enum Status {
    /// Not read yet, or being read.
    Reading,
    Ready(State),
    Failed(String),
}

pub fn read() -> Result<State, String> {
    let read = || via::read(&mut via::Device::open(&IF68)?, &IF68);
    read().map_err(|e: std::io::Error| e.to_string())
}

/// The IF68 if it is plugged in and the GK68 is not.
pub fn first() -> Keyboard {
    if gk68::discover().is_err() && via::attached(&IF68) { Keyboard::If68 } else { Keyboard::Gk68 }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let state = match &app.via {
        Status::Reading => return note("Reading. Nothing is written.", MUTED),
        Status::Failed(e) => {
            return note(
                format!("{e}\n\nPlug the keyboard in by USB, switch it to wired, close VIA, then read again."),
                ERROR,
            );
        }
        Status::Ready(state) => state,
    };
    let layer = app.layer.min(state.layers.len() - 1);
    let tabs = (0..state.layers.len()).map(|n| {
        let name = IF68.layers.get(n).map_or_else(|| format!("Layer {n}"), |name| (*name).into());
        chip_button(name, n == layer, Message::ShowLayer(n))
    });
    let page = column![
        row(tabs).spacing(8),
        keys(&IF68, &state.layers[layer], app.place),
        row![key(app, &state.layers[layer]), knob(state, layer), lighting(state)].spacing(16),
        hint("This keyboard is read only for now. Changes come next."),
    ]
    .spacing(14);
    scrollable(page.padding(iced::Padding::ZERO.right(16))).into()
}

fn index(board: &Board, (row, col): (u8, u8)) -> usize {
    usize::from(row) * usize::from(board.cols) + usize::from(col)
}

fn keys<'a>(board: &'static Board, layer: &[u16], picked: Option<(u8, u8)>) -> Element<'a, Message> {
    let unit = (board::KEY + board::GAP) * SCALE;
    let gap = board::GAP * SCALE;
    let lines = board.keys.iter().map(|line| {
        let mut out = row![];
        for &at in *line {
            let (width, before) = board.shape(at);
            let code = layer[index(board, at)];
            let ink = if code <= 1 { MUTED } else { TEXT };
            let edge = if picked == Some(at) { (PURPLE, 2.5) } else { (EDGE, 1.0) };
            let round = at == board.knob;
            let label = board::short(&keycode(code, board.custom));
            let cap = button(text(label).size(12).color(ink).center().width(Fill).height(Fill))
                .padding(1)
                .width(width * unit - gap)
                .height(board::KEY * SCALE)
                .style(move |_, status| {
                    let hover = matches!(status, button::Status::Hovered);
                    let mut style = face(if hover { EDGE } else { PANEL }, edge.0, edge.1, ink);
                    if round {
                        style.border.radius = border::radius(board::KEY * SCALE / 2.0);
                    }
                    style
                })
                .on_press(Message::SelectPlace(at));
            out = out.push(space::horizontal().width(before * unit)).push(cap);
            out = out.push(space::horizontal().width(gap));
        }
        out.into()
    });
    container(column(lines).spacing(gap)).padding(16).style(|_| panel(RAISED)).into()
}

fn line<'a>(name: &'a str, value: String) -> Element<'a, Message> {
    row![text(name).size(14).color(MUTED).width(90), text(value).size(14)].into()
}

fn key<'a>(app: &App, layer: &[u16]) -> Element<'a, Message> {
    let Some(at) = app.place else {
        return card(column![heading("Key"), hint("Click a key to see what it sends.")]);
    };
    let code = layer[index(&IF68, at)];
    card(column![
        heading(keycode(code, IF68.custom)),
        line("Code", format!("0x{code:04x}")),
        line("Matrix", format!("row {}, column {}", at.0, at.1)),
    ])
}

fn knob<'a>(state: &State, layer: usize) -> Element<'a, Message> {
    let press = state.layers[layer][index(&IF68, IF68.knob)];
    let name = |code| keycode(code, IF68.custom);
    let out = column![heading("Knob")];
    card(match &state.knob {
        Ok(knob) => out
            .push(line("Left", name(knob[layer][0])))
            .push(line("Press", name(press)))
            .push(line("Right", name(knob[layer][1]))),
        Err(e) => out.push(line("Press", name(press))).push(text(e.clone()).size(13).color(ERROR)),
    })
}

fn lighting<'a>(state: &State) -> Element<'a, Message> {
    let out = column![heading("Lighting")];
    card(match &state.lighting {
        Ok(l) => {
            let effect = IF68.effects.get(usize::from(l.effect)).copied().unwrap_or("unknown");
            out.push(text(effect).size(15).color(CYAN))
                .push(line("Brightness", l.brightness.to_string()))
                .push(line("Speed", l.speed.to_string()))
                .push(line("Hue", l.hue.to_string()))
                .push(line("Saturation", l.saturation.to_string()))
        }
        Err(e) => out.push(text(e.clone()).size(13).color(ERROR)),
    })
}
