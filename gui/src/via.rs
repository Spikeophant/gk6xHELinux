//! Shows a VIA keyboard and plans changes to it. The library checks, writes and
//! undoes them, started by `App::write` like every other change.
use crate::lighting::SWATCHES;
use crate::writer::Order;
use crate::{App, ERROR, Keyboard, MUTED, Message, ORCHID, PANEL, PURPLE, EDGE, TEXT};
use crate::{board, card, chip_button, face, heading, hint, keyboard, note, plain, primary, swatch};
use gk68::live_via::{Change, Spot, choices};
use gk68::via::{self, Board, Lighting, State};
use iced::widget::{button, column, combo_box, pick_list, row, scrollable, slider, space, text};
use iced::{Center, Color, Element, Fill, Size, border};
use std::collections::BTreeMap;

/// Something to click, on whichever layer is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// Matrix row and column. The knob press is one of these.
    Key((u8, u8)),
    Turn { clockwise: bool },
}

impl Place {
    fn on(self, layer: usize) -> Spot {
        let layer = layer as u8;
        match self {
            Place::Key((row, col)) => Spot::Key { layer, row, col },
            Place::Turn { clockwise } => Spot::Knob { layer, clockwise },
        }
    }
}

/// An assignable action by name. Two that share a name also show their code.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub code: u16,
    name: String,
}

impl std::fmt::Display for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

pub fn offered(board: &Board) -> Vec<Action> {
    let codes = choices(board);
    let names: Vec<_> = codes.iter().map(|&code| board.name(code)).collect();
    let twice = |name: &String| names.iter().filter(|other| *other == name).count() > 1;
    let action = |(&code, name): (&u16, &String)| {
        let name = if twice(name) { format!("{name} (0x{code:04x})") } else { name.clone() };
        Action { code, name }
    };
    codes.iter().zip(&names).map(action).collect()
}

/// New lighting. None keeps what the board has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tweaks {
    pub effect: Option<u8>,
    pub brightness: Option<u8>,
    pub speed: Option<u8>,
    pub color: Option<(u8, u8)>,
}

impl Tweaks {
    fn over(&self, now: &Lighting) -> Lighting {
        let (hue, saturation) = self.color.unwrap_or((now.hue, now.saturation));
        Lighting {
            effect: self.effect.unwrap_or(now.effect),
            brightness: self.brightness.unwrap_or(now.brightness),
            speed: self.speed.unwrap_or(now.speed),
            hue,
            saturation,
        }
    }
}

/// What was picked but not applied, for one keyboard.
pub struct Edits {
    pub keyboard: Keyboard,
    pub board: &'static Board,
    pub plan: BTreeMap<Spot, u16>,
    pub light: Tweaks,
    /// The Lighting tab is open instead of a layer.
    pub lighting: bool,
    actions: combo_box::State<Action>,
}

impl Edits {
    pub fn new(keyboard: Keyboard, board: &'static Board) -> Self {
        Self {
            keyboard,
            board,
            plan: BTreeMap::new(),
            light: Tweaks::default(),
            lighting: false,
            actions: combo_box::State::new(offered(board)),
        }
    }

    /// Forgets planned keys the board already has, or does not have a place for.
    pub fn drop_done(&mut self, state: &State) {
        self.plan.retain(|&spot, code| held(self.board, state, spot).is_some_and(|now| now != *code));
    }
}

#[derive(Clone, Debug)]
pub enum Edit {
    Assign(Action),
    Unplan(Spot),
    Clear,
    Apply,
    ShowLighting,
    Effect(&'static str),
    Brightness(u8),
    Speed(u8),
    Color(u8, u8),
    ResetLight,
    ApplyLight,
    SetClock,
}

/// Changes only the plans. Returns what is to be written, if that was asked.
pub fn update(app: &mut App, edit: Edit) -> Option<Order> {
    let Status::Ready(state) = &app.via else {
        return None;
    };
    let Edits { keyboard, board, plan, light, lighting, .. } = &mut app.via_edits;
    let (keyboard, board) = (*keyboard, *board);
    match edit {
        Edit::Assign(Action { code, .. }) => {
            let spot = app.place?.on(app.layer.min(state.layers.len() - 1));
            let now = held(board, state, spot).filter(|_| !locked(board, spot))?;
            if now == code {
                plan.remove(&spot);
            } else {
                plan.insert(spot, code);
            }
        }
        Edit::Unplan(spot) => _ = plan.remove(&spot),
        Edit::Clear => plan.clear(),
        Edit::Apply if !plan.is_empty() => {
            let keys = plan.iter().map(|(&spot, &code)| (spot, code)).collect();
            return Some(Order::ViaKeys(keyboard, Change { keys, ..Change::default() }));
        }
        Edit::Apply => {}
        Edit::ShowLighting => *lighting = true,
        Edit::Effect(name) => {
            light.effect = board.effects.iter().position(|&effect| effect == name).map(|n| n as u8);
        }
        Edit::Brightness(n) => light.brightness = Some(n),
        Edit::Speed(n) => light.speed = Some(n),
        Edit::Color(hue, saturation) => light.color = Some((hue, saturation)),
        Edit::SetClock if keyboard == Keyboard::If68 => return Some(Order::Clock),
        Edit::SetClock => {}
        Edit::ResetLight => *light = Tweaks::default(),
        Edit::ApplyLight => {
            let now = state.lighting.as_ref().ok()?;
            if light.over(now) == *now {
                return None;
            }
            let Tweaks { effect, brightness, speed, color } = light.clone();
            return Some(Order::ViaLights(keyboard, Change { keys: vec![], effect, brightness, speed, color }));
        }
    }
    None
}

/// What a key or the knob does now. None if it is not there or not known.
fn held(board: &Board, state: &State, spot: Spot) -> Option<u16> {
    match spot {
        Spot::Key { layer, row, col } => {
            state.layers.get(usize::from(layer))?.get(index(board, (row, col))).copied()
        }
        Spot::Knob { layer, clockwise } => {
            Some(state.knob.as_ref().ok()?.get(usize::from(layer))?[usize::from(clockwise)])
        }
    }
}

fn locked(board: &Board, spot: Spot) -> bool {
    matches!(spot, Spot::Key { row, col, .. } if board.locked.contains(&(row, col)))
}

fn layer_name(board: &Board, n: usize) -> String {
    board.layers.get(n).map_or_else(|| format!("Layer {n}"), |name| (*name).into())
}

/// A key goes by what it sends now. One that sends nothing goes by its place.
fn spot_name(board: &Board, state: &State, spot: Spot) -> String {
    let (layer, what) = match spot {
        Spot::Key { layer, row, col } if Some((row, col)) == board.knob => (layer, "Knob press".into()),
        Spot::Key { layer, row, col } => {
            let codes = [Some(spot), Some(Spot::Key { layer: 0, row, col })];
            let code = codes.into_iter().flatten().filter_map(|s| held(board, state, s)).find(|&code| code > 1);
            (layer, code.map_or_else(|| format!("Row {row}, column {col}"), |code| board.name(code)))
        }
        Spot::Knob { layer, clockwise: false } => (layer, "Knob left".into()),
        Spot::Knob { layer, clockwise: true } => (layer, "Knob right".into()),
    };
    format!("{}: {what}", layer_name(board, layer.into()))
}

/// Hue and saturation as QMK counts them, both 0 to 255.
fn hue_sat(color: Color) -> (u8, u8) {
    let Color { r, g, b, .. } = color;
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let span = max - min;
    if span <= 0.0 {
        return (0, 0);
    }
    let sixths = if max == r {
        ((g - b) / span).rem_euclid(6.0)
    } else if max == g {
        (b - r) / span + 2.0
    } else {
        (r - g) / span + 4.0
    };
    // 256 is red again.
    let hue = (sixths / 6.0 * 256.0).round() as u16 % 256;
    (hue as u8, (span / max * 255.0).round() as u8)
}

fn screen(hue: u8, saturation: u8) -> Color {
    let part = |n: f32| {
        let k = (n + f32::from(hue) / 256.0 * 6.0) % 6.0;
        1.0 - f32::from(saturation) / 255.0 * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    Color::from_rgb(part(5.0), part(3.0), part(1.0))
}

pub enum Status {
    /// Not read yet, or being read.
    Reading,
    Ready(State),
    Failed(String),
}

pub fn read(board: &Board) -> Result<State, String> {
    let read = || via::read(&mut via::Device::open(board)?, board);
    read().map_err(|e: std::io::Error| e.to_string())
}

pub fn view(app: &App, room: Size) -> Element<'_, Message> {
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
    let Edits { keyboard, board, .. } = app.via_edits;
    let layer = app.layer.min(state.layers.len() - 1);
    let lit = app.via_edits.lighting;
    let tabs = (0..state.layers.len())
        .map(|n| chip_button(layer_name(board, n), n == layer && !lit, Message::ShowLayer(n)))
        .chain([chip_button("Lighting", lit, Message::Via(Edit::ShowLighting))]);
    let clock = (keyboard == Keyboard::If68).then(|| plain("Set screen clock", Some(Message::Via(Edit::SetClock))));
    let tabs = row![row(tabs).spacing(8), space::horizontal()].push(clock).align_y(Center);
    if lit {
        return scrollable(column![tabs, lighting(app, state)].spacing(14).padding(iced::Padding::ZERO.right(board::SCROLLBAR))).into();
    }
    let legend = row![swatch(ORCHID, "Planned"), swatch(MUTED, "Protected or empty")].spacing(20);
    let page = column![
        tabs,
        keys(app, state, layer, room),
        legend,
        row![column![key(app, state, layer)].push(board.knob.map(|_| knob(app, state, layer))).spacing(16), plan(app, state)].spacing(16),
    ]
    .spacing(14);
    scrollable(page.padding(iced::Padding::ZERO.right(board::SCROLLBAR))).into()
}

fn index(board: &Board, (row, col): (u8, u8)) -> usize {
    usize::from(row) * usize::from(board.cols) + usize::from(col)
}

fn keys<'a>(app: &App, state: &State, layer: usize, room: Size) -> Element<'a, Message> {
    let board = app.via_edits.board;
    let width = |line: &&[(u8, u8)]| {
        let keys = line.iter().map(|&at| board.shape(at));
        keys.map(|(width, before)| width + before).sum::<f32>() * (board::KEY + board::GAP) - board::GAP
    };
    let longest = board.keys.iter().map(width).fold(0.0, f32::max);
    let scale = board::scale(room, longest, board.keys.len());
    let unit = (board::KEY + board::GAP) * scale;
    let gap = board::GAP * scale;
    let lines = board.keys.iter().map(|line| {
        let mut out = row![];
        for &at in *line {
            let (width, before) = board.shape(at);
            let spot = Place::Key(at).on(layer);
            let planned = app.via_edits.plan.get(&spot).copied();
            let code = planned.unwrap_or(state.layers[layer][index(board, at)]);
            let ink = if code == board.reset {
                ERROR
            } else if code <= 1 || locked(board, spot) {
                MUTED
            } else {
                TEXT
            };
            let edge = if app.place == Some(Place::Key(at)) {
                (PURPLE, 2.5)
            } else if planned.is_some() {
                (ORCHID, 2.0)
            } else {
                (EDGE, 1.0)
            };
            let round = Some(at) == board.knob;
            let label = board::short(&board.name(code));
            let cap = button(text(label).size(board::letters(scale)).color(ink).center().width(Fill).height(Fill))
                .padding(1)
                .width(width * unit - gap)
                .height(board::KEY * scale)
                .style(move |_, status| {
                    let hover = matches!(status, button::Status::Hovered);
                    let mut style = face(if hover { EDGE } else { PANEL }, edge.0, edge.1, ink);
                    if round {
                        style.border.radius = border::radius(board::KEY * scale / 2.0);
                    }
                    style
                })
                .on_press(Message::SelectPlace(Place::Key(at)));
            out = out.push(space::horizontal().width(before * unit)).push(cap);
            out = out.push(space::horizontal().width(gap));
        }
        out.into()
    });
    keyboard(lines, scale)
}

fn line<'a>(name: &'a str, value: String) -> Element<'a, Message> {
    row![text(name).size(14).color(MUTED).width(90), text(value).size(14)].into()
}

fn key<'a>(app: &'a App, state: &State, layer: usize) -> Element<'a, Message> {
    let board = app.via_edits.board;
    let what = if board.knob.is_some() {
        "Click a key or a knob direction to see or change it."
    } else {
        "Click a key to see or change it."
    };
    let nothing = || card(column![heading("Key"), hint(what)]);
    let Some(spot) = app.place.map(|place| place.on(layer)) else {
        return nothing();
    };
    let Some(now) = held(board, state, spot) else {
        return nothing();
    };
    let mut out = column![
        heading(spot_name(board, state, spot)),
        line("Now", board.name(now)),
        line("Code", format!("0x{now:04x}")),
    ];
    if now == board.reset {
        let what = if board.old {
            "Starts flashing mode, which stops the keyboard until you replug it. Better to put something else here."
        } else {
            "Resets the keyboard. Better to put something else here."
        };
        out = out.push(text(what).size(13).color(ERROR));
    }
    if locked(board, spot) {
        return card(out.push(hint("Protected, so you can always fix the keyboard.")));
    }
    let code = app.via_edits.plan.get(&spot).copied().unwrap_or(now);
    let current = Action { code, name: board.name(code) };
    let assign = |action| Message::Via(Edit::Assign(action));
    card(out.push(
        combo_box(&app.via_edits.actions, "Search for an action", Some(&current), assign)
            .size(14.0)
            .width(Fill),
    ))
}

fn knob<'a>(app: &App, state: &State, layer: usize) -> Element<'a, Message> {
    let board = app.via_edits.board;
    let turn = |label, place: Place| {
        let spot = place.on(layer);
        let planned = app.via_edits.plan.get(&spot).copied();
        let ink = if planned.is_some() { ORCHID } else { TEXT };
        let on = app.place == Some(place);
        planned.or(held(board, state, spot)).map(|code| {
            button(row![text(label).size(14).color(MUTED).width(60), text(board.name(code)).size(14).color(ink)])
                .padding([6, 12])
                .width(Fill)
                .style(move |_, _| face(PANEL, if on { PURPLE } else { EDGE }, if on { 2.5 } else { 1.0 }, ink))
                .on_press(Message::SelectPlace(place))
        })
    };
    let error = state.knob.as_ref().err().map(|e| text(e.clone()).size(13).color(ERROR));
    card(
        column![heading("Knob")]
            .push(turn("Left", Place::Turn { clockwise: false }))
            .push(board.knob.map(|at| turn("Press", Place::Key(at))))
            .push(turn("Right", Place::Turn { clockwise: true }))
            .push(error),
    )
}

/// Planned keys of all layers, applied together.
fn plan<'a>(app: &App, state: &State) -> Element<'a, Message> {
    let mut out = column![heading("Planned changes")];
    let Edits { board, plan, .. } = &app.via_edits;
    if plan.is_empty() {
        return card(out.push(hint("None yet. Click a key and pick an action.")));
    }
    for (&spot, &code) in plan {
        let label = format!("{}  →  {}", spot_name(board, state, spot), board.name(code));
        out = out.push(
            row![
                text(label).size(14).width(Fill),
                plain("Remove", Some(Message::Via(Edit::Unplan(spot)))),
            ]
            .align_y(Center),
        );
    }
    let types = |spot: &Spot| matches!(spot, Spot::Key { layer, .. } if *layer < board.typing_layers);
    out = out.push(hint(if plan.keys().any(types) {
        "Apply saves the old settings, writes, checks everything, then asks you to type a phrase. \
         Without it, the old keys come back. The phrase only tries the layer you are typing on."
    } else {
        "Apply saves the old settings, writes, then checks everything. \
         If a check fails, the old settings come back."
    }));
    card(out.push(
        row![
            primary("Apply to keyboard", Message::Via(Edit::Apply)),
            plain("Clear all", Some(Message::Via(Edit::Clear))),
        ]
        .spacing(8),
    ))
}

fn level<'a>(name: &'a str, value: u8, pick: impl Fn(u8) -> Edit + 'a) -> Element<'a, Message> {
    row![
        text(name).size(14).color(MUTED).width(90),
        slider(0..=255, value, move |n| Message::Via(pick(n))).width(300),
        text(value.to_string()).size(14),
    ]
    .spacing(10)
    .align_y(Center)
    .into()
}

fn lighting<'a>(app: &App, state: &State) -> Element<'a, Message> {
    let now = match &state.lighting {
        Ok(now) => now,
        Err(e) => return card(column![heading("Lighting"), text(e.clone()).size(13).color(ERROR)]),
    };
    let board = app.via_edits.board;
    let new = app.via_edits.light.over(now);
    let action: Element<_> = if new == *now {
        hint("This is what the board shows now.")
    } else {
        row![
            primary("Apply lighting", Message::Via(Edit::ApplyLight)),
            plain("Reset", Some(Message::Via(Edit::ResetLight))),
        ]
        .spacing(8)
        .into()
    };
    let named = |n: u8| board.effects.get(usize::from(n)).copied();
    let effect = named(new.effect);
    let effects = pick_list(board.effects, effect, |name| Message::Via(Edit::Effect(name)))
        .placeholder("unknown")
        .text_size(14)
        .width(300);
    let (hue, saturation) = (new.hue, new.saturation);
    let swatches = SWATCHES.iter().map(|&(name, color)| {
        let (h, s) = hue_sat(color);
        let on = (h, s) == (hue, saturation);
        button(text(name).size(13).color(color))
            .padding([5, 11])
            .style(move |_, _| face(PANEL, if on { color } else { EDGE }, 2.0, color))
            .on_press(Message::Via(Edit::Color(h, s)))
            .into()
    });
    let left = column![
        row![text("Now").size(14).color(MUTED).width(90), text(named(now.effect).unwrap_or("unknown")).size(14)].spacing(10),
        row![text("Effect").size(14).color(MUTED).width(90), effects].spacing(10).align_y(Center),
        level("Brightness", new.brightness, Edit::Brightness),
    ]
    // Old ones cannot store it.
    .push((!board.old).then(|| level("Speed", new.speed, Edit::Speed)))
    .spacing(10);
    let right = column![
        level("Hue", hue, move |n| Edit::Color(n, saturation)),
        level("Saturation", saturation, move |n| Edit::Color(hue, n)),
        row![text("■■■").size(18).color(screen(hue, saturation)), row(swatches).spacing(6).wrap().vertical_spacing(6)]
            .spacing(10)
            .align_y(Center),
        hint("Some effects pick their own colors."),
    ]
    .spacing(10);
    card(column![
        row![heading("Lighting"), space::horizontal(), action].height(34).align_y(Center),
        row![left, right].spacing(30),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offered_action_has_its_own_name() {
        for (board, some) in [(&gk68::if68::IF68, "Light on/off (0x7820)"), (&gk68::ut472::UT472, "Mouse left")] {
            let actions = offered(board);
            let mut names: Vec<_> = actions.iter().map(|action| action.name.clone()).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), actions.len());
            assert!(names.contains(&"A".into()) && names.contains(&some.into()));
        }
    }

    #[test]
    fn colors_convert_both_ways() {
        for (r, g, b, want) in [(255, 0, 0, (0, 255)), (0, 255, 0, (85, 255)), (0, 0, 255, (171, 255)), (9, 9, 9, (0, 0))] {
            assert_eq!(hue_sat(Color::from_rgb8(r, g, b)), want);
        }
        for hue in 0..=255 {
            for saturation in [40, 162, 255] {
                let (h, s) = hue_sat(screen(hue, saturation));
                assert_eq!((h, s), (hue, saturation));
            }
        }
    }
}
