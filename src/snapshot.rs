//! The same read plan drives live acquisition and offline validation.
//! File content never supplies a device command.
use super::{Page, Result, Value, hex, identity, io, json, packet};
use std::collections::BTreeMap;

pub type Header = [u8; 5];
pub struct Snapshot {
    pub id: Value,
    pub extended: bool,
    pub ambiguous: Vec<String>,
    pub reports: BTreeMap<String, Vec<u8>>,
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

pub fn matrix_name(i: u8) -> String {
    match i {
        16 => "fn_win".into(),
        17 => "fn_mac".into(),
        _ => format!("layer{}_bank{}", i / 4, i % 4),
    }
}

pub fn parse_page(value: &Value) -> Result<Page> {
    let text = value
        .as_str()
        .filter(|s| s.len() == 128 && s.is_ascii())
        .ok_or_else(|| invalid("expected 128 hex digits"))?;
    let mut page = [0; 64];
    for (i, b) in page.iter_mut().enumerate() {
        let pair = &text[2 * i..2 * i + 2];
        if !pair.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid("invalid hex"));
        }
        *b = u8::from_str_radix(pair, 16).map_err(|_| invalid("invalid hex"))?;
    }
    Ok(page)
}

impl Snapshot {
    fn collect(
        extended: bool,
        mut read: impl FnMut(&str, usize, Header) -> Result<Page>,
    ) -> Result<Self> {
        let id = identity(read("identity", 0, [0x8f, 0, 0, 0, 0])?)?;
        let mut reports = BTreeMap::new();
        let mut ambiguous = Vec::new();
        let mut group = |name: &str, count: u8, header: &dyn Fn(u8) -> Header| -> Result<()> {
            let mut data = Vec::new();
            for p in 0..count {
                let h = header(p);
                let page = read(name, p as usize, h)
                    .map_err(|e| invalid(format!("{name} page {p}: {e}")))?;
                if count == 1 {
                    if page[0] != h[0] || (name == "profile" && page[1] > 3) {
                        return Err(invalid(format!("{name}: unexpected response")));
                    }
                    // Some valid zero settings look exactly like the request.
                    if page == packet(h)?[1..] {
                        ambiguous.push(name.to_owned());
                    }
                } else if page == packet(h)?[1..] {
                    return Err(invalid(format!("{name} page {p}: echoed request")));
                }
                data.extend(page);
                // v4 getMacro stops at four consecutive zeros within a page.
                if h[0] == 0x8b && page.windows(4).any(|w| w == [0; 4]) {
                    break;
                }
            }
            if (name.starts_with("layer") || name.starts_with("fn_"))
                && data
                    .as_chunks::<64>()
                    .0
                    .iter()
                    .all(|page| page == &data[..64])
                && (name.starts_with("fn_")
                    || name.ends_with("_bank0")
                    || data.iter().any(|b| *b != 0))
            {
                return Err(invalid(format!("{name}: uniform matrix pages")));
            }
            reports.insert(name.to_owned(), data);
            Ok(())
        };
        for (name, op) in [("profile", 0x84), ("rgb", 0x87)] {
            group(name, 1, &|_| [op, 0, 0, 0, 0])?;
        }
        for i in 0..18 {
            group(&matrix_name(i), 8, &|p| {
                if i < 16 {
                    [0x8a, i / 4, 255, p, i % 4]
                } else {
                    [0x90, i - 16, 0, 255, p]
                }
            })?;
        }
        if extended {
            for (name, op) in [
                ("rate", 0x83),
                ("power", 0x85),
                ("debounce", 0x86),
                ("side_rgb", 0x88),
                ("options", 0x89),
                ("sleep", 0x91),
                ("auto_os", 0x97),
            ] {
                group(name, 1, &|_| [op, 0, 0, 0, 0])?;
            }
            for index in 0..5 {
                group(&format!("picture{index}"), 6, &|p| [0x8c, index, 255, p, 0])?;
            }
            for id in 0..50 {
                group(&format!("macro{id}"), 4, &|p| [0x8b, id, p, 0, 0])?;
            }
            group("features", 1, &|_| [0xe6, 0, 0, 0, 0])?;
            group("rf", 1, &|_| [0x80, 0, 0, 0, 0])?;
            group("modes", 2, &|p| [0xe5, 7, 1, p, 0])?;
            for (name, param, count) in [
                ("actuation", 0, 4),
                ("release", 1, 4),
                ("bottom_deadzone", 6, 4),
                ("dks_top", 4, 4),
                ("top_deadzone", 251, 2),
                ("switches", 252, 2),
                ("rt_press", 2, 4),
                ("rt_release", 3, 4),
                ("mt_time", 5, 2),
                ("snap_partner", 9, 2),
                ("dks_flags", 10, 8),
            ] {
                group(name, count, &|p| [0xe5, param, 1, p, 0])?;
            }
            let features = &reports["features"];
            if features[1] == 0xaa && features[2] > 2 {
                return Err(invalid("Unknown magnetic precision"));
            }
            let rf = &reports["rf"];
            let version = u16::from_le_bytes([rf[1], rf[2]]);
            if version != 0 && !(0x400..0x500).contains(&version) {
                return Err(invalid(format!(
                    "Unverified magnetic precision for RF {version:#06x}"
                )));
            }
        }
        Ok(Self {
            id,
            extended,
            ambiguous,
            reports,
        })
    }

    pub fn parse(value: &Value) -> Result<Self> {
        let extended = match value.get("schema_version") {
            None => false,
            Some(v) if v == 2 => true,
            _ => return Err(invalid("Unknown snapshot version")),
        };
        if value.as_object().map(|obj| obj.len()) != Some(if extended { 3 } else { 2 }) {
            return Err(invalid("Unexpected snapshot fields"));
        }
        let raw = value["reports"]
            .as_object()
            .ok_or_else(|| invalid("Missing reports"))?;
        let snapshot = Self::collect(extended, |name, p, _| {
            if name == "identity" {
                return parse_page(&value["identity"]["identity_payload"]);
            }
            parse_page(&value["reports"][name][p])
        })?;
        if snapshot.id != value["identity"] || snapshot.reports.len() != raw.len() {
            return Err(invalid("Identity metadata mismatch or unexpected reports"));
        }
        for (name, data) in &snapshot.reports {
            if raw[name].as_array().map(Vec::len) != Some(data.len() / 64) {
                return Err(invalid(format!("{name}: incorrect page count")));
            }
        }
        Ok(snapshot)
    }

    fn json(&self) -> Value {
        let mut out = json!({"identity":self.id,"reports":{}});
        if self.extended {
            out["schema_version"] = json!(2);
        }
        for (name, data) in &self.reports {
            out["reports"][name] = json!(
                data.as_chunks::<64>()
                    .0
                    .iter()
                    .map(|p| hex(p))
                    .collect::<Vec<_>>()
            );
        }
        out
    }
}

pub fn capture(mut read: impl FnMut(Header) -> Result<Page>) -> Result<Value> {
    let pass =
        |read: &mut dyn FnMut(Header) -> Result<Page>| Snapshot::collect(true, |_, _, h| read(h));
    let first = pass(&mut read)?;
    let second = pass(&mut read)?;
    if first.id != second.id {
        return Err(invalid("Identity changed between reads"));
    }
    for (name, data) in &first.reports {
        if second.reports.get(name) != Some(data) {
            return Err(invalid(format!("Read passes disagree on {name}")));
        }
    }
    if first.reports.len() != second.reports.len() {
        return Err(invalid("Read plan changed"));
    }
    Ok(first.json())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn fixture(h: Header) -> Result<Page> {
        packet(h)?;
        let mut reply = [0; 64];
        reply[..5].copy_from_slice(&h);
        match h[0] {
            0x8f => reply[..9].copy_from_slice(&[143, 151, 11, 0, 0, 0, 0, 5, 4]),
            0xe5 => reply.fill(0),
            _ => (),
        }
        Ok(reply)
    }

    #[test]
    fn plans_and_old_files() {
        let mut seen = std::collections::HashSet::new();
        let snap = Snapshot::collect(true, |_, _, h| {
            assert!(seen.insert(h));
            fixture(h)
        })
        .unwrap();
        assert_eq!(seen.len(), 147 + 9 + 30 + 50 + 42);
        assert!(Snapshot::parse(&snap.json()).is_ok());
        let old = Snapshot::collect(false, |_, _, h| fixture(h)).unwrap();
        assert!(Snapshot::parse(&old.json()).is_ok());
        assert_eq!(old.reports.len(), 20);
    }

    #[test]
    fn rejects_incomplete_or_misleading_files() {
        let data = capture(fixture).unwrap();
        for (key, value) in [("schema_version", json!(3)), ("identity", json!(null))] {
            let mut bad = data.clone();
            bad[key] = value;
            assert!(Snapshot::parse(&bad).is_err());
        }
        for bad in [
            json!([]),
            json!(["zz".repeat(64)]),
            json!(["00".repeat(64)]),
            json!(["00".repeat(65)]),
        ] {
            let mut file = data.clone();
            file["reports"]["rgb"] = bad;
            assert!(Snapshot::parse(&file).is_err());
        }
        let mut file = data;
        file["reports"]["picture4"].as_array_mut().unwrap().pop();
        assert!(Snapshot::parse(&file).is_err());
    }

    #[test]
    fn macro_stop_rule_and_ambiguity() {
        let data = capture(|h| match h {
            [0x84, ..] => Ok(packet(h)?[1..].try_into().unwrap()),
            [0x8b, 0, ..] => Ok([255; 64]),
            [0x8b, 1, 0, ..] => Ok([1; 64]),
            [0x8b, 1, 1, ..] => Ok([0; 64]),
            [0x8b, 1, ..] => panic!("macro overread"),
            _ => fixture(h),
        })
        .unwrap();
        let parsed = Snapshot::parse(&data).unwrap();
        assert_eq!(parsed.reports["macro0"].len(), 256);
        assert_eq!(parsed.reports["macro1"].len(), 128);
        let summary = crate::decode::render(&parsed, false);
        assert!(summary.contains("Provisional (zero fields match request bytes): profile"));
        let mut bad = data;
        bad["reports"]["macro1"].as_array_mut().unwrap().pop();
        assert!(Snapshot::parse(&bad).is_err());
    }

    #[test]
    fn decode_modes_and_vendor_defaults() {
        let snap = Snapshot::collect(true, |_, _, h| {
            let mut p = fixture(h)?;
            match h {
                [0x8a, _, 255, j, 0] | [0x90, _, 0, 255, j] => {
                    let defaults = match (h[0], h[1]) {
                        (0x90, 0) => crate::layout::WIN,
                        (0x90, 1) => crate::layout::MAC,
                        _ => crate::layout::BASE,
                    };
                    let start = j as usize * 16;
                    for (i, k) in defaults[start..start + 16].iter().enumerate() {
                        p[i * 4..i * 4 + 4].copy_from_slice(&k.to_be_bytes());
                    }
                }
                [0x8a, ..] | [0x8b, ..] => p.fill(0),
                [0xe6, ..] => p[1..3].copy_from_slice(&[0xaa, 1]),
                [0xe5, 7, 1, 0, 0] => p[1..5].copy_from_slice(&[128, 2, 3, 7]),
                [0xe5, 2, 1, 0, 0] => p[2] = 1,
                [0xe5, 251, 1, 0, 0] => p[1] = 20,
                [0xe5, 10, 1, j, 0] => p[2] = j,
                [0xe5, 5, 1, 0, 0] => p[3] = 23,
                [0xe5, 9, 1, 0, 0] => p[4] = 9,
                _ => (),
            }
            Ok(p)
        })
        .unwrap();
        let text = crate::decode::render(&snap, true);
        for expected in [
            "RT press 0.005",
            "top 0.100",
            "flags 00020406",
            "hold 230 ms",
            "partner slot 9",
            "fn_mac         0 differences",
            "12/12 auxiliary banks",
            "50 macro slots queried",
        ] {
            assert!(text.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn rejects_short_or_stale_reads() {
        for bad in [
            [0x80, 0, 0, 0, 0],
            [0x8a, 2, 255, 3, 1],
            [0x8b, 40, 0, 0, 0],
        ] {
            let error = capture(|h| {
                if h == bad {
                    Err(io::Error::other("short reply"))
                } else {
                    fixture(h)
                }
            })
            .unwrap_err();
            assert!(error.to_string().contains("short reply"));
        }
        assert!(
            capture(|h| if h[0] == 0x89 {
                Ok([0x84; 64])
            } else {
                fixture(h)
            })
            .is_err()
        );
    }

    #[test]
    fn mode_data_and_failures() {
        let data = capture(|h| {
            let mut p = fixture(h)?;
            if h == [0xe5, 7, 1, 0, 0] {
                p[1..4].copy_from_slice(&[130, 3, 7]);
            }
            Ok(p)
        })
        .unwrap();
        for key in [
            "rt_press",
            "rt_release",
            "dks_flags",
            "mt_time",
            "snap_partner",
        ] {
            assert!(data["reports"][key].is_array());
        }
        Snapshot::parse(&data).unwrap();
        let mut n = 0;
        assert!(
            capture(|h| {
                let mut p = fixture(h)?;
                if h[0] == 0x84 {
                    p[1] = n;
                    n += 1;
                }
                Ok(p)
            })
            .unwrap_err()
            .to_string()
            .contains("disagree")
        );
        assert!(
            capture(|h| {
                if h[0] == 0x8c {
                    return Ok(packet(h)?[1..].try_into().unwrap());
                }
                fixture(h)
            })
            .is_err()
        );
    }

    #[test]
    fn reject_writes_and_out_of_bounds_pages() {
        for op in 0..=127 {
            assert!(packet([op, 0, 0, 0, 0]).is_err());
        }
        for h in [
            [0x8b, 50, 0, 0, 0],
            [0x8b, 0, 4, 0, 0],
            [0xe5, 10, 1, 8, 0],
            [0x8c, 5, 255, 0, 0],
            [0x8c, 0, 255, 6, 0],
            [0xe5, 251, 1, 2, 0],
            [0xe5, 254, 1, 0, 0],
            [0xe5, 8, 0, 128, 0],
            [0xe5, 8, 1, 0, 0],
        ] {
            assert!(packet(h).is_err());
        }
    }
}
