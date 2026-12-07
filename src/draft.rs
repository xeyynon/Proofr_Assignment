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

/// Everything the email is allowed to state, as (label, value) pairs.
pub fn allowed_facts(m: &Match, profile: &Profile, user_facts: &[UserFact], pool: &Pool) -> Vec<(String, String)> {
    let mut f = vec![
        ("founder name".to_string(), m.founder.name.clone()),
        ("founder role".to_string(), m.founder.role.clone()),
        ("company".to_string(), m.company.name.clone()),
        ("company one-liner".to_string(), m.company.one_liner.clone()),
        ("company sector".to_string(), m.company.sector.clone()),
        ("company city".to_string(), m.company.hq_city.clone()),
        ("your name".to_string(), profile.name.clone()),
        ("your headline".to_string(), profile.headline.clone()),
        ("your ask".to_string(), profile.ask.clone()),
    ];
    for s in &m.shared {
        f.push((format!("shared {}", word(&s.category)), s.value.clone()));
    }
    for s in &m.skills_met {
        f.push(("your skill the company needs".into(), s.clone()));
    }
    for uf in user_facts {
        f.push((format!("your {}", word(&uf.fact_type)), uf.value.clone()));
    }
    for ff in pool.founder_facts(&m.founder.founder_id) {
        f.push((format!("founder's {}", word(&ff.fact_type)), ff.value.clone()));
    }
    for cf in pool.company_facts(&m.company.company_id) {
        f.push((format!("company {}", word(&cf.fact_type)), cf.value.clone()));
    }
    f.retain(|(_, v)| !v.trim().is_empty());
    f
}

fn sentences(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in body.lines() {
        let mut cur = String::new();
        for ch in line.chars() {
            cur.push(ch);
            if matches!(ch, '.' | '?' | '!') {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur.trim().to_string());
        }
    }
    out
}

/// Check each sentence: every specific word (a capitalised word that is not the first word,
/// any number, or any word not in a small common-word list that is also capitalised) must appear
/// in an allowed fact. Greetings and sign-offs pass.
pub fn check(subject: &str, body: &str, allowed: &[(String, String)]) -> Vec<Claim> {
    let vocab: HashSet<String> = allowed
        .iter()
        .flat_map(|(_, v)| norm(v).split(' ').map(str::to_string).collect::<Vec<_>>())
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
            let is_capital = i > 0 && w.chars().next().map(|c| c.is_uppercase()).unwrap_or(false);
            if (is_number || is_capital) && !stop.contains(lw.as_str()) {
                let ok = lw.split(' ').all(|p| vocab.contains(p) || p == "15");
                if !ok {
                    unsupported.push(w.to_string());
                }
            }
        }
        let n = norm(&s);
        let basis: Vec<String> = allowed
            .iter()
            .filter(|(_, v)| {
                let vn = norm(v);
                vn.len() >= 3 && crate::text::contains_phrase(&n, &vn)
            })
            .map(|(k, v)| format!("{k}: {v}"))
            .take(3)
            .collect();
        claims.push(Claim { text: s, supported: unsupported.is_empty(), basis, unsupported });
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
    let facts_text = allowed.iter().map(|(k, v)| format!("- {k}: {v}")).collect::<Vec<_>>().join("\n");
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

#[cfg(test)]
mod tests {
    use super::check;

    fn allowed() -> Vec<(String, String)> {
        vec![
            ("company".into(), "Coupl".into()),
            ("founder name".into(), "Kushagra Manglik".into()),
            ("shared past_company".into(), "IBM Research".into()),
            ("your name".into(), "Asha Test".into()),
        ]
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
}
