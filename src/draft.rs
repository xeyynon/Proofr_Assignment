//! Emails built only from stored facts, then checked sentence by sentence.
//!
//! Template mode needs no model. Model mode gets the same fact list and nothing else (RAG idea);
//! every sentence is then checked against the facts (FActScore idea) and failing sentences are
//! sent back once for a rewrite (Chain-of-Verification idea). If that still fails, the template wins.

use crate::llm::Llm;
use crate::pool::Pool;
use crate::rank::Match;
use crate::store::{Claim, Draft, Profile, UserFact};
use crate::text::{norm, STOPWORDS};
use serde_json::json;
use std::collections::HashSet;

fn first_name(full: &str) -> &str {
    full.split_whitespace().next().unwrap_or(full)
}

fn hook(m: &Match) -> Option<(String, String)> {
    let s = m.shared.first()?;
    let v = &s.value;
    let sentence = match s.category.as_str() {
        "school" => format!("We both studied at {v}."),
        "past_company" => format!("We have both worked at {v}."),
        "place" => {
            let you = if s.founder_fact_type == "hometown" { "are from" } else { "are based in" };
            let me = if s.user_fact_type == "hometown" { "I am from there too" } else { "I have lived there too" };
            format!("I saw that you {you} {v}, and {me}.")
        }
        "interest" => format!("We share an interest in {v}."),
        "skill" => format!("We both work with {v}."),
        _ => return None,
    };
    let subject = match s.category.as_str() {
        "school" => format!("Fellow {v} alum, interested in {}", m.company.name),
        "past_company" => format!("Ex-{v}, interested in {}", m.company.name),
        "place" => format!("From {v}, interested in {}", m.company.name),
        _ => format!("{v} and {}", m.company.name),
    };
    Some((sentence, subject))
}

/// Two or three short subject lines (2 to 5 words) built from the same facts as the draft, so
/// any of them passes the fact check. Short subjects (3 to 4 words) got the most responses in
/// Boomerang's email data; that is general email, so weak evidence for cold email. Offered, never forced.
pub fn subject_options(m: &Match, current: &str) -> Vec<String> {
    let co = &m.company.name;
    let mut out: Vec<String> = Vec::new();
    if let Some(s) = m.shared.first() {
        let v = &s.value;
        out.push(match s.category.as_str() {
            "school" => format!("Fellow {v} alum"),
            "past_company" => format!("Ex-{v}, about {co}"),
            "place" => format!("From {v} too"),
            _ => format!("{v} and {co}"),
        });
    }
    out.push(format!("A question about {co}"));
    out.push(format!("Joining {co}?"));
    let cur = current.trim().to_lowercase();
    out.retain(|o| o.to_lowercase() != cur && o.split_whitespace().count() <= 6);
    out.dedup();
    out.truncate(3);
    out
}

/// Used when the user has not written an ask. No numbers, so it never trips the fact check (audit F4).
pub const DEFAULT_ASK: &str = "a short call about joining the team";

/// One sentence giving a reason to write now, built only from the company's sourced hiring or
/// funding facts. None when there is no such fact.
pub fn why_now_sentence(pool: &Pool, company_id: &str) -> Option<String> {
    let facts: Vec<_> = pool.company_facts(company_id).collect();
    if let Some(h) = facts.iter().find(|f| f.fact_type == "hiring") {
        let v = h.value.trim();
        let n = norm(v);
        return Some(if n.contains("open") || n.contains("roles") || n.contains("positions") {
            "I saw that you have open roles listed on your site.".to_string()
        } else {
            format!("I saw that you are hiring in {v}.")
        });
    }
    if let Some(s) = facts.iter().find(|f| f.fact_type == "stage") {
        let round = match norm(&s.value).as_str() {
            "seed" => "seed".to_string(),
            "series a" => "Series A".to_string(),
            "series b" => "Series B".to_string(),
            other => other.to_string(),
        };
        return Some(format!("Congratulations on the {round} round."));
    }
    None
}

/// Short follow-up for a founder who has not replied. Same rule: only stored facts.
pub fn follow_up(m: &Match, profile: &Profile, pool: &Pool, previous_subject: &str) -> (String, String) {
    let mut lines = vec![format!("Hi {},", first_name(&m.founder.name)), String::new()];
    let mut para = vec![format!("Following up on my note about {} from last week.", m.company.name)];
    if let Some(s) = why_now_sentence(pool, &m.company.company_id) {
        para.push(s);
    }
    lines.push(para.join(" "));
    lines.push(String::new());
    let ask = if profile.ask.trim().is_empty() { DEFAULT_ASK } else { profile.ask.trim() };
    lines.push(format!("If now is a busy time, I understand. Would you still be open to {}?", ask.trim_end_matches(['?', '.'])));
    lines.push(String::new());
    lines.push("Best,".into());
    lines.push(if profile.name.is_empty() { "[your name]".into() } else { profile.name.clone() });
    let subject = if previous_subject.trim().is_empty() {
        format!("Following up: {}", m.company.name)
    } else if previous_subject.starts_with("Re: ") {
        previous_subject.to_string()
    } else {
        format!("Re: {previous_subject}")
    };
    (subject, lines.join("\n"))
}

/// Template drafter: every sentence is assembled from a stored fact.
pub fn template(m: &Match, profile: &Profile, pool: &Pool) -> (String, String) {
    let mut lines = vec![format!("Hi {},", first_name(&m.founder.name)), String::new()];
    let mut para = Vec::new();
    let subject = match hook(m) {
        Some((sentence, subject)) => {
            para.push(sentence);
            subject
        }
        None => format!("Interested in {}", m.company.name),
    };
    let ol = m.company.one_liner.trim().trim_end_matches('.');
    if !ol.is_empty() {
        // "Coupl is India's first X" -> "Coupl, India's first X"; a bare noun phrase goes in brackets.
        let is_prefix = format!("{} is ", m.company.name);
        let rest = ol.get(..is_prefix.len()).filter(|p| p.eq_ignore_ascii_case(&is_prefix)).and_then(|_| ol.get(is_prefix.len()..));
        let line = if let Some(rest) = rest.filter(|r| !r.is_empty()) {
            format!("I am writing about {}, {}.", m.company.name, rest)
        } else {
            format!("I am writing about {} ({}).", m.company.name, ol)
        };
        para.push(line);
    } else {
        para.push(format!("I am writing about {}.", m.company.name));
    }
    if let Some(s) = why_now_sentence(pool, &m.company.company_id) {
        para.push(s);
    }
    lines.push(para.join(" "));
    lines.push(String::new());
    let mut me = Vec::new();
    if !profile.headline.trim().is_empty() {
        me.push(format!("I am {}.", profile.headline.trim().trim_end_matches('.')));
    }
    if !m.skills_met.is_empty() {
        let skills: Vec<&str> = m.skills_met.iter().take(3).map(String::as_str).collect();
        me.push(format!("I work with {}, which looks relevant to what {} is building.", join_and(&skills), m.company.name));
    }
    if !me.is_empty() {
        lines.push(me.join(" "));
        lines.push(String::new());
    }
    let ask = if profile.ask.trim().is_empty() { DEFAULT_ASK } else { profile.ask.trim() };
    lines.push(format!("Would you be open to {}?", ask.trim_end_matches(['?', '.'])));
    lines.push(String::new());
    lines.push("Best,".into());
    lines.push(if profile.name.is_empty() { "[your name]".into() } else { profile.name.clone() });
    (subject, lines.join("\n"))
}

fn join_and(items: &[&str]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].to_string(),
        _ => format!("{} and {}", items[..items.len() - 1].join(", "), items[items.len() - 1]),
    }
}

fn word(fact_type: &str) -> &str {
    match fact_type {
        "past_company" => "company",
        "founded_year" => "founding year",
        "place" => "place",
        other => other,
    }
}

/// Everything the email is allowed to state, as (label, value, source URL). The URL is the
/// stored source of a pool fact; the user's own facts (CV, answers, Background) have none.
pub fn allowed_facts(m: &Match, profile: &Profile, user_facts: &[UserFact], pool: &Pool) -> Vec<(String, String, String)> {
    let fu = &m.founder.source_url;
    let cu = &m.company.source_url;
    let mut f = vec![
        ("founder name".to_string(), m.founder.name.clone(), fu.clone()),
        ("founder role".to_string(), m.founder.role.clone(), fu.clone()),
        ("company".to_string(), m.company.name.clone(), cu.clone()),
        ("company one-liner".to_string(), m.company.one_liner.clone(), cu.clone()),
        ("company sector".to_string(), m.company.sector.clone(), cu.clone()),
        ("company city".to_string(), m.company.hq_city.clone(), cu.clone()),
        ("your name".to_string(), profile.name.clone(), String::new()),
        ("your headline".to_string(), profile.headline.clone(), String::new()),
        ("your ask".to_string(), profile.ask.clone(), String::new()),
    ];
    for s in &m.shared {
        f.push((format!("shared {}", word(&s.category)), s.value.clone(), s.source_url.clone()));
    }
    for s in &m.skills_met {
        f.push(("your skill the company needs".into(), s.clone(), String::new()));
    }
    for uf in user_facts {
        f.push((format!("your {}", word(&uf.fact_type)), uf.value.clone(), String::new()));
    }
    for ff in pool.founder_facts(&m.founder.founder_id) {
        f.push((format!("founder's {}", word(&ff.fact_type)), ff.value.clone(), ff.source_url.clone()));
    }
    for cf in pool.company_facts(&m.company.company_id) {
        f.push((format!("company {}", word(&cf.fact_type)), cf.value.clone(), cf.source_url.clone()));
    }
    f.retain(|(_, v, _)| !v.trim().is_empty());
    f
}

/// True when the claim rests on something the user told us (CV, answers, Background): those
/// facts have no URL, so the margin says "from your CV/answers" instead of a citation.
pub fn uses_own_facts(c: &Claim) -> bool {
    c.basis.iter().any(|b| b.starts_with("your ") || b.starts_with("shared "))
}

/// Only web links are shown as citations.
fn is_web_url(u: &str) -> bool {
    let u = u.trim();
    u.starts_with("https://") || u.starts_with("http://")
}

fn sentences(body: &str) -> Vec<String> {
    sentence_pieces(body).into_iter().map(|(s, _)| s).collect()
}

/// The fact check's sentence split, each sentence with the gap that followed it: " " inside a
/// line, "" when the split fell inside a word ("B.Tech", "3.5", a link), one "\n" per line end
/// (so blank lines survive). The rewrite comparison uses it, so its rows are the fact-check rows
/// and a mixed text keeps its paragraphs and its words.
pub fn sentence_pieces(body: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in body.lines() {
        let mut cur = String::new();
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            cur.push(ch);
            if matches!(ch, '.' | '?' | '!') {
                if !cur.trim().is_empty() {
                    let gap = if chars.peek().is_some_and(|c| !c.is_whitespace()) { "" } else { " " };
                    out.push((cur.trim().to_string(), gap.into()));
                }
                cur.clear();
            }
        }
        if !cur.trim().is_empty() {
            out.push((cur.trim().to_string(), " ".into()));
        }
        if let Some(last) = out.last_mut() {
            if last.1 == " " {
                last.1 = "\n".into();
            } else {
                last.1.push('\n');
            }
        }
    }
    out
}

/// One step of a sentence alignment (indexes into the old and new sentence lists). `Change`
/// pairs an old sentence with the new one that took its place; one side is None when a sentence
/// was only removed or only added.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Step {
    Same(usize, usize),
    Change(Option<usize>, Option<usize>),
}

/// Most sentences per side the comparison aligns (the table is old x new cells).
pub const MAX_ALIGN: usize = 200;

/// Longest-common-subsequence alignment of two sentence lists. Between two unchanged sentences
/// the removed and added ones are paired in order; the extra ones stand alone.
pub fn align(old: &[String], new: &[String]) -> Vec<Step> {
    let (n, m) = (old.len(), new.len());
    // lcs[i][j]: length of the LCS of old[i..] and new[j..].
    let mut lcs = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let mut steps = Vec::new();
    let (mut gone, mut added): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let flush = |steps: &mut Vec<Step>, gone: &mut Vec<usize>, added: &mut Vec<usize>| {
        for k in 0..gone.len().max(added.len()) {
            steps.push(Step::Change(gone.get(k).copied(), added.get(k).copied()));
        }
        gone.clear();
        added.clear();
    };
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && old[i] == new[j] {
            flush(&mut steps, &mut gone, &mut added);
            steps.push(Step::Same(i, j));
            i += 1;
            j += 1;
        } else if j == m || (i < n && lcs[i + 1][j] >= lcs[i][j + 1]) {
            gone.push(i);
            i += 1;
        } else {
            added.push(j);
            j += 1;
        }
    }
    flush(&mut steps, &mut gone, &mut added);
    steps
}

/// The sentence pieces of both bodies and their alignment, or None when nothing changed or a side
/// is too long to align.
pub fn compare(old_body: &str, new_body: &str) -> Option<(Vec<(String, String)>, Vec<(String, String)>, Vec<Step>)> {
    let (old, new) = (sentence_pieces(old_body), sentence_pieces(new_body));
    if old.len() > MAX_ALIGN || new.len() > MAX_ALIGN {
        return None;
    }
    let texts = |p: &[(String, String)]| p.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>();
    let steps = align(&texts(&old), &texts(&new));
    if steps.iter().all(|s| matches!(s, Step::Same(..))) {
        return None;
    }
    Some((old, new, steps))
}

/// Builds the mixed text: unchanged sentences as they are, and for the k-th change the old side
/// when `use_old(k)`, else the new side. A left-out sentence passes its line break on, so a
/// paragraph break is not lost with it.
pub fn mix(old: &[(String, String)], new: &[(String, String)], steps: &[Step], use_old: impl Fn(usize) -> bool) -> String {
    let mut out: Vec<(String, String)> = Vec::new();
    // Whether each step takes its old side (unchanged steps: false).
    let mut k = 0;
    let picks: Vec<bool> = steps
        .iter()
        .map(|st| match st {
            Step::Same(..) => false,
            Step::Change(..) => {
                k += 1;
                use_old(k - 1)
            }
        })
        .collect();
    for (t, st) in steps.iter().enumerate() {
        let (keep, skip) = match *st {
            // An unchanged sentence followed by a put-back old sentence keeps the old gap between them.
            Step::Same(i, j) => match steps.get(t + 1) {
                Some(Step::Change(Some(_), _)) if picks[t + 1] => (Some(&old[i]), None),
                _ => (Some(&new[j]), None),
            },
            Step::Change(o, n) => {
                let (o, n) = (o.map(|i| &old[i]), n.map(|j| &new[j]));
                if picks[t] { (o, n) } else { (n, o) }
            }
        };
        match (keep, skip) {
            (Some(p), _) => out.push(p.clone()),
            (None, Some((_, gap))) => {
                if let Some(last) = out.last_mut() {
                    if gap.matches('\n').count() > last.1.matches('\n').count() {
                        last.1 = gap.clone();
                    }
                }
            }
            (None, None) => {}
        }
    }
    out.iter().map(|(s, gap)| format!("{s}{gap}")).collect::<String>().trim_end().to_string()
}

/// Check each sentence: every specific word (a capitalised word that is not the first word,
/// any number, or any word not in a small common-word list that is also capitalised) must appear
/// in an allowed fact. Greetings and sign-offs pass.
/// Ordinary words that start a sentence and are not names (stopwords are skipped separately).
const SENTENCE_OPENERS: &[&str] = &[
    "congratulations", "saw", "noticed", "read", "since", "after", "before", "please", "hope", "hoping",
    "currently", "recently", "given", "because", "while", "last", "next", "one", "some", "most", "many",
    "all", "every", "each", "any", "then", "now", "today", "however", "still", "even", "only", "once",
    "maybe", "perhaps", "sure", "great", "good", "nice", "wanted", "writing", "reaching", "sorry",
    "apologies", "ps", "happy", "keen", "excited", "glad", "thanks", "thank", "best", "warm", "kind",
    "sincerely", "regards", "cheers", "looking", "would", "could", "should", "can", "will", "do", "does",
    "did", "have", "has", "had", "having", "being", "is", "are", "was", "were", "am", "outside", "besides",
    "beyond", "also", "and", "but", "so", "yet", "or", "nor", "for", "in", "on", "at", "with", "without",
];

pub fn check(subject: &str, body: &str, allowed: &[(String, String, String)]) -> Vec<Claim> {
    let vocab: HashSet<String> = allowed
        .iter()
        .flat_map(|(_, v, _)| norm(v).split(' ').map(str::to_string).collect::<Vec<_>>())
        .filter(|w| !w.is_empty())
        .collect();
    let stop: HashSet<&str> = STOPWORDS.iter().copied().collect();
    let mut claims = Vec::new();
    let mut all = vec![subject.to_string()];
    all.extend(sentences(body));
    for s in all {
        let words: Vec<&str> = s.split_whitespace().collect();
        let mut unsupported = Vec::new();
        for (i, raw) in words.iter().enumerate() {
            let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
            if w.is_empty() {
                continue;
            }
            let lw = norm(w);
            let is_number = w.chars().any(|c| c.is_ascii_digit());
            // The first word of a sentence is capitalised anyway, so it counts as a name only when it
            // is not an ordinary sentence opener: "Nasscom invited me." must be checked too
            // (walkthrough review, 2026-12-07). No number is allowed without a fact behind it.
            let starts_upper = w.chars().next().map(|c| c.is_uppercase()).unwrap_or(false);
            let is_capital = starts_upper && (i > 0 || !SENTENCE_OPENERS.contains(&lw.as_str()));
            if (is_number || is_capital) && !stop.contains(lw.as_str()) {
                // Parts of a hyphenated word that are ordinary words ("Ex" in "Ex-Swiggy") need no fact.
                let ok = lw.split(' ').all(|p| vocab.contains(p) || stop.contains(p));
                if !ok {
                    unsupported.push(w.to_string());
                }
            }
        }
        let n = norm(&s);
        // The same (up to 3) facts give both the readable basis and the source URLs.
        let backing: Vec<&(String, String, String)> = allowed
            .iter()
            .filter(|(_, v, _)| {
                let vn = norm(v);
                vn.len() >= 3 && crate::text::contains_phrase(&n, &vn)
            })
            .take(3)
            .collect();
        let basis: Vec<String> = backing.iter().map(|(k, v, _)| format!("{k}: {v}")).collect();
        let mut sources: Vec<String> = Vec::new();
        for (_, _, u) in &backing {
            let u = u.trim();
            if is_web_url(u) && !sources.iter().any(|x| x == u) {
                sources.push(u.to_string());
            }
        }
        claims.push(Claim { text: s, supported: unsupported.is_empty(), basis, unsupported, sources });
    }
    claims
}

pub fn build(m: &Match, profile: &Profile, user_facts: &[UserFact], pool: &Pool, subject: String, body: String, mode: &str) -> Draft {
    let allowed = allowed_facts(m, profile, user_facts, pool);
    let claims = check(&subject, &body, &allowed);
    Draft {
        founder_id: m.founder.founder_id.clone(),
        subject,
        body,
        claims,
        mode: mode.into(),
        updated_at: String::new(),
    }
}

/// Model drafter with one verify-and-rewrite round, falling back to the template.
pub async fn with_model(m: &Match, profile: &Profile, user_facts: &[UserFact], pool: &Pool, llm: &Llm) -> Draft {
    let allowed = allowed_facts(m, profile, user_facts, pool);
    let facts_text = allowed.iter().map(|(k, v, _)| format!("- {k}: {v}")).collect::<Vec<_>>().join("\n");
    let (t_subject, t_body) = template(m, profile, pool);
    let schema = json!({
        "type": "object",
        "properties": {"subject": {"type": "string"}, "body": {"type": "string"}},
        "required": ["subject", "body"]
    });
    let system = "You write short cold emails from a job seeker to a startup founder. \
        Use ONLY the facts listed. Do not add any name, number, school, company, product, event, place or praise \
        that is not in the facts. Lead with the rarest shared fact if there is one. 70 to 120 words. Plain, warm, \
        specific, no flattery, no buzzwords, no em dashes. End with the ask and sign with the user's name. \
        Return JSON with subject (under 9 words) and body.";
    let user = format!(
        "Facts:\n{facts_text}\n\nShared facts in order of rarity: {}\n\nA safe template version for reference:\nSubject: {t_subject}\n{t_body}",
        m.shared.iter().map(|s| s.value.as_str()).collect::<Vec<_>>().join(", ")
    );
    let Ok(v) = llm.json(system, &user, schema.clone()).await else {
        return build(m, profile, user_facts, pool, t_subject, t_body, "template (model failed)");
    };
    let mut subject = v["subject"].as_str().unwrap_or("").to_string();
    let mut body = v["body"].as_str().unwrap_or("").to_string();
    let mut claims = check(&subject, &body, &allowed);
    let bad: Vec<String> = claims.iter().filter(|c| !c.supported).map(|c| c.text.clone()).collect();
    if !bad.is_empty() && !body.is_empty() {
        let fix = format!(
            "{user}\n\nYour draft:\nSubject: {subject}\n{body}\n\nThese sentences state things not in the facts: {:?}. \
             Rewrite the email without those claims. Use only the facts.",
            bad
        );
        if let Ok(v2) = llm.json(system, &fix, schema).await {
            subject = v2["subject"].as_str().unwrap_or("").to_string();
            body = v2["body"].as_str().unwrap_or("").to_string();
            claims = check(&subject, &body, &allowed);
        }
    }
    if body.trim().is_empty() || claims.iter().any(|c| !c.supported) {
        let mut d = build(m, profile, user_facts, pool, t_subject, t_body, "template (model draft failed the fact check)");
        d.mode = "template (model draft failed the fact check)".into();
        return d;
    }
    Draft { founder_id: m.founder.founder_id.clone(), subject, body, claims, mode: format!("model ({})", llm.model), updated_at: String::new() }
}

/// One fact-check row: the claim, its numbered citations (number, URL), whether it also rests on
/// the user's own facts, and whether it is the subject line (claims[0]) rather than a body sentence.
pub struct ClaimRow {
    pub c: Claim,
    pub cites: Vec<(usize, String)>,
    pub own: bool,
    pub subject: bool,
}

/// Numbers every stored source URL of the backed claims in order of first use (each URL once) and
/// returns the rows plus the numbered URL list for the "Sources" list. Flagged claims get no
/// citation, so a link never makes an unbacked sentence look backed.
pub fn cite_rows(claims: &[Claim]) -> (Vec<ClaimRow>, Vec<String>) {
    let mut urls: Vec<String> = Vec::new();
    let rows = claims
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let backed = c.supported && !c.basis.is_empty();
            let mut cites = Vec::new();
            if backed {
                for u in c.sources.iter().map(|u| u.trim()).filter(|u| is_web_url(u)) {
                    let n = match urls.iter().position(|x| x == u) {
                        Some(p) => p + 1,
                        None => {
                            urls.push(u.to_string());
                            urls.len()
                        }
                    };
                    if !cites.iter().any(|(k, _)| *k == n) {
                        cites.push((n, u.to_string()));
                    }
                }
            }
            ClaimRow { c: c.clone(), cites, own: backed && uses_own_facts(c), subject: i == 0 }
        })
        .collect();
    (rows, urls)
}

/// A shared fact is "rare" when this many founders or fewer in the pool hold it.
pub const RARE_MAX: usize = 3;

/// How many of the facts the user and this founder share the draft actually uses, and how many
/// of those are rare (held by RARE_MAX founders or fewer). Counts only, never a score.
pub fn shared_used(m: &Match, subject: &str, body: &str) -> (usize, usize) {
    let text = norm(&format!("{subject} {body}"));
    let used: Vec<_> = m.shared.iter().filter(|s| crate::text::contains_phrase(&text, &norm(&s.value))).collect();
    (used.len(), used.iter().filter(|s| s.n <= RARE_MAX).count())
}

/// Link that opens WhatsApp with the draft as the message and no recipient, so the user picks
/// who reads it.
/// Most characters of the body put into a WhatsApp share link: a long Hindi draft percent-encodes
/// to tens of KB otherwise (edge test, 2026-12-07).
pub const WA_MAX_BODY: usize = 1_500;

pub fn whatsapp_href(subject: &str, body: &str) -> String {
    // Browsers submit textarea lines as CRLF; WhatsApp only needs LF.
    let body = body.replace("\r\n", "\n");
    let body = body.trim();
    let body: String = if body.chars().count() > WA_MAX_BODY {
        body.chars().take(WA_MAX_BODY).collect::<String>() + "…"
    } else {
        body.to_string()
    };
    let text = format!("Can you read this cold email before I send it?\n\nSubject: {}\n\n{}", subject.trim(), body);
    format!("https://wa.me/?text={}", crate::mail::urlencode(&text))
}

/// Display-only reminders about things that may get a cold email filtered or read badly.
/// `first_email` is false for follow-ups and repeat sends. `known` is stored fact text: an
/// all-caps word found there (BITS, UPSC) is a name, not shouting. Never a score.
pub fn deliverability(subject: &str, body: &str, first_email: bool, known: &str) -> Vec<String> {
    let mut out = Vec::new();
    let subj = subject.trim();
    if subj.is_empty() {
        out.push("The subject is empty. An email without one may be skipped or filtered as spam.".to_string());
    }
    let lower = subj.to_lowercase();
    if first_email {
        if let Some(prefix) = ["re:", "fwd:", "fw:"].iter().find(|p| lower.starts_with(**p)) {
            out.push(format!(
                "The subject starts with \"{}\" on a first email. That can read as misleading and may be filtered.",
                &subj[..prefix.len()]
            ));
        }
    }
    let known: HashSet<&str> = known.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // A set for lookups (linear, not quadratic, on a long body) and a short ordered list for display
    // (security review, 2026-12-07).
    let mut shouty: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for t in [subj, body] {
        for w in t.split(|c: char| !c.is_alphanumeric()) {
            let is_caps = w.chars().count() > 3 && w.chars().all(|c| c.is_alphabetic() && c.is_uppercase());
            if is_caps && !known.contains(w) && seen.insert(w) {
                shouty.push(w);
            }
        }
    }
    if !shouty.is_empty() {
        // At most 20 characters of each word, so one long run of capitals is not echoed back.
        let shown: Vec<String> = shouty
            .iter()
            .take(3)
            .map(|w| if w.chars().count() > 20 { w.chars().take(20).collect::<String>() + "…" } else { w.to_string() })
            .collect();
        let more = if shouty.len() > 3 { format!(" and {} more", shouty.len() - 3) } else { String::new() };
        out.push(format!("{}{more} in capitals may read as shouting and may trip spam filters.", shown.join(", ")));
    }
    let bangs = subj.matches('!').count() + body.matches('!').count();
    if bangs > 1 || subj.contains("!!") || body.contains("!!") {
        out.push("More than one \"!\" may read as pushy and may trip spam filters.".to_string());
    }
    let links = body
        .split_whitespace()
        .map(|w| w.trim_start_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| w.starts_with("http://") || w.starts_with("https://") || w.starts_with("www."))
        .count();
    if links > 2 {
        out.push(format!("The email has {links} links. More than 2 in a cold email may get it filtered as spam."));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Profile;
    use std::path::Path;

    fn allowed() -> Vec<(String, String, String)> {
        vec![
            ("company".into(), "Coupl".into(), "https://coupl.example/about".into()),
            ("founder name".into(), "Kushagra Manglik".into(), "https://coupl.example/team".into()),
            ("shared past_company".into(), "IBM Research".into(), "https://coupl.example/team".into()),
            ("your name".into(), "Asha Test".into(), String::new()),
        ]
    }

    #[test]
    fn backed_claims_carry_their_stored_urls_and_user_facts_have_none() {
        let c = check("Hello", "We have both worked at IBM Research.\n\nBest,\nAsha Test", &allowed());
        let ibm = c.iter().find(|c| c.text.contains("IBM")).unwrap();
        assert_eq!(ibm.sources, vec!["https://coupl.example/team".to_string()]);
        assert!(uses_own_facts(ibm), "a shared fact also rests on the user's side");
        let sig = c.iter().find(|c| c.text == "Asha Test").unwrap();
        assert!(sig.sources.is_empty());
        assert!(uses_own_facts(sig));
    }

    #[test]
    fn old_claim_rows_without_sources_still_load() {
        let old = r#"[{"text":"We both studied at BITS.","supported":true,"basis":["shared school: BITS"],"unsupported":[]}]"#;
        let c: Vec<Claim> = serde_json::from_str(old).unwrap();
        assert_eq!(c.len(), 1);
        assert!(c[0].sources.is_empty());
    }

    #[test]
    fn cite_rows_number_each_url_once_and_skip_flagged_claims() {
        let mk = |text: &str, supported: bool, sources: &[&str]| Claim {
            text: text.into(),
            supported,
            basis: vec!["company: Coupl".into()],
            unsupported: vec![],
            sources: sources.iter().map(|s| s.to_string()).collect(),
        };
        let claims = vec![
            mk("Subject", true, &["https://a.example"]),
            mk("One.", true, &["https://b.example", "https://a.example"]),
            mk("Two.", false, &["https://c.example"]),
            mk("Three.", true, &["javascript:alert(1)"]),
        ];
        let (rows, urls) = cite_rows(&claims);
        assert_eq!(urls, vec!["https://a.example".to_string(), "https://b.example".to_string()]);
        assert_eq!(rows[1].cites, vec![(2, "https://b.example".to_string()), (1, "https://a.example".to_string())]);
        assert!(rows[2].cites.is_empty());
        assert!(rows[3].cites.is_empty());
        assert!(rows[0].subject && !rows[1].subject);
    }

    fn bits_match() -> (Match, Profile, Pool) {
        let pool = Pool::load(Path::new("data")).unwrap();
        let profile = Profile { name: "Asha Test".into(), headline: "a backend engineer".into(), ..Default::default() };
        let facts = vec![UserFact { id: 1, fact_type: "school".into(), value: "BITS".into(), source: "cv".into() }];
        let m = crate::rank::rank(&pool, &profile, &facts)
            .into_iter()
            .find(|m| m.founder.founder_id == "yenmo--ashutosh-purohit")
            .unwrap();
        (m, profile, pool)
    }

    #[test]
    fn template_draft_has_cites_depth_and_no_lint() {
        let (m, profile, pool) = bits_match();
        let (subject, body) = template(&m, &profile, &pool);
        assert!(format!("{subject} {body}").contains("BITS"), "{subject} {body}");
        let d = build(&m, &profile, &[UserFact { id: 1, fact_type: "school".into(), value: "BITS".into(), source: "cv".into() }], &pool, subject.clone(), body.clone(), "template");
        let (rows, urls) = cite_rows(&d.claims);
        assert!(!urls.is_empty());
        assert!(urls.iter().all(|u| pool.facts.iter().any(|f| &f.source_url == u) || pool.founders.iter().any(|f| &f.source_url == u) || pool.companies.iter().any(|c| &c.source_url == u)));
        assert!(rows.iter().any(|r| !r.cites.is_empty()));
        let (used, rare) = shared_used(&m, &subject, &body);
        assert_eq!(used, 1);
        let n = m.shared.iter().find(|s| s.value == "BITS").unwrap().n;
        assert_eq!(rare, usize::from(n <= RARE_MAX));
        let known: String = pool.facts.iter().map(|f| f.value.as_str()).chain(pool.companies.iter().map(|c| c.name.as_str())).collect::<Vec<_>>().join(" ");
        assert!(deliverability(&subject, &body, true, &known).is_empty(), "{:?}", deliverability(&subject, &body, true, &known));
    }

    #[test]
    fn lint_flags_empty_subject() {
        let l = deliverability("  ", "Hi", true, "");
        assert_eq!(l.len(), 1);
        assert!(l[0].contains("subject is empty") && l[0].contains("may"));
    }

    #[test]
    fn lint_flags_re_and_fwd_on_a_first_email_only() {
        assert!(deliverability("Re: Clueso", "Hi", true, "")[0].contains("\"Re:\""));
        assert!(deliverability("Fwd: Clueso", "Hi", true, "")[0].contains("\"Fwd:\""));
        assert!(deliverability("Re: Clueso", "Hi", false, "").is_empty(), "follow-ups reply on the thread");
        assert!(deliverability("Regarding Clueso", "Hi", true, "").is_empty());
    }

    #[test]
    fn lint_flags_long_all_caps_but_not_stored_acronyms() {
        let l = deliverability("HELLO there", "This is URGENT. I studied at BITS and IIT, worked at IBM.", true, "BITS IIT Madras");
        assert_eq!(l.len(), 1, "{l:?}");
        assert!(l[0].starts_with("HELLO, URGENT in capitals may"), "{l:?}");
        assert!(deliverability("Hi", "We use SaaS at IBM and YC.", true, "").is_empty());
    }

    #[test]
    fn lint_flags_more_than_one_exclamation() {
        assert_eq!(deliverability("Hi!!", "Body", true, "").len(), 1);
        assert_eq!(deliverability("Hi!", "Thanks!", true, "").len(), 1);
        assert!(deliverability("Hi", "Thanks!", true, "").is_empty());
    }

    #[test]
    fn lint_flags_more_than_two_links() {
        let body = "See https://a.example, (https://b.example) and www.c.example.";
        let l = deliverability("Hi", body, true, "");
        assert_eq!(l, vec!["The email has 3 links. More than 2 in a cold email may get it filtered as spam.".to_string()]);
        assert!(deliverability("Hi", "https://a.example https://b.example", true, "").is_empty());
    }

    #[test]
    fn whatsapp_link_has_no_number_and_encodes_the_draft() {
        let h = whatsapp_href("Fellow BITS alum", "Hi Ashutosh,\r\n\r\nA & B?");
        assert!(h.starts_with("https://wa.me/?text=Can%20you%20read"));
        assert!(h.contains("%0A%0ASubject%3A%20Fellow%20BITS%20alum%0A%0AHi%20Ashutosh%2C%0A%0AA%20%26%20B%3F"), "{h}");
        assert!(!h.contains(' ') && !h.contains('&') && !h.contains('\n'));
    }

    fn ss(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn align_identical_is_all_same() {
        let a = ss(&["A.", "B.", "C."]);
        assert_eq!(align(&a, &a), vec![Step::Same(0, 0), Step::Same(1, 1), Step::Same(2, 2)]);
        assert!(compare("A. B.\nC.", "A. B.\nC.").is_none());
    }

    #[test]
    fn align_insert_delete_and_replace() {
        let (a, b) = (ss(&["A.", "C."]), ss(&["A.", "B.", "C."]));
        assert_eq!(align(&a, &b), vec![Step::Same(0, 0), Step::Change(None, Some(1)), Step::Same(1, 2)]);
        assert_eq!(align(&b, &a), vec![Step::Same(0, 0), Step::Change(Some(1), None), Step::Same(2, 1)]);
        let (a, b) = (ss(&["A.", "B.", "C."]), ss(&["A.", "X.", "Y.", "C."]));
        assert_eq!(align(&a, &b), vec![Step::Same(0, 0), Step::Change(Some(1), Some(1)), Step::Change(None, Some(2)), Step::Same(2, 3)]);
        assert_eq!(align(&[], &ss(&["A."])), vec![Step::Change(None, Some(0))]);
    }

    #[test]
    fn align_reorder_keeps_the_longest_run_and_moves_the_rest() {
        let (a, b) = (ss(&["A.", "B.", "C."]), ss(&["C.", "A.", "B."]));
        assert_eq!(align(&a, &b), vec![Step::Change(None, Some(0)), Step::Same(0, 1), Step::Same(1, 2), Step::Change(Some(2), None)]);
    }

    #[test]
    fn pieces_match_the_fact_check_split_and_keep_line_breaks() {
        let body = "Hi Asha,\n\nWe both studied at BITS. Are you hiring?\nBest,\nRavi";
        let p = sentence_pieces(body);
        assert_eq!(p.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), sentences(body));
        assert_eq!(p.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), vec!["\n\n", " ", "\n", "\n", "\n"]);
        let c = check("S", body, &[]);
        assert_eq!(c.len() - 1, p.len(), "one fact-check row per body sentence, plus the subject");
    }

    #[test]
    fn mix_builds_the_chosen_text_and_keeps_paragraphs() {
        let old = "Hi Asha,\n\nI saw Coupl. I like it.\n\nBest,\nRavi";
        let new = "Hi Asha,\n\nI read about Coupl. I like it. Can we talk?\n\nBest,\nRavi";
        let (o, n, steps) = compare(old, new).unwrap();
        assert_eq!(mix(&o, &n, &steps, |_| false), new);
        assert_eq!(mix(&o, &n, &steps, |_| true), old);
        // Change 0 = the replaced sentence, change 1 = the added question.
        assert_eq!(mix(&o, &n, &steps, |k| k == 0), "Hi Asha,\n\nI saw Coupl. I like it. Can we talk?\n\nBest,\nRavi");
        assert_eq!(mix(&o, &n, &steps, |k| k == 1), "Hi Asha,\n\nI read about Coupl. I like it.\n\nBest,\nRavi");
        // A sentence put back sits on its old line, not in the rewrite's new paragraph.
        let (old, new) = ("Hi,\n\nWe both worked at IBM. I am writing about Coupl.\n\nBest,\nRavi", "Hi,\n\nWe both worked at IBM.\n\nBest,\nRavi");
        let (o, n, steps) = compare(old, new).unwrap();
        assert_eq!(mix(&o, &n, &steps, |_| true), old);
        assert_eq!(mix(&o, &n, &steps, |_| false), new);
    }

    #[test]
    fn mix_never_splits_words_the_sentence_split_cut() {
        // The split cuts "B.Tech", "3.5", "Node.js" and links; putting them back must not add spaces.
        let old = "Hi,\n\nI am a B.Tech student with 3.5 years in Node.js. See https://x.io/a.\n\nBest,\nRavi";
        let new = "Hi,\n\nI am a B.Tech student with 3.5 years in Node.js. I like Coupl.\n\nBest,\nRavi";
        let (o, n, steps) = compare(old, new).unwrap();
        assert_eq!(mix(&o, &n, &steps, |_| true), old);
        assert_eq!(mix(&o, &n, &steps, |_| false), new);
    }

    #[test]
    fn compare_refuses_bodies_too_long_to_align() {
        let long = "A. ".repeat(MAX_ALIGN + 1);
        assert!(compare(&long, "B.").is_none());
    }

    #[test]
    fn supported_sentences_pass() {
        let c = check("Ex-IBM Research, interested in Coupl", "Hi Kushagra,\n\nWe have both worked at IBM Research.\n\nBest,\nAsha Test", &allowed());
        assert!(c.iter().all(|c| c.supported), "{c:?}");
    }

    #[test]
    fn invented_names_and_numbers_are_flagged() {
        let c = check("Hello", "I loved your talk at Nasscom in 2024.", &allowed());
        let bad: Vec<_> = c.iter().filter(|c| !c.supported).collect();
        assert_eq!(bad.len(), 1);
        assert!(bad[0].unsupported.contains(&"Nasscom".to_string()));
        assert!(bad[0].unsupported.contains(&"2024".to_string()));
    }

    #[test]
    fn a_name_that_opens_a_sentence_is_checked_too() {
        let c = check("Hello", "Nasscom invited me to speak. Congratulations on the launch. Hope you are well.", &allowed());
        let bad: Vec<_> = c.iter().filter(|c| !c.supported).collect();
        assert_eq!(bad.len(), 1, "{c:?}");
        assert_eq!(bad[0].unsupported, vec!["Nasscom".to_string()]);
    }

    #[test]
    fn no_number_is_allowed_without_a_fact() {
        let c = check("Hello", "Could we talk for 15 minutes?", &allowed());
        assert!(c.iter().any(|c| c.unsupported.contains(&"15".to_string())), "{c:?}");
    }
}
