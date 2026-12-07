// Small behaviours only: theme choice, drawer focus, busy buttons. No framework.
(function () {
  var KEY = "fo:theme:v1";

  function applyTheme(v) {
    var root = document.documentElement;
    if (v === "light" || v === "dark") root.setAttribute("data-theme", v);
    else root.removeAttribute("data-theme");
    syncThemeColor(v);
  }

  // The browser's own bar follows a chosen theme, not only the system one (audit F33).
  var themeDefaults = null;
  function syncThemeColor(v) {
    var metas = document.querySelectorAll('meta[name="theme-color"]');
    if (!themeDefaults) themeDefaults = Array.prototype.map.call(metas, function (m) { return m.content; });
    var forced = v === "light" || v === "dark";
    var c = forced ? getComputedStyle(document.documentElement).getPropertyValue("--surface-card").trim() : "";
    metas.forEach(function (m, i) { m.content = forced && c ? c : themeDefaults[i]; });
  }
  document.addEventListener("DOMContentLoaded", function () {
    try { syncThemeColor(localStorage.getItem(KEY) || "auto"); } catch (e) {}
  });

  // Founders ticked on People, including ones a filter hides right now (audit F20).
  function tickedCount() {
    var vals = {};
    document.querySelectorAll('#bulk-form input[name=f]:checked').forEach(function (c) { vals[c.value] = 1; });
    getTicks().forEach(function (v) {
      if (!document.querySelector('#bulk-form input[name=f][value="' + v.replace(/"/g, '') + '"]')) vals[v] = 1;
    });
    return Object.keys(vals).length;
  }

  // Left rail: collapse to step numbers only, remembered per browser.
  var NAV = "fo:nav:v1";
  function syncToggle(btn) {
    var rail = document.documentElement.getAttribute("data-nav") === "rail";
    btn.setAttribute("aria-expanded", rail ? "false" : "true");
    var label = rail ? "Show the menu" : "Hide the menu";
    btn.setAttribute("aria-label", label);
    btn.setAttribute("title", label);
  }

  document.addEventListener("DOMContentLoaded", function () {
    var tog = document.getElementById("side-toggle");
    if (tog) {
      syncToggle(tog);
      tog.addEventListener("click", function () {
        var root = document.documentElement;
        var rail = root.getAttribute("data-nav") === "rail";
        if (rail) root.removeAttribute("data-nav"); else root.setAttribute("data-nav", "rail");
        try { localStorage.setItem(NAV, rail ? "open" : "rail"); } catch (e) {}
        syncToggle(tog);
      });
    }
    var sel = document.getElementById("theme");
    if (sel) {
      try { sel.value = localStorage.getItem(KEY) || "auto"; } catch (e) {}
      sel.addEventListener("change", function () {
        try { localStorage.setItem(KEY, sel.value); } catch (e) {}
        applyTheme(sel.value);
      });
    }
  });

  // Top-bar menu (plan, demo mode, model, theme): a disclosure. Esc closes it and returns focus
  // to the button; a click outside closes it.
  function menuParts() { return { btn: document.getElementById("menu-btn"), box: document.getElementById("app-menu") }; }
  function setMenu(open) {
    var m = menuParts();
    if (!m.btn || !m.box) return;
    m.box.hidden = !open;
    m.btn.setAttribute("aria-expanded", open ? "true" : "false");
  }
  document.addEventListener("click", function (e) {
    var m = menuParts();
    if (!m.btn) return;
    if (m.btn.contains(e.target)) { setMenu(m.box.hidden); return; }
    if (!m.box.hidden && !m.box.contains(e.target)) setMenu(false);
  });
  document.addEventListener("keydown", function (e) {
    var m = menuParts();
    if (e.key === "Escape" && m.box && !m.box.hidden) {
      e.preventDefault();
      e.stopImmediatePropagation();
      setMenu(false);
      m.btn.focus();
    }
  }, true);

  // Drawer: remember the row that opened it, focus the heading, Esc or Close returns focus.
  var opener = null;
  document.addEventListener("click", function (e) {
    var row = e.target.closest && e.target.closest(".person-main");
    if (row) {
      opener = row;
      document.querySelectorAll(".person.is-open").forEach(function (p) { p.classList.remove("is-open"); });
      row.closest(".person").classList.add("is-open");
    }
    var close = e.target.closest && e.target.closest("[data-close-drawer]");
    if (close) closeDrawer();
  });

  function closeDrawer(fromHistoryNav) {
    var host = document.getElementById("drawer");
    if (!host || !host.firstElementChild) return;
    host.innerHTML = "";
    if (!fromHistoryNav) dropOpenParam();
    document.querySelectorAll(".person.is-open").forEach(function (p) { p.classList.remove("is-open"); });
    if (opener && document.body.contains(opener)) opener.focus();
  }

  document.addEventListener("keydown", function (e) {
    if (e.key === "Escape" && !e.repeat && document.querySelector("#drawer .drawer")) {
      e.preventDefault();
      closeDrawer();
    }
  });

  document.addEventListener("htmx:afterSwap", function (e) {
    if (e.detail.target && e.detail.target.id === "drawer") {
      var h = e.detail.target.querySelector("h2");
      if (h) h.focus();
    }
  });

  // Reading a CV also saves the About-you answers typed so far (audit F2): copy them into the CV form.
  document.addEventListener("submit", function (e) {
    var cv = e.target;
    if (!cv || cv.id !== "cv-form") return;
    var prof = document.getElementById("profile-form");
    if (!prof) return;
    cv.querySelectorAll("input[data-copied]").forEach(function (n) { n.remove(); });
    Array.prototype.forEach.call(prof.elements, function (el) {
      if (!el.name || (el.type === "checkbox" && !el.checked)) return;
      var h = document.createElement("input");
      h.type = "hidden"; h.name = el.name; h.value = el.value; h.setAttribute("data-copied", "");
      cv.appendChild(h);
    });
  }, true);

  // Removing a fact that came from an answer also clears it from the open form (audit F17),
  // matching what the server does, so "Save answers" does not bring it back.
  document.addEventListener("click", function (e) {
    var x = e.target.closest && e.target.closest("button[data-answer]");
    if (!x) return;
    var prof = document.getElementById("profile-form");
    if (!prof) return;
    var val = (x.getAttribute("data-value") || "").trim().toLowerCase();
    if (x.getAttribute("data-answer") === "hometown") {
      var h = prof.elements.hometown;
      if (h && h.value.trim().toLowerCase() === val) h.value = "";
    }
    ["time_on", "other"].forEach(function (n) {
      var f = prof.elements[n];
      if (!f) return;
      f.value = f.value.split(/[,;\n]/).map(function (s) { return s.trim(); })
        .filter(function (s) { return s && s.toLowerCase() !== val; }).join(", ");
    });
  });

  // Fact list: say what changed in one short status line instead of re-reading the whole list,
  // and keep focus in the list after a removal (audit F23, F10).
  var factMsg = "", factIndex = -1;
  document.addEventListener("htmx:beforeRequest", function (e) {
    var el = e.detail.elt;
    if (el.matches && el.matches("#chips button.x")) {
      factMsg = "Removed " + (el.getAttribute("aria-label") || "").replace(/^Remove /, "");
      factIndex = Array.prototype.indexOf.call(document.querySelectorAll("#chips button.x"), el);
    } else if (el.matches && el.matches("form.add-fact")) {
      var v = el.querySelector("input[name=value]");
      factMsg = v && v.value.trim() ? "Added " + v.value.trim() : "";
      factIndex = -1;
    }
  });
  document.addEventListener("htmx:afterSwap", function (e) {
    if (!e.detail.target || e.detail.target.id !== "chips" || !factMsg) return;
    var s = document.getElementById("fact-status");
    if (s) s.textContent = factMsg;
    if (factIndex >= 0) {
      var xs = document.querySelectorAll("#chips button.x");
      var next = xs[Math.min(factIndex, xs.length - 1)] || document.querySelector(".add-fact input[name=value]");
      if (next) next.focus();
    }
    factMsg = ""; factIndex = -1;
  });

  // Errors from htmx calls show in one alert region instead of vanishing (audit F12).
  document.addEventListener("htmx:responseError", function (e) {
    var box = document.getElementById("alerts");
    if (!box) return;
    var doc = new DOMParser().parseFromString(e.detail.xhr.responseText || "", "text/html");
    var text = (doc.body.textContent || "").trim() || "Something went wrong on the server. Try again.";
    box.innerHTML = '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2l6.5 11.5h-13z M8 6.5v3.2 M8 11.6v.1"/></svg><span></span>';
    box.lastChild.textContent = text;
    box.classList.add("show");
  });
  document.addEventListener("htmx:beforeRequest", function () {
    var box = document.getElementById("alerts");
    if (box) { box.textContent = ""; box.classList.remove("show"); }
  });

  // Focus never falls to <body> after a swap (audit F10): return to the same control, else to the new status line.
  var lastFocus = null;
  document.addEventListener("htmx:beforeRequest", function () {
    var a = document.activeElement;
    lastFocus = a && a !== document.body ? { id: a.id, name: a.name, text: (a.textContent || "").trim() } : null;
  });
  document.addEventListener("htmx:afterSettle", function (e) {
    if (document.activeElement && document.activeElement !== document.body) return;
    var t = e.detail.target && document.body.contains(e.detail.target) ? e.detail.target : document.getElementById(e.detail.target && e.detail.target.id) || document;
    var next = null;
    if (lastFocus && lastFocus.id) next = document.getElementById(lastFocus.id);
    if (!next && lastFocus && lastFocus.name) next = t.querySelector('[name="' + lastFocus.name + '"]');
    // Same control by its label, allowing for "Save" -> "Saved" (a swapped Track row lost focus, audit F10).
    if (!next && lastFocus && lastFocus.text && t.querySelectorAll) {
      next = Array.prototype.find.call(t.querySelectorAll("button, a"), function (b) {
        var x = (b.textContent || "").trim();
        return x && (x.indexOf(lastFocus.text) === 0 || lastFocus.text.indexOf(x) === 0);
      }) || null;
    }
    if (!next) next = t.querySelector(".notice[role=status], .verdict, h2, h3");
    if (next) {
      if (!next.matches("a, button, input, select, textarea, [tabindex]")) next.setAttribute("tabindex", "-1");
      next.focus({ preventScroll: false });
    }
  });

  // Bulk draft: the main action only once something is ticked (audit F14).
  function syncBulk() {
    var btn = document.getElementById("bulk-btn");
    if (!btn) return;
    var n = tickedCount();
    var drawerOpen = !!document.querySelector("#drawer .drawer");
    btn.classList.toggle("primary", n > 0 && !drawerOpen);
    btn.textContent = n > 0 ? "Draft " + n + " email" + (n === 1 ? "" : "s") : "Draft emails for selected";
    var hint = document.getElementById("bulk-hint");
    if (hint) hint.textContent = n > 0 ? n + " selected. Drafts are built from facts only." : "Tick founders to draft one email each. Drafts are built from facts only.";
  }
  document.addEventListener("change", function (e) { if (e.target.name === "f") syncBulk(); });
  document.addEventListener("htmx:afterSwap", syncBulk);
  document.addEventListener("click", function () { setTimeout(syncBulk, 0); });
  document.addEventListener("submit", function (e) {
    if (e.target.id === "bulk-form" && tickedCount() === 0) {
      e.preventDefault();
      var hint = document.getElementById("bulk-hint");
      if (hint) { hint.textContent = "Tick at least one founder first."; hint.setAttribute("role", "status"); }
    }
  });
  document.addEventListener("DOMContentLoaded", syncBulk);

  // Track: a row's button says "Saved" only until the row changes again (audit F11).
  document.addEventListener("input", function (e) {
    var row = e.target.closest && e.target.closest("tr[id^=row-]");
    if (!row) return;
    var b = row.querySelector("form[hx-post] button");
    if (b && b.textContent.trim() === "Saved") b.textContent = "Save";
  });

  // People: ticks survive Filter and the why-now box (audit F20). Kept in sessionStorage until
  // drafting; ticked founders hidden by a filter still go with the bulk form.
  var TICKS = "fo:ticks:v1";
  function getTicks() { try { return JSON.parse(sessionStorage.getItem(TICKS) || "[]"); } catch (e) { return []; } }
  function setTicks(a) { try { sessionStorage.setItem(TICKS, JSON.stringify(a)); } catch (e) {} }
  document.addEventListener("DOMContentLoaded", function () {
    var form = document.getElementById("bulk-form");
    if (!form) return;
    var t = getTicks();
    form.querySelectorAll("input[name=f]").forEach(function (c) { if (t.indexOf(c.value) >= 0) c.checked = true; });
    syncBulk();
  });
  document.addEventListener("change", function (e) {
    if (e.target.name !== "f" || !e.target.closest("#bulk-form")) return;
    var t = getTicks().filter(function (v) { return v !== e.target.value; });
    if (e.target.checked) t.push(e.target.value);
    setTicks(t);
  });
  document.addEventListener("submit", function (e) {
    if (e.target.id !== "bulk-form" || e.defaultPrevented) return;
    var shown = {};
    e.target.querySelectorAll("input[name=f]").forEach(function (c) { shown[c.value] = true; });
    getTicks().forEach(function (v) {
      if (shown[v]) return;
      var h = document.createElement("input"); h.type = "hidden"; h.name = "f"; h.value = v; e.target.appendChild(h);
    });
    setTicks([]);
  });

  // Track: "Last change" in the reader's own time zone (audit F27); the server stores UTC.
  function localTimes(root) {
    (root || document).querySelectorAll('.track td[data-label="Last change"]').forEach(function (td) {
      if (td.getAttribute("data-local")) return;
      var m = td.textContent.match(/\((\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}) UTC\)/);
      if (!m) return;
      var d = new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5]));
      var mins = (Date.now() - d.getTime()) / 60000;
      var when = mins < 1 ? "just now" : d.toLocaleString(undefined, mins < 7 * 1440
        ? { weekday: "short", hour: "numeric", minute: "2-digit" }
        : { day: "numeric", month: "short", year: "numeric" });
      td.title = m[0].slice(1, -1);
      td.textContent = td.textContent.replace(m[0], "(" + when + ")");
      td.setAttribute("data-local", "1");
    });
  }
  document.addEventListener("DOMContentLoaded", function () { localTimes(); });
  document.addEventListener("htmx:afterSettle", function () { localTimes(); });

  // People: an open profile has its own address (?open=<id>), so it can be shared and Back closes it (audit F28).
  var fromHistory = false;
  function openParam() { return new URL(location.href).searchParams.get("open"); }
  function markOpen(id) {
    document.querySelectorAll(".person.is-open").forEach(function (p) { p.classList.remove("is-open"); });
    var b = document.querySelector('.person-main[hx-get="/people/' + id + '"]');
    if (b) { b.closest(".person").classList.add("is-open"); opener = b; }
  }
  document.addEventListener("htmx:afterSwap", function (e) {
    if (!e.detail.target || e.detail.target.id !== "drawer") return;
    var m = (e.detail.requestConfig && e.detail.requestConfig.path || "").match(/^\/people\/([^/?#]+)/);
    if (!m || fromHistory) { fromHistory = false; return; }
    var url = new URL(location.href);
    if (url.searchParams.get("open") === m[1]) return;
    var had = url.searchParams.has("open");
    url.searchParams.set("open", m[1]);
    if (had) history.replaceState({ drawer: true }, "", url); else history.pushState({ drawer: true }, "", url);
  });
  function dropOpenParam() {
    var url = new URL(location.href);
    if (!url.searchParams.has("open")) return;
    if (history.state && history.state.drawer) { history.back(); return; }
    url.searchParams.delete("open");
    history.replaceState(null, "", url);
  }
  window.addEventListener("popstate", function () {
    var id = openParam();
    if (id && window.htmx) { fromHistory = true; markOpen(id); htmx.ajax("GET", "/people/" + encodeURIComponent(id), { target: "#drawer", swap: "innerHTML" }); }
    else closeDrawer(true);
  });
  document.addEventListener("DOMContentLoaded", function () {
    var id = openParam();
    if (!id || !document.getElementById("drawer") || !window.htmx) return;
    fromHistory = true; markOpen(id);
    htmx.ajax("GET", "/people/" + encodeURIComponent(id), { target: "#drawer", swap: "innerHTML" });
  });

  // Review: after a send, offer the next step - the mail app and "Mark as sent" when there is no
  // SMTP here (audit F26), and the next draft or Track (audit F29).
  document.addEventListener("htmx:afterSwap", function (e) {
    var m = (e.detail.requestConfig && e.detail.requestConfig.path || "").match(/^\/drafts\/([^/]+)\/send$/);
    if (!m) return;
    var draft = document.getElementById("draft-" + m[1]);
    var note = draft && draft.querySelector(".notice[role=status]:not(.htmx-indicator)");
    if (!note || note.querySelector(".note-actions")) return;
    var mail = note.querySelector('a[href^="mailto:"]');
    var sent = /^Sent a test copy/.test(note.textContent.trim());
    if (!mail && !sent) return;
    var row = document.createElement("span");
    row.className = "note-actions row";
    if (mail) {
      var open = document.createElement("a");
      open.className = "btn"; open.href = mail.href; open.textContent = "Open in my mail app";
      var mark = document.createElement("button");
      mark.type = "button"; mark.className = "btn quiet"; mark.textContent = "Mark as sent";
      mark.setAttribute("hx-post", "/drafts/" + m[1] + "/mark-sent");
      mark.setAttribute("hx-target", "this"); mark.setAttribute("hx-swap", "outerHTML");
      row.appendChild(open); row.appendChild(mark);
    }
    var links = Array.prototype.slice.call(document.querySelectorAll(".queue a"));
    var cur = links.findIndex(function (a) { return a.getAttribute("aria-current") === "true"; });
    var next = cur >= 0 ? links[cur + 1] : null;
    var go = document.createElement("a");
    if (next) { go.href = next.href; go.textContent = "Next draft: " + (next.querySelector(".name") || next).textContent.trim(); }
    else { go.href = "/track"; go.textContent = "See everyone on Track"; }
    row.appendChild(go);
    note.appendChild(row);
    if (window.htmx) htmx.process(row);
    (mail ? row.querySelector("a.btn") : go).focus();
  });

  // One-time notices (?msg=) leave the address once shown, so a reload does not repeat them (audit F32).
  document.addEventListener("DOMContentLoaded", function () {
    var url = new URL(location.href);
    if (!url.searchParams.has("msg")) return;
    url.searchParams.delete("msg");
    history.replaceState(history.state, "", url);
  });

  // The sticky bulk bar's height feeds scroll-padding, so a focused card is never hidden under it.
  function syncBarHeight() {
    var bar = document.querySelector(".bulkbar");
    if (bar) document.documentElement.style.setProperty("--bulkbar-h", Math.ceil(bar.getBoundingClientRect().height) + "px");
  }
  document.addEventListener("DOMContentLoaded", syncBarHeight);
  window.addEventListener("resize", syncBarHeight);

  // Busy state (UI-81): mark the triggering button aria-busy instead of disabling it.
  document.addEventListener("htmx:beforeRequest", function (e) {
    var b = e.detail.elt.matches("button") ? e.detail.elt : e.detail.elt.querySelector("button[type=submit]");
    if (b) b.setAttribute("aria-busy", "true");
  });
  document.addEventListener("htmx:afterRequest", function (e) {
    var b = e.detail.elt.matches("button") ? e.detail.elt : e.detail.elt.querySelector("button[type=submit]");
    if (b) b.removeAttribute("aria-busy");
  });
})();

// Unsaved letter edits (research review, 2026-12-07): the fact check only re-runs on
// "Save and check", so mark its verdict as stale once the text changes, and warn before
// leaving the page with edits that were never saved.
(function () {
  var dirty = {};
  document.addEventListener("input", function (e) {
    var form = e.target.closest && e.target.closest("form.letter");
    if (!form || dirty[form.id]) return;
    dirty[form.id] = true;
    var box = document.getElementById(form.id.replace(/^letter-/, "draft-"));
    var verdict = box && box.querySelector(".verdict");
    if (verdict && !box.querySelector(".verdict-stale")) {
      verdict.style.opacity = "0.55";
      var note = document.createElement("p");
      note.className = "caption-1 verdict-stale";
      note.setAttribute("role", "status");
      note.textContent = "Edited since the last check. Use “Save and check” to run it again.";
      verdict.insertAdjacentElement("afterend", note);
    }
  });
  // Saving, sending or regenerating replaces the draft, so its edits are no longer at risk.
  document.addEventListener("htmx:beforeRequest", function (e) {
    var path = (e.detail && e.detail.pathInfo && e.detail.pathInfo.requestPath) || "";
    var m = path.match(/^\/drafts\/([^/]+)\/(save|send|generate)/);
    if (m) delete dirty["letter-" + decodeURIComponent(m[1])];
  });
  window.addEventListener("beforeunload", function (e) {
    for (var k in dirty) {
      if (dirty[k] && document.getElementById(k)) { e.preventDefault(); e.returnValue = ""; return ""; }
    }
  });
})();

// Subject options: clicking one fills the subject field, which marks the letter as edited
// so "Save and check" runs the fact check on it.
document.addEventListener("click", function (e) {
  var b = e.target.closest && e.target.closest("[data-subject]");
  if (!b) return;
  var box = b.closest(".draft");
  var input = box && box.querySelector("form.letter input[name=subject]");
  if (!input) return;
  input.value = b.getAttribute("data-subject");
  var meter = box.querySelector(".meter-line");
  if (meter) {
    var n = input.value.trim().split(/\s+/).filter(Boolean).length;
    meter.textContent = meter.textContent.replace(/subject of \d+ words?/, "subject of " + n + " word" + (n === 1 ? "" : "s"));
  }
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.focus();
});

// "Read my CV" with no file and no pasted text: say so next to the form, in the error colour,
// instead of a trip to the server and a grey notice at the top (owner's report, 2026-12-07).
(function () {
  var MIN = 40; // the server's minimum, in characters of pasted text
  function parts(form) {
    return { file: form.querySelector("input[type=file][name=cv]"), text: form.querySelector("textarea[name=cv_text]"), box: form.querySelector("#cv-error") };
  }
  function clear(form) {
    var p = parts(form);
    if (p.box) { p.box.hidden = true; p.box.textContent = ""; }
    [p.file, p.text].forEach(function (el) { if (el) el.removeAttribute("aria-invalid"); });
  }
  document.addEventListener("submit", function (e) {
    var form = e.target;
    if (!form || form.id !== "cv-form") return;
    var p = parts(form);
    var hasFile = p.file && p.file.files && p.file.files.length > 0;
    var pasted = p.text ? p.text.value.trim().length : 0;
    if (hasFile || pasted >= MIN) { clear(form); return; }
    e.preventDefault();
    e.stopImmediatePropagation();
    var msg = pasted > 0
      ? "That is too short to read. Paste a few more lines (education, work, skills), or choose a PDF or .txt file."
      : "Choose your CV as a PDF or .txt file, or paste your profile text, then press Read my CV.";
    if (p.box) {
      p.box.innerHTML = '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2l6.5 11.5h-13z M8 6.5v3.2 M8 11.6v.1"/></svg><span></span>';
      p.box.lastChild.textContent = msg;
      p.box.hidden = false;
    }
    if (p.file) p.file.setAttribute("aria-invalid", "true");
    if (p.text) p.text.setAttribute("aria-invalid", "true");
    var btn = form.querySelector("button[type=submit]");
    if (btn) btn.removeAttribute("aria-busy");
    (pasted > 0 && p.text ? p.text : p.file || form).focus();
  }, true);
  document.addEventListener("change", function (e) { var f = e.target.closest && e.target.closest("#cv-form"); if (f) clear(f); });
  document.addEventListener("input", function (e) { var f = e.target.closest && e.target.closest("#cv-form"); if (f && e.target.name === "cv_text" && e.target.value.trim().length >= MIN) clear(f); });
})();

// Every form error looks the same (owner's request, 2026-12-07): instead of the browser's own
// validation bubble, show the field's message inline in the error style and mark the field.
(function () {
  var ICON = '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2l6.5 11.5h-13z M8 6.5v3.2 M8 11.6v.1"/></svg>';
  function slot(el) {
    var id = (el.id || el.name || "f") + "-invalid";
    var box = document.getElementById(id);
    if (!box) {
      box = document.createElement("p");
      box.className = "field-error";
      box.id = id;
      box.setAttribute("role", "alert");
      var anchor = el.closest("label") || el;
      anchor.insertAdjacentElement("afterend", box);
      var d = el.getAttribute("aria-describedby");
      el.setAttribute("aria-describedby", (d ? d + " " : "") + id);
    }
    return box;
  }
  var first = null;
  document.addEventListener("invalid", function (e) {
    var el = e.target;
    if (!el || !el.form) return;
    e.preventDefault(); // no browser bubble
    var box = slot(el);
    box.innerHTML = ICON + "<span></span>";
    box.lastChild.textContent = el.validationMessage || "Check this field.";
    box.hidden = false;
    el.setAttribute("aria-invalid", "true");
    if (!first) { first = el; setTimeout(function () { if (first) first.focus(); first = null; }, 0); }
  }, true);
  function clearField(el) {
    if (!el || el.getAttribute("aria-invalid") !== "true" || !el.checkValidity || !el.checkValidity()) return;
    el.removeAttribute("aria-invalid");
    var box = document.getElementById((el.id || el.name || "f") + "-invalid");
    if (box) box.hidden = true;
  }
  document.addEventListener("input", function (e) { clearField(e.target); });
  document.addEventListener("change", function (e) { clearField(e.target); });
})();
