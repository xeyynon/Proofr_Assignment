//! CV text -> facts. Rules first (always available), then the local model if it is up.

use crate::llm::Llm;
use crate::pool::Pool;
use crate::text::{canonical, category, contains_phrase, norm, SKILLS};
use serde_json::json;

#[derive(Debug, Clone)]
pub struct Extracted {
    pub fact_type: String,
    pub value: String,
}

pub struct Basics {
    pub name: String,
    pub email: String,
}

pub fn pdf_to_text(bytes: &[u8]) -> anyhow::Result<String> {
    Ok(pdf_extract::extract_text_from_mem(bytes)?)
}

pub fn basics(cv: &str) -> Basics {
    let name = cv
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && l.len() <= 40 && !l.contains('@') && !l.chars().any(|c| c.is_ascii_digit()))
        .unwrap_or("")
        .to_string();
    let email = cv
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '.' && c != '_' && c != '-' && c != '+'))
        .find(|w| {
            let parts: Vec<&str> = w.split('@').collect();
            parts.len() == 2 && !parts[0].is_empty() && parts[1].contains('.')
        })
        .unwrap_or("")
        .to_string();
    Basics { name, email }
}

/// Rule-based extraction. Looks for (1) every school, company, place and interest that
/// appears anywhere in the founder pool (so shared facts are never missed), (2) a fixed
/// skill list, (3) lines that look like a school name.
pub fn rules(cv: &str, pool: &Pool) -> Vec<Extracted> {
    let text = norm(cv);
    let mut out: Vec<Extracted> = Vec::new();
    let mut push = |t: &str, v: &str, out: &mut Vec<Extracted>| {
        let cat = category(t).unwrap_or(t);
        let key = canonical(cat, v);
        if !out.iter().any(|e| category(&e.fact_type).unwrap_or(&e.fact_type) == cat && canonical(cat, &e.value) == key) {
            out.push(Extracted { fact_type: t.to_string(), value: v.trim().to_string() });
        }
    };

    // (1) gazetteer from the pool, including school aliases
    for f in &pool.facts {
        if f.entity_type != "founder" {
            continue;
        }
        let Some(cat) = category(&f.fact_type) else { continue };
        if cat == "skill" {
            continue;
        }
        let canon = canonical(cat, &f.value);
        if canon.len() >= 3 && (contains_phrase(&text, &norm(&f.value)) || contains_phrase(&text, &canon)) {
            let t = if cat == "place" { "city" } else { f.fact_type.as_str() };
            push(t, &f.value, &mut out);
        }
    }
    for c in &pool.companies {
        let n = norm(&c.name);
        if n.len() >= 4 && contains_phrase(&text, &n) {
            // Mentioning a pool company in a CV usually means the user used or worked with it;
            // keep it as an interest the user can correct.
            push("interest", &c.name, &mut out);
        }
    }
    // (2) skills
    for s in SKILLS {
        if contains_phrase(&text, &norm(s)) {
            push("skill", s, &mut out);
        }
    }
    // (3) school-looking lines
    for line in cv.lines() {
        let l = line.trim();
        let ln = norm(l);
        let looks = ["university", "institute", "college", "iit", "nit", "bits", "iiit", "iim", "school of"]
            .iter()
            .any(|k| contains_phrase(&ln, k));
        if looks && l.len() <= 90 {
            let canon = canonical("school", l);
            let value = if canon != ln { title_case(&canon) } else { l.trim_matches(|c: char| c == ',' || c == '|').to_string() };
            push("school", &value, &mut out);
        }
    }
    out
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            if ["iit", "iim", "iiit", "nit", "bits", "iisc"].contains(&w) {
                w.to_uppercase()
            } else {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Local-model extraction into a fixed schema (ResumeFlow-style). Returns nothing on any failure.
pub async fn with_model(cv: &str, llm: &Llm) -> Vec<Extracted> {
    let schema = json!({
        "type": "object",
        "properties": {
            "schools": {"type": "array", "items": {"type": "string"}},
            "companies": {"type": "array", "items": {"type": "string"}},
            "skills": {"type": "array", "items": {"type": "string"}},
            "cities": {"type": "array", "items": {"type": "string"}},
            "interests": {"type": "array", "items": {"type": "string"}}
        },
        "required": ["schools", "companies", "skills", "cities", "interests"]
    });
    let cv_short: String = cv.chars().take(12_000).collect();
    let system = "You extract facts from a CV. Copy names exactly as written in the CV. \
        Only include items that appear in the text. schools: universities and colleges attended. \
        companies: employers and internships (not clients, not tools). skills: technical or professional skills, \
        at most 12, short. cities: cities the person lived, studied or worked in. interests: hobbies, sports, \
        causes, side projects. Return JSON only.";
    let Ok(v) = llm.json(system, &cv_short, schema).await else { return Vec::new() };
    let cvn = norm(cv);
    let mut out = Vec::new();
    for (key, t) in [("schools", "school"), ("companies", "past_company"), ("skills", "skill"), ("cities", "city"), ("interests", "interest")] {
        for item in v[key].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
            // Keep only items whose words actually occur in the CV (guards against invention).
            if !item.trim().is_empty() && item.len() <= 80 && contains_phrase(&cvn, &norm(item)) {
                out.push(Extracted { fact_type: t.into(), value: item.trim().into() });
            }
        }
    }
    out
}
