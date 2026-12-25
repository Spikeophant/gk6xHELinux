//! Semitek GK6X keyboards, such as the older GK64 and GK68. Identifies
//! them, and src/semitek/light.rs lights them. All models share one USB identity, so the model is asked for.
//! Sources: wgwoods' notes and pixeltris/GK6X, see PROTOCOL.md.
pub mod counts;
pub mod keys;
pub mod layer;
pub mod learn;
pub mod light;
mod macros;
pub mod map;
pub mod remap;
pub mod saved;
use crate::{Page, Result, Usb, find, hex, state_dir, take_turn};
use std::collections::VecDeque;
use std::ffi::{CString, c_int, c_void};
use std::io::Error;
use std::time::{Duration, Instant};

const SEMITEK: Usb = Usb {
    name: "Semitek GK6X",
    vendor: "1ea7",
    id: "0907",
    product: "USB-HID Gaming Keyboard",
    interface: "01",
    // Vendor usage FF00, 64 bytes in and 64 out, no report ids.
    descriptor: &[
        6, 0, 255, 9, 80, 161, 1, 9, 2, 21, 0, 38, 255, 0, 117, 8, 149, 64, 129, 2, 9, 3, 21, 0,
        38, 255, 0, 117, 8, 149, 64, 145, 2, 192,
    ],
};

/// The only reads there are. 03 restarts into a bootloader and is never sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Read {
    Firmware,
    Model,
    /// How often keys were pressed. See counts.rs.
    Counts { part: u8 },
}

/// CRC-16/CCITT-FALSE.
fn crc(data: &[u8]) -> u16 {
    data.iter().fold(0xffff, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) << 8), |crc, _| {
            if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 }
        })
    })
}

/// Of the whole packet with its own two bytes zero.
fn packet_crc(page: &Page) -> [u8; 2] {
    let mut page = *page;
    page[6..8].fill(0);
    crc(&page).to_le_bytes()
}

impl Read {
    pub fn request(self) -> Page {
        let mut page = [0; 64];
        let head = match self {
            Read::Firmware => [1, 1],
            Read::Model => [1, 8],
            Read::Counts { .. } => [4, 1],
        };
        page[..2].copy_from_slice(&head);
        if let Read::Counts { part } = self {
            let (offset, size) = counts::span(part);
            page[2..4].copy_from_slice(&offset.to_le_bytes());
            page[5] = size;
        }
        let sum = packet_crc(&page);
        page[6..8].copy_from_slice(&sum);
        page
    }

    fn answer(self, page: &Page) -> Result<[u8; 8]> {
        let bad = |why| Err(Error::other(format!("{self:?}: {why}: {}", hex(&page[..16]))));
        if page[6..8] != packet_crc(page) {
            return bad("wrong checksum");
        }
        if page[..2] != self.request()[..2] {
            return bad("answer to something else");
        }
        // The request has 0 here, so an echo is not taken for an answer.
        if page[2] != 1 {
            return bad("refused");
        }
        Ok(page[8..16].try_into().unwrap())
    }
}

pub trait Link {
    fn read(&mut self, what: Read) -> Result<Page>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub model: u32,
    pub firmware: u32,
    /// Major and minor.
    pub version: (u8, u8),
    raw: [[u8; 8]; 2],
}

fn once(dev: &mut impl Link) -> Result<Identity> {
    let fw = Read::Firmware.answer(&dev.read(Read::Firmware)?)?;
    let id = Read::Model.answer(&dev.read(Read::Model)?)?;
    if id[6..8] != crc(&id[..6]).to_le_bytes() {
        return Err(Error::other(format!("Model: wrong inner checksum: {}", hex(&id))));
    }
    let number = |from: &[u8; 8]| u32::from_le_bytes(from[..4].try_into().unwrap());
    let (model, firmware) = (number(&id), number(&fw));
    if model == 0 || firmware == 0 {
        return Err(Error::other("The keyboard has no model or firmware number"));
    }
    Ok(Identity { model, firmware, version: (fw[5], fw[4]), raw: [fw, id] })
}

/// Reads twice, and both must agree.
pub fn identify(dev: &mut impl Link) -> Result<Identity> {
    let first = once(dev)?;
    if once(dev)? != first {
        return Err(Error::other("Two reads of the identity differ"));
    }
    Ok(first)
}

pub fn render(id: &Identity) -> String {
    format!(
        "Semitek GK6X keyboard\nModel     {}\nFirmware  {:08x}, version {:x}.{:02x}\nRaw       {} {}\n",
        id.model, id.firmware, id.version.0, id.version.1, hex(&id.raw[0]), hex(&id.raw[1])
    )
}

#[link(name = "libhidapi-hidraw.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn hid_write(dev: *mut c_void, buf: *const u8, len: usize) -> c_int;
    fn hid_read_timeout(dev: *mut c_void, buf: *mut u8, len: usize, ms: c_int) -> c_int;
}

pub struct Device {
    ptr: *mut c_void,
    /// Macro keys that went down while waiting for something else.
    macros: VecDeque<u8>,
    /// Held while the keyboard is in use, so our programs take turns.
    _turn: std::fs::File,
}

impl Drop for Device {
    fn drop(&mut self) {
        // Sole owner of a non-null handle from hid_open_path.
        unsafe { crate::hid_close(self.ptr) }
    }
}

/// Whether one is plugged in.
pub fn attached() -> bool {
    find(&SEMITEK).is_ok()
}

/// Whether another program of ours waits for the keyboard.
fn is_wanted() -> bool {
    state_dir().is_ok_and(|dir| crate::waits(&dir.join("semitek.lock")))
}

impl Device {
    pub fn open() -> Result<Self> {
        let turn = take_turn(&state_dir()?.join("semitek.lock"), Duration::from_secs(5))?;
        let found = find(&SEMITEK)?;
        let path = CString::new(found.0.as_bytes())?;
        // The path remains NUL-terminated for the duration of the call.
        let ptr = unsafe { crate::hid_open_path(path.as_ptr()) };
        if ptr.is_null() {
            return Err(Error::other(format!(
                "Cannot open {}. Install 70-semitek.rules and plug the keyboard in again",
                found.0
            )));
        }
        let dev = Self { ptr, macros: VecDeque::new(), _turn: turn };
        if find(&SEMITEK)? != found {
            return Err(Error::other("Device changed during open"));
        }
        Ok(dev)
    }

    fn keep(&mut self, page: &Page) {
        // More would go on typing long after the last press.
        if let Some(id) = light::macro_down(page)
            && self.macros.len() < 4
        {
            self.macros.push_back(id);
        }
    }

    fn next(&self, ms: c_int) -> Result<Option<Page>> {
        let mut page = [0; 64];
        // Handle stays open and the buffer spans the full transfer.
        match unsafe { hid_read_timeout(self.ptr, page.as_mut_ptr(), 64, ms) } {
            0 => Ok(None),
            64 => Ok(Some(page)),
            _ => Err(Error::other("Reading from the keyboard failed")),
        }
    }

    /// Private, so callers never supply raw bytes.
    fn send(&self, page: &Page) -> Result<()> {
        let mut request = [0; 65];
        request[1..].copy_from_slice(page);
        // Handle stays open and the buffer spans the full transfer.
        if unsafe { hid_write(self.ptr, request.as_ptr(), 65) } != 65 {
            return Err(Error::other("Request failed"));
        }
        Ok(())
    }
}

impl light::Port for Device {
    fn write(&mut self, what: light::Write) -> Result<Page> {
        self.send(&what.request()?)?;
        let end = Instant::now() + what.patience();
        // Only the kind of packet. The rest of a key press can tell what is typed.
        let mut skipped = vec![];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let page = if left.is_zero() { None } else { self.next(left.as_millis() as c_int)? };
            let page = page.ok_or_else(|| {
                Error::other(format!("{what:?}: no answer, other packets: [{}]", hex(&skipped)))
            })?;
            if let Some(page) = what.answer(&page)? {
                return Ok(page);
            }
            self.keep(&page);
            skipped.push(page[0]);
        }
    }

    fn macro_key(&mut self, wait: Duration) -> Result<Option<u8>> {
        let end = Instant::now() + wait;
        while self.macros.is_empty() {
            let left = end.saturating_duration_since(Instant::now()).as_millis() as c_int;
            match self.next(left)? {
                Some(page) => self.keep(&page),
                None => break,
            }
        }
        Ok(self.macros.pop_front())
    }
}

impl Link for Device {
    fn read(&mut self, what: Read) -> Result<Page> {
        // Something else is talking to it, or an old answer is left over.
        if !matches!(what, Read::Counts { .. }) && self.next(0)?.is_some() {
            return Err(Error::other("Unexpected data from the keyboard. Close other configurators"));
        }
        self.send(&what.request())?;
        if let Read::Counts { .. } = what {
            // Read while keys are pressed, so other packets can come in between.
            for _ in 0..20 {
                match self.next(1000)? {
                    Some(page) if page[..2] != [4, 1] => continue,
                    Some(page) => return Ok(page),
                    None => break,
                }
            }
            return Err(Error::other("Counts: no answer"));
        }
        self.next(1000)?.ok_or_else(|| Error::other(format!("{what:?}: no answer")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Answers of a GK64 in wgwoods' notes. The packet around them is ours.
    const FIRMWARE: [u8; 8] = [1, 0x39, 0x10, 2, 0x12, 1, 0, 0];
    const MODEL: [u8; 8] = [0x0c, 0, 0x12, 0x27, 0, 0, 0x6a, 0xf0];

    fn seal(mut page: Page) -> Page {
        let sum = packet_crc(&page);
        page[6..8].copy_from_slice(&sum);
        page
    }

    fn reply(what: Read, data: [u8; 8]) -> Page {
        let mut page = what.request();
        page[2] = 1;
        page[8..16].copy_from_slice(&data);
        seal(page)
    }

    struct Fake(Vec<Page>, Vec<Read>);
    impl Link for Fake {
        fn read(&mut self, what: Read) -> Result<Page> {
            self.1.push(what);
            Ok(self.0.remove(0))
        }
    }

    #[test]
    fn known_checksum() {
        assert_eq!(crc(b"123456789"), 0x29b1);
        assert_eq!(crc(&MODEL[..6]).to_le_bytes(), MODEL[6..8]);
    }

    #[test]
    fn requests_are_exact() {
        for (what, start) in [
            (Read::Firmware, [1, 1, 0, 0, 0, 0, 0x74, 0x1b]),
            (Read::Model, [1, 8, 0, 0, 0, 0, 0x68, 0x97]),
        ] {
            let page = what.request();
            assert_eq!(page[..8], start);
            assert!(page[8..].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn identifies_a_gk64() {
        let (fw, id) = (reply(Read::Firmware, FIRMWARE), reply(Read::Model, MODEL));
        let mut dev = Fake(vec![fw, id, fw, id], vec![]);
        let got = identify(&mut dev).unwrap();
        assert_eq!((got.model, got.firmware, got.version), (655491084, 0x02103901, (1, 0x12)));
        assert_eq!(dev.1, [Read::Firmware, Read::Model, Read::Firmware, Read::Model]);
        assert!(render(&got).contains("version 1.12"));
    }

    #[test]
    fn identifies_ours() {
        // Read live on 2026-12-25.
        let fw = reply(Read::Firmware, [0x10, 0x64, 0x20, 0x90, 5, 1, 0, 0]);
        let id = reply(Read::Model, [9, 0, 0x26, 0x27, 0xff, 0xff, 0x7c, 0x48]);
        let got = identify(&mut Fake(vec![fw, id, fw, id], vec![])).unwrap();
        assert_eq!((got.model, got.firmware, got.version), (656801801, 0x90206410, (1, 5)));
    }

    #[test]
    fn two_reads_must_agree() {
        let (fw, id) = (reply(Read::Firmware, FIRMWARE), reply(Read::Model, MODEL));
        let mut other = FIRMWARE;
        other[4] = 9;
        let mut dev = Fake(vec![fw, id, reply(Read::Firmware, other), id], vec![]);
        assert!(identify(&mut dev).unwrap_err().to_string().contains("differ"));
    }

    #[test]
    fn bad_answers_are_refused() {
        let good = reply(Read::Model, MODEL);
        assert!(Read::Model.answer(&good).is_ok());
        let error = |page: &Page| Read::Model.answer(page).unwrap_err().to_string();
        let mut page = good;
        page[40] = 1;
        assert!(error(&page).contains("checksum"));
        assert!(error(&reply(Read::Firmware, FIRMWARE)).contains("something else"));
        assert!(error(&Read::Model.request()).contains("refused"));

        let mut wrong = MODEL;
        wrong[0] = 13;
        let mut dev = Fake(vec![reply(Read::Firmware, FIRMWARE), reply(Read::Model, wrong)], vec![]);
        assert!(identify(&mut dev).unwrap_err().to_string().contains("inner checksum"));
    }
}
