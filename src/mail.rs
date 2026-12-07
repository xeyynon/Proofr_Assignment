//! Sending. In demo mode (the default) every message goes to the user's own address,
//! whatever the caller asked for. This is enforced here, on the server, not in the page.

use lettre::message::header::ContentType;
use lettre::message::{Attachment, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

#[derive(Clone)]
pub struct Mailer {
    pub demo_mode: bool,
    pub demo_recipient: String,
    smtp: Option<(String, String, String)>, // host, user, pass
}

pub enum Outcome {
    Sent { to: String },
    NotConfigured { compose_url: String },
}

impl Mailer {
    pub fn from_env() -> Mailer {
        let user = std::env::var("SMTP_USER").unwrap_or_default();
        let pass = std::env::var("SMTP_PASS").unwrap_or_default();
        let host = std::env::var("SMTP_HOST").unwrap_or_else(|_| "smtp.gmail.com".into());
        // A public demo never sends through a mail server and always stays in demo mode.
        let public = crate::web::public_demo();
        Mailer {
            // Anything other than an explicit "false" keeps demo mode on.
            demo_mode: public || std::env::var("DEMO_MODE").map(|v| v != "false").unwrap_or(true),
            demo_recipient: std::env::var("DEMO_RECIPIENT").unwrap_or_else(|_| user.clone()),
            smtp: if public || user.is_empty() || pass.is_empty() { None } else { Some((host, user, pass)) },
        }
    }

    pub fn smtp_ready(&self) -> bool {
        self.smtp.is_some()
    }

    /// Who the message will really go to.
    pub fn resolve(&self, requested: &str, profile_email: &str) -> String {
        if self.demo_mode {
            if !self.demo_recipient.is_empty() { self.demo_recipient.clone() } else { profile_email.to_string() }
        } else {
            requested.to_string()
        }
    }

    /// `attachment` is (filename, mime, bytes). A mailto link cannot carry it; the caller says so.
    pub async fn send(
        &self,
        requested_to: &str,
        profile_email: &str,
        founder_name: &str,
        subject: &str,
        body: &str,
        attachment: Option<(String, String, Vec<u8>)>,
    ) -> anyhow::Result<Outcome> {
        let to = self.resolve(requested_to, profile_email);
        if to.is_empty() {
            anyhow::bail!("No address to send the test to. Add your email on the Background screen.");
        }
        let subject = if self.demo_mode {
            format!("[TEST, would go to {founder_name}] {subject}")
        } else {
            subject.to_string()
        };
        let Some((host, user, pass)) = &self.smtp else {
            let url = format!(
                "mailto:{}?subject={}&body={}",
                to,
                urlencode(&subject),
                urlencode(body)
            );
            return Ok(Outcome::NotConfigured { compose_url: url });
        };
        let msg = build_message(user, &to, &subject, body, attachment)?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::relay(host)?
            .credentials(Credentials::new(user.clone(), pass.clone()))
            .build();
        transport.send(msg).await?;
        Ok(Outcome::Sent { to })
    }
}

/// The message itself: plain text, or plain text plus one file when `attachment` is (filename, mime, bytes).
pub fn build_message(from: &str, to: &str, subject: &str, body: &str, attachment: Option<(String, String, Vec<u8>)>) -> anyhow::Result<Message> {
    let builder = Message::builder().from(from.parse()?).to(to.parse()?).subject(subject);
    let msg = match attachment {
        None => builder.header(ContentType::TEXT_PLAIN).body(body.to_string())?,
        Some((filename, mime, bytes)) => {
            let file = Attachment::new(filename).body(bytes, ContentType::parse(&mime)?);
            builder.multipart(MultiPart::mixed().singlepart(SinglePart::plain(body.to_string())).singlepart(file))?
        }
    };
    Ok(msg)
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_mode_never_returns_the_requested_address() {
        let m = Mailer { demo_mode: true, demo_recipient: "me@example.com".into(), smtp: None };
        assert_eq!(m.resolve("founder@startup.in", "other@example.com"), "me@example.com");
        let m2 = Mailer { demo_mode: true, demo_recipient: String::new(), smtp: None };
        assert_eq!(m2.resolve("founder@startup.in", "me2@example.com"), "me2@example.com");
    }

    #[test]
    fn build_message_attaches_the_cv_only_when_given() {
        let file = Some(("asha_resume.pdf".to_string(), "application/pdf".to_string(), b"%PDF-1.4 test".to_vec()));
        let with = build_message("me@example.com", "you@example.com", "Hello", "Short note.", file).unwrap();
        let with = String::from_utf8_lossy(&with.formatted()).into_owned();
        assert!(with.contains("Content-Disposition: attachment"), "{with}");
        assert!(with.contains("asha_resume.pdf"), "{with}");

        let without = build_message("me@example.com", "you@example.com", "Hello", "Short note.", None).unwrap();
        let without = String::from_utf8_lossy(&without.formatted()).into_owned();
        assert!(!without.contains("Content-Disposition: attachment"), "{without}");
        assert!(!without.contains("asha_resume.pdf"), "{without}");
    }
}
