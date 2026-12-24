mod chatter;
mod decode;
mod diff;
mod keymap;
mod layout;
mod live;
mod live_debounce;
mod live_keymap;
mod live_switch;
mod live_theme;
mod rgb;
mod snapshot;
mod theme;
use serde_json::{Value, json};
use snapshot::capture;
use std::ffi::{CString, c_char, c_int, c_void};
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::Duration;

type Result<T> = io::Result<T>;
type Page = [u8; 64];
const DESC: &[u8] = &[
    6, 255, 255, 9, 2, 161, 1, 9, 2, 21, 128, 37, 127, 149, 64, 117, 8, 177, 2, 192,
];

fn discover() -> Result<(String, PathBuf)> {
    let mut matches = vec![];
    for entry in fs::read_dir("/sys/class/hidraw")? {
        let entry = entry?;
        let dev = entry.path().join("device").canonicalize()?;
        let Some(interface) = dev.parent() else {
            continue;
        };
        let Some(usb) = interface.parent() else {
            continue;
        };
        let attr = |key: &str| fs::read_to_string(usb.join(key)).unwrap_or_default();
        if attr("idVendor").trim() == "3151"
            && attr("idProduct").trim() == "5030"
            && attr("product").trim() == "Skyloong Gaming Keyboard"
            && fs::read_to_string(interface.join("bInterfaceNumber"))?.trim() == "02"
            && fs::read(dev.join("report_descriptor"))? == DESC
        {
            matches.push((format!("/dev/{}", entry.file_name().to_string_lossy()), dev));
        }
    }
    if matches.len() != 1 {
        return Err(io::Error::other(format!(
            "Expected one GK68 candidate, got {}",
            matches.len()
        )));
    }
    Ok(matches.remove(0))
}

#[link(
    name = "libhidapi-hidraw.so.0",
    kind = "dylib",
    modifiers = "+verbatim"
)]
unsafe extern "C" {
    fn hid_open_path(path: *const c_char) -> *mut c_void;
    fn hid_close(dev: *mut c_void);
    fn hid_send_feature_report(dev: *mut c_void, buf: *const u8, len: usize) -> c_int;
    fn hid_get_feature_report(dev: *mut c_void, buf: *mut u8, len: usize) -> c_int;
}

unsafe extern "C" {
    fn tcflush(fd: c_int, queue: c_int) -> c_int;
}

/// Asks for typed text. False on anything else, or when time runs out.
fn confirm_typed(text: &str, seconds: u64, check: impl Fn(&str) -> bool) -> Result<bool> {
    println!("On the GK68, type  {text}  then Enter within {seconds} seconds to keep this.");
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

struct Device(*mut c_void);
impl Drop for Device {
    fn drop(&mut self) {
        // Sole owner of a non-null handle from hid_open_path.
        unsafe { hid_close(self.0) }
    }
}

fn packet(header: [u8; 5]) -> Result<[u8; 65]> {
    match header {
        [0x80 | 0x83..=0x89 | 0x8f | 0x91 | 0x94 | 0x97 | 0xe6, 0, 0, 0, 0]
        | [0x8b, 0..=49, 0..=3, 0, 0]
        | [0x8c, 0..=4, 255, 0..=5, 0]
        | [0xe5, 0..=4 | 6, 1, 0..=3, 0]
        | [0xe5, 5 | 7 | 9 | 251 | 252, 1, 0..=1, 0]
        | [0xe5, 10, 1, 0..=7, 0]
        | [0x8a, 0..=3, 255, 0..=7, 0..=3]
        | [0x90, 0..=1, 0, 255, 0..=7] => (),
        _ => return Err(io::Error::other("Unrecognized read")),
    }
    let mut buf = [0; 65];
    buf[1..6].copy_from_slice(&header);
    buf[8] = !header.into_iter().fold(0u8, u8::wrapping_add);
    Ok(buf)
}

impl Device {
    fn open(found: &(String, PathBuf)) -> Result<Self> {
        let path = CString::new(found.0.as_bytes())?;
        // The path remains NUL-terminated for the duration of the call.
        let ptr = unsafe { hid_open_path(path.as_ptr()) };
        if ptr.is_null() {
            return Err(io::Error::other("Cannot open hidraw, check uaccess"));
        }
        let dev = Self(ptr);
        if &discover()? != found {
            return Err(io::Error::other("Device changed during open"));
        }
        Ok(dev)
    }

    fn query(&self, header: [u8; 5]) -> Result<Page> {
        let request = packet(header)?;
        let mut reply = [0u8; 65];
        let delay = Duration::from_millis(10);
        std::thread::sleep(delay);
        // Handle stays open and both buffers span the full transfer.
        if unsafe { hid_send_feature_report(self.0, request.as_ptr(), 65) } != 65 {
            return Err(io::Error::other("Feature request failed"));
        }
        std::thread::sleep(delay);
        if unsafe { hid_get_feature_report(self.0, reply.as_mut_ptr(), 65) } != 65 || reply[0] != 0
        {
            return Err(io::Error::other("Invalid feature reply"));
        }
        Ok(reply[1..].try_into().unwrap())
    }
}

impl live::Port for Device {
    fn query(&mut self, header: [u8; 5]) -> Result<Page> {
        Device::query(self, header)
    }

    // The only setters. Each accepts only its own checked frame type.
    fn write_rgb(&mut self, frame: &rgb::Frame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_picture(&mut self, frame: &theme::PictureFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_debounce(&mut self, frame: &live_debounce::DebounceFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_switch(&mut self, frame: &live_switch::SwitchFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_key(&mut self, frame: &keymap::KeyFrame) -> Result<()> {
        self.send(frame.bytes())
    }
}

impl Device {
    /// Private to the setters above. Callers never supply raw bytes.
    fn send(&self, bytes: &Page) -> Result<()> {
        let mut request = [0u8; 65];
        request[1..].copy_from_slice(bytes);
        std::thread::sleep(Duration::from_millis(10));
        // Handle stays open and the buffer spans the full transfer.
        if unsafe { hid_send_feature_report(self.0, request.as_ptr(), 65) } != 65 {
            return Err(io::Error::other("Feature write failed"));
        }
        Ok(())
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

fn identity(page: Page) -> Result<Value> {
    if page[..5] != [0x8f, 0x97, 11, 0, 0] || page[7..9] != [5, 4] {
        return Err(io::Error::other("Unexpected model or revision"));
    }
    Ok(json!({"model_id":2967,"usb_version":1029,"identity_payload":hex(&page)}))
}

/// Reply to 94, documented only by the vendor's Dynamic RGB app.
fn dynamic_light(page: &Page) -> Result<&'static str> {
    if page[..] == packet([0x94, 0, 0, 0, 0])?[1..] {
        return Ok("inconclusive: reply matches the request (off, or not supported)");
    }
    Ok(match (page[0], page[1]) {
        (0x94, 1) => "on",
        (0x94, 0) => "off, with other data in the reply",
        (0x94, _) => "unknown value",
        _ => "unexpected reply, opcode not echoed",
    })
}

fn save(path: &str, data: &Value) -> Result<()> {
    let tmp = format!("{path}.{}.partial", std::process::id());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        file.write_all(&serde_json::to_vec_pretty(data)?)?;
        file.sync_all()?;
        fs::hard_link(&tmp, path)
    })();
    let cleanup = fs::remove_file(tmp);
    result.and(cleanup)
}

/// A new file name under the user's state directory for the replaced setting.
fn backup_path(prefix: &str) -> Result<String> {
    let base = match (std::env::var("XDG_STATE_HOME"), std::env::var("HOME")) {
        (Ok(dir), _) if dir.starts_with('/') => PathBuf::from(dir),
        (_, Ok(home)) if home.starts_with('/') => PathBuf::from(home).join(".local/state"),
        _ => return Err(io::Error::other("HOME is not set, nowhere to save")),
    };
    let dir = base.join("gk68");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let path = dir.join(format!("{prefix}-{}.json", now.as_millis()));
    path.into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("State directory is not valid UTF-8"))
}

fn load(path: &str) -> Result<snapshot::Snapshot> {
    let read = || snapshot::Snapshot::parse(&serde_json::from_slice(&fs::read(path)?)?);
    read().map_err(|e| io::Error::new(e.kind(), format!("{path}: {e}")))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();

    match args.as_slice() {
        [cmd] if cmd == "scan" => println!("3151:5030 interface 02 {}", discover()?.0),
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
        [cmd, flag] if cmd == "key-test" && flag == "--write" => {
            let path = backup_path("keymap")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved all keymaps in {path}");
                Ok(())
            };
            live_keymap::key_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("Key write test passed. All keymaps are as they were.");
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
            let mut request = ["--mode", "picture", "--option", "4"]
                .map(String::from)
                .to_vec();
            request.extend_from_slice(rest);
            let changes = rgb::parse(&request)?;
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
        [cmd, path] if cmd == "theme-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_theme::theme_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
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
                 | rgb-set CHANGES | rgb-restore FILE | theme FILE [--slot 0-4] \
                 | theme-set FILE [--brightness 1-4] | theme-restore SAVED_FILE \
                 | debounce-set 0-10 | debounce-restore FILE \
                 | switch-set I mechanical|magnetic | switch-restore FILE \
                 | switch-all mechanical|magnetic \
                 | keymap FILE [--layer 0-3] KEY=ACTION... | key-test --write \
                 | key-set KEY=ACTION... | key-restore FILE",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_and_checksum() {
        assert_eq!(
            &packet([0x8f, 0, 0, 0, 0]).unwrap()[..9],
            &[0, 143, 0, 0, 0, 0, 0, 0, 112]
        );
        assert_eq!(packet([0x8a, 3, 255, 7, 3]).unwrap()[8], 105);
        for bad in [[10, 0, 0, 0, 0], [0x8a, 4, 255, 0, 0], [0x90, 1, 0, 255, 8]] {
            assert!(packet(bad).is_err());
        }
    }

    #[test]
    fn dynamic_light_replies() {
        let mut page: Page = packet([0x94, 0, 0, 0, 0]).unwrap()[1..].try_into().unwrap();
        assert_eq!(page[7], 0x6b);
        assert!(dynamic_light(&page).unwrap().starts_with("inconclusive"));
        page[1] = 1;
        assert_eq!(dynamic_light(&page).unwrap(), "on");
        page[1] = 2;
        assert_eq!(dynamic_light(&page).unwrap(), "unknown value");
        page[..2].copy_from_slice(&[0, 1]);
        assert!(dynamic_light(&page).unwrap().starts_with("unexpected"));
        // The matching setter and the color stream stay blocked.
        for bad in [[0x14, 0, 0, 0, 0], [0x14, 1, 0, 0, 0], [0x0f, 1, 0, 56, 1], [0x94, 1, 0, 0, 0]] {
            assert!(packet(bad).is_err());
        }
    }

    #[test]
    fn reject_wrong_device_before_config() {
        let mut calls = 0;
        assert!(
            capture(|_| {
                calls += 1;
                Ok([0; 64])
            })
            .is_err()
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn never_replace_original() {
        let path = format!("target/test-{}.json", std::process::id());
        save(&path, &json!(1)).unwrap();
        assert!(save(&path, &json!(2)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "1");
        fs::remove_file(path).unwrap();
    }
}
