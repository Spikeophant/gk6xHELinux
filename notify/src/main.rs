//! Shows messages on the screen of the Yunzii IF68.
mod card;

use card::{Message, draw};
use cosmic_text::FontSystem;
use gk68::screen::{Size, show_picture};
use std::io::{self, Error, Write};

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let message = |app: &str, title: &str, body: &str| Message {
        app: app.into(),
        title: title.into(),
        body: body.into(),
    };
    match args[..] {
        ["send", app, title, body] => {
            let message = message(app, title, body);
            // Before the screen is opened, since finding fonts takes a moment.
            let mut fonts = FontSystem::new();
            show_picture(|size| draw(&mut fonts, &message, size), &mut io::stdout())
        }
        ["preview", file, app, title, body] => {
            let size = Size { width: 200, height: 480 };
            let pixels = draw(&mut FontSystem::new(), &message(app, title, body), size);
            let mut out = std::fs::File::create_new(file)?;
            write!(out, "P6 {} {} 255\n", size.width, size.height)?;
            out.write_all(pixels.as_flattened())
        }
        _ => Err(Error::other(
            "Usage: gk68-notify send APP TITLE BODY | preview NEW_FILE.ppm APP TITLE BODY",
        )),
    }
}
