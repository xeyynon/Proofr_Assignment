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
