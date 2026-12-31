// Shared by all screens: talking to the app, small DOM helpers, live job states.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

export const $ = id => document.getElementById(id);
export const call = invoke;
export const onEvent = listen;

export function el(tag, className = '', text = '') {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text) e.textContent = text;
  return e;
}

export function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('class', 'i');
  svg.setAttribute('aria-hidden', 'true');
  const use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
  use.setAttribute('href', '#i-' + name);
  svg.append(use);
  return svg;
}

export function button(text, onclick, className = '') {
  const b = el('button', className, text);
  b.type = 'button';
  b.onclick = onclick;
  return b;
}

export function iconButton(name, label, onclick) {
  const b = button('', onclick, 'icon');
  b.append(icon(name));
  b.title = label;
  b.setAttribute('aria-label', label);
  return b;
}

export const clock = s => {
  if (!s) return '';
  s = Math.round(s);
  const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, sec = String(s % 60).padStart(2, '0');
  return h ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`;
};

export const plural = (n, word) => `${n.toLocaleString('en')} ${word}${n === 1 ? '' : 's'}`;

/** Text of an error from the app, or of a mistake in this code. */
export const problem = e => e?.message ?? String(e);

export function say(id, text = '', bad = false, detail = '') {
  const p = $(id);
  p.textContent = text;
  p.title = detail;
  p.classList.toggle('bad', bad);
}

export function banner(text) {
  $('banner').firstElementChild.textContent = text;
  $('banner').hidden = !text;
}

export const reveal = path => call('reveal', { path }).catch(e => banner(problem(e)));

// ---- Settings -------------------------------------------------------------

export let settings = {};
const settingsWatchers = [];
export const watchSettings = f => settingsWatchers.push(f);

export function setSettings(s) {
  settings = s;
  settingsWatchers.forEach(f => f());
}

export async function change(patch) {
  const next = { ...settings, ...patch };
  try {
    await call('save_settings', { settings: next });
    setSettings(next);
  } catch (e) {
    setSettings(settings);
    banner(problem(e));
  }
}

export const FORMATS = [['mp3', 'MP3'], ['m4a', 'M4A'], ['flac', 'FLAC'], ['wav', 'WAV']];
export const QUALITIES = [['V0', 'V0'], ['320', '320'], ['256', '256'], ['192', '192']];
export const formatName = (f, q) => FORMATS.find(x => x[0] === f)[1] + (f === 'mp3' ? ' ' + q : '');

/** A row of choices tied to one setting. */
export function segments(id, choices, key) {
  for (const [value, label] of choices) {
    const l = el('label'), input = el('input');
    input.type = 'radio';
    input.name = id;
    input.value = value;
    input.onchange = () => change({ [key]: value });
    l.append(input, label);
    $(id).append(l);
  }
  watchSettings(() => $(id).querySelectorAll('input').forEach(i => { i.checked = i.value === settings[key]; }));
}

export function folderButton(id, key) {
  const text = el('span');
  $(id).append(icon('folder'), text);
  $(id).onclick = async () => {
    const folder = await call('pick_folder', { current: settings[key] });
    if (folder) change({ [key]: folder });
  };
  watchSettings(() => { text.textContent = settings[key]; });
}

// ---- Jobs -----------------------------------------------------------------

/** Newest state of every job this session, by "queue:id". */
export const jobs = new Map();
const jobWatchers = [];
export const watchJobs = f => jobWatchers.push(f);
export const jobOf = (queue, id) => jobs.get(queue + ':' + id);
export const isActive = j => ['waiting', 'downloading', 'converting'].includes(j?.state);
export const canRetry = j => ['failed', 'stopped'].includes(j?.state);

let changed = new Set();
export function listenForJobs() {
  return listen('job', ({ payload }) => {
    const key = payload.queue + ':' + payload.id;
    jobs.set(key, payload);
    // Many updates can arrive between two frames; draw once.
    if (!changed.size) {
      setTimeout(() => {
        const now = changed;
        changed = new Set();
        jobWatchers.forEach(f => f(now));
      }, 50);
    }
    changed.add(key);
  });
}
