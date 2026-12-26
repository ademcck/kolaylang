//! `mail`: sends email over SMTP.
use crate::native::native;
use crate::runtime::{flush, io_text};
use lettre::message::{Attachment, Mailbox, Mailboxes, Message, MultiPart, SinglePart, header::ContentType};
use lettre::transport::smtp::{SmtpTransport, authentication::Credentials, client::{Tls, TlsParameters}};
use lettre::Transport;

type R<T> = Result<T, String>;
fn people(t: &str) -> R<Vec<Mailbox>> { if t.trim().is_empty() { return Ok(vec![]); } t.parse::<Mailboxes>().map(|m| m.into_iter().collect()).map_err(|_| format!("mail: {t:?} is not a valid address")) }

native! { table:
    fn mail_send(server: (&str, &str, &str, i64), people_: (&str, &str, &str, &str, &str), what: (&str, &str, &str), files: Vec<&str>) -> R<()> {
        let ((host, user, password, port), (from, to, cc, bcc, reply), (subject, text, html)) = (server, people_, what);
        let mut m = Message::builder().subject(subject);
        for p in people(from)? { m = m.from(p); }
        for p in people(to)? { m = m.to(p); }
        for p in people(cc)? { m = m.cc(p); }
        for p in people(bcc)? { m = m.bcc(p); }
        for p in people(reply)? { m = m.reply_to(p); }
        let plain = SinglePart::plain(text.to_string());
        let body = match (html.is_empty(), text.is_empty()) {
            (true, _) => MultiPart::mixed().singlepart(plain),
            (_, true) => MultiPart::mixed().singlepart(SinglePart::html(html.to_string())),
            _ => MultiPart::mixed().multipart(MultiPart::alternative().singlepart(plain).singlepart(SinglePart::html(html.to_string()))),
        };
        let mut body = body;
        for f in files {
            let data = std::fs::read(f).map_err(|e| format!("cannot read {f}: {}", io_text(&e)))?;
            let kind = ContentType::parse(super::http::kind_of(f).split(';').next().unwrap()).map_err(|e| e.to_string())?;
            let name = std::path::Path::new(f).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            body = body.singlepart(Attachment::new(name).body(data, kind));
        }
        let m = m.multipart(body).map_err(|e| format!("mail: {}", match e { lettre::error::Error::MissingFrom => "the sender is missing".into(), lettre::error::Error::MissingTo => "nobody is named who gets it".into(), e => e.to_string() }))?;
        let p = u16::try_from(port).map_err(|_| "mail: the port must be between 0 and 65535".to_string())?;
        let tls = || TlsParameters::new(host.to_string()).map_err(|e| format!("mail: {host}: {e}"));
        let secure = match p {
            465 => Tls::Wrapper(tls()?),
            // A password never travels where others could read it.
            _ if !password.is_empty() => Tls::Required(tls()?),
            _ if matches!(host, "localhost" | "127.0.0.1") => Tls::None,
            _ => Tls::Opportunistic(tls()?),
        };
        let mut t = SmtpTransport::builder_dangerous(host).port(p).tls(secure).timeout(Some(std::time::Duration::from_secs(60)));
        if !password.is_empty() { t = t.credentials(Credentials::new(user.into(), password.into())); }
        flush();
        t.build().send(&m).map(|_| ()).map_err(|e| {
            use std::error::Error;
            let mut text = e.to_string();
            let mut from = e.source();
            while let Some(s) = from { let s2 = s.to_string(); if !text.contains(&s2) { text += &format!(": {s2}"); } from = s.source(); }
            format!("mail: {host}: {text}")
        })
    }
}
