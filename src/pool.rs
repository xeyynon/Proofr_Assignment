//! The founder pool: companies, founders and sourced facts, loaded from data/*.csv.

use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct Company {
    pub company_id: String,
    pub name: String,
    pub website: String,
    #[serde(default)]
    pub one_liner: String,
    #[serde(default)]
    pub sector: String,
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub founded_year: String,
    #[serde(default)]
    pub hq_city: String,
    #[serde(default)]
    pub careers_url: String,
    #[serde(default)]
    pub hiring_evidence_url: String,
    #[serde(default)]
    pub why_join: String,
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub retrieved_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Founder {
    pub founder_id: String,
    pub company_id: String,
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub source_url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Fact {
    pub entity_type: String,
    pub entity_id: String,
    pub fact_type: String,
    pub value: String,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub source_url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EmailCandidate {
    pub founder_id: String,
    pub address: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub evidence_url: String,
    #[serde(default)]
    pub mx_provider: String,
    #[serde(default)]
    pub smtp_status: String,
}

#[derive(Debug, Default)]
pub struct Pool {
    pub companies: Vec<Company>,
    pub founders: Vec<Founder>,
    pub facts: Vec<Fact>,
    pub emails: Vec<EmailCandidate>,
    company_idx: HashMap<String, usize>,
    /// (category, normalised value) -> number of founders holding that fact
    pub fact_counts: HashMap<(String, String), usize>,
}

fn read_csv<T: for<'de> Deserialize<'de>>(path: &Path) -> anyhow::Result<Vec<T>> {
    let mut rdr = csv::Reader::from_path(path)?;
    let mut out = Vec::new();
    for row in rdr.deserialize() {
        match row {
            Ok(r) => out.push(r),
            Err(e) => eprintln!("skipping bad row in {}: {e}", path.display()),
        }
    }
    Ok(out)
}

impl Pool {
    pub fn load(dir: &Path) -> anyhow::Result<Pool> {
        let mut pool = Pool {
            companies: read_csv(&dir.join("companies.csv"))?,
            founders: read_csv(&dir.join("founders.csv"))?,
            facts: read_csv(&dir.join("facts.csv"))?,
            emails: read_csv(&dir.join("emails.csv")).unwrap_or_default(),
            ..Default::default()
        };
        pool.company_idx = pool
            .companies
            .iter()
            .enumerate()
            .map(|(i, c)| (c.company_id.clone(), i))
            .collect();
        // Founders whose company is missing are dropped, so every card has a company.
        let known = pool.company_idx.clone();
        pool.founders.retain(|f| known.contains_key(&f.company_id));
        let mut counts: HashMap<(String, String), usize> = HashMap::new();
        for f in &pool.founders {
            let mut seen = std::collections::HashSet::new();
            for fact in pool.founder_facts(&f.founder_id) {
                if let Some(cat) = crate::text::category(&fact.fact_type) {
                    let key = (cat.to_string(), crate::text::canonical(cat, &fact.value));
                    if seen.insert(key.clone()) {
                        *counts.entry(key).or_insert(0) += 1;
                    }
                }
            }
        }
        pool.fact_counts = counts;
        Ok(pool)
    }

    pub fn company(&self, id: &str) -> Option<&Company> {
        self.company_idx.get(id).map(|&i| &self.companies[i])
    }

    pub fn founder(&self, id: &str) -> Option<&Founder> {
        self.founders.iter().find(|f| f.founder_id == id)
    }

    pub fn founder_facts<'a>(&'a self, founder_id: &'a str) -> impl Iterator<Item = &'a Fact> + 'a {
        self.facts
            .iter()
            .filter(move |f| f.entity_type == "founder" && f.entity_id == founder_id)
    }

    pub fn company_facts<'a>(&'a self, company_id: &'a str) -> impl Iterator<Item = &'a Fact> + 'a {
        self.facts
            .iter()
            .filter(move |f| f.entity_type == "company" && f.entity_id == company_id)
    }

    pub fn best_email(&self, founder_id: &str) -> Option<&EmailCandidate> {
        let rank = |e: &EmailCandidate| match e.smtp_status.as_str() {
            "valid" => 0,
            "risky" => 1,
            "" | "unknown" => 2,
            _ => 3,
        };
        self.emails
            .iter()
            .filter(|e| e.founder_id == founder_id)
            .min_by_key(|e| (rank(e), if e.method == "published" { 0 } else { 1 }))
    }

    /// Latest collection date across companies, for the freshness line (UI-08).
    pub fn collected(&self) -> String {
        self.companies.iter().map(|c| c.retrieved_at.clone()).max().unwrap_or_default()
    }

    pub fn n_founders(&self) -> usize {
        self.founders.len()
    }
}
