//! Shows messages on the screen of the Yunzii IF68.
mod card;
mod watch;

use card::{Message, draw, fonts};
use gk68::screen::{Size, show_picture};
use std::ffi::c_int;
use std::io::{self, Error, Write};

unsafe extern "C" {
    fn signal(number: c_int, handler: usize) -> usize;
}

/// Ctrl+C and a service stop reach busctl too. It ends, which ends this program
/// once the message being shown is complete. Call this after busctl started, or
/// it would ignore them as well.
fn finish_what_is_started() {
    // SIGINT and SIGTERM to SIG_IGN on Linux. No handler runs.
    unsafe {
        signal(2, 1);
        signal(15, 1);
    }
}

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
            let mut fonts = fonts();
            show_picture(|size| draw(&mut fonts, &message, size), &mut io::stdout())
        }
        ["watch", ref apps @ ..] => {
            let mut fonts = fonts();
            let (mut busctl, messages) = watch::listen()?;
            finish_what_is_started();
            let who = if apps.is_empty() { "any app".into() } else { apps.join(", ") };
            println!("Waiting for {who}. Ctrl+C ends this.");
            let show = |message: &Message| show_picture(|size| draw(&mut fonts, message, size), &mut io::sink());
            watch::run(&messages, apps, show, &mut io::stdout());
            let status = busctl.wait()?;
            // None is a signal, which is how it is meant to end.
            match status.code() {
                None | Some(0) => Ok(()),
                Some(_) => Err(Error::other(format!("busctl failed: {status}"))),
            }
        }
        ["names"] => {
            println!("Names of apps that notify, for watch. Ctrl+C ends this.");
            let (_busctl, messages) = watch::listen()?;
            messages.iter().for_each(|message| println!("{}", message.app));
            Ok(())
        }
        ["preview", file, app, title, body] => {
            let size = Size { width: 200, height: 480 };
            let pixels = draw(&mut fonts(), &message(app, title, body), size);
            let mut out = std::fs::File::create_new(file)?;
            write!(out, "P6 {} {} 255\n", size.width, size.height)?;
            out.write_all(pixels.as_flattened())
        }
        _ => Err(Error::other(
            "Usage: gk68-notify watch [APP...] | names | send APP TITLE BODY | preview NEW_FILE.ppm APP TITLE BODY",
        )),
    }
}
