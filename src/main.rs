//! Command line. The work is in the library.
use gk68::snapshot::capture;
use gk68::{Device, Result, backup_path, discover, dynamic_light, hex, identity, load, save};
use gk68::{chatter, decode, diff, keymap, live, live_debounce, live_keymap, live_macro, live_options, live_profile, live_switch, live_theme, live_via, rgb, screen, semitek, snapshot, theme, via};
use gk68::if68::IF68;
use gk68::ut472::UT472;
use serde_json::Value;
use std::ffi::c_int;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::time::Duration;

unsafe extern "C" {
    fn tcflush(fd: c_int, queue: c_int) -> c_int;
    fn signal(number: c_int, handler: usize) -> usize;
}

/// Asks for typed text. False on anything else, or when time runs out.
fn confirm_typed(text: &str, seconds: u64, check: impl Fn(&str) -> bool) -> Result<bool> {
    println!("On the keyboard, type  {text}  then Enter within {seconds} seconds to keep this.");
    println!("Do nothing, or press Enter alone, to undo it.");
    // Drop anything typed before the change. 0 is stdin and TCIFLUSH on Linux.
    if unsafe { tcflush(0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = tx.send(io::stdin().read_line(&mut line).map(|_| line));
    });
    match rx.recv_timeout(Duration::from_secs(seconds)) {
        Ok(line) => Ok(check(&line?)),
        Err(_) => Ok(false),
    }
}

/// For live lighting, which ends by itself and must get to the way back.
fn ignore_signals() {
    // SIGHUP, SIGINT and SIGTERM to SIG_IGN on Linux. No handler runs.
    for number in [1, 2, 15] {
        unsafe { signal(number, 1) };
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();

    match args.as_slice() {
        [cmd] if cmd == "scan" => println!("3151:5030 interface 02 {}", discover()?.0),
        [cmd, flag] if cmd == "if68-test" && flag == "--write" => {
            let path = backup_path("if68")?;
            let mut dev = via::Device::open(&IF68)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 if68-restore {path}");
                Ok(())
            };
            live_via::test(&mut dev, &IF68, keep, std::thread::sleep, &mut io::stdout())?;
            println!("IF68 write test passed. Everything is as it was.");
        }
        [cmd, flag] if cmd == "if68-screen-open" && flag == "--write" => {
            let path = backup_path("if68")?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved keys, knob and lighting in {path}");
                Ok(())
            };
            let usb = || screen::interfaces("/sys/bus/usb/devices".as_ref());
            let connect = || via::Device::open(&IF68);
            screen::open(connect, &IF68, usb, keep, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, flag] if cmd == "if68-clock" && flag == "--write" => {
            let keep = |v: &Value| {
                let path = backup_path("if68")?;
                save(&path, v)?;
                println!("Restore with  gk68 if68-restore {path}");
                Ok(())
            };
            screen::clock(
                || via::Device::open(&IF68),
                via::Lcd::open,
                &IF68,
                screen::Moment::now,
                keep,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, flag] if cmd == "if68-picture-test" && flag == "--write" => {
            screen::show_picture(screen::corners, &mut io::stdout())?;
            println!("Press Fn+O to see it. Which color is in which corner?");
        }
        [cmd, flag] if cmd == "if68-live-test" && flag == "--write" => {
            println!("Press Fn+P now and watch. This replaces all GIFs on the screen.");
            screen::live_test(&mut io::stdout())?;
            println!("Did it count from 1 to 20 without white or broken parts? It now repeats.");
        }
        [cmd, flag] if cmd == "if68-switch-test" && flag == "--write" => {
            println!("Press Fn+P now and watch. This replaces all GIFs on the screen.");
            screen::switch_test(&mut io::stdout())?;
            println!("Did it go 1 2 1 2 1 2 1 2, and was there a download page in between?");
        }
        [cmd, flag] if cmd == "if68-erase-test" && flag == "--write" => {
            println!("Press Fn+P now and watch. This replaces all GIFs on the screen.");
            screen::erase_test(&mut io::stdout())?;
            println!("Did it go 1 2 3 2 4 2 5, and was the 2 whole each time?");
        }
        [cmd, path] if cmd == "if68-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = via::Device::open(&IF68)?;
            live_via::restore(&mut dev, &IF68, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd] if cmd == "if68-read" => {
            let mut dev = via::Device::open(&IF68)?;
            print!("{}", via::render(&via::read(&mut dev, &IF68)?, &IF68));
        }
        [cmd, flag] if cmd == "ut472-test" && flag == "--write" => {
            let path = backup_path("ut472")?;
            let mut dev = via::Device::open(&UT472)?;
            ignore_signals();
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 ut472-restore {path}");
                Ok(())
            };
            live_via::test(&mut dev, &UT472, keep, std::thread::sleep, &mut io::stdout())?;
            println!("UT47.2 write test passed. Everything is as it was.");
        }
        [cmd, path] if cmd == "ut472-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = via::Device::open(&UT472)?;
            ignore_signals();
            live_via::restore(&mut dev, &UT472, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd] if cmd == "ut472-read" => {
            let mut dev = via::Device::open(&UT472)?;
            print!("{}", via::render(&via::read(&mut dev, &UT472)?, &UT472));
        }
        [cmd] if cmd == "semitek-counts" => {
            let counts = semitek::counts::read(&mut semitek::Device::open()?)?;
            let total: u64 = counts.iter().copied().map(u64::from).sum();
            println!("{total} presses on {} keys", counts.iter().filter(|c| **c != 0).count());
            for (number, _) in counts.iter().enumerate().filter(|(n, c)| {
                **c != 0 && !semitek::keys::numbered().any(|(key, _)| key == *n)
            }) {
                println!("Key {number} has presses but is not in our table");
            }
            for (number, key) in semitek::keys::numbered().filter(|(n, _)| counts[*n] == 0) {
                println!("Key {number}, {}, has none", decode::binding(key));
            }
        }
        [cmd, path, flag] if cmd == "semitek-save" && flag == "--write" => {
            let theme = theme::Theme::parse(&serde_json::from_slice(&fs::read(path)?)?)?;
            let mut dev = semitek::Device::open()?;
            ignore_signals();
            let picture = semitek::keys::themed(&theme);
            semitek::saved::save(&mut dev, &picture, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, rest @ .., flag]
            if ["semitek-keys", "semitek-fn", "semitek-layer"].contains(&cmd.as_str()) && flag == "--write" =>
        {
            use semitek::remap::Change;
            let change = match (cmd.as_str(), rest) {
                ("semitek-layer", [path]) => Change::layer(&serde_json::from_slice(&fs::read(path)?)?)?,
                ("semitek-layer", _) => return Err(io::Error::other("Usage: gk68 semitek-layer FILE --write")),
                _ => Change::keys(cmd == "semitek-fn", rest)?,
            };
            let mut dev = semitek::Device::open()?;
            ignore_signals();
            let confirm = |phrase: &str| confirm_typed(phrase, 60, |line| live_switch::same_typed(line, phrase));
            let memory = semitek::layer::Memory::here()?;
            semitek::remap::save(&mut dev, &change, &memory, confirm, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd] if cmd == "semitek-identity" => {
            print!("{}", semitek::render(&semitek::identify(&mut semitek::Device::open()?)?));
        }
        [cmd, flag] if ["semitek-light-test", "semitek-map", "semitek-learn"].contains(&cmd.as_str()) && flag == "--write" => {
            let mut dev = semitek::Device::open()?;
            ignore_signals();
            if cmd == "semitek-map" {
                semitek::map::find(&mut dev, std::thread::sleep, &mut io::stdout())?;
            } else if cmd == "semitek-learn" {
                semitek::learn::learn(&mut dev, std::thread::sleep, &mut io::stdout())?;
            } else {
                semitek::light::test(&mut dev, std::thread::sleep, &mut io::stdout())?;
            }
        }
        [cmd, path, flag] if cmd == "semitek-theme" && flag == "--write" => {
            let theme = theme::Theme::parse(&serde_json::from_slice(&fs::read(path)?)?)?;
            let mut dev = semitek::Device::open()?;
            ignore_signals();
            semitek::map::theme(&mut dev, &theme, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd] if cmd == "identity" => {
            println!(
                "{}",
                identity(Device::open(&discover()?)?.query([0x8f, 0, 0, 0, 0])?)?
            );
        }
        [cmd, rest @ ..] if cmd == "chatter" && rest.len() <= 1 => {
            let seconds = match rest {
                [text] => text.parse().ok().filter(|n| (1..=3600).contains(n)),
                _ => Some(60),
            }
            .ok_or_else(|| io::Error::other("chatter takes 1 to 3600 seconds"))?;
            println!("Listening for {seconds} seconds. Type normally, but no passwords.");
            print!(
                "{}",
                chatter::run(&discover()?.1, Duration::from_secs(seconds))?
            );
        }
        [cmd] if cmd == "dynamic-light" => {
            let dev = Device::open(&discover()?)?;
            identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
            let page = dev.query([0x94, 0, 0, 0, 0])?;
            println!("{}\nDynamic light: {}", hex(&page), dynamic_light(&page)?);
        }
        [cmd, path, rest @ ..] if cmd == "decode" && (rest.is_empty() || rest == ["--all"]) => {
            let snapshot = load(path)?;
            io::stdout().write_all(decode::render(&snapshot, !rest.is_empty()).as_bytes())?;
        }
        [cmd, old, new] if cmd == "diff" => {
            let text = diff::render(&load(old)?, &load(new)?);
            io::stdout().write_all(text.as_bytes())?;
        }
        [cmd, path, rest @ ..] if cmd == "rgb" => {
            let text = rgb::preview(&load(path)?, rest)?;
            io::stdout().write_all(text.as_bytes())?;
        }
        [cmd, path, rest @ ..] if cmd == "keymap" => {
            print!("{}", keymap::preview(&load(path)?, rest)?);
        }
        [cmd, rest @ ..] if cmd == "key-set" && !rest.is_empty() => {
            let changes = keymap::parse_changes(rest)?;
            if !io::stdin().is_terminal() {
                return Err(io::Error::other("key-set must run in a terminal"));
            }
            let path = backup_path("keymap")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 key-restore {path}");
                Ok(())
            };
            live_keymap::key_set(
                &mut dev,
                None,
                &changes,
                keep,
                |text| confirm_typed(text, 60, |line| live_switch::same_typed(line, text)),
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, path] if cmd == "key-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_keymap::key_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, rest @ ..] if cmd == "fn-set" && !rest.is_empty() => {
            let (os, rest) = match rest {
                [flag, rest @ ..] if flag == "--mac" => (keymap::FN_MAC, rest),
                rest => (keymap::FN_WIN, rest),
            };
            let changes = keymap::parse_fn_changes(os, rest)?;
            let path = backup_path("keymap")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 fn-restore {path}");
                Ok(())
            };
            let out = &mut io::stdout();
            live_keymap::fn_set(&mut dev, os, &changes, keep, std::thread::sleep, out)?;
        }
        [cmd, path] if cmd == "fn-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_keymap::fn_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, flag] if cmd == "fn-test" && flag == "--write" => {
            let path = backup_path("keymap")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved all keymaps in {path}");
                Ok(())
            };
            live_keymap::fn_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("Fn write test passed. All keymaps are as they were.");
        }
        [cmd, path, rest @ ..] if cmd == "theme" && matches!(rest.len(), 0 | 2) => {
            let slot = match rest {
                [flag, slot] if flag == "--slot" => theme::parse_slot(slot)?,
                [] => 4,
                _ => return Err(io::Error::other("Usage: gk68 theme FILE [--slot 0-4]")),
            };
            let theme = theme::Theme::parse(&serde_json::from_slice(&fs::read(path)?)?)?;
            let ansi = io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
            io::stdout().write_all(theme::preview(&theme, slot, ansi).as_bytes())?;
        }
        [cmd, path, flag] if cmd == "rgb-test" && flag == "--write" => {
            let mut dev = Device::open(&discover()?)?;
            let save = |v: &Value| save(path, v);
            live::rgb_test(&mut dev, save, std::thread::sleep, &mut io::stdout())?;
            println!("RGB write test passed. Original saved in {path}");
        }
        [cmd, rest @ ..] if cmd == "rgb-set" && !rest.is_empty() => {
            let changes = rgb::parse(rest)?;
            let path = backup_path("rgb")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 rgb-restore {path}");
                Ok(())
            };
            live::rgb_set(
                &mut dev,
                &changes,
                keep,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, path, rest @ ..]
            if cmd == "theme-set"
                && (rest.is_empty() || (rest.len() == 2 && rest[0] == "--brightness")) =>
        {
            let theme = theme::Theme::parse(&serde_json::from_slice(&fs::read(path)?)?)?;
            let changes = rgb::parse(&theme::show_args(rest.get(1).map(String::as_str)))?;
            let saved = backup_path("theme")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&saved, v)?;
                println!("Undo with  gk68 theme-restore {saved}");
                Ok(())
            };
            live_theme::theme_set(
                &mut dev,
                &theme.picture(),
                &changes,
                keep,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, key, kind] if cmd == "switch-set" => {
            let kind = live_switch::parse_args(key, kind)?;
            if !io::stdin().is_terminal() {
                return Err(io::Error::other("switch-set must run in a terminal"));
            }
            let path = backup_path("switch")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 switch-restore {path}");
                Ok(())
            };
            live_switch::switch_set(
                &mut dev,
                kind,
                keep,
                || confirm_typed("i", 30, live_switch::confirms),
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, kind] if cmd == "switch-all" => {
            let kind = live_switch::parse_kind(kind)?;
            if !io::stdin().is_terminal() {
                return Err(io::Error::other("switch-all must run in a terminal"));
            }
            let path = backup_path("switch-all")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved the current settings in {path}");
                println!("Undo with  gk68 switch-all magnetic");
                Ok(())
            };
            let phrase = live_switch::PHRASE;
            live_switch::switch_all(
                &mut dev,
                kind,
                keep,
                || confirm_typed(phrase, 60, live_switch::confirms_phrase),
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, path] if cmd == "switch-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_switch::switch_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, value] if cmd == "debounce-set" => {
            let value = live_debounce::parse_value(value)?;
            let path = backup_path("debounce")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 debounce-restore {path}");
                Ok(())
            };
            live_debounce::debounce_set(
                &mut dev,
                value,
                keep,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, path] if cmd == "debounce-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_debounce::debounce_restore(
                &mut dev,
                &file,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, flag] if cmd == "macro-test" && flag == "--write" => {
            let path = backup_path("macro-test")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved the unused slot in {path}");
                Ok(())
            };
            live_macro::macro_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("Macro write test passed.");
        }
        [cmd, flag] if cmd == "profile-test" && flag == "--write" => {
            let path = backup_path("profile-test")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved the current settings in {path}");
                Ok(())
            };
            live_profile::profile_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("Profile test passed. Profile 1 is back and everything is as it was.");
        }
        [cmd, n] if cmd == "profile-set" => {
            let n = n.parse().ok().filter(|n| (1..=4).contains(n));
            let n: u8 = n.ok_or_else(|| io::Error::other("Profiles are 1 to 4"))?;
            let path = backup_path("profile")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 profile-set {}", v["profile"].as_u64().unwrap_or(0) + 1);
                Ok(())
            };
            live_profile::profile_set(
                &mut dev,
                n - 1,
                keep,
                |text| confirm_typed(text, 60, |line| live_switch::same_typed(line, text)),
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd] if cmd == "profile-home" => {
            let mut dev = Device::open(&discover()?)?;
            live_profile::profile_home(&mut dev, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, name, value] if cmd == "option-set" => {
            let change = live_options::Change::parse(name, value)?;
            if !io::stdin().is_terminal() {
                return Err(io::Error::other("option-set must run in a terminal"));
            }
            let path = backup_path("option")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  gk68 option-restore {path}");
                Ok(())
            };
            live_options::option_set(
                &mut dev,
                change,
                keep,
                |text| confirm_typed(text, 60, |line| live_switch::same_typed(line, text)),
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, path] if cmd == "option-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_options::option_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, flag] if cmd == "option-test" && flag == "--write" => {
            let path = backup_path("option")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved the current settings in {path}");
                Ok(())
            };
            live_options::option_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("All four settings can be written. Everything is as it was.");
        }
        [cmd, path] if cmd == "theme-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_theme::theme_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, name, flag] if cmd == "rgb-paint" && flag == "--write" => {
            let paint = rgb::Paint::parse(name)?;
            let path = backup_path("rgb")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved the current effect only. gk68 rgb-restore {path}");
                Ok(())
            };
            live::paint_effects(&mut dev, paint, keep, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, path] if cmd == "rgb-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live::rgb_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, path] if cmd == "snapshot" => {
            let dev = Device::open(&discover()?)?;
            let data = capture(|h| dev.query(h))?;
            snapshot::Snapshot::parse(&data)?;
            save(path, &data)?;
            println!("Saved partial snapshot to {path}");
        }
        _ => {
            return Err(io::Error::other(
                "Usage: gk68 scan | identity | dynamic-light | chatter [SECONDS] | snapshot FILE | decode FILE [--all] \
                 | diff OLD NEW | rgb FILE [CHANGES] | rgb-test NEW_FILE --write \
                 | rgb-set CHANGES | rgb-restore FILE \
                 | rgb-paint cyberpastel|dazzle --write | theme FILE [--slot 0-4] \
                 | theme-set FILE [--brightness 1-4] | theme-restore SAVED_FILE \
                 | debounce-set 0-10 | debounce-restore FILE \
                 | profile-set 1-4 | profile-test --write | profile-home | macro-test --write | option-test --write | option-set NAME VALUE | option-restore FILE \
                 | switch-set I mechanical|magnetic | switch-restore FILE \
                 | switch-all mechanical|magnetic \
                 | keymap FILE [--layer 0-3] KEY=ACTION... \
                 | semitek-identity | semitek-light-test --write | semitek-map --write | semitek-learn --write | semitek-theme FILE --write | semitek-save FILE --write | semitek-counts | semitek-keys KEY=ACTION... --write | semitek-fn KEY=ACTION... --write | semitek-layer FILE --write | ut472-read | ut472-test --write | ut472-restore FILE | if68-read | if68-test --write | if68-restore FILE | if68-screen-open --write | if68-clock --write | if68-picture-test --write | if68-live-test --write | if68-switch-test --write | if68-erase-test --write | key-set KEY=ACTION... | key-restore FILE \
                 | fn-test --write | fn-set [--mac] KEY=ACTION... | fn-restore FILE",
            ));
        }
    }
    Ok(())
}
