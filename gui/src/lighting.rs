//! The Lighting tab: a draft of the main lighting, and per-key themes.
//! Drafts become rgb-set flags, so the library checks them the same way.
use crate::{
    App, CYAN, EDGE, ERROR, LILAC, MUTED, Message, ORCHID, PANEL, PURPLE, SUCCESS, TEXT,
    card, face, heading, hint, plain, primary,
};
use gk68::rgb::{Lights, MODES, Mode, Paint, parse_color};
use gk68::theme::{Rgb, Theme};
use iced::widget::{button, column, row, space, text, text_input};
use iced::{Center, Color, Element};
use std::path::Path;

const SWATCHES: [(&str, Color); 8] = [
    ("Purple", PURPLE),
    ("Lilac", LILAC),
    ("Orchid", ORCHID),
    ("Cyan", CYAN),
    ("Blue", iced::color!(0x78AAFF)),
    ("Green", SUCCESS),
    ("Red", ERROR),
    ("White", TEXT),
];

/// Only what was picked. None or empty keeps what the board has.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    mode: Option<&'static Mode>,
    brightness: Option<u8>,
    speed: Option<u8>,
    option: Option<u8>,
    color: String,
    dazzle: bool,
    pub theme: Option<usize>,
}

#[derive(Clone, Debug)]
pub enum Pick {
    Mode(&'static Mode),
    Brightness(u8),
    Speed(u8),
    Variant(u8),
    Color(String),
    Dazzle,
    KeepColor,
    Theme(usize),
}

impl Draft {
    pub fn pick(&mut self, pick: Pick, now: &Lights) {
        let lit = matches!(pick, Pick::Theme(_)) || matches!(pick, Pick::Mode(m) if m.id != 0);
        match pick {
            Pick::Mode(mode) => {
                self.theme = None;
                self.mode = Some(mode);
                self.option = None;
            }
            Pick::Brightness(n) => self.brightness = Some(n),
            Pick::Speed(n) => self.speed = Some(n),
            Pick::Variant(n) => self.option = Some(n),
            Pick::Color(text) => {
                self.color = text;
                self.dazzle = false;
            }
            Pick::Dazzle => {
                self.color.clear();
                self.dazzle = true;
            }
            Pick::KeepColor => {
                self.color.clear();
                self.dazzle = false;
            }
            Pick::Theme(n) => {
                *self = Self { theme: Some(n), brightness: self.brightness, ..Self::default() };
            }
        }
        // Nothing shows at brightness 0, as when leaving "off".
        if lit && self.level(now) == 0 {
            self.brightness = Some(4);
        }
    }

    fn mode(&self, now: &Lights) -> &'static Mode {
        self.mode.unwrap_or(now.mode)
    }

    pub fn level(&self, now: &Lights) -> u8 {
        self.brightness.unwrap_or(now.brightness())
    }

    /// The rgb-set flags for this draft. Fields the mode lacks are left out.
    pub fn args(&self, now: &Lights) -> Vec<String> {
        let mode = self.mode(now);
        let mut out = vec!["--mode".to_string(), mode.name.into()];
        if mode.id == 0 {
            return out;
        }
        let mut add = |flag: &str, value: Option<String>| {
            if let Some(value) = value {
                out.extend([flag.to_string(), value]);
            }
        };
        add("--brightness", self.brightness.map(|n| n.to_string()));
        add("--speed", self.speed.filter(|_| mode.speed).map(|n| n.to_string()));
        add("--option", self.option.filter(|_| mode.options > 1).map(|n| n.to_string()));
        if mode.color && self.dazzle {
            out.push("--dazzle".into());
        } else if mode.color && !self.color.is_empty() {
            add("--color", Some(self.color.clone()));
        }
        out
    }
}

/// The shipped theme, then every theme file in `dir`. Bad files give a reason.
pub fn themes(dir: Option<&Path>) -> Vec<Result<Theme, String>> {
    let parse = |bytes: &[u8]| -> gk68::Result<Theme> { Theme::parse(&serde_json::from_slice(bytes)?) };
    let shipped = parse(include_bytes!("../../themes/cyberpastel.json"));
    let mut out = vec![shipped.map_err(|e| e.to_string())];
    let entries = dir.and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten();
    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    out.extend(files.into_iter().map(|path| {
        let theme = std::fs::read(&path).and_then(|bytes| parse(&bytes));
        theme.map_err(|e| format!("{}: {e}", path.display()))
    }));
    out
}

/// Asks before writing, because this cannot be fully undone.
pub fn paint_card(asked: Option<Paint>) -> Element<'static, Message> {
    let out = column![heading("All effects")];
    let Some(paint) = asked else {
        return card(
            out.push(hint("Set the saved color of all 17 color effects, for Fn+[ and Fn+]."))
                .push(plain("Paint in CyberPastel", Some(Message::AskPaint(Paint::CyberPastel))))
                .push(plain("Back to rainbow", Some(Message::AskPaint(Paint::Dazzle)))),
        );
    };
    let warning = "This replaces the saved color of all 17, and any variants you picked. \
                   Undo brings back only the effect showing now. The board flashes through \
                   them for a few seconds.";
    card(out.push(text(warning).size(13).color(ORCHID)).push(
        row![primary("Replace all 17", Message::Paint(paint)), plain("Cancel", Some(Message::CancelPaint))]
            .spacing(8),
    ))
}

pub fn screen([r, g, b]: Rgb) -> Color {
    Color::from_rgb8(r, g, b)
}

fn chip<'a>(label: impl text::IntoFragment<'a>, on: bool, pick: Pick) -> Element<'a, Message> {
    button(text(label).size(13).color(if on { TEXT } else { MUTED }))
        .padding([5, 11])
        .style(move |_, _| face(if on { PURPLE } else { PANEL }, EDGE, 1.0, TEXT))
        .on_press(Message::Pick(pick))
        .into()
}

fn setting<'a>(name: &'a str, chips: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let chips = row(chips).spacing(6).align_y(Center).wrap().vertical_spacing(6);
    row![text(name).size(14).color(MUTED).width(90), chips].align_y(Center).into()
}

fn levels<'a>(name: &'a str, on: u8, pick: fn(u8) -> Pick) -> Element<'a, Message> {
    setting(name, (0..=4).map(|n| chip(n.to_string(), n == on, pick(n))).collect())
}

pub fn effect<'a>(app: &'a App, now: &'a Lights) -> Element<'a, Message> {
    let draft = &app.draft;
    let mode = draft.mode(now);
    let same = mode == now.mode;
    let themed = draft.theme.is_some();
    let modes = MODES.iter().map(|m| {
        let label = m.name.replace('-', " ");
        chip(label, !themed && m == mode, Pick::Mode(m))
    });
    // On top, so it stays in view however long the card gets.
    let action: Element<_> = match now.would_change(&draft.args(now)) {
        _ if themed => hint("Showing a theme. Pick an effect to leave it."),
        Err(e) => text(e.to_string()).size(13).color(ERROR).into(),
        Ok(false) => hint("This is what the board shows now."),
        Ok(true) => {
            row![primary("Apply lighting", Message::ApplyLights), plain("Reset", Some(Message::ResetDraft))]
                .spacing(8)
                .into()
        }
    };
    let top = row![heading("Effect"), space::horizontal(), action].height(34).align_y(Center);
    let mut out = column![top, row(modes).spacing(6).wrap().vertical_spacing(6)];
    if mode.id != 0 || themed {
        out = out.push(levels("Brightness", draft.level(now), Pick::Brightness));
    }
    if themed {
        return card(out);
    }
    if mode.speed {
        out = out.push(levels("Speed", draft.speed.unwrap_or(now.speed()), Pick::Speed));
    }
    if mode.options > 1 {
        let on = draft.option.unwrap_or(if same { now.option() } else { 0 });
        let name = if mode.name == "picture" { "Slot" } else { "Variant" };
        let chips = (0..mode.options).map(|n| chip(n.to_string(), n == on, Pick::Variant(n)));
        out = out.push(setting(name, chips.collect()));
    }
    if mode.color {
        let keep = draft.color.is_empty() && !draft.dazzle;
        let dazzle = draft.dazzle || (keep && now.dazzle());
        let kept = if now.dazzle() { "Keep dazzle" } else { "Keep color" };
        let mut chips = vec![
            chip(kept, keep, Pick::KeepColor),
            chip("Dazzle", dazzle, Pick::Dazzle),
        ];
        for (name, color) in SWATCHES {
            let [r, g, b, _] = color.into_rgba8();
            let code = format!("{r:02X}{g:02X}{b:02X}");
            let on = draft.color.trim_start_matches('#').eq_ignore_ascii_case(&code);
            chips.push(
                button(text(name).size(13).color(color))
                    .padding([5, 11])
                    .style(move |_, _| face(PANEL, if on { color } else { EDGE }, 2.0, color))
                    .on_press(Message::Pick(Pick::Color(code.clone())))
                    .into(),
            );
        }
        let mut code = row![
            text_input("Or RRGGBB", &draft.color)
                .size(14)
                .width(130)
                .on_input(|text| Message::Pick(Pick::Color(text))),
        ]
        .spacing(10)
        .align_y(Center);
        if let Ok(rgb) = parse_color(&draft.color) {
            code = code.push(text("■■■").size(18).color(screen(rgb)));
        }
        chips.push(code.into());
        out = out.push(setting("Color", chips));
    }
    card(out)
}

pub fn theme_list<'a>(app: &'a App, now: Option<&Lights>) -> Element<'a, Message> {
    let mut out = column![heading("Themes")];
    for (n, theme) in app.themes.iter().enumerate() {
        out = out.push(match theme {
            Ok(theme) => chip(theme.name(), app.draft.theme == Some(n), Pick::Theme(n)),
            Err(e) => text(e).size(13).color(ERROR).into(),
        });
    }
    let dark = now.is_some_and(|now| app.draft.level(now) == 0);
    if app.draft.theme.is_some() && dark {
        out = out.push(text("Brightness 0 would hide the theme.").size(13).color(ERROR));
    } else if app.draft.theme.is_some() {
        out = out
            .push(hint("Replaces picture slot 4 only. The old picture is saved first."))
            .push(
                row![primary("Apply theme", Message::ApplyTheme), plain("Reset", Some(Message::ResetDraft))]
                    .spacing(8),
            );
    } else {
        out = out.push(hint("Pick one to preview it on the keys above."));
    }
    card(out.push(hint("Your own go in ~/.config/gk68/themes. Restart to load new ones.")))
}
