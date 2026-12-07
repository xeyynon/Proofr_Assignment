# Founder database

A small, hand-checked pool of Indian startups and their founders. Every fact carries the URL it came from and a short quote copied from that page, and `tools/check_provenance.py` re-fetches each page to confirm the quote is still there.

## Sources and rules
- **Discovery:** which startups exist, from the YC India directory (looked at by hand), funding news and the founder's own knowledge. Facts are **not** copied from YC pages, because YC's terms forbid copying or scraping site content.
- **Facts:** taken from the company's own website (About, Team, Careers, blog), the founder's own site, and press whose terms and robots.txt allow automated reading (Entrackr, CEO Vine). Inc42, YourStory, TechCrunch, Medium, CXOToday and Forbes block AI agents in robots.txt, so their rows were removed. robots.txt is checked before any page is fetched.
- **Never used:** LinkedIn (its user agreement bans scraping), GitHub commit emails (GitHub's policy bans using them for unsolicited email), paid databases (Crunchbase, Tracxn).

## Files
| File | One row per | Key columns |
|---|---|---|
| `companies.csv` | startup | `company_id`, `website`, `sector`, `stage`, `hq_city`, `careers_url`, `why_join` |
| `founders.csv` | founder | `founder_id`, `company_id`, `name`, `role` |
| `facts.csv` | fact about a company or founder | `entity_type` (company/founder), `entity_id`, `fact_type`, `value`, `quote`, `source_url` |
| `emails.csv` | email candidate | `address`, `method` (published/pattern), `mx_provider`, `smtp_status` (valid/risky/invalid/unknown) |

`fact_type` values: `school`, `past_company`, `city`, `hometown`, `skill`, `interest`, `sector`, `stage`, `founded_year`, `hiring`.

## Selection criteria ("startups I'd want to work at")
Active, 5 to 300 people · HQ in India (Lab0, RamAIn and Peoplebox were dropped for US HQs) · at least one founder named on a permitted page · preferably a hiring signal (a careers page or posts) and a technical or product-led team. Stages in the pool today: seed and Series A.
