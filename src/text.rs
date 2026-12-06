//! Text normalisation shared by extraction, ranking and the claim checker.

/// Lowercase, keep letters and digits, collapse everything else to single spaces.
pub fn norm(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    out.trim_end().to_string()
}

/// Fact types are grouped into the categories used for common ground.
/// Returns None for types that never count as common ground (role, stage...).
pub fn category(fact_type: &str) -> Option<&'static str> {
    match fact_type {
        "school" => Some("school"),
        "past_company" => Some("past_company"),
        "city" | "hometown" => Some("place"),
        "interest" => Some("interest"),
        "skill" => Some("skill"),
        _ => None,
    }
}

/// Weight per category (hand-set; see MD/decisions.md).
pub fn weight(cat: &str) -> f64 {
    match cat {
        "past_company" => 1.2,
        "school" => 1.0,
        "place" => 0.8,
        "interest" => 0.6,
        "skill" => 0.4,
        _ => 0.0,
    }
}

const SCHOOL_ALIASES: &[(&str, &str)] = &[
    ("iitb", "iit bombay"),
    ("iit b", "iit bombay"),
    ("indian institute of technology bombay", "iit bombay"),
    ("iitd", "iit delhi"),
    ("indian institute of technology delhi", "iit delhi"),
    ("iitm", "iit madras"),
    ("indian institute of technology madras", "iit madras"),
    ("iitk", "iit kanpur"),
    ("indian institute of technology kanpur", "iit kanpur"),
    ("iitkgp", "iit kharagpur"),
    ("iit kgp", "iit kharagpur"),
    ("indian institute of technology kharagpur", "iit kharagpur"),
    ("iitr", "iit roorkee"),
    ("indian institute of technology roorkee", "iit roorkee"),
    ("iitg", "iit guwahati"),
    ("indian institute of technology guwahati", "iit guwahati"),
    ("iith", "iit hyderabad"),
    ("indian institute of technology hyderabad", "iit hyderabad"),
    ("bits", "bits pilani"),
    ("birla institute of technology and science", "bits pilani"),
    ("birla institute of technology and science pilani", "bits pilani"),
    ("iima", "iim ahmedabad"),
    ("indian institute of management ahmedabad", "iim ahmedabad"),
    ("iimb", "iim bangalore"),
    ("indian institute of management bangalore", "iim bangalore"),
    ("iimc", "iim calcutta"),
    ("indian institute of management calcutta", "iim calcutta"),
    ("iiit h", "iiit hyderabad"),
    ("iiith", "iiit hyderabad"),
    ("international institute of information technology hyderabad", "iiit hyderabad"),
    ("iisc", "iisc bangalore"),
    ("indian institute of science", "iisc bangalore"),
    ("nitk", "nit surathkal"),
    ("nit karnataka", "nit surathkal"),
    ("dtu", "delhi technological university"),
    ("dce", "delhi technological university"),
    ("delhi college of engineering", "delhi technological university"),
];

const PLACE_ALIASES: &[(&str, &str)] = &[
    ("bengaluru", "bangalore"),
    ("bombay", "mumbai"),
    ("gurgaon", "gurugram"),
    ("new delhi", "delhi"),
    ("madras", "chennai"),
    ("calcutta", "kolkata"),
];

/// Canonical form of a value within a category, so "IIT-B" and "IIT Bombay" match.
pub fn canonical(cat: &str, value: &str) -> String {
    let n = norm(value);
    let table: &[(&str, &str)] = match cat {
        "school" => SCHOOL_ALIASES,
        "place" => PLACE_ALIASES,
        _ => &[],
    };
    for (alias, canon) in table {
        if n == *alias {
            return canon.to_string();
        }
    }
    if cat == "school" {
        // "IIT Bombay, Mumbai" or "B.Tech, IIT Bombay" -> look for a known canonical inside.
        for (_, canon) in table {
            if contains_phrase(&n, canon) {
                return canon.to_string();
            }
        }
        for (alias, canon) in table {
            if alias.len() > 6 && contains_phrase(&n, alias) {
                return canon.to_string();
            }
        }
    }
    n
}

/// Whole-word phrase containment on normalised text.
pub fn contains_phrase(haystack_norm: &str, needle_norm: &str) -> bool {
    if needle_norm.is_empty() {
        return false;
    }
    let h = format!(" {haystack_norm} ");
    let n = format!(" {needle_norm} ");
    h.contains(&n)
}

/// Skills the rule-based extractor looks for. Kept short and common on purpose.
pub const SKILLS: &[&str] = &[
    "rust", "python", "go", "golang", "java", "kotlin", "swift", "c++", "typescript", "javascript",
    "react", "next js", "node js", "flutter", "android", "ios", "django", "fastapi", "sql",
    "postgres", "postgresql", "mongodb", "redis", "kafka", "spark", "aws", "gcp", "azure",
    "docker", "kubernetes", "terraform", "linux", "machine learning", "deep learning", "nlp",
    "computer vision", "llm", "llms", "pytorch", "tensorflow", "data science", "data engineering",
    "analytics", "statistics", "figma", "ui design", "ux design", "product design",
    "product management", "growth", "marketing", "seo", "sales", "operations", "finance",
    "fintech", "payments", "blockchain", "solidity", "embedded", "robotics", "devops",
    "security", "backend", "frontend", "full stack", "distributed systems", "speech", "voice ai",
    "generative ai", "rag", "agents", "edtech", "healthtech", "legal tech", "saas", "b2b",
];

/// Words that carry no claim when the checker looks for unsupported specifics.
pub const STOPWORDS: &[&str] = &[
    "i", "im", "i'm", "hi", "hello", "dear", "best", "thanks", "thank", "regards", "cheers",
    "we", "you", "your", "my", "our", "the", "a", "an", "and", "or", "but", "at", "in", "on",
    "of", "to", "for", "with", "from", "by", "as", "is", "are", "was", "were", "be", "been",
    "it", "its", "this", "that", "these", "those", "would", "could", "can", "will", "if",
    "also", "both", "like", "love", "loved", "really", "very", "so", "just", "about", "how",
    "what", "when", "where", "who", "why", "which", "there", "here", "open", "quick", "call",
    "minute", "minutes", "chat", "team", "role", "roles", "work", "working", "worked", "building",
    "build", "built", "follow", "following", "followed", "interested", "interest", "excited",
    "admire", "keen", "happy", "glad", "looking", "forward", "hear", "time", "share", "shared",
    "common", "thread", "roots", "based", "studied", "alum", "fellow", "ex", "monday", "tuesday",
    "wednesday", "thursday", "friday", "saturday", "sunday", "linkedin", "cv", "resume",
    "attached", "internship", "intern", "full", "joining", "join", "help", "relevant", "looks",
    "seems", "think", "believe", "may", "might", "let", "me", "know", "no", "yes", "not",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn school_aliases_meet() {
        assert_eq!(canonical("school", "IIT-B"), "iit bombay");
        assert_eq!(canonical("school", "Indian Institute of Technology Kanpur"), "iit kanpur");
        assert_eq!(canonical("school", "B.Tech, IIT Madras"), "iit madras");
        assert_eq!(canonical("place", "Bengaluru"), "bangalore");
    }

    #[test]
    fn phrases_match_whole_words_only() {
        assert!(contains_phrase("worked at ibm research", "ibm research"));
        assert!(!contains_phrase("rustic furniture", "rust"));
    }
}
