//! The Settings tab: debounce, switch type, polling, sleep and layout.
use crate::{App, ERROR, MUTED, Message, card, chip_button, heading, hint, plain, primary};
use gk68::live::Port;
use gk68::live_debounce::{MAX, read_debounce};
use gk68::live_options::{Change, Options, Timer, read_options};
use gk68::live_switch::{Switches, read_switches};
use iced::widget::{column, row, text};
use iced::{Center, Element};

/// Each is read on its own, so odd values in one do not hide the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub debounce: Result<u8, String>,
    pub switches: Result<Switches, String>,
    pub options: Result<Options, String>,
}

pub fn read(dev: &mut impl Port) -> Settings {
    Settings {
        debounce: read_debounce(dev).map_err(|e| e.to_string()),
        switches: read_switches(dev).map_err(|e| e.to_string()),
        options: read_options(dev).map_err(|e| e.to_string()),
    }
}

fn problem<'a>(e: &str) -> Element<'a, Message> {
    text(format!("This cannot be changed here: {e}")).size(14).color(ERROR).into()
}

pub fn view<'a>(app: &App, now: &'a Settings) -> Element<'a, Message> {
    let top = row![debounce(app.debounce, &now.debounce), switches(&now.switches)].spacing(16);
    let options = match &now.options {
        Ok(now) => {
            let left = column![polling(app.option, now), layout(app.option, now)].spacing(16);
            row![left, sleep(app.option, now)].spacing(16).into()
        }
        Err(e) => card(column![heading("Polling, sleep and layout"), problem(e)]),
    };
    column![top, options].spacing(16).into()
}

/// Buttons for some of the values of one setting.
fn choices(
    name: &'static str,
    values: Vec<(String, Change)>,
    draft: Option<Change>,
    now: &Options,
) -> Element<'static, Message> {
    let picked = draft.filter(|d| values.iter().any(|(_, change)| change == d));
    let chips = values.into_iter().map(|(label, change)| {
        let on = picked.map_or_else(|| now.has(change), |d| d == change);
        chip_button(label, on, Message::PickOption(change))
    });
    let chips = row(chips).spacing(6).wrap().vertical_spacing(6);
    let mut out = column![].spacing(6);
    if !name.is_empty() {
        out = out.push(text(name).size(14).color(MUTED));
    }
    let out = out.push(chips);
    match picked.filter(|&d| !now.has(d)).map(|d| now.preview(d)) {
        None => out.into(),
        Some(Err(e)) => out.push(text(e.to_string()).size(13).color(ERROR)).into(),
        Some(Ok((old, new))) => out
            .push(text(format!("{old}  →  {new}")).size(14))
            .push(primary("Apply setting", Message::ApplyOption))
            .into(),
    }
}

fn polling(draft: Option<Change>, now: &Options) -> Element<'static, Message> {
    let rates = (0..=6).rev().map(|n| (format!("{} Hz", 8000 >> n), Change::Rate(n))).collect();
    card(column![
        heading("Polling rate"),
        hint("How often the keyboard reports over USB. A change asks you to type a phrase."),
        choices("", rates, draft, now),
    ])
}

fn layout(draft: Option<Change>, now: &Options) -> Element<'static, Message> {
    let pair = |off: &str, on: &str, change: fn(bool) -> Change| {
        vec![(off.to_owned(), change(false)), (on.to_owned(), change(true))]
    };
    card(column![
        heading("Layout"),
        choices("Fn map in use", pair("Windows", "Mac", Change::Mac), draft, now),
        choices("Swap W A S D with the arrows", pair("No swap", "Swap", Change::WasdSwap), draft, now),
    ])
}

fn sleep(draft: Option<Change>, now: &Options) -> Element<'static, Message> {
    let timer = |name, timer, presets: &[u16]| {
        let mut all = presets.to_vec();
        all.extend(now.minutes(timer));
        all.sort();
        all.dedup();
        let values = all.into_iter().map(|n| (format!("{n} min"), Change::Sleep(timer, n))).collect();
        choices(name, values, draft, now)
    };
    card(column![
        heading("Sleep"),
        hint("Time without typing before the keyboard sleeps, for wireless use."),
        timer("Bluetooth", Timer::Bluetooth, &[1, 2, 5, 10, 20, 30]),
        timer("Bluetooth deep sleep", Timer::BluetoothDeep, &[10, 30, 60, 120, 240]),
        timer("2.4 GHz", Timer::Wireless, &[1, 2, 5, 10, 20, 30]),
    ])
}

fn debounce(draft: Option<u8>, now: &Result<u8, String>) -> Element<'_, Message> {
    let out = column![
        heading("Debounce"),
        hint("Meant to ignore a switch that bounces. Higher should mean fewer double presses."),
    ];
    let now = match now {
        Ok(now) => *now,
        Err(e) => return card(out.push(problem(e))),
    };
    let picked = draft.unwrap_or(now);
    let chips = (0..=MAX).map(|n| chip_button(n.to_string(), n == picked, Message::PickDebounce(n)));
    let out = out.push(row(chips).spacing(6).wrap().vertical_spacing(6));
    card(if picked == now {
        out.push(text(format!("The keyboard is set to {now}.")).size(13).color(MUTED))
    } else {
        out.push(text(format!("{now}  →  {picked}")).size(14))
            .push(primary("Apply debounce", Message::ApplyDebounce))
    })
}

fn switches(now: &Result<Switches, String>) -> Element<'_, Message> {
    let out = column![
        heading("Switch type"),
        hint("What the keyboard thinks is under the keys. Pick the kind you really have."),
    ];
    let now = match now {
        Ok(now) => *now,
        Err(e) => return card(out.push(problem(e))),
    };
    let state = match now {
        Switches::Mechanical => "All keys are set to mechanical.",
        Switches::Magnetic => "All keys are set to magnetic.",
        Switches::Mixed => "The keys do not all have the same type.",
    };
    let set = |label, to| plain(label, (now != to).then_some(Message::SetSwitches(to)));
    card(
        out.push(text(state).size(14))
            .push(
                row![
                    set("Set all to mechanical", Switches::Mechanical),
                    set("Set all to magnetic", Switches::Magnetic),
                ]
                .spacing(8)
                .align_y(Center),
            )
            .push(hint("Mechanical asks you to type a phrase, and goes to magnetic if you cannot.")),
    )
}
