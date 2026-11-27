const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const els = {
  library: $('library'), novels: $('novels'), newNovel: $('new-novel'), newTitle: $('new-title'), where: $('where'),
  places: $('places'),
  desk: $('desk'), novelTitle: $('novel-title'), chapters: $('chapters'), addChapter: $('add-chapter'),
  total: $('total'), allNovels: $('all-novels'), page: $('page'),
  writing: $('writing'), number: $('number'), title: $('title'), twin: $('twin'), prose: $('prose'),
  reading: $('reading'), margin: $('margin'), count: $('count'), notesToggle: $('notes-toggle'),
  folio: $('folio'), paging: $('paging'), prev: $('page-prev'), next: $('page-next'),
  contentsToggle: $('contents-toggle'), mode: $('mode'), toast: $('toast'), settings: $('settings'), settingsDone: $('settings-done'),
};

let novel = null;      // { dir, title, chapters: [{ id, title, words }] }
let chapter = null;    // the open chapter, one of novel.chapters
let base = '';         // the open chapter's text as last seen on disk
let lines = [''];      // the open chapter's text, line by line
let notes = [];        // the open chapter's margin notes: { line, text, el }
let notesOn = false;   // whether the margin is showing
let reading = false;
let paged = true;      // when reading: turn pages, or scroll
let pageAt = 0;        // the page showing, counted from zero
let pageCount = 1;
let landOnLast = false; // the next chapter opened should show its last page
let dirty = { text: false, title: false, novel: false, notes: false };
let timer = 0;
let queue = Promise.resolve(true);

const words = (text) => (text.match(/\S+/g) || []).length;
const figure = (n) => n.toLocaleString();
const wordsLabel = (n) => `${figure(n)} ${n === 1 ? 'word' : 'words'}`;
const remember = (key, value) => { try { localStorage.setItem(key, value); } catch {} };
const recall = (key) => { try { return localStorage.getItem(key); } catch { return null; } };
const forget = (key) => { try { localStorage.removeItem(key); } catch {} };

/* ── Messages ─────────────────────────────────────────── */

let toastTimer = 0;
function toast(message, problem = false) {
  clearTimeout(toastTimer);
  els.toast.textContent = message;
  els.toast.classList.toggle('problem', problem);
  els.toast.hidden = false;
  // Problems stay until dismissed; notes leave on their own.
  if (!problem) toastTimer = setTimeout(() => { els.toast.hidden = true; }, 5000);
}
els.toast.addEventListener('click', () => { els.toast.hidden = true; });

/* ── Saving ───────────────────────────────────────────── */

function saveSoon() {
  clearTimeout(timer);
  timer = setTimeout(flush, 400);
}

// Sends everything unsaved to disk, in order. Resolves true when it all landed.
function flush() {
  clearTimeout(timer);
  if (!novel) return queue;
  const dir = novel.dir;
  const jobs = [];
  if (dirty.novel) {
    dirty.novel = false;
    const title = novel.title;
    jobs.push([() => invoke('rename_novel', { dir, title }), 'novel']);
  }
  if (chapter && dirty.title) {
    dirty.title = false;
    const args = { dir, id: chapter.id, title: chapter.title };
    jobs.push([() => invoke('rename_chapter', args), 'title']);
  }
  if (chapter && dirty.text) {
    dirty.text = false;
    const args = { dir, id: chapter.id, text: els.prose.value, base };
    jobs.push([async () => {
      const setAside = await invoke('save_chapter', args);
      base = args.text;
      if (setAside) toast('This chapter was also changed on another device. That version is in the novel’s trash folder.', true);
    }, 'text']);
  }
  if (chapter && dirty.notes) {
    dirty.notes = false;
    const kept = notes.filter((n) => n.text.trim());
    const args = {
      dir,
      id: chapter.id,
      notes: kept.map((n) => ({ line: n.line, quote: (lines[n.line] || '').trim().slice(0, 60), text: n.text })),
    };
    jobs.push([() => invoke('save_notes', args), 'notes']);
  }
  if (!jobs.length) return queue;
  queue = queue.then(async () => {
    let ok = true;
    for (const [job, what] of jobs) {
      try { await job(); } catch (err) {
        dirty[what] = true;
        ok = false;
        toast(`Not saved. ${err}`, true);
      }
    }
    return ok;
  });
  return queue;
}

/* ── Library ──────────────────────────────────────────── */

function row(number, title, figureText) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'row';
  if (number) button.append(span('n', number));
  const t = span('t', title || 'Untitled');
  if (!title) t.classList.add('untitled');
  button.append(t, span('dots', ''), span('w', figureText));
  return button;
}

function span(cls, text) {
  const el = document.createElement('span');
  el.className = cls;
  el.textContent = text;
  return el;
}

async function showLibrary() {
  if (novel && !(await flush())) return;
  novel = null;
  chapter = null;
  forget('acorn.novel');
  let novels = [];
  let info = null;
  let trouble = '';
  try { info = await invoke('library_info'); } catch {}
  try {
    novels = await invoke('list_novels');
  } catch (err) {
    trouble = String(err);
  }
  els.novels.replaceChildren(...novels.map((n) => {
    const li = document.createElement('li');
    const button = row('', n.title, figure(n.words));
    button.addEventListener('click', () => openNovel(n.dir));
    li.append(button);
    return li;
  }));
  renderWhere(info, trouble);
  els.desk.hidden = true;
  els.library.hidden = false;
  els.newTitle.value = '';
  els.newTitle.focus();
}

// Says where the novels are kept and offers the other places they could be.
// If the folder can't be opened, says so here and offers the ways out.
function renderWhere(info, trouble) {
  const place = info?.place;
  const offer = (label, act) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = label;
    button.addEventListener('click', act);
    return button;
  };
  els.where.classList.toggle('trouble', Boolean(trouble));
  if (trouble) {
    const blocked = /not permitted|permission denied/i.test(trouble);
    els.where.textContent = blocked
      ? `macOS is not letting Acorn open its folder, ${info?.path || 'Acorn'}. Choose that folder again to give Acorn access, or allow Acorn under Files & Folders in Privacy settings and reopen it.`
      : `Acorn couldn’t open its folder, ${info?.path || 'Acorn'}. ${trouble}`;
    els.places.replaceChildren(
      offer('Choose the folder…', () => moveLibrary('choose')),
      ...(blocked ? [offer('Open Privacy settings', () => invoke('open_privacy_settings'))] : []),
    );
    return;
  }
  els.where.textContent = {
    icloud: 'Your novels sync through iCloud Drive, in the Acorn folder.',
    google: 'Your novels sync through Google Drive, in the Acorn folder.',
    documents: 'Your novels are in Documents, in the Acorn folder. They are not synced.',
  }[place] || `Your novels are in ${info?.path || 'the Acorn folder'}.`;
  const offers = [];
  if (place !== 'google') offers.push(offer('Sync with Google Drive', () => {
    if (info?.google) return moveLibrary('google');
    toast('Google Drive for desktop isn’t set up on this Mac. Install it from google.com/drive/download, sign in, then choose this again.', true);
  }));
  if (place !== 'icloud' && info?.icloud) offers.push(offer('Sync with iCloud Drive', () => moveLibrary('icloud')));
  offers.push(offer('Choose a folder…', () => moveLibrary('choose')));
  offers.push(offer('Show in Finder', showInFinder));
  els.places.replaceChildren(...offers);
}

async function moveLibrary(place) {
  try {
    const moved = await invoke('move_library', { place });
    if (moved.cancelled) return;
    await showLibrary();
    if (moved.copied) {
      const n = moved.copied === 1 ? '1 novel was' : `${moved.copied} novels were`;
      toast(`${n} copied to the new folder. The originals are still in the old one.`);
    }
  } catch (err) {
    toast(`Couldn’t use that folder. ${err}`, true);
  }
}

els.newNovel.addEventListener('submit', async (event) => {
  event.preventDefault();
  const title = els.newTitle.value.trim();
  if (!title) return els.newTitle.focus();
  try {
    openNovel(await invoke('create_novel', { title }), 'title');
  } catch (err) {
    toast(`Couldn’t start the novel. ${err}`, true);
  }
});

/* ── A novel and its contents ─────────────────────────── */

async function openNovel(dir, focus = 'end') {
  try {
    novel = await invoke('open_novel', { dir });
  } catch (err) {
    novel = null;
    return showLibrary();
  }
  remember('acorn.novel', dir);
  els.novelTitle.value = novel.title;
  els.library.hidden = true;
  els.desk.hidden = false;
  chapter = null;
  await openChapter(recall(`acorn.chapter.${dir}`), focus);
}

function renderContents() {
  const only = novel.chapters.length === 1;
  els.chapters.replaceChildren(...novel.chapters.map((c, i) => {
    const li = document.createElement('li');
    li.dataset.id = c.id;
    li.classList.toggle('current', c === chapter);
    const button = row(String(i + 1), c.title, figure(c.words));
    if (c === chapter) button.setAttribute('aria-current', 'true');
    li.append(button);
    if (!only) {
      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'del';
      del.textContent = 'Delete';
      del.setAttribute('aria-label', `Delete chapter ${i + 1}`);
      li.append(del);
    }
    return li;
  }));
  els.chapters.querySelector('.current')?.scrollIntoView({ block: 'nearest' });
  renderTotals();
}

function renderTotals() {
  const total = novel.chapters.reduce((sum, c) => sum + c.words, 0);
  els.total.textContent = wordsLabel(total);
  els.count.textContent = chapter ? wordsLabel(chapter.words) : '';
}

// Opens a chapter. `focus` is where the cursor goes: 'end' to carry on
// writing where the text stops, 'start', or 'title' for a new chapter.
async function openChapter(id, focus = 'start') {
  if (!(await flush())) return;
  const next = novel.chapters.find((c) => c.id === id) || novel.chapters[0];
  let text;
  try {
    text = await invoke('read_chapter', { dir: novel.dir, id: next.id });
  } catch (err) {
    return toast(`Couldn’t open the chapter. ${err}`, true);
  }
  let found = [];
  try {
    found = await invoke('read_notes', { dir: novel.dir, id: next.id });
  } catch (err) {
    toast(`Couldn’t open this chapter’s margin notes. ${err}`, true);
  }
  chapter = next;
  base = text;
  remember(`acorn.chapter.${novel.dir}`, chapter.id);
  els.title.value = chapter.title;
  setProse(text);
  notes = anchored(found);
  pageAt = landOnLast ? Infinity : 0;
  landOnLast = false;
  renderContents();
  renderSheet();
  renderNotes();
  els.page.scrollTop = 0;
  if (reading) return;
  if (focus === 'title') return els.title.focus();
  const at = focus === 'end' ? text.length : 0;
  els.prose.focus({ preventScroll: true });
  els.prose.setSelectionRange(at, at);
  if (focus === 'end') els.page.scrollTop = els.page.scrollHeight;
}

function twinLine(text) {
  const div = document.createElement('div');
  div.textContent = text || '\u200b'; // an empty line still takes up a line
  return div;
}

function setProse(text) {
  els.prose.value = text;
  lines = text.split('\n');
  els.twin.replaceChildren(...lines.map(twinLine));
}

// How many lines two versions of the text share at the start and at the end.
function shared(old, now) {
  const most = Math.min(old.length, now.length);
  let head = 0;
  while (head < most && old[head] === now[head]) head += 1;
  let tail = 0;
  while (tail < most - head && old[old.length - 1 - tail] === now[now.length - 1 - tail]) tail += 1;
  return { head, tail };
}

// Follows an edit: only the lines that changed are rebuilt in the twin, and
// each margin note stays with its paragraph as lines are added or removed.
function proseChanged() {
  const now = els.prose.value.split('\n');
  const { head, tail } = shared(lines, now);
  const oldEnd = lines.length - tail;
  const newEnd = now.length - tail;
  for (let i = head; i < oldEnd; i += 1) els.twin.children[head].remove();
  const after = els.twin.children[head] || null;
  for (let i = head; i < newEnd; i += 1) els.twin.insertBefore(twinLine(now[i]), after);
  for (const note of notes) {
    if (note.line < head) continue;
    if (note.line >= oldEnd) note.line += now.length - lines.length;
    else note.line = Math.min(note.line, Math.max(head, newEnd - 1));
    note.line = Math.max(0, Math.min(note.line, now.length - 1));
  }
  lines = now;
  if (notes.length) dirty.notes = true;
}

function renderSheet() {
  const n = novel.chapters.indexOf(chapter) + 1;
  els.number.textContent = `Chapter ${n}`;
  els.writing.hidden = reading;
  els.reading.hidden = !reading;
  els.mode.textContent = reading ? 'Write' : 'Read';
  if (reading) renderReading(n);
  layoutPages();
}

els.prose.addEventListener('input', () => {
  proseChanged();
  chapter.words = words(els.prose.value);
  const li = els.chapters.querySelector('.current .w');
  if (li) li.textContent = figure(chapter.words);
  renderTotals();
  dirty.text = true;
  document.body.classList.add('typing');
  layoutNotes();
  saveSoon();
});

els.title.addEventListener('input', () => {
  chapter.title = els.title.value.trim();
  const t = els.chapters.querySelector('.current .t');
  if (t) {
    t.textContent = chapter.title || 'Untitled';
    t.classList.toggle('untitled', !chapter.title);
  }
  dirty.title = true;
  saveSoon();
});

els.title.addEventListener('keydown', (event) => {
  if (event.key === 'Enter' || event.key === 'ArrowDown') {
    event.preventDefault();
    els.prose.focus();
    els.prose.setSelectionRange(0, 0);
  }
});

els.novelTitle.addEventListener('input', () => {
  novel.title = els.novelTitle.value.trim() || 'Untitled';
  dirty.novel = true;
  saveSoon();
});

els.novelTitle.addEventListener('keydown', (event) => {
  if (event.key === 'Enter') els.novelTitle.blur();
});

document.addEventListener('mousemove', () => document.body.classList.remove('typing'));
window.addEventListener('blur', flush);

/* ── Structuring: add, delete, reorder ────────────────── */

async function addChapter() {
  if (!novel || !(await flush())) return;
  try {
    const id = await invoke('create_chapter', { dir: novel.dir, title: '', after: chapter?.id });
    novel = await invoke('open_novel', { dir: novel.dir });
    chapter = null;
    if (reading) reading = false;
    await openChapter(id, 'title');
  } catch (err) {
    toast(`Couldn’t add a chapter. ${err}`, true);
  }
}

async function deleteChapter(id) {
  if (!(await flush())) return;
  const at = novel.chapters.findIndex((c) => c.id === id);
  const neighbour = novel.chapters[at + 1] || novel.chapters[at - 1];
  const stay = chapter.id === id ? neighbour.id : chapter.id;
  try {
    await invoke('delete_chapter', { dir: novel.dir, id });
    novel = await invoke('open_novel', { dir: novel.dir });
    chapter = null;
    await openChapter(stay);
    toast('Chapter deleted. Its text is kept in the novel’s trash folder.');
  } catch (err) {
    toast(`Couldn’t delete the chapter. ${err}`, true);
  }
}

async function moveChapter(from, to) {
  if (to < 0 || to >= novel.chapters.length || from === to) return;
  const before = novel.chapters.slice();
  novel.chapters.splice(to, 0, novel.chapters.splice(from, 1)[0]);
  renderContents();
  renderSheet();
  try {
    await invoke('reorder_chapters', { dir: novel.dir, ids: novel.chapters.map((c) => c.id) });
  } catch (err) {
    novel.chapters = before;
    renderContents();
    renderSheet();
    toast(`Couldn’t move the chapter. ${err}`, true);
  }
}

function step(by) {
  if (!novel) return;
  const next = novel.chapters[novel.chapters.indexOf(chapter) + by];
  if (next) openChapter(next.id);
}

els.addChapter.addEventListener('click', addChapter);
els.contentsToggle.addEventListener('click', () => toggleContents());
els.allNovels.addEventListener('click', showLibrary);

// Click a chapter to open it; drag it to move it.
els.chapters.addEventListener('pointerdown', (event) => {
  const li = event.target.closest('li');
  if (!li || event.button !== 0) return;
  const del = event.target.closest('.del');
  if (del) return;
  const from = [...els.chapters.children].indexOf(li);
  const startY = event.clientY;
  let dragging = false;
  let to = from;

  const clear = () => {
    els.chapters.classList.remove('sorting', 'drop-end');
    for (const r of els.chapters.children) r.classList.remove('lifted', 'drop-before');
  };
  const move = (ev) => {
    if (!dragging && Math.abs(ev.clientY - startY) < 5) return;
    dragging = true;
    const rows = [...els.chapters.children];
    to = rows.findIndex((r) => {
      const box = r.getBoundingClientRect();
      return ev.clientY < box.top + box.height / 2;
    });
    if (to < 0) to = rows.length;
    clear();
    els.chapters.classList.add('sorting');
    li.classList.add('lifted');
    rows.forEach((r, i) => r.classList.toggle('drop-before', i === to));
    els.chapters.classList.toggle('drop-end', to === rows.length);
  };
  const up = () => {
    window.removeEventListener('pointermove', move);
    window.removeEventListener('pointerup', up);
    window.removeEventListener('pointercancel', up);
    clear();
    if (dragging) moveChapter(from, to > from ? to - 1 : to);
  };
  window.addEventListener('pointermove', move);
  window.addEventListener('pointerup', up);
  window.addEventListener('pointercancel', up);
});

els.chapters.addEventListener('click', (event) => {
  const li = event.target.closest('li');
  if (!li) return;
  const del = event.target.closest('.del');
  if (!del) return openChapter(li.dataset.id);
  // Deleting takes two clicks: the first one asks.
  if (del.classList.contains('sure')) return deleteChapter(li.dataset.id);
  del.classList.add('sure');
  del.textContent = 'Delete?';
  li.addEventListener('mouseleave', () => {
    del.classList.remove('sure');
    del.textContent = 'Delete';
  }, { once: true });
});

/* ── Reading ──────────────────────────────────────────── */

// Curls straight quotes and joins double hyphens into dashes, for reading only.
// The words on disk stay exactly as typed.
function typeset(text) {
  return text
    .replace(/(^|[\s(\[{—–*_])"/g, '$1“')
    .replace(/"/g, '”')
    .replace(/(^|[\s(\[{—–*_“])'/g, '$1‘')
    .replace(/'/g, '’')
    .replace(/--/g, '—');
}

// Turns *emphasis* and **strong** marks into real italics and bold.
function inline(text) {
  text = typeset(text);
  const out = document.createDocumentFragment();
  const marks = /(\*\*|__)(?=\S)(.+?)(?<=\S)\1|(\*|_)(?=\S)(.+?)(?<=\S)\3/g;
  let last = 0;
  for (const m of text.matchAll(marks)) {
    out.append(text.slice(last, m.index));
    const el = document.createElement(m[1] ? 'strong' : 'em');
    el.textContent = m[2] ?? m[4];
    out.append(el);
    last = m.index + m[0].length;
  }
  out.append(text.slice(last));
  return out;
}

function renderReading(n) {
  const header = document.createElement('header');
  header.append(span('numeral', String(n)));
  if (chapter.title) {
    const h2 = document.createElement('h2');
    h2.textContent = chapter.title;
    header.append(h2);
  }
  const body = [];
  let blanks = 0;
  let flush = true;       // the next paragraph starts without an indent
  let afterBreak = false; // …and with space above it
  for (const [at, line] of lines.entries()) {
    const text = line.trim();
    if (!text) { blanks += 1; continue; }
    const p = document.createElement('p');
    p.dataset.line = at;
    // A line of only asterisks, dashes or a # marks a scene break.
    if (/^([*#~—–-]\s*){1,5}$/.test(text)) {
      p.className = 'break';
      p.textContent = '***';
      body.push(p);
      blanks = 0;
      flush = true;
      afterBreak = false;
      continue;
    }
    // So do two or more empty lines in a row.
    if (blanks >= 2 && body.length) { flush = true; afterBreak = true; }
    if (!body.length && /^\p{L}/u.test(text)) p.classList.add('opening');
    if (flush) p.classList.add('flush');
    if (afterBreak) p.classList.add('after-break');
    p.append(inline(text));
    body.push(p);
    blanks = 0;
    flush = false;
    afterBreak = false;
  }
  if (!body.length) {
    const p = document.createElement('p');
    p.className = 'empty';
    p.textContent = 'Nothing written here yet.';
    body.push(p);
  }
  const flow = document.createElement('div');
  flow.className = 'flow';
  flow.append(header, ...body);
  els.reading.replaceChildren(flow);
  const next = novel.chapters[n];
  if (next) {
    const onward = document.createElement('button');
    onward.type = 'button';
    onward.className = 'onward';
    onward.append(`Chapter ${n + 1}`);
    if (next.title) {
      const b = document.createElement('b');
      b.textContent = next.title;
      onward.append(b);
    }
    onward.addEventListener('click', () => openChapter(next.id));
    flow.append(onward);
  }
}

function toggleReading() {
  if (!novel) return;
  reading = !reading;
  pageAt = 0;
  renderSheet();
  els.page.scrollTop = 0;
  if (!reading) els.prose.focus({ preventScroll: true });
}

els.mode.addEventListener('click', toggleReading);

/* ── Reading in pages ─────────────────────────────────── */

const PAGE_GAP = 64; // the space between one page and the next, in pixels

// Sets the chapter out in pages and shows the current one. In scroll mode,
// or when writing, it puts things back to one long sheet.
function layoutPages() {
  const on = reading && paged;
  document.body.classList.toggle('paged', on);
  els.folio.hidden = !on;
  els.prev.hidden = !on;
  els.next.hidden = !on;
  els.paging.hidden = !reading;
  els.paging.textContent = paged ? 'Scroll' : 'Pages';
  const flow = els.reading.firstElementChild;
  if (flow && !on) flow.removeAttribute('style');
  if (flow && on) {
    els.page.scrollTop = 0;
    const width = els.reading.clientWidth;
    flow.style.columnWidth = `${width}px`;
    flow.style.columnGap = `${PAGE_GAP}px`;
    pageCount = Math.max(1, Math.round((flow.scrollWidth + PAGE_GAP) / (width + PAGE_GAP)));
    pageAt = Math.min(Math.max(pageAt, 0), pageCount - 1);
    flow.style.transform = `translateX(${-pageAt * (width + PAGE_GAP)}px)`;
    els.folio.textContent = `Page ${pageAt + 1} of ${pageCount}`;
  }
  layoutNotes();
}

// Turns forward or back. Past the last page is the next chapter; before
// the first is the end of the chapter before.
function turn(by) {
  if (!novel || !(reading && paged)) return;
  const to = pageAt + by;
  const at = novel.chapters.indexOf(chapter);
  if (to >= pageCount) {
    if (novel.chapters[at + 1]) openChapter(novel.chapters[at + 1].id);
  } else if (to < 0) {
    if (!novel.chapters[at - 1]) return;
    landOnLast = true;
    openChapter(novel.chapters[at - 1].id);
  } else {
    pageAt = to;
    layoutPages();
  }
}

function setPaging(on) {
  paged = on;
  remember('acorn.paging', on ? 'pages' : 'scroll');
  pageAt = 0;
  layoutPages();
}

els.paging.addEventListener('click', () => setPaging(!paged));
els.prev.addEventListener('click', () => turn(-1));
els.next.addEventListener('click', () => turn(1));

document.addEventListener('keydown', (event) => {
  if (!(reading && paged) || !els.settings.hidden) return;
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  if (event.target.matches?.('textarea, input')) return;
  const forward = ['ArrowRight', 'PageDown'].includes(event.key) || (event.key === ' ' && !event.shiftKey);
  const back = ['ArrowLeft', 'PageUp'].includes(event.key) || (event.key === ' ' && event.shiftKey);
  if (!forward && !back) return;
  event.preventDefault();
  turn(forward ? 1 : -1);
});

// A swipe or a turn of the wheel turns one page, then rests a moment so
// the tail of the gesture doesn't turn another.
let wheelSum = 0;
let wheelLast = 0;
let wheelRest = 0;
els.page.addEventListener('wheel', (event) => {
  if (!(reading && paged)) return;
  event.preventDefault();
  const now = Date.now();
  if (now < wheelRest) return;
  if (now - wheelLast > 200) wheelSum = 0;
  wheelLast = now;
  wheelSum += Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
  if (Math.abs(wheelSum) < 60) return;
  turn(wheelSum > 0 ? 1 : -1);
  wheelSum = 0;
  wheelRest = now + 700;
}, { passive: false });

/* ── Margin notes ─────────────────────────────────────── */

// Notes as read from disk, each put back beside its paragraph. If lines have
// moved since the note was saved, it looks for the line that starts as its
// paragraph did, nearest to where it was.
function anchored(found) {
  return found.map(({ line, quote, text }) => {
    const last = lines.length - 1;
    let at = Math.min(line, last);
    if (quote && !lines[at].trim().startsWith(quote)) {
      let best = -1;
      lines.forEach((l, i) => {
        if (l.trim().startsWith(quote) && (best < 0 || Math.abs(i - line) < Math.abs(best - line))) best = i;
      });
      if (best >= 0) at = best;
    }
    return { line: at, text };
  });
}

// The things on the page that notes line up with, and the line each stands for.
function anchors() {
  if (!reading) return [...els.twin.children].map((el, line) => ({ el, line }));
  return [...els.reading.querySelectorAll('p[data-line]')].map((el) => ({ el, line: Number(el.dataset.line) }));
}

const pageY = (el) => el.getBoundingClientRect().top - els.page.getBoundingClientRect().top + els.page.scrollTop;

// Where an anchor sits: how far down the page, and whether it is on the
// page now showing (always, unless reading in pages).
function place(el) {
  const flow = els.reading.firstElementChild;
  if (!(reading && paged && flow)) return { y: pageY(el), shown: true };
  // A paragraph split across two pages belongs to the page it starts on.
  const box = el.getClientRects()[0] || el.getBoundingClientRect();
  const across = box.left - flow.getBoundingClientRect().left;
  return {
    y: box.top - els.page.getBoundingClientRect().top,
    shown: Math.round(across / (els.reading.clientWidth + PAGE_GAP)) === pageAt,
  };
}

function noteField(note) {
  const field = document.createElement('textarea');
  field.className = 'note';
  field.rows = 1;
  field.value = note.text;
  field.placeholder = 'Note';
  field.spellcheck = true;
  field.setAttribute('aria-label', 'Margin note');
  field.addEventListener('input', () => {
    note.text = field.value;
    dirty.notes = true;
    layoutNotes();
    renderNotesToggle();
    saveSoon();
  });
  // A note left empty goes away.
  field.addEventListener('blur', () => {
    if (note.text.trim() || !notes.includes(note)) return;
    notes = notes.filter((n) => n !== note);
    field.remove();
    dirty.notes = true;
    layoutNotes();
    renderNotesToggle();
    saveSoon();
  });
  field.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape') return;
    field.blur();
    if (!reading) els.prose.focus({ preventScroll: true });
  });
  note.el = field;
  return field;
}

function renderNotes() {
  els.margin.replaceChildren(...notes.map(noteField));
  renderNotesToggle();
  layoutNotes();
}

function renderNotesToggle() {
  const n = notes.filter((note) => note.text.trim()).length;
  els.notesToggle.textContent = notesOn ? 'Hide notes' : n ? `${n} ${n === 1 ? 'note' : 'notes'}` : 'Notes';
}

// Puts each note level with its paragraph, moving it down only as far as
// it must to clear the note above.
function layoutNotes() {
  const on = notesOn && Boolean(novel && chapter);
  els.margin.hidden = !on;
  if (!on) return;
  const sheet = reading ? els.reading : els.writing;
  els.margin.style.left = `${sheet.offsetLeft + sheet.offsetWidth}px`;
  els.margin.style.height = `${sheet.offsetHeight}px`;
  const marks = anchors();
  const nudge = 6; // the note's smaller type sits lower in the line
  const spot = (line) => {
    let mark = marks[0];
    for (const m of marks) { if (m.line > line) break; mark = m; }
    return mark ? place(mark.el) : { y: 0, shown: true };
  };
  let hint = els.margin.querySelector('.hint');
  if (!notes.length) {
    if (!hint) {
      hint = document.createElement('p');
      hint.className = 'hint';
      hint.textContent = 'Click here, beside a paragraph, to leave a note.';
      els.margin.append(hint);
    }
    const first = marks.map((m) => place(m.el)).find((p) => p.shown);
    hint.style.top = `${(first?.y ?? 0) + nudge}px`;
    return;
  }
  hint?.remove();
  let floor = 0;
  for (const note of [...notes].sort((a, b) => a.line - b.line)) {
    const field = note.el;
    if (!field) continue; // its field is made a moment later, by renderNotes
    const { y, shown } = spot(note.line);
    field.hidden = !shown;
    if (!shown) continue;
    field.style.height = 'auto';
    field.style.height = `${field.scrollHeight}px`;
    const top = Math.max(y + nudge, floor);
    field.style.top = `${top}px`;
    floor = top + field.offsetHeight + 12;
  }
}

function showNotes(on) {
  notesOn = on;
  document.body.classList.toggle('notes-on', on);
  remember('acorn.notes', on ? 'shown' : 'hidden');
  renderNotesToggle();
  layoutPages();
}

// Opens the note beside a line, starting one if there is none.
function addNote(line) {
  if (!novel || !chapter) return;
  // A note belongs to a paragraph, so step back over empty lines.
  while (line > 0 && !lines[line].trim()) line -= 1;
  if (!notesOn) showNotes(true);
  let note = notes.find((n) => n.line === line);
  if (!note) {
    note = { line, text: '' };
    notes.push(note);
    els.margin.append(noteField(note));
    layoutNotes();
  }
  note.el.focus({ preventScroll: true });
  note.el.scrollIntoView({ block: 'nearest' });
}

// The line the cursor is on, or the top of what's in view when reading.
function currentLine() {
  if (!reading && document.activeElement === els.prose) {
    return els.prose.value.slice(0, els.prose.selectionStart).split('\n').length - 1;
  }
  return lineAt(els.page.scrollTop + els.page.clientHeight / 3);
}

function lineAt(y) {
  let line = null;
  for (const mark of anchors()) {
    const spot = place(mark.el);
    if (!spot.shown) continue;
    if (line === null) line = mark.line;
    if (spot.y > y) break;
    line = mark.line;
  }
  return line ?? 0;
}

// Clicking the empty margin starts a note beside the paragraph at that height.
els.margin.addEventListener('mousedown', (event) => {
  if (event.target !== els.margin) return;
  event.preventDefault();
  addNote(lineAt(event.clientY - els.page.getBoundingClientRect().top + els.page.scrollTop));
});

els.notesToggle.addEventListener('click', () => showNotes(!notesOn));
new ResizeObserver(() => layoutPages()).observe(els.page);

/* ── Sync: pick up changes made on another device ─────── */

async function refresh() {
  if (!novel || dirty.text || dirty.title || dirty.novel || dirty.notes) return;
  if (document.activeElement === els.novelTitle || els.margin.contains(document.activeElement)) return;
  await queue;
  const dir = novel.dir;
  const id = chapter?.id;
  try {
    const fresh = await invoke('open_novel', { dir });
    const still = fresh.chapters.find((c) => c.id === id);
    const text = still ? await invoke('read_chapter', { dir, id }) : null;
    const found = still ? await invoke('read_notes', { dir, id }) : [];
    // Typing may have started while the disk was being read.
    if (novel?.dir !== dir || chapter?.id !== id || dirty.text || dirty.title || dirty.novel || dirty.notes) return;
    if (els.margin.contains(document.activeElement)) return;
    novel = fresh;
    els.novelTitle.value = novel.title;
    if (!still) { chapter = null; return openChapter(null); }
    chapter = still;
    if (document.activeElement !== els.title) els.title.value = chapter.title;
    if (text !== base) {
      base = text;
      const caret = els.prose.selectionStart;
      setProse(text);
      els.prose.setSelectionRange(caret, caret);
    }
    const fresh_notes = anchored(found);
    const same = (a, b) => a.length === b.length && a.every((n, i) => n.line === b[i].line && n.text === b[i].text);
    renderContents();
    renderSheet();
    if (same(fresh_notes, notes)) layoutNotes();
    else { notes = fresh_notes; renderNotes(); }
  } catch {
    // The folder may be mid-sync; the next look will catch up.
  }
}

window.addEventListener('focus', refresh);
setInterval(() => { if (document.hasFocus()) refresh(); }, 20000);

/* ── Typing aids ──────────────────────────────────────── */

// Replaces part of a text field the way typing would, so Undo still works.
function retype(field, start, end, text) {
  field.focus({ preventScroll: true });
  field.setSelectionRange(start, end);
  document.execCommand('insertText', false, text);
}

// Two hyphens typed in a row become an em dash.
document.addEventListener('beforeinput', (event) => {
  const field = event.target;
  if (event.inputType !== 'insertText' || event.data !== '-') return;
  if (!field.matches?.('textarea, input[type="text"]')) return;
  const at = field.selectionStart;
  if (at !== field.selectionEnd || field.value[at - 1] !== '-') return;
  event.preventDefault();
  retype(field, at - 1, at, '—');
});

// Italics are written as *asterisks* around the words, and shown as real
// italics when reading. This puts the asterisks around the selection, or
// takes them away if they are already there.
function italicize() {
  const field = document.activeElement;
  if (field !== els.prose && !field?.classList?.contains('note')) return;
  const { value, selectionStart: from, selectionEnd: to } = field;
  const chosen = value.slice(from, to);
  const single = (text, i) => text[i] === '*' && text[i - 1] !== '*' && text[i + 1] !== '*';
  if (!chosen && value.slice(from - 1, from + 1) === '**' && value[from - 2] !== '*' && value[from + 1] !== '*') {
    // An empty pair, just made: take it back.
    retype(field, from - 1, from + 1, '');
  } else if (chosen.length > 1 && single(chosen, 0) && single(chosen, chosen.length - 1)) {
    retype(field, from, to, chosen.slice(1, -1));
    field.setSelectionRange(from, to - 2);
  } else if (single(value, from - 1) && single(value, to)) {
    retype(field, from - 1, to + 1, chosen);
    field.setSelectionRange(from - 1, to - 1);
  } else {
    // Keep the asterisks tight against the words, not against spaces.
    const lead = chosen.length - chosen.trimStart().length;
    const trail = chosen.length - chosen.trimEnd().length;
    const core = chosen.trim();
    if (!core && chosen) return;
    retype(field, from + lead, to - trail, `*${core}*`);
    field.setSelectionRange(from + lead + 1, to - trail + 1);
  }
}

async function showInFinder() {
  try {
    await invoke('show_in_finder', { dir: novel?.dir ?? null });
  } catch (err) {
    toast(`Couldn’t show the folder. ${err}`, true);
  }
}

/* ── Settings ─────────────────────────────────────────── */

// 'light' or 'dark' holds the look whatever the Mac is set to;
// 'system' follows the Mac.
function applyTheme(theme) {
  if (theme === 'light' || theme === 'dark') {
    document.documentElement.dataset.theme = theme;
    remember('acorn.theme', theme);
  } else {
    delete document.documentElement.dataset.theme;
    forget('acorn.theme');
  }
}

const settings = {
  theme: { get: () => recall('acorn.theme') || 'system', set: applyTheme },
  notes: { get: () => (notesOn ? 'shown' : 'hidden'), set: (value) => showNotes(value === 'shown') },
  paging: { get: () => (paged ? 'pages' : 'scroll'), set: (value) => setPaging(value === 'pages') },
};

function renderSettings() {
  for (const group of els.settings.querySelectorAll('.choices')) {
    const current = settings[group.dataset.setting].get();
    for (const button of group.children) button.setAttribute('aria-pressed', String(button.dataset.value === current));
  }
}

let beforeSettings = null;
function openSettings() {
  if (!els.settings.hidden) return closeSettings();
  beforeSettings = document.activeElement;
  renderSettings();
  els.settings.hidden = false;
  els.settingsDone.focus();
}

function closeSettings() {
  els.settings.hidden = true;
  beforeSettings?.focus?.({ preventScroll: true });
}

els.settings.addEventListener('click', (event) => {
  const choice = event.target.closest('.choices button');
  if (choice) {
    settings[choice.parentElement.dataset.setting].set(choice.dataset.value);
    return renderSettings();
  }
  // Clicking outside the card, or Done, closes it.
  if (event.target === els.settings || event.target === els.settingsDone) closeSettings();
});

document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !els.settings.hidden) closeSettings();
});

/* ── Menus and quitting ───────────────────────────────── */

function toggleContents() {
  const hidden = document.body.classList.toggle('no-contents');
  remember('acorn.contents', hidden ? 'hidden' : 'shown');
}

async function exportManuscript() {
  if (!novel || !(await flush())) return;
  try {
    await invoke('export_manuscript', { dir: novel.dir });
    toast('Manuscript exported. It’s in the novel’s folder, shown in Finder.');
  } catch (err) {
    toast(`Couldn’t export the manuscript. ${err}`, true);
  }
}

async function exportArchive() {
  if (!novel || !(await flush())) return;
  try {
    const path = await invoke('export_archive', { dir: novel.dir });
    if (path) toast('Zip exported, shown in Finder. It holds the manuscript, each chapter, and your margin notes.');
  } catch (err) {
    toast(`Couldn’t export the zip. ${err}`, true);
  }
}

const menu = {
  'library': showLibrary,
  'export': exportManuscript,
  'export-zip': exportArchive,
  'add-note': () => addNote(currentLine()),
  'notes': () => novel && showNotes(!notesOn),
  'settings': openSettings,
  'italic': italicize,
  'paging': () => setPaging(!paged),
  'finder': showInFinder,
  'new-chapter': addChapter,
  'previous': () => step(-1),
  'next': () => step(1),
  'move-up': () => novel && moveChapter(novel.chapters.indexOf(chapter), novel.chapters.indexOf(chapter) - 1),
  'move-down': () => novel && moveChapter(novel.chapters.indexOf(chapter), novel.chapters.indexOf(chapter) + 1),
  'read': toggleReading,
  'contents': toggleContents,
};

listen('menu', (event) => menu[event.payload]?.());

// Closing the window or quitting comes here first, so nothing is lost.
listen('save-and-quit', async () => {
  if (await flush()) invoke('quit');
});

/* ── Start ────────────────────────────────────────────── */

applyTheme(recall('acorn.theme'));
paged = recall('acorn.paging') !== 'scroll';
if (recall('acorn.contents') === 'hidden') document.body.classList.add('no-contents');
if (recall('acorn.notes') === 'shown') showNotes(true);
const last = recall('acorn.novel');
(last ? openNovel(last) : showLibrary()).finally(() => invoke('ready'));
