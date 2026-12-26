//! Shows messages on the screen of the Yunzii IF68, and with the lights of the GK64 and GK68.
mod alert;
mod card;
mod lights;
mod music;
mod page;
mod watch;

use card::{Message, draw, fonts};
use gk68::screen::{Ended, Size, show_picture, stream};
use page::Page;
use watch::Event;
use std::ffi::c_int;
use std::io::{self, Error, Write};
use std::sync::atomic::{AtomicBool, Ordering};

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

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn stop(_: c_int) {
    STOP.store(true, Ordering::Relaxed);
}

fn save(file: &str, size: Size, pixels: &[gk68::theme::Rgb]) -> io::Result<()> {
    let mut out = std::fs::File::create_new(file)?;
    write!(out, "P6 {} {} 255\n", size.width, size.height)?;
    out.write_all(pixels.as_flattened())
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
            let _only = gk68::claim_screen()?;
            let mut fonts = fonts();
            let (mut busctl, messages) = watch::listen(Event::message)?;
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
        ["page", ref apps @ ..] => {
            let _only = gk68::claim_screen()?;
            // Drawing before the screen is opened, since finding fonts takes a moment.
            let fonts = fonts();
            let (mut busctl, messages) = watch::listen(Some)?;
            finish_what_is_started();
            println!("Showing a page on the GIF page of the screen, Fn+P. Ctrl+C ends this.");
            let mut page = Page::new(fonts, messages, apps);
            let mut last = String::new();
            while !page.over() {
                let wait = match stream(|size| page.next(size), &mut io::sink()) {
                    Ok(Ended::Stopped) => break,
                    // Long enough for the other program to begin.
                    Ok(Ended::Wanted) => 3,
                    Err(e) => {
                        // The same again and again would fill the log.
                        if e.to_string() != last {
                            last = e.to_string();
                            println!("Trying again every 10 seconds: {last}");
                        }
                        10
                    }
                };
                page.wait(std::time::Duration::from_secs(wait));
            }
            let status = busctl.wait()?;
            match status.code() {
                None | Some(0) => Ok(()),
                Some(_) => Err(Error::other(format!("busctl failed: {status}"))),
            }
        }
        ["lights", ref rest @ ..] => {
            let options = lights::options(rest)
                .ok_or_else(|| Error::other(format!("Usage: gk68-notify {}", lights::USAGE)))?;
            let _only = gk68::claim_lights()?;
            let theme = lights::theme(options.theme)?;
            let keys = lights::keys(options.keys)?;
            // SIGHUP, SIGINT and SIGTERM. The handler only stores to an atomic.
            for number in [1, 2, 15] {
                unsafe { signal(number, stop as extern "C" fn(c_int) as usize) };
            }
            let (mut busctl, messages) = watch::listen(Some)?;
            println!("Lighting the keyboard with {}. Ctrl+C ends this.", theme.name());
            if let Some(file) = options.keys {
                println!("Using the keys, Fn combos and macros of {file} meanwhile.");
            }
            let music = options.music.then(music::Music::listen).transpose()?;
            if music.is_some() {
                println!("Showing what the computer plays. The microphone is not used.");
            }
            let over = || STOP.load(Ordering::Relaxed);
            let mut lights = lights::Lights::new(&theme, messages, music);
            let connect = || {
                lights.again();
                gk68::semitek::light::stream(&keys, || {
                    if over() { gk68::semitek::light::Next::Stop } else { lights.next(std::time::Instant::now()) }
                })
            };
            lights::run(connect, &over, std::thread::sleep, &mut io::stdout());
            // Ctrl+C reaches busctl too, so it may be gone first.
            let lost = lights.over() && !over();
            let _ = busctl.kill();
            let _ = busctl.wait();
            if lost { Err(Error::other("busctl ended, so no messages can be seen")) } else { Ok(()) }
        }
        ["alert", ref apps @ ..] if !apps.is_empty() && apps.iter().all(|app| !app.starts_with('-')) => {
            let _only = gk68::claim_alerts()?;
            let mut board = alert::Gk68::new()?;
            // SIGHUP, SIGINT and SIGTERM. The handler only stores to an atomic.
            for number in [1, 2, 15] {
                unsafe { signal(number, stop as extern "C" fn(c_int) as usize) };
            }
            let (mut busctl, messages) = watch::listen(Some)?;
            println!("The GK68 turns green for messages of {}. Ctrl+C ends this.", apps.join(", "));
            let mut alerts = alert::Alerts::new(apps, messages);
            while !STOP.load(Ordering::Relaxed) && !alerts.over() {
                alerts.step(&mut board, std::time::Instant::now(), &mut io::stdout());
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            // Ctrl+C reaches busctl too, so it may be gone first.
            let lost = !STOP.load(Ordering::Relaxed);
            let _ = busctl.kill();
            let _ = busctl.wait();
            alert::leave(&mut board, std::thread::sleep, &mut io::stdout())?;
            if lost { Err(Error::other("busctl ended, so no messages can be seen")) } else { Ok(()) }
        }
        ["alert-test", "--write"] => {
            let _only = gk68::claim_alerts()?;
            // Ctrl+C does not leave it green. This takes a few seconds only.
            finish_what_is_started();
            alert::test(&mut alert::Gk68::new()?, std::thread::sleep, &mut io::stdout())?;
            println!("The lighting from before is back and verified.");
            Ok(())
        }
        ["names"] => {
            println!("Names of apps that notify, for watch. Ctrl+C ends this.");
            let (_busctl, messages) = watch::listen(Event::message)?;
            messages.iter().for_each(|message| println!("{}", message.app));
            Ok(())
        }
        ["preview", file, app, title, body] => {
            let size = Size { width: 200, height: 480 };
            save(file, size, &draw(&mut fonts(), &message(app, title, body), size))
        }
        ["preview-page", file, app, title, body] => {
            let size = Size { width: 200, height: 480 };
            save(file, size, &page::sample(&mut fonts(), &message(app, title, body), size)?)
        }
        _ => Err(Error::other(format!(
            "Usage: gk68-notify page [APP...] | watch [APP...] | lights [THEME_FILE] [--keys LAYER_FILE] [--music] | {} | names | send APP TITLE BODY | preview NEW_FILE.ppm APP TITLE BODY | preview-page NEW_FILE.ppm APP TITLE BODY",
            alert::USAGE
        ))),
    }
}
