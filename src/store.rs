//! The user's own data in SQLite: profile, facts, preferences, drafts and outreach.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub name: String,
    pub email: String,
    pub headline: String,
    pub ask: String,
    pub hometown: String,
    pub time_on: String,
    pub other: String,
    pub sectors: String,
    pub stages: String,
    pub cities: String,
    pub remote: bool,
    pub cv_chars: i64,
}

#[derive(Debug, Clone)]
pub struct UserFact {
    pub id: i64,
    pub fact_type: String,
    pub value: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claim {
    pub text: String,
    pub supported: bool,
    /// Which stored facts the sentence rests on (human-readable).
    pub basis: Vec<String>,
    /// Words in the sentence that no stored fact supports.
    pub unsupported: Vec<String>,
    /// Source URLs of the pool facts in `basis` (empty for the user's own facts). Older rows have none.
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Draft {
    pub founder_id: String,
    pub subject: String,
    pub body: String,
    pub claims: Vec<Claim>,
    pub mode: String,
    pub updated_at: String,
}

/// An earlier text of a founder's draft, kept so a rewrite or start-over can be undone.
#[derive(Debug, Clone)]
pub struct DraftVersion {
    pub id: i64,
    pub founder_id: String,
    pub subject: String,
    pub body: String,
    pub mode: String,
    pub created_at: String,
}

/// Versions kept per founder; older ones are pruned.
pub const MAX_VERSIONS: i64 = 20;

/// Versions kept per founder: 20 on your own computer, 10 on the shared hosted demo, where every
/// space lives in server memory (security review, 2026-12-07).
pub fn max_versions() -> i64 {
    if crate::web::public_demo() { 10 } else { MAX_VERSIONS }
}

/// The stored CV file without its bytes.
#[derive(Debug, Clone)]
pub struct CvMeta {
    pub filename: String,
    pub size: i64,
    pub uploaded_at: String,
}

#[derive(Debug, Clone)]
pub struct Outreach {
    pub founder_id: String,
    pub stage: String,
    pub note: String,
    pub follow_up: String,
    pub updated_at: String,
}

pub const STAGES: &[&str] = &["Drafted", "Sent", "Replied", "Call booked", "Closed"];

fn now() -> String {
    // UTC timestamp without pulling in a date crate.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86_400;
    let (y, m, d) = civil_from_days(days as i64);
    let rem = secs % 86_400;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", rem / 3600, (rem % 3600) / 60)
}

pub const FOLLOW_UP_DAYS: i64 = 7;

fn days_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64 / 86_400)
        .unwrap_or(0)
}

/// Today's date (UTC) as YYYY-MM-DD.
pub fn today() -> String {
    date_in_days(0)
}

/// The date `n` days from today (UTC) as YYYY-MM-DD.
pub fn date_in_days(n: i64) -> String {
    let (y, m, d) = civil_from_days(days_now() + n);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant's days-to-civil algorithm.
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

impl Store {
    pub fn open(path: &str) -> anyhow::Result<Store> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS profile (
               id INTEGER PRIMARY KEY CHECK (id = 1),
               name TEXT NOT NULL DEFAULT '', email TEXT NOT NULL DEFAULT '',
               headline TEXT NOT NULL DEFAULT '', ask TEXT NOT NULL DEFAULT '',
               hometown TEXT NOT NULL DEFAULT '', time_on TEXT NOT NULL DEFAULT '',
               other TEXT NOT NULL DEFAULT '', sectors TEXT NOT NULL DEFAULT '',
               stages TEXT NOT NULL DEFAULT '', cities TEXT NOT NULL DEFAULT '',
               remote INTEGER NOT NULL DEFAULT 0, cv_text TEXT NOT NULL DEFAULT '');
             INSERT OR IGNORE INTO profile (id) VALUES (1);
             CREATE TABLE IF NOT EXISTS user_facts (
               id INTEGER PRIMARY KEY, fact_type TEXT NOT NULL, value TEXT NOT NULL,
               source TEXT NOT NULL, UNIQUE (fact_type, value));
             CREATE TABLE IF NOT EXISTS drafts (
               founder_id TEXT PRIMARY KEY, subject TEXT NOT NULL, body TEXT NOT NULL,
               claims TEXT NOT NULL, mode TEXT NOT NULL, updated_at TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS outreach (
               founder_id TEXT PRIMARY KEY, stage TEXT NOT NULL, note TEXT NOT NULL DEFAULT '',
               follow_up TEXT NOT NULL DEFAULT '', updated_at TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS events (
               id INTEGER PRIMARY KEY, founder_id TEXT NOT NULL, what TEXT NOT NULL, at TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS account (
               id INTEGER PRIMARY KEY CHECK (id = 1), plan TEXT NOT NULL DEFAULT 'free');
             INSERT OR IGNORE INTO account (id) VALUES (1);
             CREATE TABLE IF NOT EXISTS usage (
               month TEXT PRIMARY KEY, drafts INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS cv_file (
               id INTEGER PRIMARY KEY CHECK (id = 1), filename TEXT NOT NULL, mime TEXT NOT NULL,
               bytes BLOB NOT NULL, size INTEGER NOT NULL, uploaded_at TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS google_account (
               id INTEGER PRIMARY KEY CHECK (id = 1), email TEXT NOT NULL, access_token TEXT NOT NULL,
               refresh_token TEXT NOT NULL DEFAULT '', expires_at INTEGER NOT NULL DEFAULT 0,
               scope TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS draft_versions (
               id INTEGER PRIMARY KEY, founder_id TEXT NOT NULL, subject TEXT NOT NULL,
               body TEXT NOT NULL, mode TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS draft_versions_founder ON draft_versions (founder_id, id);",
        )?;
        // Per-draft choice to attach the stored CV; ignore the error when the column already exists.
        let _ = conn.execute("ALTER TABLE drafts ADD COLUMN attach_cv INTEGER NOT NULL DEFAULT 1", []);
        // Added after first release; ignore the error when the column already exists.
        for col in [
            "sample INTEGER NOT NULL DEFAULT 0",
            "pass_kind TEXT NOT NULL DEFAULT ''",
            "pass_until TEXT NOT NULL DEFAULT ''",
            "bonus_drafts INTEGER NOT NULL DEFAULT 0",
            "invite_code TEXT NOT NULL DEFAULT ''",
            "redeemed_code TEXT NOT NULL DEFAULT ''",
        ] {
            let _ = conn.execute(&format!("ALTER TABLE account ADD COLUMN {col}"), []);
        }
        Ok(Store { conn })
    }

    /// The active pass ("week" or "month") and its last day, if one is running today.
    pub fn active_pass(&self) -> Option<(String, String)> {
        let (kind, until): (String, String) = self
            .conn
            .query_row("SELECT pass_kind, pass_until FROM account WHERE id=1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .ok()?;
        if !kind.is_empty() && until.as_str() >= today().as_str() { Some((kind, until)) } else { None }
    }

    /// Start a pass that covers today plus `days - 1` more days. Never renews by itself.
    pub fn start_pass(&self, kind: &str, days: i64) -> anyhow::Result<String> {
        let until = date_in_days(days - 1);
        self.conn.execute("UPDATE account SET pass_kind=?1, pass_until=?2 WHERE id=1", params![kind, until])?;
        Ok(until)
    }

    pub fn end_pass(&self) -> anyhow::Result<()> {
        self.conn.execute("UPDATE account SET pass_kind='', pass_until='' WHERE id=1", [])?;
        Ok(())
    }

    pub fn bonus_drafts(&self) -> i64 {
        self.conn.query_row("SELECT bonus_drafts FROM account WHERE id=1", [], |r| r.get(0)).unwrap_or(0)
    }

    /// This user's own invite code, created on first use.
    pub fn invite_code(&self) -> String {
        let code: String = self.conn.query_row("SELECT invite_code FROM account WHERE id=1", [], |r| r.get(0)).unwrap_or_default();
        if !code.is_empty() {
            return code;
        }
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(7);
        let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let mut x = n as u64 ^ 0x9E37_79B9_7F4A_7C15;
        let mut code = String::from("SANJOG-");
        for _ in 0..5 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            code.push(alphabet[(x % alphabet.len() as u64) as usize] as char);
        }
        let _ = self.conn.execute("UPDATE account SET invite_code=?1 WHERE id=1", params![code]);
        code
    }

    pub fn redeemed_code(&self) -> String {
        self.conn.query_row("SELECT redeemed_code FROM account WHERE id=1", [], |r| r.get(0)).unwrap_or_default()
    }

    /// Redeem a friend's code once: +`bonus` drafts. Returns false if already used or it is your own code.
    pub fn redeem(&self, code: &str, bonus: i64) -> anyhow::Result<bool> {
        if !self.redeemed_code().is_empty() || code == self.invite_code() {
            return Ok(false);
        }
        self.conn.execute(
            "UPDATE account SET redeemed_code=?1, bonus_drafts=bonus_drafts+?2 WHERE id=1",
            params![code, bonus],
        )?;
        Ok(true)
    }

    /// True while the labelled synthetic sample profile is loaded.
    pub fn is_sample(&self) -> bool {
        self.conn
            .query_row("SELECT sample FROM account WHERE id=1", [], |r| r.get::<_, i64>(0))
            .map(|v| v != 0)
            .unwrap_or(false)
    }

    pub fn set_sample(&self, on: bool) -> anyhow::Result<()> {
        self.conn.execute("UPDATE account SET sample=?1 WHERE id=1", params![on as i64])?;
        Ok(())
    }

    pub fn plan(&self) -> String {
        self.conn
            .query_row("SELECT plan FROM account WHERE id=1", [], |r| r.get(0))
            .unwrap_or_else(|_| "free".into())
    }

    pub fn set_plan(&self, plan: &str) -> anyhow::Result<()> {
        self.conn.execute("UPDATE account SET plan=?1 WHERE id=1", params![plan])?;
        Ok(())
    }

    /// Drafts written this calendar month (UTC); regenerations count, as on Mapped.
    pub fn drafts_this_month(&self) -> i64 {
        self.conn
            .query_row("SELECT drafts FROM usage WHERE month=?1", params![&today()[..7]], |r| r.get(0))
            .unwrap_or(0)
    }

    pub fn count_draft(&self) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO usage (month,drafts) VALUES (?1,1) ON CONFLICT(month) DO UPDATE SET drafts=drafts+1",
            params![&today()[..7]],
        )?;
        Ok(())
    }

    pub fn profile(&self) -> Profile {
        self.conn
            .query_row(
                "SELECT name,email,headline,ask,hometown,time_on,other,sectors,stages,cities,remote,length(cv_text) FROM profile WHERE id=1",
                [],
                |r| {
                    Ok(Profile {
                        name: r.get(0)?,
                        email: r.get(1)?,
                        headline: r.get(2)?,
                        ask: r.get(3)?,
                        hometown: r.get(4)?,
                        time_on: r.get(5)?,
                        other: r.get(6)?,
                        sectors: r.get(7)?,
                        stages: r.get(8)?,
                        cities: r.get(9)?,
                        remote: r.get::<_, i64>(10)? != 0,
                        cv_chars: r.get(11)?,
                    })
                },
            )
            .unwrap_or_default()
    }

    pub fn save_profile(&self, p: &Profile) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE profile SET name=?1,email=?2,headline=?3,ask=?4,hometown=?5,time_on=?6,other=?7,sectors=?8,stages=?9,cities=?10,remote=?11 WHERE id=1",
            params![p.name, p.email, p.headline, p.ask, p.hometown, p.time_on, p.other, p.sectors, p.stages, p.cities, p.remote as i64],
        )?;
        Ok(())
    }

    pub fn cv_text(&self) -> String {
        self.conn.query_row("SELECT cv_text FROM profile WHERE id=1", [], |r| r.get(0)).unwrap_or_default()
    }

    pub fn set_cv_text(&self, text: &str) -> anyhow::Result<()> {
        self.conn.execute("UPDATE profile SET cv_text=?1 WHERE id=1", params![text])?;
        Ok(())
    }

    pub fn set_name_if_empty(&self, name: &str, email: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE profile SET name = CASE WHEN name='' THEN ?1 ELSE name END,
                                email = CASE WHEN email='' THEN ?2 ELSE email END WHERE id=1",
            params![name, email],
        )?;
        Ok(())
    }

    pub fn facts(&self) -> Vec<UserFact> {
        let mut st = self
            .conn
            .prepare("SELECT id,fact_type,value,source FROM user_facts ORDER BY fact_type, id")
            .unwrap();
        st.query_map([], |r| {
            Ok(UserFact { id: r.get(0)?, fact_type: r.get(1)?, value: r.get(2)?, source: r.get(3)? })
        })
        .unwrap()
        .filter_map(Result::ok)
        .collect()
    }

    pub fn add_fact(&self, fact_type: &str, value: &str, source: &str) -> anyhow::Result<()> {
        let value = value.trim();
        if value.is_empty() || value.len() > 120 {
            return Ok(());
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO user_facts (fact_type,value,source) VALUES (?1,?2,?3)",
            params![fact_type, value, source],
        )?;
        Ok(())
    }

    pub fn delete_fact(&self, id: i64) -> anyhow::Result<()> {
        self.conn.execute("DELETE FROM user_facts WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn clear_facts_from(&self, source: &str) -> anyhow::Result<()> {
        self.conn.execute("DELETE FROM user_facts WHERE source=?1", params![source])?;
        Ok(())
    }

    pub fn delete_all(&self) -> anyhow::Result<()> {
        self.conn.execute_batch(
            "DELETE FROM user_facts; DELETE FROM drafts; DELETE FROM outreach; DELETE FROM events;
             DELETE FROM cv_file; DELETE FROM draft_versions;
             UPDATE profile SET name='',email='',headline='',ask='',hometown='',time_on='',other='',
               sectors='',stages='',cities='',remote=0,cv_text='' WHERE id=1;",
        )?;
        Ok(())
    }

    pub fn draft(&self, founder_id: &str) -> Option<Draft> {
        self.conn
            .query_row(
                "SELECT founder_id,subject,body,claims,mode,updated_at FROM drafts WHERE founder_id=?1",
                params![founder_id],
                row_to_draft,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn drafts(&self) -> Vec<Draft> {
        let mut st = self
            .conn
            .prepare("SELECT founder_id,subject,body,claims,mode,updated_at FROM drafts ORDER BY updated_at DESC")
            .unwrap();
        st.query_map([], row_to_draft).unwrap().filter_map(Result::ok).collect()
    }

    /// Saves the draft and keeps its text in Versions. Every save point (generate, rewrite, save,
    /// send of edited text, follow-up) goes through here, so none can drop a version.
    pub fn save_draft(&self, d: &Draft) -> anyhow::Result<()> {
        // A draft written before versions existed is kept before it is replaced. Skipped when any
        // version already holds its text (an unsaved edit kept just now may be the newest one).
        if let Some(old) = self.draft(&d.founder_id) {
            if !self.versions(&d.founder_id).iter().any(|v| v.subject == old.subject && v.body == old.body) {
                self.save_version(&old)?;
            }
        }
        self.conn.execute(
            "INSERT INTO drafts (founder_id,subject,body,claims,mode,updated_at) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(founder_id) DO UPDATE SET subject=?2,body=?3,claims=?4,mode=?5,updated_at=?6",
            params![d.founder_id, d.subject, d.body, serde_json::to_string(&d.claims)?, d.mode, now()],
        )?;
        self.save_version(d)?;
        if self.outreach(&d.founder_id).is_none() {
            self.set_stage(&d.founder_id, "Drafted")?;
        }
        Ok(())
    }

    /// Keeps this text as the founder's newest version, unless it equals the newest one already.
    /// Keeps the newest `MAX_VERSIONS` per founder. Uses the draft's own time when it has one.
    pub fn save_version(&self, d: &Draft) -> anyhow::Result<()> {
        // Any identical text already kept (not only the newest): restoring a version must not add a
        // second copy of it (edge test, 2026-12-07).
        let exists: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM draft_versions WHERE founder_id=?1 AND subject=?2 AND body=?3)",
                params![d.founder_id, d.subject, d.body],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if exists {
            return Ok(());
        }
        let at = if d.updated_at.is_empty() { now() } else { d.updated_at.clone() };
        self.conn.execute(
            "INSERT INTO draft_versions (founder_id,subject,body,mode,created_at) VALUES (?1,?2,?3,?4,?5)",
            params![d.founder_id, d.subject, d.body, d.mode, at],
        )?;
        // Order by id, not time: times have minute resolution.
        self.conn.execute(
            "DELETE FROM draft_versions WHERE founder_id=?1 AND id NOT IN
               (SELECT id FROM draft_versions WHERE founder_id=?1 ORDER BY id DESC LIMIT ?2)",
            params![d.founder_id, max_versions()],
        )?;
        Ok(())
    }

    /// A founder's versions, newest first.
    pub fn versions(&self, founder_id: &str) -> Vec<DraftVersion> {
        let Ok(mut st) = self.conn.prepare(
            "SELECT id,founder_id,subject,body,mode,created_at FROM draft_versions WHERE founder_id=?1 ORDER BY id DESC",
        ) else {
            return Vec::new();
        };
        st.query_map(params![founder_id], row_to_version)
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn version(&self, id: i64) -> Option<DraftVersion> {
        self.conn
            .query_row(
                "SELECT id,founder_id,subject,body,mode,created_at FROM draft_versions WHERE id=?1",
                params![id],
                row_to_version,
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Whether this draft's send should carry the stored CV. True when not set (the column default).
    pub fn attach_cv(&self, founder_id: &str) -> bool {
        self.conn
            .query_row("SELECT attach_cv FROM drafts WHERE founder_id=?1", params![founder_id], |r| r.get::<_, i64>(0))
            .map(|v| v != 0)
            .unwrap_or(true)
    }

    pub fn set_attach(&self, founder_id: &str, on: bool) -> anyhow::Result<()> {
        self.conn.execute("UPDATE drafts SET attach_cv=?2 WHERE founder_id=?1", params![founder_id, on as i64])?;
        Ok(())
    }

    /// Forget the stored file, e.g. when the CV is replaced by pasted text, so an old file is never sent.
    pub fn delete_cv_file(&self) -> anyhow::Result<()> {
        self.conn.execute("DELETE FROM cv_file", [])?;
        Ok(())
    }

    /// Keep the uploaded CV file (one per user) so it can be attached to emails.
    pub fn save_cv_file(&self, filename: &str, mime: &str, bytes: &[u8]) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO cv_file (id,filename,mime,bytes,size,uploaded_at) VALUES (1,?1,?2,?3,?4,?5)
             ON CONFLICT(id) DO UPDATE SET filename=?1,mime=?2,bytes=?3,size=?4,uploaded_at=?5",
            params![filename, mime, bytes, bytes.len() as i64, now()],
        )?;
        Ok(())
    }

    pub fn cv_file_meta(&self) -> Option<CvMeta> {
        self.conn
            .query_row("SELECT filename,size,uploaded_at FROM cv_file WHERE id=1", [], |r| {
                Ok(CvMeta { filename: r.get(0)?, size: r.get(1)?, uploaded_at: r.get(2)? })
            })
            .optional()
            .ok()
            .flatten()
    }

    /// (filename, mime, bytes) of the stored CV file.
    pub fn cv_file(&self) -> Option<(String, String, Vec<u8>)> {
        self.conn
            .query_row("SELECT filename,mime,bytes FROM cv_file WHERE id=1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()
            .ok()
            .flatten()
    }

    pub fn outreach(&self, founder_id: &str) -> Option<Outreach> {
        self.conn
            .query_row(
                "SELECT founder_id,stage,note,follow_up,updated_at FROM outreach WHERE founder_id=?1",
                params![founder_id],
                row_to_outreach,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn outreach_all(&self) -> Vec<Outreach> {
        let mut st = self
            .conn
            .prepare("SELECT founder_id,stage,note,follow_up,updated_at FROM outreach ORDER BY updated_at DESC")
            .unwrap();
        st.query_map([], row_to_outreach).unwrap().filter_map(Result::ok).collect()
    }

    pub fn set_stage(&self, founder_id: &str, stage: &str) -> anyhow::Result<()> {
        let t = now();
        self.conn.execute(
            "INSERT INTO outreach (founder_id,stage,updated_at) VALUES (?1,?2,?3)
             ON CONFLICT(founder_id) DO UPDATE SET stage=?2, updated_at=?3",
            params![founder_id, stage, t],
        )?;
        if stage == "Sent" {
            // A follow-up is due a week after sending, unless the user already picked a date.
            self.conn.execute(
                "UPDATE outreach SET follow_up=?2 WHERE founder_id=?1 AND follow_up=''",
                params![founder_id, date_in_days(FOLLOW_UP_DAYS)],
            )?;
        }
        self.log(founder_id, &format!("Stage: {stage}"))
    }

    pub fn update_outreach(&self, founder_id: &str, stage: &str, note: &str, follow_up: &str) -> anyhow::Result<()> {
        let before = self.outreach(founder_id);
        let follow_up = if stage == "Sent" && follow_up.is_empty() && before.as_ref().map(|b| b.stage != "Sent").unwrap_or(true) {
            date_in_days(FOLLOW_UP_DAYS)
        } else {
            follow_up.to_string()
        };
        let follow_up = follow_up.as_str();
        let t = now();
        self.conn.execute(
            "INSERT INTO outreach (founder_id,stage,note,follow_up,updated_at) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(founder_id) DO UPDATE SET stage=?2, note=?3, follow_up=?4, updated_at=?5",
            params![founder_id, stage, note, follow_up, t],
        )?;
        if before.map(|b| b.stage != stage).unwrap_or(true) {
            self.log(founder_id, &format!("Stage: {stage}"))?;
        }
        Ok(())
    }

    pub fn log(&self, founder_id: &str, what: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO events (founder_id,what,at) VALUES (?1,?2,?3)",
            params![founder_id, what, now()],
        )?;
        Ok(())
    }

    pub fn events(&self, founder_id: &str) -> Vec<(String, String)> {
        let mut st = self
            .conn
            .prepare("SELECT what, at FROM events WHERE founder_id=?1 ORDER BY id DESC LIMIT 20")
            .unwrap();
        st.query_map(params![founder_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect()
    }
}

/// The connected Google account. No Debug derive, so tokens never reach a log line by accident.
#[derive(Clone)]
pub struct GoogleAccount {
    pub email: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds.
    pub expires_at: i64,
    pub scope: String,
}

impl Store {
    pub fn google_account(&self) -> Option<GoogleAccount> {
        self.conn
            .query_row("SELECT email,access_token,refresh_token,expires_at,scope FROM google_account WHERE id=1", [], |r| {
                Ok(GoogleAccount { email: r.get(0)?, access_token: r.get(1)?, refresh_token: r.get(2)?, expires_at: r.get(3)?, scope: r.get(4)? })
            })
            .optional()
            .ok()
            .flatten()
    }

    /// Only the email, for status checks.
    pub fn google_email(&self) -> String {
        self.conn
            .query_row("SELECT email FROM google_account WHERE id=1", [], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn save_google(&self, a: &GoogleAccount) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO google_account (id,email,access_token,refresh_token,expires_at,scope) VALUES (1,?1,?2,?3,?4,?5)
             ON CONFLICT(id) DO UPDATE SET email=?1, access_token=?2, refresh_token=?3, expires_at=?4, scope=?5",
            params![a.email, a.access_token, a.refresh_token, a.expires_at, a.scope],
        )?;
        Ok(())
    }

    /// After a refresh: a new access token; the refresh token stays.
    pub fn set_google_access(&self, access_token: &str, expires_at: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE google_account SET access_token=?1, expires_at=?2 WHERE id=1",
            params![access_token, expires_at],
        )?;
        Ok(())
    }

    pub fn delete_google(&self) -> anyhow::Result<()> {
        self.conn.execute("DELETE FROM google_account", [])?;
        Ok(())
    }
}

fn row_to_draft(r: &rusqlite::Row) -> rusqlite::Result<Draft> {
    let claims: String = r.get(3)?;
    Ok(Draft {
        founder_id: r.get(0)?,
        subject: r.get(1)?,
        body: r.get(2)?,
        claims: serde_json::from_str(&claims).unwrap_or_default(),
        mode: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

fn row_to_version(r: &rusqlite::Row) -> rusqlite::Result<DraftVersion> {
    Ok(DraftVersion {
        id: r.get(0)?,
        founder_id: r.get(1)?,
        subject: r.get(2)?,
        body: r.get(3)?,
        mode: r.get(4)?,
        created_at: r.get(5)?,
    })
}

fn row_to_outreach(r: &rusqlite::Row) -> rusqlite::Result<Outreach> {
    Ok(Outreach {
        founder_id: r.get(0)?,
        stage: r.get(1)?,
        note: r.get(2)?,
        follow_up: r.get(3)?,
        updated_at: r.get(4)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(founder: &str, body: &str, mode: &str) -> Draft {
        Draft {
            founder_id: founder.into(),
            subject: "Hello".into(),
            body: body.into(),
            claims: Vec::new(),
            mode: mode.into(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn an_unchanged_save_adds_no_version() {
        let s = Store::open(":memory:").unwrap();
        s.save_draft(&draft("a", "one", "template")).unwrap();
        s.save_draft(&draft("a", "one", "template, edited")).unwrap();
        assert_eq!(s.versions("a").len(), 1);
        s.save_version(&draft("a", "one", "template")).unwrap();
        assert_eq!(s.versions("a").len(), 1);
        s.save_draft(&draft("a", "two", "template, edited")).unwrap();
        assert_eq!(s.versions("a").len(), 2);
    }

    #[test]
    fn restoring_an_older_text_adds_no_second_copy() {
        let s = Store::open(":memory:").unwrap();
        s.save_draft(&draft("a", "one", "template")).unwrap();
        s.save_draft(&draft("a", "two", "template, edited")).unwrap();
        assert_eq!(s.versions("a").len(), 2);
        // Restore puts "one" back: it is already kept, so no duplicate.
        s.save_draft(&draft("a", "one", "template, edited")).unwrap();
        assert_eq!(s.versions("a").len(), 2);
    }

    #[test]
    fn versions_are_newest_first_and_per_founder() {
        let s = Store::open(":memory:").unwrap();
        for b in ["one", "two", "three"] {
            s.save_draft(&draft("a", b, "template")).unwrap();
        }
        s.save_draft(&draft("b", "other", "template")).unwrap();
        let bodies: Vec<String> = s.versions("a").into_iter().map(|v| v.body).collect();
        assert_eq!(bodies, ["three", "two", "one"]);
        let first = s.versions("a").pop().unwrap();
        assert_eq!(s.version(first.id).unwrap().body, "one");
        assert_eq!(s.versions("b").len(), 1);
        assert!(s.version(999_999).is_none());
    }

    #[test]
    fn versions_are_capped_per_founder() {
        let s = Store::open(":memory:").unwrap();
        for i in 0..(MAX_VERSIONS + 5) {
            s.save_draft(&draft("a", &format!("text {i}"), "template")).unwrap();
        }
        s.save_draft(&draft("b", "other", "template")).unwrap();
        let v = s.versions("a");
        assert_eq!(v.len() as i64, MAX_VERSIONS);
        assert_eq!(v[0].body, format!("text {}", MAX_VERSIONS + 4));
        assert_eq!(v.last().unwrap().body, "text 5");
        assert_eq!(s.versions("b").len(), 1, "pruning one founder leaves the others alone");
    }

    #[test]
    fn a_draft_from_before_versions_is_kept_before_it_is_replaced() {
        let s = Store::open(":memory:").unwrap();
        s.save_draft(&draft("a", "old", "template")).unwrap();
        s.conn.execute("DELETE FROM draft_versions", []).unwrap();
        s.save_draft(&draft("a", "new", "model (x)")).unwrap();
        let bodies: Vec<String> = s.versions("a").into_iter().map(|v| v.body).collect();
        assert_eq!(bodies, ["new", "old"]);
    }

    #[test]
    fn a_kept_unsaved_edit_does_not_duplicate_the_stored_draft() {
        let s = Store::open(":memory:").unwrap();
        s.save_draft(&draft("a", "stored", "template, edited")).unwrap();
        s.save_version(&draft("a", "unsaved", "template, edited")).unwrap();
        s.save_draft(&draft("a", "new", "model (x)")).unwrap();
        let bodies: Vec<String> = s.versions("a").into_iter().map(|v| v.body).collect();
        assert_eq!(bodies, ["new", "unsaved", "stored"]);
    }

    #[test]
    fn delete_all_clears_versions() {
        let s = Store::open(":memory:").unwrap();
        s.save_draft(&draft("a", "one", "template")).unwrap();
        s.save_draft(&draft("a", "two", "template")).unwrap();
        let id = s.versions("a")[0].id;
        s.delete_all().unwrap();
        assert!(s.versions("a").is_empty());
        assert!(s.version(id).is_none());
    }
}
