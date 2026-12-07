// Keyboard layer (lane 3): "?" opens the cheat sheet (the <dialog id="keys-dialog"> in base.html),
// j / k / o / x on People, Ctrl or Cmd + Enter on Review. Letter keys never fire while the user
// types in a text field, a textarea, a select or an editable region; only the Ctrl/Cmd chords do (UI-80).
(function () {
  var MAC = /Mac|iPhone|iPad|iPod/.test(navigator.platform || navigator.userAgent || "");
  var sheet = null, back = null;

  // Text-entry targets. A checkbox or a button is not typing, so x still works on a focused tick box.
  var NOT_TEXT = { checkbox: 1, radio: 1, button: 1, submit: 1, reset: 1, range: 1, color: 1, file: 1, image: 1 };
  function isTyping(t) {
    if (!t || !t.tagName) return false;
    if (t.isContentEditable) return true;
    var tag = t.tagName;
    if (tag === "TEXTAREA" || tag === "SELECT") return true;
    return tag === "INPUT" && !NOT_TEXT[(t.type || "text").toLowerCase()];
  }
  function modalOpen() { return !!document.querySelector("dialog[open]"); }

  // ---------- Cheat sheet ----------
  function closeMenu() {
    var box = document.getElementById("app-menu"), btn = document.getElementById("menu-btn");
    if (box && !box.hidden) { box.hidden = true; if (btn) btn.setAttribute("aria-expanded", "false"); }
  }
  function openSheet(from) {
    sheet = document.getElementById("keys-dialog");
    if (!sheet || sheet.open || typeof sheet.showModal !== "function") return;
    var f = from || document.activeElement;
    // Opened from a row inside the menu: the menu closes, so focus goes back to the menu button.
    var menu = document.getElementById("app-menu");
    if (f && menu && menu.contains(f)) f = document.getElementById("menu-btn");
    back = f;
    closeMenu();
    sheet.showModal();
    var h = sheet.querySelector("h2");
    if (h) { h.setAttribute("tabindex", "-1"); h.focus(); }
  }
  function closeSheet() {
    if (!sheet || !sheet.open) return;
    sheet.close();
  }
  function restore() {
    var b = back;
    back = null;
    if (b && b !== document.body && document.body.contains(b) && typeof b.focus === "function") b.focus();
  }

  function init() {
    sheet = document.getElementById("keys-dialog");
    if (sheet) {
      sheet.addEventListener("close", restore);
      // Esc reaching the dialog natively: same path as the Close button.
      sheet.addEventListener("cancel", function (e) { e.preventDefault(); closeSheet(); });
      // A click on the backdrop (outside the box) closes it.
      sheet.addEventListener("click", function (e) { if (e.target === sheet) closeSheet(); });
    }
    if (MAC) {
      document.querySelectorAll("kbd[data-mod]").forEach(function (k) { k.textContent = "Cmd"; });
    }
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();

  document.addEventListener("click", function (e) {
    var o = e.target.closest && e.target.closest("[data-keys-open]");
    if (o) { openSheet(o); return; }
    var c = e.target.closest && e.target.closest("[data-keys-close]");
    if (c) closeSheet();
  });

  // ---------- People: j / k / Enter / o / x ----------
  function cardButtons() { return Array.prototype.slice.call(document.querySelectorAll(".people .person .person-main")); }
  function currentCard() {
    var a = document.activeElement;
    var p = a && a.closest ? a.closest(".person") : null;
    return p || document.querySelector(".person.is-open");
  }
  function moveCard(step) {
    var list = cardButtons();
    if (!list.length) return false;
    var p = currentCard();
    var i = p ? list.indexOf(p.querySelector(".person-main")) : -1;
    var next = i < 0 ? 0 : Math.min(Math.max(i + step, 0), list.length - 1);
    list[next].focus();
    list[next].scrollIntoView({ block: "nearest" });
    return true;
  }

  // ---------- Review: Ctrl/Cmd + Enter, Ctrl/Cmd + Shift + Enter ----------
  function usable(b) { return b && !b.disabled && b.getAttribute("aria-busy") !== "true"; }
  function saveButton(form) {
    if (!form || !form.id) return null;
    return document.querySelector('button[type=submit][form="' + form.id + '"]') || form.querySelector("button[type=submit]");
  }
  function sendButton(from) {
    // Only the draft the focus is in: never fall back to the first draft on the page (security review).
    var d = from && from.closest && from.closest(".draft");
    if (!d) return null;
    return d.querySelector(".send-row button[type=submit]") || d.querySelector("button.btn.primary[type=submit]");
  }

  document.addEventListener("keydown", function (e) {
    if (e.defaultPrevented || e.isComposing || e.keyCode === 229) return; // IME composition (UI-176)
    var t = e.target;
    var mod = MAC ? e.metaKey : e.ctrlKey;

    // Ctrl/Cmd chords: allowed while typing, never with a modal open.
    if (e.key === "Enter" && mod && !e.altKey) {
      if (modalOpen() || e.repeat) return;
      if (e.shiftKey) {
        var send = sendButton(t);
        if (!usable(send)) return;
        e.preventDefault();
        send.click();
        return;
      }
      var form = t && t.closest ? t.closest("form.letter") : null;
      var save = saveButton(form);
      if (!usable(save)) return;
      e.preventDefault();
      save.click();
      return;
    }

    // Single keys: no modifiers (Shift only for "?"), not while typing, not over a modal.
    if (e.ctrlKey || e.metaKey || e.altKey || isTyping(t) || modalOpen()) return;
    if (e.key === "?") {
      if (e.repeat) return;
      e.preventDefault();
      openSheet();
      return;
    }
    if (e.shiftKey || !document.querySelector(".people .person")) return;
    var k = e.key;
    if (k === "j" || k === "k") {
      if (moveCard(k === "j" ? 1 : -1)) e.preventDefault();
      return;
    }
    if (e.repeat) return;
    var p = currentCard();
    if (!p) return;
    if (k === "o" || (k === "Enter" && t && t.matches && t.matches(".pick input"))) {
      var b = p.querySelector(".person-main");
      if (b) { e.preventDefault(); b.click(); }
    } else if (k === "x") {
      var box = p.querySelector(".pick input[type=checkbox]");
      if (box) { e.preventDefault(); box.click(); }
    }
  });

  // Esc with the cheat sheet open closes only the sheet, before app.js would also close the drawer.
  window.addEventListener("keydown", function (e) {
    if (e.key !== "Escape" || !sheet || !sheet.open) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    closeSheet();
  }, true);

  window.foKeys = { open: openSheet };
})();
