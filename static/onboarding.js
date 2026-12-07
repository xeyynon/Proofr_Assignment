// Lane file: welcome, coach marks, skeletons (lane B).
// 1. Coach marks: on the first visit to each step, a small card points at the key control.
//    Shown once per step (localStorage "fo:tour:v1"), "Skip tour" ends it, Esc closes it.
//    A step whose control is not on the page (e.g. Review with no drafts) waits for a later visit.
//    Step 5 (Settings, Connect Google) is optional: it only exists when Google is configured, and never blocks.
// 2. Replay: any element with [data-tour-start] resets the tour and starts it again from step 1 on /background.
//    State stays {done:[], skip:false}; "replay": true is added so step 1 shows even when facts already exist.
(function () {
  "use strict";

  var KEY = "fo:tour:v1";
  var TOTAL = 5;
  var STEPS = [
    // doneIf: the step is already behind the user (facts exist), so count it as seen.
    // waitIf: the tip would not be true on this page yet (People unranked), so wait for a later visit.
    { path: "/background", n: 1, sel: "#read-cv-btn", doneIf: "#chips .fact", title: "Start with your CV",
      text: "Choose a PDF or paste your profile, then press Read my CV. The facts it finds appear under What we read; remove any that are wrong." },
    { path: "/people", n: 2, sel: ".people .person", waitIf: ".page-head .notice", title: "Founders ranked for you",
      text: "Open a founder to see what you share and where each fact comes from. Tick the ones you want, then draft their emails." },
    { path: "/review", n: 3, sel: ".draft .margin", title: "Check every sentence",
      text: "Each sentence shows the stored fact behind it; any it cannot back is flagged. A clean draft shows how many claims rest on a fact. A Before you send list appears for things like an unfilled [your name] or a repeat send." },
    // anchor: place the card by this line instead of the target, so it covers none of the cards' controls.
    { path: "/track", n: 4, sel: "#board .bcard select, .track tbody select", anchor: ".board-hint", title: "Keep track of replies",
      text: "Move a card to another column, or pick its stage in Move to. Marking Sent sets a follow-up 7 days later. Replies are not read from your inbox." },
    // Optional: only present when the server has Google settings (the disabled button has no href).
    { path: "/settings", n: 5, sel: 'a.btn[href="/oauth/google/start"]', title: "Optional: your own Gmail",
      text: "Connect Google to send test emails through your Gmail and book calls as Calendar events with a Meet link. Without it, SMTP or your mail app still work." }
  ];

  function load() {
    try { return JSON.parse(localStorage.getItem(KEY)) || { done: [], skip: false }; }
    catch (e) { return { done: [], skip: false }; }
  }
  function save(s) { try { localStorage.setItem(KEY, JSON.stringify(s)); } catch (e) { /* private mode: show again next time */ } }

  function reduced() { return window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches; }

  // ---------- Coach marks ----------
  var card = null, target = null, step = null;

  function startTour() {
    var st = load();
    if (st.skip) return;
    step = null;
    for (var i = 0; i < STEPS.length; i++) if (STEPS[i].path === location.pathname) step = STEPS[i];
    if (!step || st.done.indexOf(step.n) !== -1) return;
    if (step.doneIf && !st.replay && document.querySelector(step.doneIf)) { st.done.push(step.n); save(st); return; }
    if (step.waitIf && document.querySelector(step.waitIf)) return;
    target = document.querySelector(step.sel);
    if (!target) return;   // nothing to point at yet: do not mark it seen
    show();
    return true;
  }

  function show() {
    card = document.createElement("aside");
    card.className = "coach";
    card.setAttribute("aria-labelledby", "coach-h");
    card.innerHTML =
      '<p class="caption-1 coach-step">Step ' + step.n + ' of ' + TOTAL + '</p>' +
      '<h2 id="coach-h"></h2><p id="coach-text"></p>' +
      '<div class="coach-actions"><button class="btn" type="button" data-coach="ok">Got it</button>' +
      '<button class="textlink" type="button" data-coach="skip">Skip tour</button></div>';
    card.querySelector("#coach-h").textContent = step.title;
    card.querySelector("#coach-text").textContent = step.text;
    document.body.appendChild(card);
    // Screen readers hear the tip when they reach the control.
    var prev = target.getAttribute("aria-describedby");
    target.setAttribute("aria-describedby", (prev ? prev + " " : "") + "coach-text");
    card.addEventListener("click", function (e) {
      var b = e.target.closest("[data-coach]");
      if (!b) return;
      close(b.getAttribute("data-coach") === "skip", true);
    });
    target.addEventListener("click", onTargetUse, true);
    place();
  }

  function onTargetUse() { close(false, false); }

  function close(skip, restoreFocus) {
    if (!card) return;
    var st = load();
    if (st.done.indexOf(step.n) === -1) st.done.push(step.n);
    if (skip) st.skip = true;
    if (skip || st.done.length >= TOTAL - 1) delete st.replay;   // step 5 is optional
    save(st);
    var hadFocus = card.contains(document.activeElement);
    card.remove();
    card = null;
    if (target) {
      target.removeEventListener("click", onTargetUse, true);
      var d = (target.getAttribute("aria-describedby") || "").split(" ").filter(function (x) { return x && x !== "coach-text"; }).join(" ");
      if (d) target.setAttribute("aria-describedby", d); else target.removeAttribute("aria-describedby");
    }
    // Focus never falls to <body> (UI-78): go to the control the tip was about, or the page heading.
    if (hadFocus || restoreFocus) {
      var f = target && document.body.contains(target) ? (target.matches("a,button,input,select,textarea,[tabindex]") ? target : target.querySelector("a,button,input,select,textarea")) : null;
      if (!f) { f = document.querySelector("main h1"); if (f) f.setAttribute("tabindex", "-1"); }
      if (f && hadFocus) f.focus();
    }
  }

  function place() {
    if (!card || !target) return;
    if (!document.body.contains(target)) {   // an htmx swap replaced it: find the new one or hide
      target = document.querySelector(step.sel);
      if (!target) { card.hidden = true; return; }
      target.addEventListener("click", onTargetUse, true);
    }
    card.hidden = false;
    if (window.matchMedia("(max-width: 640px)").matches) return;   // CSS pins it to the bottom
    var r = anchorRect() || target.getBoundingClientRect();
    var sx = window.scrollX, sy = window.scrollY, w = card.offsetWidth, h = card.offsetHeight, gap = 14, m = 16;
    // A small control (a button, a select) gets the card beside it, so the card covers nothing below it.
    if (r.width < 360 && r.right + gap + w + m <= document.documentElement.clientWidth) {
      card.dataset.side = "right";
      card.style.left = (r.right + sx + gap) + "px";
      card.style.top = Math.max(r.top + sy + r.height / 2 - 28, sy + m) + "px";
      card.style.setProperty("--coach-notch", "28px");
      return;
    }
    var left = Math.min(Math.max(r.left + sx, sx + m), sx + document.documentElement.clientWidth - w - m);
    var below = !!step.anchor || r.bottom + gap + h <= window.innerHeight || r.top < h + gap;
    var top = below ? r.bottom + sy + gap : r.top + sy - h - gap;
    card.dataset.side = below ? "below" : "above";
    card.style.left = left + "px";
    card.style.top = top + "px";
    var notch = r.left + sx + Math.min(r.width / 2, 40) - left;
    card.style.setProperty("--coach-notch", Math.min(Math.max(notch, 20), w - 20) + "px");
  }

  // The rect of the step's anchor text (not its full-width box), or null when there is none or it is hidden
  // (e.g. the Table view hides the board hint): then the card goes by the target as before.
  function anchorRect() {
    var a = step && step.anchor ? document.querySelector(step.anchor) : null;
    if (!a) return null;
    var range = document.createRange();
    range.selectNodeContents(a);
    var r = range.getBoundingClientRect();
    return r.width && r.height ? r : null;
  }

  document.addEventListener("keydown", function (e) {
    if (e.key !== "Escape" || e.repeat || !card) return;
    // The drawer and the app menu handle Esc themselves (app.js); they are on top.
    if (document.querySelector("#drawer .drawer")) return;
    var menu = document.getElementById("app-menu");
    if (menu && !menu.hidden) return;
    close(false, true);
  });
  var t = null;
  window.addEventListener("resize", function () { clearTimeout(t); t = setTimeout(place, 100); });
  document.addEventListener("htmx:afterSettle", place);

  // ---------- Replay ("Take the tour") ----------
  // Contract: a click on any element with [data-tour-start] resets fo:tour:v1 to
  // {done:[], skip:false, replay:true} and goes to /background, or starts step 1 at once when already there.
  function dropCard() {   // remove an open card without marking its step seen (close() would)
    if (!card) return;
    card.remove();
    card = null;
    if (target) {
      target.removeEventListener("click", onTargetUse, true);
      var d = (target.getAttribute("aria-describedby") || "").split(" ").filter(function (x) { return x && x !== "coach-text"; }).join(" ");
      if (d) target.setAttribute("aria-describedby", d); else target.removeAttribute("aria-describedby");
    }
  }
  document.addEventListener("click", function (e) {
    var b = e.target.closest && e.target.closest("[data-tour-start]");
    if (!b) return;
    e.preventDefault();
    var menu = document.getElementById("app-menu");
    if (menu && !menu.hidden && menu.contains(b)) {
      menu.hidden = true;
      var mb = document.getElementById("menu-btn");
      if (mb) mb.setAttribute("aria-expanded", "false");
    }
    dropCard();
    save({ done: [], skip: false, replay: true });
    if (location.pathname !== "/background") { location.assign("/background"); return; }
    if (startTour() && target && card) {
      target.scrollIntoView({ block: "center", behavior: reduced() ? "auto" : "smooth" });
      place();
      var ok = card.querySelector('[data-coach="ok"]');
      if (ok) ok.focus({ preventScroll: true });
    }
  });

  startTour();
  // exposed for checks in the browser console / automated screenshots
  window.foTour = { reset: function () { try { localStorage.removeItem(KEY); } catch (e) {} }, place: place, reduced: reduced };
})();
