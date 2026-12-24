//! The Settings tab: debounce and the stored switch type.
use crate::{App, ERROR, MUTED, Message, card, chip_button, heading, hint, plain, primary};
use gk68::live::Port;
use gk68::live_debounce::{MAX, read_debounce};
use gk68::live_switch::{Switches, read_switches};
use iced::widget::{column, row, text};
use iced::{Center, Element};

/// Each is read on its own, so odd values in one do not hide the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub debounce: Result<u8, String>,
    pub switches: Result<Switches, String>,
}

pub fn read(dev: &mut impl Port) -> Settings {
    Settings {
        debounce: read_debounce(dev).map_err(|e| e.to_string()),
        switches: read_switches(dev).map_err(|e| e.to_string()),
    }
}

fn problem<'a>(e: &str) -> Element<'a, Message> {
    text(format!("This cannot be changed here: {e}")).size(14).color(ERROR).into()
}

pub fn view<'a>(app: &App, now: &'a Settings) -> Element<'a, Message> {
    row![debounce(app.debounce, &now.debounce), switches(&now.switches)].spacing(16).into()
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
