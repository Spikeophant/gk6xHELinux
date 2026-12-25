//! Draws a message for the screen of the IF68. The background is white, because
//! only what is not white has to be sent, and sending is slow. The live page in
//! page.rs draws with the same tools, but on a dark background.
use cosmic_text::{Attrs, Buffer, Color, FontSystem, Metrics, Shaping, SwashCache, Weight};
use gk68::screen::Size;
use gk68::theme::Rgb;

pub const MARGIN: i32 = 12;
const WHITE: Rgb = [255; 3];
// CyberPastel: purple-main, and the background color for the text.
pub const PURPLE: Rgb = [0x78, 0x50, 0xdc];
pub const INK: Rgb = [0x1a, 0x1a, 0x2e];

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub app: String,
    pub title: String,
    pub body: String,
}

/// Keeps a long message from taking long to lay out. The screen holds less.
pub fn tidy(text: &str) -> String {
    let clean = |c: char| if c.is_control() && c != '\n' { ' ' } else { c };
    text.trim().chars().take(600).map(clean).collect()
}

/// The installed fonts, but not the color emoji font. Its format cannot be drawn
/// here, and emoji would be left blank. Without it, a font in one color is used,
/// such as Noto Emoji.
pub fn fonts() -> FontSystem {
    let mut fonts = FontSystem::new();
    let color: Vec<_> = fonts
        .db()
        .faces()
        .filter(|face| face.families.iter().any(|(name, _)| name == "Noto Color Emoji"))
        .map(|face| face.id)
        .collect();
    color.into_iter().for_each(|id| fonts.db_mut().remove_face(id));
    fonts
}

pub struct Canvas {
    pub size: Size,
    pub pixels: Vec<Rgb>,
}

impl Canvas {
    /// Mixes a color in. Anything outside the margins is left out.
    pub fn dot(&mut self, x: i32, y: i32, color: Rgb, alpha: u8) {
        let (width, height) = (i32::from(self.size.width), i32::from(self.size.height));
        if !(MARGIN..width - MARGIN).contains(&x) || !(MARGIN..height - MARGIN).contains(&y) {
            return;
        }
        let old = &mut self.pixels[(y * width + x) as usize];
        let mix = |old: u8, new: u8| {
            ((u32::from(old) * u32::from(255 - alpha) + u32::from(new) * u32::from(alpha)) / 255) as u8
        };
        *old = std::array::from_fn(|i| mix(old[i], color[i]));
    }

    /// Returns where the text ends.
    pub fn text(&mut self, fonts: &mut FontSystem, text: &str, top: i32, size: f32, bold: bool, color: Rgb) -> i32 {
        if text.is_empty() {
            return top;
        }
        let metrics = Metrics::new(size, (size * 1.25).round());
        let mut buffer = Buffer::new(fonts, metrics);
        let width = i32::from(self.size.width) - 2 * MARGIN;
        let room = i32::from(self.size.height) - MARGIN - top;
        buffer.set_size(fonts, Some(width as f32), Some(room.max(0) as f32));
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        buffer.set_text(fonts, text, &Attrs::new().weight(weight), Shaping::Advanced, None);
        buffer.shape_until_scroll(fonts, false);
        // Whole lines only.
        let line = metrics.line_height as i32;
        let end = top + (room / line).max(0) * line;
        let [r, g, b] = color;
        buffer.draw(fonts, &mut SwashCache::new(), Color::rgb(r, g, b), |x, y, w, h, color| {
            for (dx, dy) in (0..h as i32).flat_map(|dy| (0..w as i32).map(move |dx| (dx, dy))) {
                if top + y + dy < end {
                    let [r, g, b, a] = color.as_rgba();
                    self.dot(MARGIN + x + dx, top + y + dy, [r, g, b], a);
                }
            }
        });
        top + buffer.layout_runs().count() as i32 * line
    }
}

pub fn draw(fonts: &mut FontSystem, message: &Message, size: Size) -> Vec<Rgb> {
    let pixels = vec![WHITE; usize::from(size.width) * usize::from(size.height)];
    let mut canvas = Canvas { size, pixels };
    let [app, title, body] = [&message.app, &message.title, &message.body].map(|text| tidy(text));
    let mut top = canvas.text(fonts, &app, MARGIN, 18.0, true, PURPLE) + 4;
    for y in top..top + 3 {
        for x in 0..size.width.into() {
            canvas.dot(x, y, PURPLE, 255);
        }
    }
    top += 13;
    top = canvas.text(fonts, &title, top, 26.0, true, INK) + 8;
    canvas.text(fonts, &body, top, 22.0, false, INK);
    canvas.pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size { width: 200, height: 480 };

    fn message(app: &str, title: &str, body: &str) -> Message {
        Message { app: app.into(), title: title.into(), body: body.into() }
    }

    fn inked(pixels: &[Rgb], rows: std::ops::Range<usize>) -> usize {
        pixels[rows.start * 200..rows.end * 200].iter().filter(|&&p| p != WHITE).count()
    }

    #[test]
    fn a_message_is_mostly_white_and_stays_inside() {
        let mut fonts = fonts();
        let long = "word ".repeat(400);
        for message in [message("Signal", "Hello", "How are you?"), message(&long, &long, &long), message("", "", "")] {
            let pixels = draw(&mut fonts, &message, SIZE);
            assert_eq!(pixels.len(), 200 * 480);
            for (i, _) in pixels.iter().enumerate().filter(|(_, p)| **p != WHITE) {
                let (x, y) = (i % 200, i / 200);
                assert!((12..188).contains(&x) && (12..468).contains(&y), "{x} {y}");
            }
        }
        let short = draw(&mut fonts, &message("Signal", "Hello", "How are you?"), SIZE);
        assert!(inked(&short, 0..200) > 500 && inked(&short, 250..480) == 0);
    }

    #[test]
    fn title_and_body_do_not_overlap() {
        let mut fonts = fonts();
        let ink = |title, body| inked(&draw(&mut fonts, &message("App", title, body), SIZE), 0..480);
        let mut ink = ink;
        let both = ink("A longer title that wraps", "Body");
        let (title, body, none) = (ink("A longer title that wraps", ""), ink("", "Body"), ink("", ""));
        assert_eq!(both - none, (title - none) + (body - none));
    }

    #[test]
    fn emoji_are_drawn() {
        let mut fonts = fonts();
        // Only a computer with such a font can tell.
        if !fonts.db().faces().any(|face| face.families.iter().any(|(name, _)| name == "Noto Emoji")) {
            return;
        }
        let mut ink = |body| inked(&draw(&mut fonts, &message("App", "Hi", body), SIZE), 0..480);
        assert!(ink("🔊") > ink("") + 50);
    }

    #[test]
    fn control_characters_are_dropped() {
        assert_eq!(tidy("  a\tb\u{1b}[31m\nc "), "a b [31m\nc");
        assert_eq!(tidy(&"x".repeat(5000)).len(), 600);
    }
}
