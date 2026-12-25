//! Keeps a theme on the lights of a Semitek keyboard, such as the GK64.
use gk68::semitek::keys::themed;
use gk68::semitek::light::{Ended, Next};
use gk68::theme::Theme;
use std::io::{Result, Write};
use std::time::Duration;

const CYBERPASTEL: &str = include_str!("../../themes/cyberpastel.json");

pub fn theme(file: Option<&str>) -> Result<Theme> {
    let text = file.map_or(Ok(CYBERPASTEL.into()), std::fs::read_to_string)?;
    Theme::parse(&serde_json::from_str(&text)?)
}

/// Shows the theme once per connection. The keyboard keeps it from then on.
pub fn keep<'a>(theme: &Theme, stop: &'a impl Fn() -> bool) -> impl FnMut() -> Next + 'a {
    let mut picture = Some(themed(theme));
    move || match picture.take() {
        _ if stop() => Next::Stop,
        Some(picture) => Next::Show(picture),
        None => Next::Same,
    }
}

/// Connects again and again until it is stopped.
pub fn run(
    mut connect: impl FnMut() -> Result<Ended>,
    stop: &impl Fn() -> bool,
    sleep: impl Fn(Duration),
    out: &mut impl Write,
) {
    let mut last = String::new();
    while !stop() {
        let wait = match connect() {
            Ok(Ended::Stopped) => break,
            Ok(Ended::Lapsed) => 0,
            // Long enough for the other program to begin.
            Ok(Ended::Wanted) => 3,
            Err(e) => {
                // The same again and again would fill the log.
                if e.to_string() != last {
                    last = e.to_string();
                    let _ = writeln!(out, "Trying again every 5 seconds: {last}");
                }
                5
            }
        };
        // In steps, so a stop does not have to wait for it.
        for _ in 0..wait * 5 {
            if stop() {
                break;
            }
            sleep(Duration::from_millis(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::Error;

    #[test]
    fn the_theme_is_shown_once_and_then_kept() {
        let stopped = Cell::new(false);
        let stop = || stopped.get();
        let theme = theme(None).unwrap();
        let mut next = keep(&theme, &stop);
        assert!(matches!(next(), Next::Show(picture) if picture == themed(&theme)));
        assert!(matches!(next(), Next::Same));
        stopped.set(true);
        assert!(matches!(next(), Next::Stop));
    }

    #[test]
    fn connects_again_until_stopped() {
        let (calls, slept) = (Cell::new(0), Cell::new(Duration::ZERO));
        let connect = || {
            calls.set(calls.get() + 1);
            match calls.get() {
                1 | 2 => Err(Error::other("unplugged")),
                3 => Ok(Ended::Lapsed),
                4 => Ok(Ended::Wanted),
                _ => Ok(Ended::Stopped),
            }
        };
        let mut out = vec![];
        run(connect, &|| false, |time| slept.set(slept.get() + time), &mut out);
        assert_eq!((calls.get(), slept.get()), (5, Duration::from_secs(13)));
        assert_eq!(String::from_utf8(out).unwrap().matches("unplugged").count(), 1);
    }

    #[test]
    fn a_stop_does_not_wait() {
        let steps = Cell::new(0);
        let sleep = |_| steps.set(steps.get() + 1);
        run(|| Err(Error::other("unplugged")), &|| steps.get() == 2, sleep, &mut vec![]);
        assert_eq!(steps.get(), 2);
    }
}
