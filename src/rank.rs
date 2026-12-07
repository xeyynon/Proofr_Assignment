//! Two-sided ranking: A = you -> company fit, B = founder -> you fit, fused by harmonic mean.
//!
//! CG(u,f) = sum over shared facts k of w_type(k) * ln(N / n_k)   (rarity-weighted common ground)
//! B = 0.5 * skill_fit + 0.5 * (1 - exp(-CG / 2))
//! A = 0.3 sector + 0.2 stage + 0.2 city + 0.3 interest overlap
//! score = 2AB / (A + B)

use crate::pool::{Company, Founder, Pool};
use crate::store::{Profile, UserFact};
use crate::text::{canonical, category, contains_phrase, norm, weight};

#[derive(Debug, Clone)]
pub struct Shared {
    pub category: String,
    pub value: String,
    /// How many founders in the pool share this fact.
    pub n: usize,
    pub weight: f64,
    pub founder_fact_type: String,
    pub user_fact_type: String,
    pub source_url: String,
}

impl Shared {
    /// Reason phrase around the value, e.g. ("Worked at", "too").
    pub fn lead(&self) -> &'static str {
        match self.category.as_str() {
            "school" => "Studied at",
            "past_company" => "Worked at",
            "place" => "Both linked to",
            "interest" => "Also into",
            "skill" => "Also works with",
            _ => "Shares",
        }
    }
    pub fn tail(&self) -> &'static str {
        match self.category.as_str() {
            "school" | "past_company" => "too",
            _ => "",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Match {
    pub founder: Founder,
    pub company: Company,
    pub a: f64,
    pub b: f64,
    pub score: f64,
    pub cg: f64,
    pub shared: Vec<Shared>,
    pub skills_met: Vec<String>,
    pub fit_notes: Vec<String>,
}

impl Match {
    pub fn score_pct(&self) -> u32 {
        (self.score * 100.0).round() as u32
    }
    pub fn a_pct(&self) -> u32 {
        (self.a * 100.0).round() as u32
    }
    pub fn b_pct(&self) -> u32 {
        (self.b * 100.0).round() as u32
    }
    pub fn initials(&self) -> String {
        self.founder
            .name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase()
    }
}

fn list(s: &str) -> Vec<String> {
    s.split([',', ';', '\n'])
        .map(|x| norm(x))
        .filter(|x| !x.is_empty())
        .collect()
}

fn company_text(pool: &Pool, c: &Company) -> String {
    let mut t = format!("{} {} {} {}", c.name, c.one_liner, c.sector, c.why_join);
    for f in pool.company_facts(&c.company_id) {
        t.push(' ');
        t.push_str(&f.value);
    }
    norm(&t)
}

pub fn rank(pool: &Pool, profile: &Profile, facts: &[UserFact]) -> Vec<Match> {
    let n_total = pool.n_founders().max(1) as f64;
    let sectors = list(&profile.sectors);
    let stages = list(&profile.stages);
    let cities: Vec<String> = list(&profile.cities).iter().map(|c| canonical("place", c)).collect();
    let user_skills: Vec<String> = facts
        .iter()
        .filter(|f| f.fact_type == "skill")
        .map(|f| norm(&f.value))
        .collect();
    let user_interests: Vec<String> = facts
        .iter()
        .filter(|f| f.fact_type == "interest")
        .map(|f| norm(&f.value))
        .collect();
    let user_keys: Vec<(String, String, &UserFact)> = facts
        .iter()
        .filter_map(|f| category(&f.fact_type).map(|cat| (cat.to_string(), canonical(cat, &f.value), f)))
        .collect();

    let mut out = Vec::new();
    for founder in &pool.founders {
        let Some(company) = pool.company(&founder.company_id) else { continue };
        let ctext = company_text(pool, company);

        // --- B: founder -> you ---
        let mut shared = Vec::new();
        let mut cg = 0.0;
        for ff in pool.founder_facts(&founder.founder_id) {
            let Some(cat) = category(&ff.fact_type) else { continue };
            let key = canonical(cat, &ff.value);
            if let Some((_, _, uf)) = user_keys.iter().find(|(c, k, _)| c == cat && *k == key) {
                if shared.iter().any(|s: &Shared| s.category == cat && canonical(cat, &s.value) == key) {
                    continue;
                }
                let n = *pool.fact_counts.get(&(cat.to_string(), key.clone())).unwrap_or(&1);
                let w = weight(cat) * (n_total / n as f64).ln().max(0.0);
                cg += w;
                shared.push(Shared {
                    category: cat.to_string(),
                    value: ff.value.clone(),
                    n,
                    weight: w,
                    founder_fact_type: ff.fact_type.clone(),
                    user_fact_type: uf.fact_type.clone(),
                    source_url: ff.source_url.clone(),
                });
            }
        }
        shared.sort_by(|x, y| y.weight.partial_cmp(&x.weight).unwrap());
        let founder_skill_text = norm(
            &pool
                .founder_facts(&founder.founder_id)
                .filter(|f| f.fact_type == "skill")
                .map(|f| f.value.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        );
        let skills_met: Vec<String> = user_skills
            .iter()
            .filter(|s| contains_phrase(&ctext, s) || contains_phrase(&founder_skill_text, s))
            .cloned()
            .collect();
        let skill_fit = (skills_met.len() as f64 / 3.0).min(1.0);
        let cg_scaled = 1.0 - (-cg / 2.0).exp();
        let b = 0.5 * skill_fit + 0.5 * cg_scaled;

        // --- A: you -> company ---
        let mut fit_notes = Vec::new();
        let sector_n = norm(&company.sector);
        let sector = if sectors.is_empty() {
            0.5
        } else if let Some(hit) = sectors.iter().find(|s| contains_phrase(&sector_n, s) || contains_phrase(&ctext, s)) {
            // Say which of the user's words matched and where, not just "sector you picked" (audit F8).
            let place = if company.sector.is_empty() { "what they build".to_string() } else { company.sector.clone() };
            fit_notes.push(format!("Matches \"{hit}\" from your sectors: {place}"));
            1.0
        } else {
            0.0
        };
        let stage_n = norm(&company.stage);
        let stage = if stages.is_empty() || stage_n.is_empty() || stage_n == "unknown" {
            0.5
        } else if stages.iter().any(|s| stage_n.contains(s.as_str()) || s.contains(stage_n.as_str())) {
            fit_notes.push(format!("Stage you picked: {}", company.stage));
            1.0
        } else {
            0.0
        };
        let hq = canonical("place", &company.hq_city);
        let city = if cities.is_empty() {
            0.5
        } else if !hq.is_empty() && cities.iter().any(|c| contains_phrase(&hq, c) || contains_phrase(c, &hq)) {
            fit_notes.push(format!("In a city you picked: {}", company.hq_city));
            1.0
        } else if profile.remote {
            0.5
        } else {
            0.0
        };
        let interest_hits = user_interests.iter().filter(|i| contains_phrase(&ctext, i)).count()
            + skills_met.len();
        let interest = (interest_hits as f64 / 2.0).min(1.0);
        let a = 0.3 * sector + 0.2 * stage + 0.2 * city + 0.3 * interest;

        let score = if a + b > 0.0 { 2.0 * a * b / (a + b) } else { 0.0 };
        out.push(Match {
            founder: founder.clone(),
            company: company.clone(),
            a,
            b,
            score,
            cg,
            shared,
            skills_met,
            fit_notes,
        });
    }
    out.sort_by(|x, y| y.score.partial_cmp(&x.score).unwrap().then(x.founder.name.cmp(&y.founder.name)));
    out
}
