// Small behaviours only: theme choice, drawer focus, busy buttons. No framework.
(function () {
  var KEY = "fo:theme:v1";

  function applyTheme(v) {
    var root = document.documentElement;
    if (v === "light" || v === "dark") root.setAttribute("data-theme", v);
    else root.removeAttribute("data-theme");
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

  function closeDrawer() {
    var host = document.getElementById("drawer");
    if (!host || !host.firstElementChild) return;
    host.innerHTML = "";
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
    box.textContent = text;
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
    var n = document.querySelectorAll('#bulk-form input[name=f]:checked').length;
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
    if (e.target.id === "bulk-form" && !e.target.querySelector("input[name=f]:checked")) {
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
