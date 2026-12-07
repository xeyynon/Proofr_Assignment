<img src="static/favicon.svg" width="56" alt="Sanjog logo: the syllable सं">

# Sanjog

*Sanjog (संजोग): a fortunate coincidence.* Shared things that feel like a rare coincidence are what make a cold email land, and that is what this tool ranks on.

A cold-email tool for reaching founders of Indian startups, built for the Proofr founding-engineer assignment (reference product: [Mapped](https://mpped.com)).

**Live demo: https://sanjog.onrender.com** (choose "Continue with a demo account"; the free server can take about a minute to wake). The version submitted to Proofr is tagged [`submission-2026-12-07`](https://github.com/xeyynon/Proofr_Assignment/tree/submission-2026-12-07); later commits are improvements made after submitting.

You add your CV and answer three questions. The tool ranks founders by what you have in common and how well their company fits you. It then drafts a short email that may only state facts it has a source for, and a checker flags any sentence it cannot back. You edit, send a test to yourself, and track what happens next. **It never emails a founder**: in demo mode the server rewrites every recipient to your own address.

![Sanjog in 17 seconds: founders ranked, the score explained, a sourced draft, an invented sentence flagged by the fact check, and the tracking board](docs/demo.gif)

| Ranked founders, with a profile open | Review: the email and its fact check |
|---|---|
| ![Ranked founders with a profile open](docs/screenshots/people.png) | ![Review screen with fact check](docs/screenshots/review.png) |

Screenshots use a synthetic test profile ("Asha Test") against the real founder pool.

## Run it

Needs Docker with Compose v2 (Docker Desktop is fine). The first build downloads the Rust image and compiles for a few minutes; the optional model download is a few GB.

```bash
git clone https://github.com/xeyynon/Proofr_Assignment.git
cd Proofr_Assignment
cp .env.example .env        # optional: Google sign-in or an SMTP app password for real test sends
docker compose up --build   # http://localhost:8080
```

The app works at once in **template mode** (no model). The `model-pull` service downloads Qwen3.5 4B (about 3.4 GB) into the `ollama` container in the background; reading CVs and rewriting drafts with the model switch on when it is ready. No API keys are needed to run it.

The app listens on this computer only (`127.0.0.1:8080`): open it as `http://localhost:8080`, since other host names and LAN addresses get a 403. It has no login, so it also refuses form posts that come from any other website.

## Public demo (hosted)

`render.yaml` deploys the demo on Render's free plan with `PUBLIC_DEMO=true`. Visitors **sign in with Google** (name and email only, never Gmail or Calendar) or **continue with a demo account** that starts on the synthetic "Asha Test" profile. Each visitor gets a **private space** (an in-memory database) that is deleted when the server restarts or sleeps, and a free demo pass, so every feature is on. Gmail, SMTP and the model are off there (template mode), and nothing is ever emailed. For your own Gmail and the local model, run it on your computer as above. Note: a blueprint added from a public repo URL does not auto-deploy on push; use Render's "Manual Deploy".

## Connect Gmail and Google Calendar (optional)

With Google connected, test emails go out through your own Gmail, and "Schedule a call" puts an event with a Google Meet link on your calendar. Sanjog asks Google for two things only, sending email and adding calendar events. It never reads your inbox. Without Google, sending uses SMTP or your mail app, and a call can still be added from an `.ics` file or a Google Calendar link.

Google needs the person running Sanjog to register it once. This takes about 10 minutes in the [Google Cloud console](https://console.cloud.google.com/):

1. **Create a project**, for example `sanjog-demo`.
2. **Enable two APIs:** APIs & Services → Library → **Gmail API** → Enable, then **Google Calendar API** → Enable.
3. **Set up the consent screen:** Google Auth Platform → Get started. Give an app name (Sanjog) and your support email. Choose **External**, add a contact email, accept the policy and create.
4. **Add yourself as a test user:** Audience → Test users → Add users → your Gmail address → Save. While the app is in Testing, only listed test users can connect.
5. **Create the OAuth client:** Clients → Create client → Application type **Web application**. Under *Authorised redirect URIs*, add:
   ```
   http://localhost:8080/oauth/google/callback
   ```
6. **Copy the keys into `.env`.** Paste the Client ID and Client secret with no quotes around them:
   ```
   GOOGLE_CLIENT_ID=1234-abc.apps.googleusercontent.com
   GOOGLE_CLIENT_SECRET=GOCSPX-...
   GOOGLE_REDIRECT_URI=http://localhost:8080/oauth/google/callback
   ```
   `.env` is gitignored. If you click "Download JSON", the file is ignored too (`client_secret*.json`), but keep it out of the project folder anyway.
7. **Restart:** `docker compose up --build --force-recreate app`. For development, use `bash scripts/dev.sh`.
8. **Connect:** open Settings → **Connect Google** and pick the test-user account. Google warns "Google hasn't verified this app"; that is expected in Testing, so click **Continue**. Tick **both** boxes (send email, calendar events), then Continue. Settings then shows "Connected as …". If a box was left unticked, it says which one.

Then:
- In demo mode, a test send through Gmail goes only to the connected Gmail address.
- **Disconnect Google** in Settings revokes the grant at Google and deletes the tokens. **Delete my data** does the same.
- If you run Sanjog on another port, change the redirect URI in both places (Google Cloud and `.env`).

## How it works

| Step | What happens |
|---|---|
| 1. Background | PDF or pasted text → text → facts. Rules match every school, company, place and interest in the founder pool, plus a skill list; the local model adds more when it is running and is kept only if its words appear in the CV. You correct the facts on screen. |
| 2. People | Every founder gets two scores: **A**, how well the company fits you (sector, stage, city, interests), and **B**, the founder's reason to care (skills their company needs plus **rarity-weighted common ground**, `Σ w_type · ln(N / n_k)`). The final score is the harmonic mean `2AB / (A + B)`, so both must be high. |
| 3. Profile | Founder background, company card and email status. Every fact carries a numbered footnote to the page it came from. **How the score is worked out** lists each shared item with its weight, how many founders share it and its contribution, step by step down to the score. |
| 4. Review and send | The draft is built only from stored facts. The checker splits it into sentences and flags any name or number that no fact supports, and a flagged draft cannot be sent until you edit it or confirm it. The model can rewrite a draft, but a rewrite that fails the check falls back to the template. |
| 5. Track | A kanban board: Drafted → Sent → Replied → Call booked → Closed. Drag a card, or use its "Move to" control with the keyboard. Each founder has a timeline of what happened and when the follow-up is due. A table view and CSV export are one click away. |

**Beyond Mapped**
- **Sources on every claim:** each backed sentence in the fact check carries numbered citations to the page it came from, with a Sources list. Clicking a claim highlights its sentence in the letter.
- **Before you send:** reminders for an unfilled name, a repeat send, a co-founder already contacted, and things that may trip spam filters (a fake "Re:", ALL CAPS, "!!", many links). A depth line counts the rare and common shared facts the draft uses. Counts only: no made-up reply score.
- **Draft versions:** every saved, generated or rewritten text is kept; restore any one and the fact check runs again.
- **Keyboard first:** j/k/o/x on People, Ctrl+Enter to save, Ctrl+Shift+Enter to send a test, "?" for the shortcuts, Ctrl+K for the command palette.
- **Ask a friend:** share the draft on WhatsApp with someone you pick before sending.
- **Why now:** each founder shows a sourced reason to write today (hiring, a recent round, an open-roles page), and drafts use it. You can filter to only those founders.
- **Follow-ups:** marking an email Sent sets a follow-up 7 days later. Due ones rise to the top of Track, and "Draft follow-up" writes a short fact-checked nudge (needs a pass; in this demo a pass starts free from Plans).
- **Call prep sheet:** a printable page per founder with what you share, why now, their background, your one-line pitch, questions built from their facts, and sources (needs a pass, as above).
- **CV attached:** your uploaded CV goes with each test send, with a per-draft "Don't attach" switch. The screen says plainly when a mail-app link can't carry the file.
- **Gmail and Google Calendar:** send through your own Gmail and book a call as a calendar event with a Meet link (see *Connect Gmail and Google Calendar* above). The founder is never invited in demo mode.
- **Settings and Ctrl+K:** a Settings page shows how the app is set up (never the SMTP password). A command palette (Ctrl+K) jumps to any step or founder.
- **Priced for India:** Free gives 10 drafts a month, forever. A Week pass (₹79) or Month pass (₹199) unlocks everything and never renews by itself. Students pay half (₹39 / ₹99), invites earn both people 5 drafts, and prices include GST. Checkout is UPI-first; in this demo no payment is connected, and the pass starts locally.

## The database

`data/` holds the founder pool as CSV: **15 Indian startups, 32 founders, 96 facts**, each with a source URL and an exact quote (all 96 re-confirmed against the live pages on 6 Dec 2026). `python -I tools/check_provenance.py` re-fetches each page and confirms the quote is still there. Startups were found through the YC India directory and press, but facts come only from sites whose terms and robots.txt allow it (details in `data/README.md`).

**Founder emails:** published address → pattern guess (first@, first.last@ …) → MX lookup → SMTP `RCPT` check (nothing is sent) → catch-all probe. See `tools/find_emails.py`. On the 32 founders (6 Dec 2026): 1 personal address published, 5 pattern guesses confirmed Valid, 23 Risky (the domain also accepts a random address), 3 Unknown. Guessed addresses are masked in this public repo (`k***@coupl.money`).

## Stack

Rust (axum 0.8, Askama, rusqlite with bundled SQLite, lettre, reqwest) · Gmail and Google Calendar APIs over OAuth 2.0, optional · htmx 2.0.11, vendored · plain CSS with light and dark tokens · Ollama + Qwen3.5 4B, optional. One binary in an image of about 150 MB, ₹0 to run locally.

## Development

```bash
bash scripts/dev.sh        # build in a rust:1-bookworm container and run on :8080 (uses host Ollama)
bash scripts/dev.sh test   # unit tests
```

## Known limits

- The pool is small and hand-checked, and dated to the week it was built.
- Ranking weights are hand-set; there is no reply data to learn them from yet.
- Replies are not read from your inbox: Sanjog asks Google only to send, so you set the stage yourself.
- Google sign-in on the hosted demo asks only for name and email. Connecting Gmail and Calendar (local copy) uses sensitive scopes, so Google shows an "unverified app" warning until the app is verified.
- The hosted demo has no model, so "Rewrite with model" works only on a local copy.
- On a laptop CPU the model takes tens of seconds per draft.
