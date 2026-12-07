// Lane file: Ctrl+K command palette (lane C), plus the theme select on Settings.
// A native modal <dialog> with a combobox and a listbox. Esc closes it and returns focus to
// where it was. The shortcut is ignored while typing in a field (UI-80).
(function () {
  var THEME_KEY = "fo:theme:v1";
  var MAX_FOUNDERS = 8;
  var PAGES = [
    { label: "Go to Background", href: "/background" },
    { label: "Go to People", href: "/people" },
    { label: "Go to Review and send", href: "/review" },
    { label: "Go to Track", href: "/track" },
    { label: "Go to Plans", href: "/plan" },
    { label: "Go to Settings", href: "/settings" }
  ];
  var ACTIONS = [
    { label: "Theme: Auto", meta: "Follow the system", theme: "auto" },
    { label: "Theme: Light", meta: "Theme", theme: "light" },
    { label: "Theme: Dark", meta: "Theme", theme: "dark" },
    { label: "Try the sample profile", meta: "Not loaded if you have your own work", post: "/background/sample" },
    // keys: the shortcut shown on the row (static/keys.js handles it). Rows without one show none.
    { label: "Keyboard shortcuts", meta: "Help", keys: ["?"], sheet: true }
  ];

  var dlg, input, list, status, opener = null;
  var shown = [], active = -1;
  var founders = null, loading = false, failed = false;

  // ---------- Theme: the menu's #theme select in app.js saves and applies it ----------
  function currentTheme() {
    try { return localStorage.getItem(THEME_KEY) || "auto"; } catch (e) { return "auto"; }
  }
  function setTheme(v) {
    var menu = document.getElementById("theme");
    if (menu) {
      menu.value = v;
      menu.dispatchEvent(new Event("change", { bubbles: true }));
    } else {
      try { localStorage.setItem(THEME_KEY, v); } catch (e) {}
      if (v === "light" || v === "dark") document.documentElement.setAttribute("data-theme", v);
      else document.documentElement.removeAttribute("data-theme");
    }
    var mine = document.getElementById("settings-theme");
    if (mine) mine.value = v;
  }

  // ---------- Palette ----------
  function build() {
    dlg = document.createElement("dialog");
    dlg.className = "palette";
    dlg.setAttribute("aria-labelledby", "pal-title");
    dlg.innerHTML =
      '<h2 class="sr-only" id="pal-title">Command palette</h2>' +
      '<input id="pal-q" class="pal-q" type="text" role="combobox" aria-expanded="true" aria-controls="pal-list" ' +
      'aria-autocomplete="list" aria-label="Go to a step, find a founder or run an action" autocomplete="off" ' +
      'spellcheck="false" placeholder="Go to a step or find a founder">' +
      '<div id="pal-list" class="pal-list" role="listbox" aria-label="Results"></div>' +
      '<p id="pal-status" class="pal-status caption-1" role="status" aria-live="polite"></p>' +
      '<div class="pal-foot"><p class="pal-keys caption-1" aria-hidden="true"><span><kbd>Up</kbd> <kbd>Down</kbd> to move</span>' +
      '<span><kbd>Enter</kbd> to open</span><span><kbd>Esc</kbd> to close</span></p>' +
      '<button class="btn small quiet pal-close" type="button">Close</button></div>';
    document.body.appendChild(dlg);
    input = dlg.querySelector("#pal-q");
    list = dlg.querySelector("#pal-list");
    status = dlg.querySelector("#pal-status");
    dlg.querySelector(".pal-close").addEventListener("click", function () { close(); });

    input.addEventListener("input", function () { render(input.value); });
    input.addEventListener("keydown", onInputKey);
    list.addEventListener("click", function (e) {
      var o = e.target.closest && e.target.closest("[role=option]");
      if (o) choose(shown[+o.getAttribute("data-i")]);
    });
    list.addEventListener("mousemove", function (e) {
      var o = e.target.closest && e.target.closest("[role=option]");
      if (o) setActive(+o.getAttribute("data-i"), false);
    });
    // A click on the backdrop (outside the box) closes it.
    dlg.addEventListener("click", function (e) { if (e.target === dlg) close(); });
    // Esc while focus is in the dialog: the native cancel, handled the same way.
    dlg.addEventListener("cancel", function (e) { e.preventDefault(); close(); });
  }

  function norm(s) { return (s || "").toLowerCase().normalize("NFD").replace(/[̀-ͯ]/g, "").trim(); }

  function loadFounders() {
    if (founders || loading) return;
    loading = true; failed = false;
    fetch("/palette.json", { headers: { Accept: "application/json" } })
      .then(function (r) { if (!r.ok) throw new Error(r.status); return r.json(); })
      .then(function (rows) { founders = rows; })
      .catch(function () { failed = true; })
      .then(function () { loading = false; if (dlg && dlg.open) render(input.value); });
  }

  function render(q) {
    var n = norm(q);
    var here = location.pathname;
    var groups = [];
    var pages = PAGES.filter(function (p) { return !n || norm(p.label).indexOf(n) !== -1; })
      .map(function (p) { return { label: p.label, meta: p.href === here ? "This page" : "Page", href: p.href }; });
    if (pages.length) groups.push({ name: "Go to", items: pages });

    var note = "";
    if (n) {
      if (founders) {
        var hits = founders.filter(function (f) { return norm(f.name).indexOf(n) !== -1 || norm(f.company).indexOf(n) !== -1; });
        if (hits.length) {
          groups.push({
            name: "Founders",
            items: hits.slice(0, MAX_FOUNDERS).map(function (f) {
              return { label: f.name, meta: f.company, href: "/people?open=" + encodeURIComponent(f.id) };
            })
          });
        }
        if (hits.length > MAX_FOUNDERS) note = "Showing " + MAX_FOUNDERS + " of " + hits.length + " founders. Type more of the name to narrow it.";
      } else if (failed) {
        note = "Could not load the founder list. Close this and press Ctrl K to try again.";
      } else {
        note = "Loading founders...";
      }
    } else if (founders) {
      note = "Type a name or company to find one of " + founders.length + " founders.";
    } else if (failed) {
      note = "Could not load the founder list. Close this and press Ctrl K to try again.";
    }

    var acts = ACTIONS.filter(function (a) { return !n || norm(a.label).indexOf(n) !== -1 || norm(a.meta).indexOf(n) !== -1; })
      .map(function (a) {
        var meta = a.theme && a.theme === currentTheme() ? "Current theme" : a.meta;
        return { label: a.label, meta: meta, theme: a.theme, post: a.post, keys: a.keys, sheet: a.sheet };
      });
    if (acts.length) groups.push({ name: "Actions", items: acts });

    list.textContent = "";
    shown = [];
    groups.forEach(function (g, gi) {
      var box = document.createElement("div");
      box.setAttribute("role", "group");
      box.setAttribute("aria-labelledby", "pal-g" + gi);
      var h = document.createElement("div");
      h.className = "pal-group";
      h.id = "pal-g" + gi;
      h.textContent = g.name;
      box.appendChild(h);
      g.items.forEach(function (it) {
        var i = shown.length;
        shown.push(it);
        var o = document.createElement("div");
        o.className = "pal-opt";
        o.id = "pal-o" + i;
        o.setAttribute("role", "option");
        o.setAttribute("aria-selected", "false");
        o.setAttribute("data-i", String(i));
        var a = document.createElement("span");
        a.className = "pal-label";
        a.textContent = it.label;
        o.appendChild(a);
        if (it.meta) {
          var m = document.createElement("span");
          m.className = "pal-meta";
          m.textContent = it.meta;
          o.appendChild(m);
        }
        if (it.keys) {
          var kk = document.createElement("span");
          kk.className = "pal-kbd";
          kk.appendChild(document.createElement("span")).className = "sr-only";
          kk.firstChild.textContent = ", shortcut ";
          it.keys.forEach(function (key) {
            var k = document.createElement("kbd");
            k.textContent = key;
            kk.appendChild(k);
          });
          o.appendChild(kk);
        }
        box.appendChild(o);
      });
      list.appendChild(box);
    });

    if (!shown.length && (founders || !n)) note = 'Nothing matches "' + q.trim() + '". Try a founder\'s first name or a company.';
    status.textContent = note;
    setActive(shown.length ? 0 : -1, true);
  }

  function setActive(i, scroll) {
    if (active === i && !scroll) return;
    var old = list.querySelector('[aria-selected="true"]');
    if (old) old.setAttribute("aria-selected", "false");
    active = i;
    if (i < 0) { input.removeAttribute("aria-activedescendant"); return; }
    var el = document.getElementById("pal-o" + i);
    el.setAttribute("aria-selected", "true");
    input.setAttribute("aria-activedescendant", el.id);
    if (scroll) el.scrollIntoView({ block: "nearest" });
  }

  function onInputKey(e) {
    if (e.isComposing || e.keyCode === 229) return; // IME composition (UI-176)
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!shown.length) return;
      var step = e.key === "ArrowDown" ? 1 : -1;
      setActive((active + step + shown.length) % shown.length, true);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (e.repeat || active < 0) return;
      choose(shown[active]);
    }
  }

  function choose(it) {
    if (!it) return;
    if (it.theme) { close(); setTheme(it.theme); return; }
    if (it.sheet && window.foKeys) {
      var back = opener;
      opener = null;
      dlg.close();
      window.foKeys.open(back);
      return;
    }
    if (it.post) {
      var f = document.createElement("form");
      f.method = "post";
      f.action = it.post;
      document.body.appendChild(f);
      dlg.close();
      f.submit();
      return;
    }
    if (it.href) { dlg.close(); location.href = it.href; }
  }

  function closeMenu() {
    var box = document.getElementById("app-menu"), btn = document.getElementById("menu-btn");
    if (box && !box.hidden) { box.hidden = true; if (btn) btn.setAttribute("aria-expanded", "false"); }
  }

  function open(from) {
    if (!dlg) build();
    if (dlg.open) return;
    closeMenu();
    opener = from || document.activeElement;
    if (failed) founders = null;
    loadFounders();
    input.value = "";
    render("");
    dlg.showModal();
    input.focus();
  }

  function close() {
    if (!dlg || !dlg.open) return;
    dlg.close();
    if (opener && opener !== document.body && document.body.contains(opener)) opener.focus();
    opener = null;
  }

  function isTyping(t) {
    if (!t || !t.tagName) return false;
    var tag = t.tagName;
    return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || t.isContentEditable;
  }

  // Window, capture phase: runs before app.js's document handlers, so Esc closes only the
  // palette (the topmost thing) and leaves an open drawer or menu alone.
  window.addEventListener("keydown", function (e) {
    var isK = (e.key === "k" || e.key === "K") && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey;
    if (dlg && dlg.open) {
      if (e.key === "Escape" || isK) {
        e.preventDefault();
        e.stopImmediatePropagation();
        close();
      }
      return;
    }
    if (!isK || e.repeat || isTyping(e.target)) return;
    e.preventDefault();
    open();
  }, true);

  document.addEventListener("click", function (e) {
    var b = e.target.closest && e.target.closest("[data-palette-open]");
    if (b) open(b);
  });

  function initSettings() {
    var mine = document.getElementById("settings-theme");
    if (!mine) return;
    mine.value = currentTheme();
    mine.addEventListener("change", function () { setTheme(mine.value); });
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", initSettings);
  else initSettings();
})();
