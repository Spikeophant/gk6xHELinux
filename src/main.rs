use serde_json::{Value, json};
use std::ffi::{CString, c_char, c_int, c_void};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::Duration;

type Result<T> = io::Result<T>;
type Page = [u8; 64];
const DESC: &[u8] = &[6,255,255,9,2,161,1,9,2,21,128,37,127,149,64,117,8,177,2,192];

fn discover() -> Result<(String, PathBuf)> {
    let mut matches = vec![];
    for entry in fs::read_dir("/sys/class/hidraw")? {
        let entry = entry?;
        let dev = entry.path().join("device").canonicalize()?;
        let Some(interface) = dev.parent() else { continue };
        let Some(usb) = interface.parent() else { continue };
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
        return Err(io::Error::other(format!("Expected one GK68 candidate, got {}", matches.len())));
    }
    Ok(matches.remove(0))
}

#[link(name = "libhidapi-hidraw.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn hid_open_path(path: *const c_char) -> *mut c_void;
    fn hid_close(dev: *mut c_void);
    fn hid_send_feature_report(dev: *mut c_void, buf: *const u8, len: usize) -> c_int;
    fn hid_get_feature_report(dev: *mut c_void, buf: *mut u8, len: usize) -> c_int;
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
        [0x8f | 0x87 | 0x84, 0, 0, 0, 0]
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
        if unsafe { hid_get_feature_report(self.0, reply.as_mut_ptr(), 65) } != 65
            || reply[0] != 0
        {
            return Err(io::Error::other("Invalid feature reply"));
        }
        Ok(reply[1..].try_into().unwrap())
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

fn capture(mut read: impl FnMut([u8; 5]) -> Result<Page>) -> Result<Value> {
    let id = identity(read([0x8f,0,0,0,0])?)?;
    let mut reports = json!({});
    for (name, op) in [("profile",0x84), ("rgb",0x87)] {
        let page = read([op,0,0,0,0])?;
        if page[0] != op || (op == 0x84 && page[1] > 3) {
            return Err(io::Error::other("Unexpected settings response"));
        }
        reports[name] = json!([hex(&page)]);
    }
    for i in 0..18 {
        let name = match i {
            16 => "fn_win".into(),
            17 => "fn_mac".into(),
            _ => format!("layer{}_bank{}", i / 4, i % 4),
        };
        let mut pages = vec![];
        for p in 0..8 {
            let page = if i < 16 {
                read([0x8a, i / 4, 255, p, i % 4])?
            } else {
                read([0x90, i - 16, 0, 255, p])?
            };
            pages.push(hex(&page));
        }
        if pages.iter().all(|p| p == &pages[0])
            && (i >= 16 || i % 4 == 0 || pages[0] != hex(&[0;64]))
        {
            return Err(io::Error::other(format!("Uniform pages in {name}")));
        }
        reports[name] = json!(pages);
    }
    Ok(json!({"identity":id,"reports":reports}))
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

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();

    match args.as_slice() {
        [cmd] if cmd == "scan" => println!("3151:5030 interface 02 {}", discover()?.0),
        [cmd] if cmd == "identity" => {
            println!("{}", identity(Device::open(&discover()?)?.query([0x8f,0,0,0,0])?)?);
        }
        [cmd, path] if cmd == "snapshot" => {
            let dev = Device::open(&discover()?)?;
            let data = capture(|h| dev.query(h))?;
            if data != capture(|h| dev.query(h))? {
                return Err(io::Error::other("Read passes disagree"));
            }
            save(path, &data)?;
            println!("Saved partial snapshot to {path}");
        }
        _ => return Err(io::Error::other("Usage: gk68 scan | identity | snapshot FILE")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_and_checksum() {
        assert_eq!(&packet([0x8f,0,0,0,0]).unwrap()[..9], &[0,143,0,0,0,0,0,0,112]);
        assert_eq!(packet([0x8a,3,255,7,3]).unwrap()[8], 105);
        for bad in [[10,0,0,0,0], [0x8a,4,255,0,0], [0x90,1,0,255,8]] {
            assert!(packet(bad).is_err());
        }
    }

    #[test]
    fn reject_wrong_device_before_config() {
        let mut calls = 0;
        assert!(capture(|_| {
            calls += 1;
            Ok([0;64])
        }).is_err());
        assert_eq!(calls, 1);
    }

    #[test]
    fn read_plan() {
        let mut seen = std::collections::HashSet::new();
        let data = capture(|h| {
            assert!(seen.insert(h));
            packet(h)?;
            let mut page = [0;64];
            page[..5].copy_from_slice(&h);
            if h[0] == 0x8f {
                page[..9].copy_from_slice(&[143,151,11,0,0,0,0,5,4]);
            }
            Ok(page)
        }).unwrap();
        assert_eq!(seen.len(), 147);
        assert_eq!(data["reports"]["fn_mac"].as_array().unwrap().len(), 8);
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
