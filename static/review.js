// Review screen: links the fact-check rows to the sentences in the letter.
// Click a row (or Enter/Space on its sentence) to select that sentence in the letter; moving the
// caret in the letter marks the matching row with aria-current. Listeners sit on document because
// htmx replaces the whole draft after each save. Does nothing on pages without a draft.
(function () {
  'use strict';

  function rowsOf(draft) {
    return Array.prototype.slice.call(draft.querySelectorAll('.claims .claim[data-sentence]'));
  }

  // Where each body sentence sits in the letter as it is now (unsaved edits included). Searched
  // in order, so a sentence that appears twice maps to the right copy. Missing sentences are skipped.
  function ranges(draft) {
    var ta = draft.querySelector('textarea[name="body"]');
    if (!ta) return [];
    var v = ta.value, from = 0, out = [];
    rowsOf(draft).forEach(function (row) {
      if (row.dataset.in !== 'body') return;
      var s = row.dataset.sentence;
      if (!s) return;
      var i = v.indexOf(s, from);
      if (i < 0) i = v.indexOf(s);
      if (i < 0) return;
      out.push({ row: row, start: i, end: i + s.length });
      if (i >= from) from = i + s.length;
    });
    return out;
  }

  function mark(draft, row) {
    rowsOf(draft).forEach(function (r) {
      if (r === row) r.setAttribute('aria-current', 'true');
      else r.removeAttribute('aria-current');
    });
  }

  // Scroll the textarea so the selection start is visible (setSelectionRange alone does not
  // always scroll), then bring the letter into view on the page.
  function scrollToOffset(ta, start) {
    var cs = window.getComputedStyle(ta);
    var lh = parseFloat(cs.lineHeight);
    if (!lh) lh = parseFloat(cs.fontSize) * 1.5;
    var line = ta.value.slice(0, start).split('\n').length - 1;
    ta.scrollTop = Math.max(0, line * lh - ta.clientHeight / 3);
    ta.scrollIntoView({ block: 'nearest' });
  }

  function show(row) {
    var draft = row.closest('.draft');
    if (!draft) return;
    var s = row.dataset.sentence || '';
    if (row.dataset.in === 'subject') {
      var inp = draft.querySelector('input[name="subject"]');
      if (!inp) return;
      var j = inp.value.indexOf(s);
      inp.focus();
      if (j >= 0) inp.setSelectionRange(j, j + s.length);
      else inp.select();
      inp.scrollIntoView({ block: 'nearest' });
      mark(draft, row);
      return;
    }
    var ta = draft.querySelector('textarea[name="body"]');
    if (!ta) return;
    var hit = ranges(draft).filter(function (x) { return x.row === row; })[0];
    if (!hit) return; // the sentence was edited away; leave the caret where it is
    ta.focus();
    ta.setSelectionRange(hit.start, hit.end);
    scrollToOffset(ta, hit.start);
    mark(draft, row);
  }

  // The row whose sentence holds the caret gets aria-current; none when the caret is elsewhere.
  function syncFromCaret(field) {
    var draft = field.closest('.draft');
    if (!draft) return;
    if (field.name === 'subject') {
      mark(draft, rowsOf(draft).filter(function (r) { return r.dataset.in === 'subject'; })[0] || null);
      return;
    }
    var pos = field.selectionStart;
    var hit = ranges(draft).filter(function (x) { return pos >= x.start && pos <= x.end; })[0];
    mark(draft, hit ? hit.row : null);
  }

  function letterField(el) {
    return el && el.closest && el.closest('.draft') && el.matches('textarea[name="body"], input[name="subject"]') ? el : null;
  }

  document.addEventListener('click', function (e) {
    var t = e.target;
    if (!t.closest) return;
    var f = letterField(t);
    if (f) { syncFromCaret(f); return; }
    if (t.closest('a, button, input, textarea')) return; // citations open their source
    var row = t.closest('.claims .claim[data-sentence]');
    if (row) show(row);
  });

  document.addEventListener('keydown', function (e) {
    var t = e.target;
    if (!t.matches || !t.matches('.claims .claim .text[role="button"]')) return;
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      var row = t.closest('.claim[data-sentence]');
      if (row) show(row);
    }
  });

  ['keyup', 'input', 'focusin', 'select'].forEach(function (type) {
    document.addEventListener(type, function (e) {
      var f = letterField(e.target);
      if (f) syncFromCaret(f);
    });
  });

  // The WhatsApp link carries the letter as it is now, not only as last saved.
  document.addEventListener('input', function (e) {
    var f = letterField(e.target);
    if (!f) return;
    var draft = f.closest('.draft');
    var wa = draft.querySelector('a[data-wa]');
    var subj = draft.querySelector('input[name="subject"]');
    var body = draft.querySelector('textarea[name="body"]');
    if (!wa || !subj || !body) return;
    // Same cap as the server's whatsapp_href (1,500 characters of the body).
    var b = Array.from(body.value.trim());
    var bodyText = b.length > 1500 ? b.slice(0, 1500).join('') + '…' : b.join('');
    var text = 'Can you read this cold email before I send it?\n\nSubject: ' + subj.value.trim() + '\n\n' + bodyText;
    wa.href = 'https://wa.me/?text=' + encodeURIComponent(text);
  });
})();
