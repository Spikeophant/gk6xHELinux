//! Shows a Semitek GK64 and plans what goes on its layer 3. The keyboard cannot be
//! asked what is there, so this shows what this computer stored last.
use crate::writer::Order;
use crate::{App, CYAN, EDGE, ERROR, MUTED, Message, ORCHID, PANEL, PURPLE, TEXT};
use crate::{board, card, chip_button, face, heading, hint, keyboard, lighting, note, plain, primary, swatch};
use gk68::decode::{binding, position};
use gk68::semitek::keys::{Key, rows, themed};
use gk68::semitek::layer::{Does, Keys, Layer, Memory, can_change, choices};
use gk68::semitek::remap::Change;
use gk68::semitek::{Device, counts, identify};
use iced::widget::{button, column, combo_box, container, row, scrollable, space, text, text_input};
use iced::{Center, Color, Element, Fill, Size};
use serde_json::json;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    Keys,
    Combos,
    Macros,
    Lighting,
    Wear,
}

const TABS: [(&str, Tab); 5] = [
    ("Keys", Tab::Keys),
    ("Fn combos", Tab::Combos),
    ("Macros", Tab::Macros),
    ("Lighting", Tab::Lighting),
    ("Wear", Tab::Wear),
];

#[derive(Clone, Debug)]
pub struct State {
    /// Presses by key number, counted by the keyboard.
    pub counts: [u32; counts::KEYS],
    /// What this computer stored on layer 3, if it knows all of it.
    pub known: Option<Layer>,
}

pub enum Status {
    Reading,
    Ready(Box<State>),
    Failed(String),
}

pub fn read() -> Result<Box<State>, String> {
    let read = || {
        let mut dev = Device::open()?;
        identify(&mut dev)?;
        let counts = counts::read(&mut dev)?;
        Ok(Box::new(State { counts, known: Memory::here()?.layer() }))
    };
    read().map_err(|e: std::io::Error| e.to_string())
}

/// Something to put on a key. None is what is built in.
#[derive(Clone, Debug, PartialEq)]
pub struct Action(Option<Does>);

impl std::fmt::Display for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match &self.0 {
            None => f.write_str("Built-in"),
            Some(Does::Action(0)) => f.write_str("None"),
            Some(Does::Action(action)) => f.write_str(&binding(*action)),
            Some(Does::Macro(name)) => write!(f, "Macro: {name}"),
        }
    }
}

type File = Result<(String, Layer), String>;

/// What was picked but not applied.
pub struct Edits {
    tab: Tab,
    selected: Option<usize>,
    /// The layer as it should be, if that differs from what is known.
    pub draft: Option<Layer>,
    actions: combo_box::State<Action>,
    /// Being typed for a new macro.
    name: String,
    text: String,
    presses: bool,
    error: Option<String>,
    pub theme: Option<usize>,
    files: Vec<File>,
}

/// The shipped example, then every layer file in `dir`. Bad files give a reason.
fn files(dir: Option<&Path>) -> Vec<File> {
    let parse = |bytes: &[u8]| {
        let layer = Layer::parse(&serde_json::from_slice(bytes)?)?;
        Change::of(&layer)?;
        gk68::Result::Ok(layer)
    };
    let example = parse(include_bytes!("../../layers/gk64-example.json"));
    let mut out = vec![example.map(|layer| ("Example".into(), layer)).map_err(|e| e.to_string())];
    let entries = dir.and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten();
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
    paths.sort();
    out.extend(paths.into_iter().map(|path| {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let layer = std::fs::read(&path).and_then(|bytes| parse(&bytes));
        layer.map(|layer| (name, layer)).map_err(|e| format!("{}: {e}", path.display()))
    }));
    out
}

fn offered(layer: &Layer) -> combo_box::State<Action> {
    let macros = layer.macros.keys().map(|name| Does::Macro(name.clone()));
    let all = macros.chain(choices().map(Does::Action)).map(|does| Action(Some(does)));
    combo_box::State::new(std::iter::once(Action(None)).chain(all).collect())
}

impl Edits {
    pub fn new(dir: Option<&Path>) -> Self {
        Self {
            tab: Tab::Keys,
            selected: None,
            draft: None,
            actions: offered(&Layer::default()),
            name: String::new(),
            text: String::new(),
            presses: false,
            error: None,
            theme: None,
            files: files(dir),
        }
    }

    /// After a read, or after the draft changed.
    pub fn refresh(&mut self, state: &State) {
        if self.draft.is_some() && self.draft == state.known {
            self.draft = None;
        }
        self.actions = offered(&self.layer(state));
    }

    fn layer(&self, state: &State) -> Layer {
        self.draft.clone().or_else(|| state.known.clone()).unwrap_or_default()
    }

    fn map<'a>(&self, layer: &'a mut Layer) -> Option<&'a mut Keys> {
        match self.tab {
            Tab::Keys => Some(&mut layer.keys),
            Tab::Combos => Some(&mut layer.combos),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Edit {
    Show(Tab),
    Select(usize),
    Assign(Action),
    Load(usize),
    /// Nothing of its own on any key.
    Empty,
    /// Back to what is stored.
    Reset,
    Name(String),
    Text(String),
    Presses(bool),
    AddMacro,
    DropMacro(String),
    Apply,
    Theme(usize),
    Store,
}

/// Changes only the plans. Returns what is to be written, if that was asked.
pub fn update(app: &mut App, edit: Edit) -> Option<Order> {
    let Status::Ready(state) = &app.gk64 else {
        return None;
    };
    let edits = &mut app.gk64_edits;
    let mut layer = edits.layer(state);
    edits.error = None;
    match edit {
        Edit::Show(tab) => {
            edits.tab = tab;
            return None;
        }
        Edit::Select(slot) => {
            edits.selected = Some(slot);
            return None;
        }
        Edit::Name(name) => {
            edits.name = name;
            return None;
        }
        Edit::Text(text) => {
            edits.text = text;
            return None;
        }
        Edit::Presses(on) => {
            edits.presses = on;
            return None;
        }
        Edit::Theme(n) => {
            edits.theme = Some(n);
            return None;
        }
        Edit::Store => {
            let theme = app.themes.get(edits.theme?)?.as_ref().ok()?;
            return Some(Order::Gk64Lights(Box::new(themed(theme))));
        }
        Edit::Apply => {
            let draft = edits.draft.clone()?;
            return Change::of(&draft).is_ok().then_some(Order::Gk64Layer(draft));
        }
        Edit::Reset => {
            edits.draft = None;
            edits.refresh(state);
            return None;
        }
        Edit::Empty => layer = Layer::default(),
        Edit::Load(n) => layer = edits.files.get(n)?.as_ref().ok()?.1.clone(),
        Edit::Assign(Action(does)) => {
            let slot = edits.selected.filter(|&slot| can_change(slot, edits.tab == Tab::Combos))?;
            let map = edits.map(&mut layer)?;
            match does {
                Some(does) => _ = map.insert(slot, does),
                None => _ = map.remove(&slot),
            }
        }
        Edit::AddMacro => {
            let name = edits.name.trim();
            let what = if edits.presses {
                json!({ "press": edits.text.split(',').map(str::trim).collect::<Vec<_>>() })
            } else {
                json!({ "type": edits.text.replace("\\n", "\n") })
            };
            // Alone, so that nothing else is to blame.
            let alone = Layer { macros: [(name.into(), what.clone())].into(), ..Layer::default() };
            if let Err(e) = Change::of(&alone) {
                edits.error = Some(e.to_string());
                return None;
            }
            if name.is_empty() {
                edits.error = Some("The macro needs a name".into());
                return None;
            }
            layer.macros.insert(name.into(), what);
            edits.name.clear();
            edits.text.clear();
        }
        Edit::DropMacro(name) => {
            layer.macros.remove(&name);
            let gone = Does::Macro(name);
            layer.keys.retain(|_, does| *does != gone);
            layer.combos.retain(|_, does| *does != gone);
        }
    }
    edits.draft = Some(layer);
    edits.refresh(state);
    None
}

/// How a key looks.
struct Look {
    label: String,
    below: Option<String>,
    ink: Color,
    fill: Color,
    edge: (Color, f32),
    press: Option<Message>,
}

fn keys_with<'a>(room: Size, look: impl Fn(&Key) -> Look) -> Element<'a, Message> {
    let rows = rows();
    let unit = board::KEY + board::GAP;
    let longest = rows.iter().map(|row| row.iter().map(|key| key.width).sum::<f32>() * unit - board::GAP);
    let scale = board::scale(room, longest.fold(0.0, f32::max), rows.len());
    let unit = unit * scale;
    let gap = board::GAP * scale;
    let lines = rows.into_iter().map(|line| {
        let caps = line.into_iter().map(|key| {
            let Look { label, below, ink, fill, edge, press } = look(&key);
            let below = below.map(|words| text(words).size(board::letters(scale) * 0.85).color(ink));
            let words = column![text(board::short(&label)).size(board::letters(scale)).color(ink)].push(below).align_x(Center);
            button(container(words).center(Fill))
                .padding(1)
                .width(key.width * unit - gap)
                .height(board::KEY * scale)
                .style(move |_, status| {
                    let hover = matches!(status, button::Status::Hovered);
                    face(if hover { EDGE } else { fill }, edge.0, edge.1, ink)
                })
                .on_press_maybe(press)
                .into()
        });
        row(caps).spacing(gap).into()
    });
    keyboard(lines, scale)
}

pub fn view(app: &App, room: Size) -> Element<'_, Message> {
    let state = match &app.gk64 {
        Status::Reading => return note("Reading. Nothing is written.", MUTED),
        Status::Failed(e) => {
            return note(
                format!("{e}\n\nPlug the keyboard in by USB, close other configurators, then read again."),
                ERROR,
            );
        }
        Status::Ready(state) => state,
    };
    let edits = &app.gk64_edits;
    let tabs = TABS.map(|(name, tab)| chip_button(name, tab == edits.tab, Message::Gk64(Edit::Show(tab))));
    let layer = edits.layer(state);
    let page = match edits.tab {
        Tab::Keys | Tab::Combos => keys(edits, state, &layer, room),
        Tab::Macros => macros(edits, state, &layer),
        Tab::Lighting => lights(app, room),
        Tab::Wear => wear(state, room),
    };
    let page = column![row(tabs).spacing(8), page].spacing(14);
    scrollable(page.padding(iced::Padding::ZERO.right(board::SCROLLBAR))).into()
}

fn keys<'a>(edits: &'a Edits, state: &State, layer: &Layer, room: Size) -> Element<'a, Message> {
    let combos = edits.tab == Tab::Combos;
    let pick = |layer: &Layer| if combos { layer.combos.clone() } else { layer.keys.clone() };
    let (now, known) = (pick(layer), state.known.as_ref().map(pick));
    let keyboard = keys_with(room, |key| {
        let does = now.get(&key.slot);
        let planned = match &known {
            Some(known) => known.get(&key.slot) != does,
            None => does.is_some(),
        };
        let label = match does {
            None => position(key.slot),
            Some(Does::Macro(_)) => "Macro".into(),
            Some(Does::Action(0)) => "none".into(),
            Some(Does::Action(action)) => binding(*action),
        };
        let edge = match () {
            _ if edits.selected == Some(key.slot) => (PURPLE, 2.5),
            _ if planned => (ORCHID, 2.0),
            _ if does.is_some() => (CYAN, 2.0),
            _ => (EDGE, 1.0),
        };
        let idle = !can_change(key.slot, combos) || (combos && does.is_none());
        let press = Some(Message::Gk64(Edit::Select(key.slot)));
        Look { label, below: None, ink: if idle { MUTED } else { TEXT }, fill: PANEL, edge, press }
    });
    let legend = row![swatch(CYAN, "Your own"), swatch(ORCHID, "Planned"), swatch(MUTED, "Protected or built-in")];
    column![
        keyboard,
        legend.spacing(20),
        row![key(edits, &now, combos), plan(edits, state)].spacing(16),
    ]
    .spacing(14)
    .into()
}

fn key<'a>(edits: &'a Edits, now: &Keys, combos: bool) -> Element<'a, Message> {
    let Some(slot) = edits.selected else {
        return card(column![heading("Key"), hint("Click a key to change what it does on layer 3.")]);
    };
    let name = position(slot);
    let out = column![heading(if combos { format!("Fn + {name}") } else { name })];
    if !can_change(slot, combos) {
        return card(out.push(hint("Protected, so you can always fix the keyboard and leave layer 3.")));
    }
    let current = Action(now.get(&slot).cloned());
    let assign = |action| Message::Gk64(Edit::Assign(action));
    let back = current.0.is_some().then(|| plain("Back to built-in", Some(assign(Action(None)))));
    let hidden = hint("What Fn does with this key from the factory is not known to this window.");
    card(
        out.push((combos && current.0.is_none()).then_some(hidden))
            .push(
                combo_box(&edits.actions, "Search for an action", Some(&current), assign)
                    .size(14.0)
                    .width(Fill),
            )
            .push(back),
    )
}

/// Everything on layer 3 is replaced together, so this is the same on three tabs.
fn plan<'a>(edits: &'a Edits, state: &State) -> Element<'a, Message> {
    let mut out = column![heading("Layer 3")];
    out = out.push(match (&edits.draft, &state.known) {
        (None, Some(_)) => hint("This is what this computer stored there. Press Fn+R to use it, and again to leave."),
        (None, None) => hint(
            "The keyboard cannot tell what is there, and this computer has no record of it. \
             Load a layer or change a key to start.",
        ),
        (Some(_), None) => text("Apply replaces all keys, Fn combos and macros there. What it has now is not known, so there is no undo.")
            .size(13)
            .color(ORCHID)
            .into(),
        (Some(_), Some(_)) => hint("Apply replaces the keys, Fn combos and macros there. Undo brings the old ones back."),
    });
    if let Some(draft) = &edits.draft {
        out = match Change::of(draft) {
            Err(e) => out.push(text(e.to_string()).size(13).color(ERROR)),
            Ok(_) => out
                .push(hint("It then asks for a phrase. Without it, layer 3 goes back to built-in. Your base layer is never touched."))
                .push(primary("Apply to keyboard", Message::Gk64(Edit::Apply))),
        };
    }
    let mut load = vec![];
    for (n, file) in edits.files.iter().enumerate() {
        match file {
            Ok((name, _)) => load.push(plain(name, Some(Message::Gk64(Edit::Load(n))))),
            Err(e) => out = out.push(text(e).size(13).color(ERROR)),
        }
    }
    load.push(plain("All built-in", Some(Message::Gk64(Edit::Empty))));
    if edits.draft.is_some() {
        load.push(plain("Drop changes", Some(Message::Gk64(Edit::Reset))));
    }
    card(
        out.push(row(load).spacing(8).wrap().vertical_spacing(8))
            .push(hint("Your own layers go in ~/.config/gk68/layers. Restart to load new ones.")),
    )
}

fn macros<'a>(edits: &'a Edits, state: &State, layer: &Layer) -> Element<'a, Message> {
    let mut list = column![heading("Macros")];
    if layer.macros.is_empty() {
        list = list.push(hint("None yet."));
    }
    for (name, what) in &layer.macros {
        // Not what it types, since someone may be looking.
        let size = match (&what["type"], &what["press"]) {
            (serde_json::Value::String(typed), _) => format!("types {} characters", typed.chars().count()),
            (_, serde_json::Value::Array(steps)) => format!("presses {} in a row", steps.len()),
            _ => String::new(),
        };
        list = list.push(
            row![
                text(name.clone()).size(14).width(Fill),
                text(size).size(13).color(MUTED),
                plain("Remove", Some(Message::Gk64(Edit::DropMacro(name.clone())))),
            ]
            .spacing(12)
            .align_y(Center),
        );
    }
    let kind = |label, on| chip_button(label, edits.presses == on, Message::Gk64(Edit::Presses(on)));
    let (example, help) = if edits.presses {
        ("lctrl+a, lctrl+c", "Keys with their modifiers, separated by commas.")
    } else {
        ("What it types", "Up to 31 characters of a US keyboard. \\n is Enter. Do not store passwords.")
    };
    let field = |hint, value, change: fn(String) -> Edit| {
        text_input(hint, value).size(14).on_input(move |typed| Message::Gk64(change(typed)))
    };
    let new = card(
        column![
            heading("New macro"),
            field("Name", &edits.name, Edit::Name),
            row![kind("Types text", false), kind("Presses keys", true)].spacing(8),
            field(example, &edits.text, Edit::Text),
            hint(help),
        ]
        .push(edits.error.as_ref().map(|e| text(e).size(13).color(ERROR)))
        .push(plain("Add macro", Some(Message::Gk64(Edit::AddMacro))))
        .push(hint("Then pick it for a key on the Keys or Fn combos tab.")),
    );
    row![column![card(list), new].spacing(16), plan(edits, state)].spacing(16).into()
}

fn lights(app: &App, room: Size) -> Element<'_, Message> {
    let picked = app.gk64_edits.theme;
    let theme = picked.and_then(|n| app.themes.get(n)?.as_ref().ok());
    let keyboard = keys_with(room, |key| {
        let color = theme.and_then(|theme| theme.color(key.slot)).map(lighting::screen);
        let edge = color.map_or((EDGE, 1.0), |color| (color, 1.5));
        Look { label: position(key.slot), below: None, ink: color.unwrap_or(MUTED), fill: PANEL, edge, press: None }
    });
    let mut out = column![heading("Themes")];
    for (n, theme) in app.themes.iter().enumerate() {
        out = out.push(match theme {
            Ok(theme) => chip_button(theme.name(), picked == Some(n), Message::Gk64(Edit::Theme(n))),
            Err(e) => text(e).size(13).color(ERROR).into(),
        });
    }
    out = out.push(if theme.is_some() {
        column![
            hint("Replaces the lighting of layer 3, which cannot be saved first. Then shows it for 15 seconds."),
            primary("Store on layer 3", Message::Gk64(Edit::Store)),
        ]
        .spacing(10)
        .into()
    } else {
        hint("Pick one to preview it on the keys above.")
    });
    let live = hint(
        "Music, message ripples and live themes come from gk68-notify lights. It steps aside while this window uses the keyboard.",
    );
    column![keyboard, card(out.push(live))].spacing(14).into()
}

fn short_count(n: u32) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..100_000 => format!("{:.1}k", f64::from(n) / 1e3),
        100_000..1_000_000 => format!("{}k", n / 1000),
        _ => format!("{:.1}M", f64::from(n) / 1e6),
    }
}

fn wear<'a>(state: &State, room: Size) -> Element<'a, Message> {
    let mut all: Vec<_> =
        rows().iter().flatten().map(|key| (state.counts[key.number], position(key.slot))).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    let most = all[0].0.max(1);
    let keyboard = keys_with(room, |key| {
        let count = state.counts[key.number];
        // Evens out, or only Space would stand out.
        let much = (count as f32 / most as f32).sqrt();
        let mix = |from: f32, to: f32| from + (to - from) * much;
        let fill = Color::from_rgb(mix(PANEL.r, PURPLE.r), mix(PANEL.g, PURPLE.g), mix(PANEL.b, PURPLE.b));
        let ink = if count == 0 { MUTED } else { TEXT };
        let edge = if count == most { (ORCHID, 2.0) } else { (EDGE, 1.0) };
        Look { label: position(key.slot), below: Some(short_count(count)), ink, fill, edge, press: None }
    });
    let total: u64 = all.iter().map(|key| u64::from(key.0)).sum();
    let share = |n: u32| 100.0 * f64::from(n) / total.max(1) as f64;
    let mut out = column![heading(format!("{total} presses"))];
    for (count, name) in all.iter().take(5) {
        out = out.push(
            row![
                text(name.clone()).size(14).width(120),
                text(count.to_string()).size(14).width(90),
                text(format!("{:.1}%", share(*count))).size(14).color(MUTED),
            ]
            .spacing(10),
        );
    }
    let about = hint("The keyboard counts these itself. They are read here and not saved or sent.");
    column![keyboard, card(out.push(space::vertical().height(4)).push(about))].spacing(14).into()
}

#[cfg(test)]
pub fn macro_action(name: &str) -> Action {
    Action(Some(Does::Macro(name.into())))
}
