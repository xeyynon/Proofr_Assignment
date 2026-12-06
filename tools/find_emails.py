"""Founder email waterfall: published address -> pattern guess -> MX lookup -> SMTP RCPT check.

Nothing is ever sent. The SMTP check opens a connection, says EHLO, MAIL FROM:<>, asks RCPT TO
for each candidate (and one random address to detect catch-all domains), then QUITs.

Usage: python -I tools/find_emails.py [--no-smtp] [--limit N]
Writes data/emails.csv (keeps published rows, replaces pattern rows) and prints a results table.
Standard library only; MX records come from DNS-over-HTTPS (dns.google).
"""
import csv
import json
import random
import re
import smtplib
import socket
import string
import sys
import time
import unicodedata
import urllib.request
from datetime import date
from pathlib import Path
from urllib.parse import urlparse

DATA = Path(__file__).resolve().parent.parent / "data"
TODAY = date.today().isoformat()


def ascii_name(s: str) -> str:
    s = unicodedata.normalize("NFKD", s).encode("ascii", "ignore").decode()
    return re.sub(r"[^a-z ]", "", s.lower()).strip()


def candidates(full_name: str, domain: str) -> list[str]:
    parts = [p for p in ascii_name(full_name).split() if p]
    if not parts:
        return []
    first, last = parts[0], parts[-1] if len(parts) > 1 else ""
    pats = [f"{first}"]
    if last:
        pats += [f"{first}.{last}", f"{first}{last}", f"{first[0]}{last}", f"{first[0]}.{last}", f"{last}"]
    seen, out = set(), []
    for p in pats:
        if p not in seen:
            seen.add(p)
            out.append(f"{p}@{domain}")
    return out[:6]


def mx_lookup(domain: str) -> list[str] | None:
    """MX hosts by preference; [] when the domain has none; None when the lookup itself failed."""
    url = f"https://dns.google/resolve?name={domain}&type=MX"
    data = None
    for attempt in range(3):  # flaky networks: a failed lookup is not "no MX"
        try:
            with urllib.request.urlopen(url, timeout=10) as r:
                data = json.load(r)
            break
        except Exception:
            time.sleep(2 * (attempt + 1))
    if data is None:
        return None
    answers = [a["data"].split() for a in data.get("Answer", []) if a.get("type") == 15]
    answers.sort(key=lambda a: int(a[0]))
    return [a[1].rstrip(".") for a in answers if len(a) == 2]


def provider(mx: list[str]) -> str:
    j = " ".join(mx).lower()
    if "google" in j:
        return "google-workspace"
    if "outlook" in j or "microsoft" in j:
        return "microsoft-365"
    if "zoho" in j:
        return "zoho"
    return "other" if mx else "none"


def smtp_check(mx_host: str, addresses: list[str], domain: str) -> tuple[dict, str]:
    """Return ({address: 'valid'|'invalid'|'unknown'}, note). Catch-all makes every 'valid' 'risky'."""
    result = {a: "unknown" for a in addresses}
    probe = "".join(random.choices(string.ascii_lowercase, k=14)) + "@" + domain
    try:
        with smtplib.SMTP(mx_host, 25, timeout=15, local_hostname=socket.getfqdn() or "localhost") as s:
            s.ehlo_or_helo_if_needed()
            code, _ = s.mail("")
            if code != 250:
                return result, f"MAIL FROM refused ({code})"
            codes = {}
            for a in addresses + [probe]:
                code, msg = s.rcpt(a)
                codes[a] = (code, msg[:80])
                time.sleep(0.5)
    except Exception as e:
        return result, f"SMTP failed: {type(e).__name__}"
    catch_all = codes[probe][0] == 250
    note = "catch-all domain" if catch_all else ""
    for a in addresses:
        code, msg = codes[a]
        if code == 250:
            result[a] = "risky" if catch_all else "valid"
        elif 550 <= code <= 553:
            result[a] = "invalid"
        else:
            result[a] = "unknown"
            note = note or f"RCPT answered {code}: {msg.decode(errors='ignore') if isinstance(msg, bytes) else msg}"
    return result, note


def main() -> int:
    use_smtp = "--no-smtp" not in sys.argv
    limit = int(sys.argv[sys.argv.index("--limit") + 1]) if "--limit" in sys.argv else None
    companies = {r["company_id"]: r for r in csv.DictReader(open(DATA / "companies.csv", encoding="utf-8"))}
    founders = list(csv.DictReader(open(DATA / "founders.csv", encoding="utf-8")))
    old = list(csv.DictReader(open(DATA / "emails.csv", encoding="utf-8")))
    published = [r for r in old if r["method"] == "published"]
    published_by_founder = {r["founder_id"] for r in published}
    if limit:
        founders = founders[:limit]

    rows = list(published)
    stats = {"founders": len(founders), "published_personal": 0, "valid": 0, "risky": 0, "invalid_or_none": 0, "unknown": 0}
    notes = {}
    mx_cache: dict[str, list[str]] = {}
    for f in founders:
        if f["founder_id"] in published_by_founder:
            stats["published_personal"] += 1
            continue
        c = companies.get(f["company_id"])
        if not c or not c["website"]:
            stats["invalid_or_none"] += 1
            continue
        domain = urlparse(c["website"]).netloc.lower().removeprefix("www.")
        if domain not in mx_cache:
            mx_cache[domain] = mx_lookup(domain)
        mx = mx_cache[domain]
        cands = candidates(f["name"], domain)
        if mx is None:
            stats["unknown"] += 1
            notes[domain] = "MX lookup failed (network)"
            continue
        if not mx or not cands:
            stats["invalid_or_none"] += 1
            notes[domain] = "no MX record"
            continue
        status = {a: "unknown" for a in cands}
        if use_smtp:
            status, note = smtp_check(mx[0], cands, domain)
            if note:
                notes[domain] = note
            time.sleep(3)  # be gentle: one domain every few seconds
        best = next((a for a in cands if status[a] == "valid"), None) or next((a for a in cands if status[a] == "risky"), None)
        if best:
            stats[status[best]] += 1
            rows.append({"founder_id": f["founder_id"], "address": best, "method": "pattern", "evidence_url": "",
                         "mx_provider": provider(mx), "smtp_status": status[best], "checked_at": TODAY})
        elif all(v == "invalid" for v in status.values()):
            stats["invalid_or_none"] += 1
        else:
            stats["unknown"] += 1
            rows.append({"founder_id": f["founder_id"], "address": cands[0], "method": "pattern", "evidence_url": "",
                         "mx_provider": provider(mx), "smtp_status": "unknown", "checked_at": TODAY})
        print(f"{f['founder_id']}: {status.get(best, 'none') if best else 'no valid candidate'}")

    with open(DATA / "emails.csv", "w", newline="", encoding="utf-8") as fh:
        w = csv.DictWriter(fh, fieldnames=["founder_id", "address", "method", "evidence_url", "mx_provider", "smtp_status", "checked_at"])
        w.writeheader()
        w.writerows(rows)
    print("\n| Metric | Count |\n|---|---|")
    for k, v in stats.items():
        print(f"| {k} | {v} |")
    if notes:
        print("\nNotes by domain:")
        for d, n in sorted(notes.items()):
            print(f"  {d}: {n}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
