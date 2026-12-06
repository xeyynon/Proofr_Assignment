"""Re-fetch every source URL in data/*.csv and confirm each fact's quote is on the page.

Usage: python -I tools/check_provenance.py [data_dir]
Exit code 1 if any fact's quote is missing or its page cannot be read.
Standard library only. Fetches each URL once, politely (1 s apart per host).
"""
import csv
import html
import re
import sys
import time
import urllib.request
from pathlib import Path
from urllib.parse import urlparse

UA = "founder-outreach-research/0.1 (assignment; built with Claude)"


def normalise(text: str) -> str:
    text = html.unescape(text)
    text = re.sub(r"<script.*?</script>|<style.*?</style>", " ", text, flags=re.S | re.I)
    text = re.sub(r"<[^>]+>", " ", text)
    text = text.replace("’", "'").replace("‘", "'").replace(" ", " ")
    return re.sub(r"\s+", " ", text).strip().lower()


def fetch(url: str, last_hit: dict) -> str | None:
    host = urlparse(url).netloc
    wait = 1.0 - (time.time() - last_hit.get(host, 0))
    if wait > 0:
        time.sleep(wait)
    last_hit[host] = time.time()
    err = None
    for attempt in range(3):  # this network drops connections; retry before calling it a failure
        try:
            req = urllib.request.Request(url, headers={"User-Agent": UA})
            with urllib.request.urlopen(req, timeout=20) as r:
                return r.read().decode("utf-8", errors="replace")
        except Exception as e:  # report, don't crash the whole run
            err = e
            time.sleep(2 * (attempt + 1))
    print(f"  FETCH FAIL {url}: {err}")
    return None


def main() -> int:
    data = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).parent.parent / "data")
    facts = list(csv.DictReader(open(data / "facts.csv", encoding="utf-8")))
    pages: dict[str, str | None] = {}
    last_hit: dict[str, float] = {}
    ok = bad = unreachable = 0
    for i, f in enumerate(facts, start=2):
        url, quote = f["source_url"].strip(), f["quote"].strip()
        if not url or not quote:
            print(f"row {i}: missing source_url or quote ({f['entity_id']} {f['fact_type']})")
            bad += 1
            continue
        if url not in pages:
            raw = fetch(url, last_hit)
            pages[url] = normalise(raw) if raw is not None else None
        page = pages[url]
        if page is None:
            unreachable += 1
            print(f"row {i}: PAGE UNREACHABLE {f['entity_id']} {f['fact_type']} ({url})")
        elif normalise(quote) in page:
            ok += 1
        else:
            bad += 1
            print(f"row {i}: NOT FOUND {f['entity_id']} {f['fact_type']}={f['value']!r} in {url}")
    print(f"\n{ok} facts confirmed, {bad} quotes missing, {unreachable} on unreachable pages, {len(pages)} pages fetched")
    return 1 if bad or unreachable else 0


if __name__ == "__main__":
    sys.exit(main())
