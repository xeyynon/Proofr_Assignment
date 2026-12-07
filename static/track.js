// Lane file: kanban drag and keyboard moves for Track (lane A).
// Every move posts to the existing POST /track/{id} (stage, note, follow_up), then re-reads
// /track so the columns, counts, due marks, timelines and the table all come from the server.
(function () {
  "use strict";
  var KEY = "fo:track-view:v1";
  function $(s, r) { return (r || document).querySelector(s); }

  // Times in the reader's own time zone; the server stores UTC (same rule as app.js, audit F27).
  function localize(root) {
    (root || document).querySelectorAll("time[data-utc]").forEach(function (t) {
      if (t.getAttribute("data-local")) return;
      var d = new Date(t.getAttribute("datetime"));
      if (isNaN(d.getTime())) return;
      var mins = (Date.now() - d.getTime()) / 60000;
      t.title = t.textContent;
      t.textContent = mins < 1 ? "just now" : d.toLocaleString(undefined, mins < 7 * 1440
        ? { weekday: "short", hour: "numeric", minute: "2-digit" }
        : { day: "numeric", month: "short", year: "numeric" });
      t.setAttribute("data-local", "1");
    });
    localDates(root);
    // The table's "Last change" cells: app.js converts them only on page load and htmx swaps,
    // and a board move re-reads the table without either.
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

  // Follow-up dates (YYYY-MM-DD, no time zone) as "Mon, 14 Dec".
  function localDates(root) {
    (root || document).querySelectorAll("time[data-date]").forEach(function (t) {
      if (t.getAttribute("data-local")) return;
      var m = (t.getAttribute("datetime") || "").match(/^(\d{4})-(\d{2})-(\d{2})$/);
      if (!m) return;
      var d = new Date(+m[1], +m[2] - 1, +m[3]);
      t.title = t.textContent;
      t.textContent = d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
      t.setAttribute("data-local", "1");
    });
  }

  // Board / Table switch, remembered.
  function getView() { try { return localStorage.getItem(KEY) === "table" ? "table" : "board"; } catch (e) { return "board"; } }
  function applyView(v) {
    var b = $("#view-board"), t = $("#view-table");
    if (!b || !t) return;
    b.hidden = v !== "board";
    t.hidden = v !== "table";
    document.querySelectorAll(".view-switch [data-view]").forEach(function (btn) {
      btn.setAttribute("aria-pressed", String(btn.getAttribute("data-view") === v));
    });
  }
  document.addEventListener("click", function (e) {
    var btn = e.target.closest && e.target.closest(".view-switch [data-view]");
    if (!btn) return;
    var v = btn.getAttribute("data-view");
    try { localStorage.setItem(KEY, v); } catch (err) { /* private mode: still switch */ }
    applyView(v);
  });

  // Success is announced to screen readers only; a failure is shown to everyone.
  function say(msg, failed) {
    var s = $("#board-status");
    if (!s) return;
    s.className = failed ? "notice is-error" : "sr-only";
    s.textContent = "";
    setTimeout(function () {
      if (failed) { s.innerHTML = '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2l6.5 11.5h-13z M8 6.5v3.2 M8 11.6v.1"/></svg><span></span>'; s.lastChild.textContent = msg; }
      else s.textContent = msg;
    }, 30);
  }

  // Re-read /track and swap the given parts in place.
  function refresh(sels) {
    return fetch("/track", { credentials: "same-origin" }).then(function (r) {
      if (!r.ok) throw new Error(r.status);
      return r.text();
    }).then(function (html) {
      var doc = new DOMParser().parseFromString(html, "text/html");
      sels.forEach(function (sel) {
        var cur = $(sel), next = doc.querySelector(sel);
        if (!cur || !next) return;
        cur.replaceWith(next);
        if (window.htmx) window.htmx.process(next);
        localize(next);
      });
      applyView(getView());
    });
  }

  var busy = false;
  function move(id, stage, refocus) {
    var card = document.getElementById("card-" + id);
    if (!card || busy) return;
    var col = card.closest(".bcol");
    var name = card.getAttribute("data-name") || "Founder";
    if (col && col.getAttribute("data-stage") === stage) { say(name + " is already in " + stage + "."); return; }
    var body = new URLSearchParams();
    body.set("stage", stage);
    body.set("note", (card.querySelector("input[name=note]") || {}).value || "");
    body.set("follow_up", (card.querySelector("input[name=follow_up]") || {}).value || "");
    busy = true;
    card.setAttribute("aria-busy", "true");
    fetch("/track/" + encodeURIComponent(id), {
      method: "POST", credentials: "same-origin", body: body,
      headers: { "Content-Type": "application/x-www-form-urlencoded" }
    }).then(function (r) {
      if (!r.ok) throw new Error(r.status);
      return refresh(["#track-body"]);
    }).then(function () {
      say("Moved " + name + " to " + stage + ".");
      if (refocus) { var sel = document.getElementById("mv-" + id); if (sel) sel.focus(); }
    }).catch(function () {
      card.removeAttribute("aria-busy");
      say(name + " was not moved. Check that Sanjog is still running, then try again.", true);
    }).then(function () { busy = false; });
  }

  // Keyboard and touch: the card's "Move to" list and button.
  document.addEventListener("submit", function (e) {
    var f = e.target.closest && e.target.closest("form.bmove");
    if (!f) return;
    e.preventDefault();
    var card = f.closest(".bcard");
    if (card) move(card.getAttribute("data-id"), f.querySelector("select[name=stage]").value, true);
  });

  // Mouse: native drag and drop, an enhancement over the list above.
  var dragId = null;
  function board() { return $("#board"); }
  function clearOver() { document.querySelectorAll(".bcol.is-over").forEach(function (c) { c.classList.remove("is-over"); }); }
  document.addEventListener("dragstart", function (e) {
    var card = e.target.closest && e.target.closest(".bcard");
    if (!card) return;
    dragId = card.getAttribute("data-id");
    try { e.dataTransfer.setData("text/plain", dragId); e.dataTransfer.effectAllowed = "move"; } catch (err) { /* old browsers */ }
    card.classList.add("is-dragging");
    var b = board(); if (b) b.classList.add("is-dragging");
  });
  document.addEventListener("dragend", function () {
    dragId = null;
    clearOver();
    document.querySelectorAll(".bcard.is-dragging").forEach(function (c) { c.classList.remove("is-dragging"); });
    var b = board(); if (b) b.classList.remove("is-dragging");
  });
  document.addEventListener("dragover", function (e) {
    var col = dragId && e.target.closest && e.target.closest(".bcol");
    if (!col) return;
    e.preventDefault();
    try { e.dataTransfer.dropEffect = "move"; } catch (err) { /* ignore */ }
    if (!col.classList.contains("is-over")) { clearOver(); col.classList.add("is-over"); }
  });
  document.addEventListener("dragleave", function (e) {
    var col = e.target.closest && e.target.closest(".bcol");
    if (col && !col.contains(e.relatedTarget)) col.classList.remove("is-over");
  });
  document.addEventListener("drop", function (e) {
    var col = dragId && e.target.closest && e.target.closest(".bcol");
    if (!col) return;
    e.preventDefault();
    var id = dragId;
    dragId = null;
    clearOver();
    move(id, col.getAttribute("data-stage"), false);
  });

  // A save in the table changes the board too; refresh only the board so focus stays on Save.
  document.addEventListener("htmx:afterSettle", function (e) {
    // After an outerHTML swap the target is the old, detached element, so localise the whole
    // page; times already shown in local form are skipped (data-local).
    localize();
    var t = e.detail && e.detail.target;
    if (t && t.id && t.id.indexOf("row-") === 0 && $("#board")) refresh(["#board", "#due-note"]).catch(function () {});
  });

  document.addEventListener("DOMContentLoaded", function () { applyView(getView()); localize(); });
})();

// "Move to" starts on the card's own stage, so Move would do nothing: keep it disabled until a
// different stage is picked (second UI review, 2026-12-07). Without JS the button stays usable.
(function () {
  function current(sel) {
    for (var i = 0; i < sel.options.length; i++) if (sel.options[i].defaultSelected) return sel.options[i].value;
    return "";
  }
  function sync(root) {
    (root || document).querySelectorAll("form.bmove").forEach(function (f) {
      var sel = f.querySelector("select[name=stage]"), b = f.querySelector("button[type=submit]");
      if (sel && b) b.disabled = sel.value === current(sel);
    });
  }
  document.addEventListener("change", function (e) {
    var f = e.target.closest && e.target.closest("form.bmove");
    if (f) sync(f.parentNode);
  });
  document.addEventListener("DOMContentLoaded", function () {
    sync();
    var board = document.getElementById("board");
    if (board && window.MutationObserver) new MutationObserver(function () { sync(board); }).observe(board, { childList: true, subtree: true });
  });
  document.addEventListener("htmx:afterSwap", function () { sync(); });
})();
