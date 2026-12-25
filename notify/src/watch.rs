//! Listens for desktop notifications with busctl, which systemd brings along.
//! If apps are named, only those get through. Message text is never printed.
use crate::card::Message;
use serde_json::Value;
use std::io::{BufRead, BufReader, Error, Result, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

const MATCHES: [&str; 3] = [
    "--match=type='method_call',interface='org.freedesktop.Notifications',member='Notify'",
    // The answer to it has the number of the notification.
    "--match=type='method_return',sender='org.freedesktop.Notifications'",
    "--match=type='signal',interface='org.freedesktop.Notifications',member='NotificationClosed'",
];

/// Who called, and the number of the call.
pub type Call = (String, u64);

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    New(Call, Message),
    /// The number that the notification of a call got. It may be one that this replaces.
    Numbered(Call, u32),
    /// Dismissed, or taken back by its app. Not when only its popup went away.
    Closed(u32),
}

impl Event {
    pub fn message(self) -> Option<Message> {
        match self {
            Self::New(_, message) => Some(message),
            _ => None,
        }
    }
}

/// Reads a line of busctl.
pub fn parse(line: &str) -> Option<Event> {
    let event: Value = serde_json::from_str(line).ok()?;
    let who = |key: &str| event[key].as_str().map(String::from);
    let data = &event["payload"]["data"];
    let number = |i: usize| data[i].as_u64().and_then(|n| u32::try_from(n).ok());
    if event["type"] == "method_return" {
        // Other answers are not a single number.
        let one = event["payload"]["type"] == "u";
        return one.then_some(Event::Numbered((who("destination")?, event["reply_cookie"].as_u64()?), number(0)?));
    }
    if event["interface"] != "org.freedesktop.Notifications" {
        return None;
    }
    if event["type"] == "signal" && event["member"] == "NotificationClosed" {
        // 1 is that it expired, 2 that the user dismissed it, 3 that the app closed it.
        return matches!(number(1)?, 2 | 3).then_some(Event::Closed(number(0)?));
    }
    Some(Event::New((who("sender")?, event["cookie"].as_u64()?), notify(&event)?))
}

/// A Notify call: app, replaced id, icon, title, body, and more.
fn notify(call: &Value) -> Option<Message> {
    if call["member"] != "Notify" {
        return None;
    }
    let text = |i: usize| call["payload"]["data"][i].as_str();
    let message = Message { app: text(0)?.into(), title: text(3)?.into(), body: plain(text(4)?) };
    // Without words there is nothing to show.
    (!message.title.trim().is_empty() || !message.body.trim().is_empty()).then_some(message)
}

/// Bodies may hold simple markup. Titles may not.
fn plain(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(start) = rest.find('<') {
        let (before, tag) = rest.split_at(start);
        out += before;
        let name = tag[1..].trim_start_matches('/');
        match tag.find('>') {
            // Only what looks like a tag, so "a < b" stays.
            Some(end) if name.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                if name.starts_with("br") {
                    out.push('\n');
                }
                rest = &tag[end + 1..];
            }
            _ => {
                out.push('<');
                rest = &tag[1..];
            }
        }
    }
    out += rest;
    for (code, c) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")] {
        out = out.replace(code, c);
    }
    out
}

/// No names means every app.
pub fn wanted(apps: &[&str], app: &str) -> bool {
    apps.is_empty() || apps.iter().any(|name| name.eq_ignore_ascii_case(app))
}

/// Starts listening for what `pick` returns. The channel ends when busctl does.
pub fn listen<T: Send + 'static>(pick: fn(Event) -> Option<T>) -> Result<(Child, Receiver<T>)> {
    let mut child = Command::new("busctl")
        .args(["--user", "--json=short"])
        .args(MATCHES)
        .arg("monitor")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| Error::other(format!("Cannot run busctl: {e}")))?;
    let lines = BufReader::new(child.stdout.take().expect("piped above")).lines();
    let (send, messages) = channel();
    std::thread::spawn(move || {
        for message in lines.map_while(Result::ok).filter_map(|line| parse(&line)).filter_map(pick) {
            if send.send(message).is_err() {
                break;
            }
        }
    });
    Ok((child, messages))
}

/// Shows each wanted message until the channel ends. If several arrive while
/// one is being shown, only the newest is shown next.
pub fn run(
    messages: &Receiver<Message>,
    apps: &[&str],
    mut show: impl FnMut(&Message) -> Result<()>,
    out: &mut impl Write,
) {
    let mut last = None;
    while let Ok(first) = messages.recv() {
        let waiting = std::iter::once(first).chain(messages.try_iter());
        let mut fresh: Vec<_> = waiting.filter(|message| wanted(apps, &message.app)).collect();
        let Some(message) = fresh.pop() else {
            continue;
        };
        if !fresh.is_empty() {
            let _ = writeln!(out, "Skipped {} older", fresh.len());
        }
        // Some apps repeat themselves.
        if last.as_ref() == Some(&message) {
            continue;
        }
        // The text stays out of the output, which may end up in a log.
        match show(&message) {
            Ok(()) => {
                let _ = writeln!(out, "Showed one from {}", message.app);
                last = Some(message);
            }
            Err(e) => _ = writeln!(out, "Could not show one from {}: {e}", message.app),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(app: &str, title: &str) -> Message {
        Message { app: app.into(), title: title.into(), body: String::new() }
    }

    #[test]
    fn reads_what_busctl_prints() {
        // As captured on 2026-12-24 with a made-up message.
        let line = r#"{"type":"method_call","endian":"l","flags":0,"version":1,"cookie":9,"timestamp-realtime":1798171810580944,"sender":":1.284","destination":":1.31","path":"/org/freedesktop/Notifications","interface":"org.freedesktop.Notifications","member":"Notify","payload":{"type":"susssasa{sv}i","data":["gk68-probe",0,"","Test & <title>","Body with <b>bold</b> &amp; more",[],{"urgency":{"type":"y","data":1}},2000]}}"#;
        let expected = Message {
            app: "gk68-probe".into(),
            title: "Test & <title>".into(),
            body: "Body with bold & more".into(),
        };
        assert_eq!(parse(line), Some(Event::New((":1.284".into(), 9), expected)));
        for bad in ["", "{}", "Monitoring bus message stream.", &line.replace("Notify\"", "Other\""), &line.replace("[\"gk68-probe\",", "["),
            &line.replace("Test & <title>", " ").replace("Body with <b>bold</b> &amp; more", ""),
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn numbers_and_closing_are_read() {
        // Shaped as COSMIC sent them on 2026-12-24 for made-up messages.
        let reply = r#"{"type":"method_return","cookie":175,"reply_cookie":9,"sender":":1.31","destination":":1.320","payload":{"type":"u","data":[19]}}"#;
        assert_eq!(parse(reply), Some(Event::Numbered((":1.320".into(), 9), 19)));
        assert_eq!(parse(&reply.replace("\"u\"", "\"as\"").replace("[19]", "[[\"body\"]]")), None);
        let closed = |reason| {
            parse(&format!(
                r#"{{"type":"signal","interface":"org.freedesktop.Notifications","member":"NotificationClosed","payload":{{"type":"uu","data":[20,{reason}]}}}}"#
            ))
        };
        assert_eq!([closed(2), closed(3)], [Some(Event::Closed(20)), Some(Event::Closed(20))]);
        // A popup that went away by itself is still in the tray.
        assert_eq!([closed(1), closed(4)], [None, None]);
    }

    #[test]
    fn markup_goes_and_text_stays() {
        for (body, want) in [
            ("a < b > c", "a < b > c"),
            ("<a href=\"x\">link</a><br/>next", "link\nnext"),
            ("1 <3 you", "1 <3 you"),
            ("&amp;lt; stays", "&lt; stays"),
            ("open <b", "open <b"),
            ("<", "<"),
        ] {
            assert_eq!(plain(body), want);
        }
    }

    #[test]
    fn shows_the_newest_of_the_wanted_ones() {
        let (send, messages) = channel();
        let other = send.clone();
        for m in [message("Signal", "1"), message("Bank", "secret"), message("signal", "2"), message("Bank", "secret")] {
            send.send(m).unwrap();
        }
        drop(send);
        let mut other = Some(other);
        let (mut shown, mut out) = (vec![], vec![]);
        let show = |m: &Message| {
            shown.push(m.title.clone());
            // More arrive while the first is being shown.
            if let Some(send) = other.take() {
                for title in ["2", "3", "4"] {
                    send.send(message("Signal", title)).unwrap();
                }
            }
            if m.title == "4" { Err(Error::other("unplugged")) } else { Ok(()) }
        };
        run(&messages, &["Signal"], show, &mut out);
        assert_eq!(shown, ["2", "4"]);
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("Skipped 1 older") && out.contains("Showed one from signal"), "{out}");
        assert!(out.contains("Skipped 2 older") && out.contains("unplugged") && !out.contains("Bank"), "{out}");
    }

    #[test]
    fn without_names_every_app_gets_through() {
        assert!(wanted(&[], "Anything") && wanted(&[], ""));
        assert!(wanted(&["Signal"], "signal") && !wanted(&["Signal"], "Signal Beta"));
    }

    #[test]
    fn a_repeated_message_is_shown_once() {
        let (send, messages) = channel();
        let mut send = Some(send);
        send.as_ref().unwrap().send(message("Signal", "1")).unwrap();
        let mut shown = 0;
        let show = |_: &Message| {
            shown += 1;
            if let Some(send) = send.take() {
                send.send(message("Signal", "1")).unwrap();
            }
            Ok(())
        };
        run(&messages, &["Signal"], show, &mut vec![]);
        assert_eq!(shown, 1);
    }
}
