import {
  $, FORMATS, QUALITIES, banner, button, call, canRetry, change, el, folderButton, formatName, iconButton, isActive, jobOf, jobs, listenForJobs, onEvent,
  plural, problem, reveal, say, segments, setSettings, settings, watchJobs, watchSettings,
} from './core.js';
import { TrackList } from './tracklist.js';

// ---- Screens --------------------------------------------------------------

export function show(screen) {
  document.querySelectorAll('main > section').forEach(s => { s.hidden = s.id !== screen; });
  document.querySelectorAll('[data-screen]').forEach(b => {
    if (b.dataset.screen === screen) b.setAttribute('aria-current', 'page');
    else b.removeAttribute('aria-current');
  });
  ({ download: $('link'), search: $('query') })[screen]?.focus();
}
document.querySelectorAll('[data-screen]').forEach(b => { b.onclick = () => show(b.dataset.screen); });
$('banner').querySelector('button').onclick = () => banner('');

// ---- Bar under a list -----------------------------------------------------

/** Select all, what happened so far, and the one main action. */
function drawBar(id, list, { verb = 'Download', format, start }) {
  const bar = $(id), open = list.openRows, picked = list.picked, all = list.jobs;
  const active = all.filter(isActive), again = all.filter(canRetry), done = all.filter(j => j.state === 'done');
  const parts = [];
  if (open.length) {
    const label = el('label'), box = el('input');
    box.type = 'checkbox';
    box.checked = picked.length === open.length;
    box.indeterminate = picked.length > 0 && !box.checked;
    box.onclick = () => list.tickAll(picked.length !== open.length);
    label.append(box, 'All');
    parts.push(label);
  }
  const failed = all.filter(j => j.state === 'failed').length;
  const note = [done.length && `${done.length} saved`, failed && `${failed} failed`, active.length && `${active.length} to go`];
  parts.push(el('span', 'grow', note.filter(Boolean).join(', ')));
  const saved = done.at(-1)?.path;
  if (saved && !active.length) parts.push(button('Show in folder', () => reveal(saved)));
  if (again.length && !active.length) {
    parts.push(button(`Retry ${again.length}`, () => call('retry_jobs', { queue: list.queue, ids: again.map(j => j.id) })));
  }
  if (active.length) parts.push(button('Stop', () => call('stop_jobs', { queue: list.queue, ids: active.map(j => j.id) })));
  // Failed tracks have their own Retry, so only untouched ones count here.
  const fresh = picked.filter(t => !again.some(j => j.id === t.id));
  if (format) parts.push(button(format(), () => show('settings'), 'quick'));
  if (fresh.length) parts.push(button(`${verb} ${fresh.length}`, () => start(fresh), 'primary'));
  const focused = [...bar.children].indexOf(document.activeElement);
  bar.replaceChildren(...parts);
  if (focused >= 0) bar.children[Math.min(focused, bar.children.length - 1)]?.focus();
  bar.hidden = !list.rows.size;
}

const download = (tracks, playlist = null, again = false) => {
  call('download', { tracks, playlist, again });
};
const downloadFormat = () => formatName(settings.format, settings.quality);

// ---- Download -------------------------------------------------------------

let listing = null, reading = false;
const drawDownloadBar = () => drawBar('download-bar', downloadList, { format: downloadFormat, start: t => download(t, folder()) });
const folder = () => (listing?.isPlaylist ? listing.title : null);
const downloadList = new TrackList('download-list', {
  queue: 'downloads',
  again: t => download([t], folder(), true),
  onChange: () => drawDownloadBar(),
});

$('link-form').onsubmit = async e => {
  e.preventDefault();
  if (reading) return call('cancel_reading');
  const link = $('link').value.trim();
  if (!link) return $('link').focus();
  reading = true;
  $('link-go').textContent = 'Cancel';
  say('link-message', 'Reading the link…');
  try {
    const next = await call('read_link', { link });
    const saved = await call('downloaded', { ids: next.tracks.map(t => t.id) });
    listing = next;
    $('download-empty').hidden = true;
    $('download-head').hidden = false;
    const have = Object.keys(saved).length;
    $('download-title').textContent = next.isPlaylist ? next.title : next.tracks[0].title;
    $('download-sub').textContent = [
      plural(next.tracks.length, 'track'),
      have && `${have} already downloaded`,
      next.hidden && `${plural(next.hidden, 'private or deleted video')} left out`,
    ].filter(Boolean).join(', ');
    downloadList.clear();
    downloadList.add(next.tracks, saved);
    say('link-message');
  } catch (err) {
    say('link-message', problem(err), true, err.detail);
  }
  reading = false;
  $('link-go').textContent = 'Load';
};
// Pasting into the empty box is the same as asking for it to load.
$('link').addEventListener('paste', () => {
  const empty = !$('link').value;
  setTimeout(() => { if (empty && $('link').value.trim() && !reading) $('link-form').requestSubmit(); });
});
$('link').onfocus = () => $('link').select();

// ---- Search ---------------------------------------------------------------

let found = null, searching = 0;
const searchList = new TrackList('search-list', {
  queue: 'downloads',
  ticked: false,
  idle: t => button('Download', () => download([t])),
  again: t => download([t], null, true),
  onChange: () => drawBar('search-bar', searchList, { format: downloadFormat, start: t => download(t) }),
});
async function runSearch(more = null) {
  const query = more ? found.query : $('query').value.trim();
  if (!query) return $('query').focus();
  const videos = more ? found.videos : document.querySelector('[name=kind]:checked').value === 'videos';
  const mine = ++searching;
  say('search-message', more ? '' : 'Searching…');
  $('search-more').disabled = true;
  try {
    const page = await call('search', { query, videos, more });
    const saved = await call('downloaded', { ids: page.tracks.map(t => t.id) });
    if (mine !== searching) return; // a newer search is on its way
    found = { query, videos, more: page.more };
    if (!more) { searchList.clear(); $('search').scrollTop = 0; }
    searchList.add(page.tracks, saved);
    $('search-empty').hidden = true;
    $('search-more').hidden = !page.more;
    say('search-message', !searchList.rows.size ? `Nothing found for “${query}”.`
      : page.basic ? 'YouTube Music’s full search isn’t answering, so these results show titles only. Artists are filled in when you download.' : '');
  } catch (e) {
    if (mine === searching) say('search-message', problem(e), true, e.detail);
  }
  $('search-more').disabled = false;
}
$('search-form').onsubmit = e => { e.preventDefault(); runSearch(); };
$('search-kind').onchange = () => { if ($('query').value.trim()) runSearch(); };
$('search-more').onclick = () => runSearch(found.more);
$('query').onfocus = () => $('query').select();

// ---- Convert --------------------------------------------------------------

const convertList = new TrackList('convert-list', {
  queue: 'converts',
  covers: false,
  idle: t => iconButton('x', 'Remove from the list', () => convertList.remove(t.id)),
  onChange: () => {
    drawBar('convert-bar', convertList, { verb: 'Convert', start: tracks => call('convert_files', { tracks }) });
    $('drop').classList.toggle('small', convertList.rows.size > 0);
    const idle = convertList.rows.size && !convertList.jobs.some(isActive);
    if (idle) $('convert-bar').prepend(button('Clear list', () => { convertList.clear(); convertList.onChange(); say('convert-message'); }));
  },
});
/** Adds files; one that was finished earlier and is dropped again starts fresh. */
function addAgain(list, tracks) {
  for (const t of tracks) {
    if (['done', 'failed', 'stopped'].includes(jobOf(list.queue, t.id)?.state)) {
      jobs.delete(list.queue + ':' + t.id);
      list.remove(t.id);
    }
  }
  list.add(tracks);
}
async function addFiles(paths) {
  if (!paths?.length) return;
  say('convert-message', 'Looking for audio and video files…');
  const tracks = await call('scan_files', { paths });
  addAgain(convertList, tracks);
  say('convert-message', tracks.length ? '' : 'There are no audio or video files in there.', !tracks.length);
}
$('add-files').onclick = async () => addFiles(await call('pick_files'));
$('add-folder').onclick = async () => {
  const folder = await call('pick_folder', { current: settings.convertFolder });
  if (folder) addFiles([folder]);
};
segments('convert-format', FORMATS, 'convertFormat');
segments('convert-quality', QUALITIES, 'convertQuality');
folderButton('convert-folder', 'convertFolder');
watchSettings(() => { $('convert-quality').hidden = settings.convertFormat !== 'mp3'; });

// ---- Check quality --------------------------------------------------------

const VERDICTS = [['fake', 'Fake'], ['unsure', 'Unsure'], ['youtube', 'YouTube'], ['good', 'Good'], ['failed', 'Unreadable']];

/** The track's sound from low to high pitch, with a line where it is cut. */
function spectrum({ bands, cut }) {
  const NS = 'http://www.w3.org/2000/svg', svg = document.createElementNS(NS, 'svg');
  // Bands are 250 Hz wide and in dB below the loudest; 100 dB down is silence.
  const height = db => Math.min(100, -db).toFixed(1);
  svg.setAttribute('viewBox', `0 0 ${bands.length} 100`);
  svg.setAttribute('preserveAspectRatio', 'none');
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-label', cut ? `Sound up to ${cut} kHz` : 'Sound all the way up');
  const area = document.createElementNS(NS, 'path');
  area.setAttribute('d', `M0 100L${bands.map((b, i) => `${i} ${height(b)}`).join('L')}L${bands.length} 100Z`);
  svg.append(area);
  if (cut) {
    const line = document.createElementNS(NS, 'path');
    line.setAttribute('class', 'cut');
    line.setAttribute('d', `M${cut * 4} 0V100`);
    svg.append(line);
  }
  return svg;
}

const checkList = new TrackList('check-list', {
  queue: 'checks',
  plain: true,
  covers: false,
  art: j => spectrum(j.report),
  detail: j => `${j.report.claim}. ${j.report.reason}`,
  done: j => [el('span', 'verdict ' + j.report.verdict, j.report.short), iconButton('folder', 'Show in folder', () => reveal(j.id))],
  onChange: () => drawChecks(),
});
const verdictOf = j => (j?.state === 'done' ? j.report.verdict : j?.state === 'failed' ? 'failed' : '');
let showing = '';
function drawChecks() {
  const all = checkList.jobs, active = all.filter(isActive), again = all.filter(canRetry);
  const count = v => all.filter(j => verdictOf(j) === v).length;
  $('check-drop').classList.toggle('small', checkList.rows.size > 0);
  const kinds = VERDICTS.map(([v, name]) => [v, name, count(v)]).filter(k => k[2]);
  if (!kinds.some(k => k[0] === showing)) showing = '';
  for (const [id, row] of checkList.rows) row.li.hidden = !!showing && verdictOf(jobOf('checks', id)) !== showing;
  $('check-filter').hidden = kinds.length < 2;
  const had = $('check-filter').contains(document.activeElement);
  $('check-filter').replaceChildren(...[['', 'All', checkList.rows.size], ...kinds].map(([v, name, n]) => {
    const label = el('label'), input = el('input');
    input.type = 'radio';
    input.name = 'check-filter';
    input.checked = v === showing;
    input.onchange = () => { showing = v; drawChecks(); };
    label.append(input, `${name} ${n}`);
    return label;
  }));
  if (had) $('check-filter').querySelector(':checked')?.focus();
  const parts = [el('span', 'grow', active.length ? `${plural(all.length - active.length, 'file')} checked, ${active.length} to go` : `${plural(all.length, 'file')} checked`)];
  if (active.length) parts.push(button('Stop', () => call('stop_jobs', { queue: 'checks', ids: null })));
  else if (again.length) parts.push(button(`Retry ${again.length}`, () => call('retry_jobs', { queue: 'checks', ids: again.map(j => j.id) })));
  if (!active.length) parts.push(button('Clear list', () => { checkList.clear(); drawChecks(); say('check-message'); }));
  $('check-bar').replaceChildren(...parts);
  $('check-bar').hidden = !checkList.rows.size;
}
async function checkFiles(paths) {
  if (!paths?.length) return;
  say('check-message', 'Looking for audio files…');
  const tracks = (await call('scan_files', { paths })).filter(t => !isActive(jobOf('checks', t.id)));
  addAgain(checkList, tracks);
  await call('check_files', { tracks });
  say('check-message', tracks.length ? '' : 'There are no new audio files in there.', !tracks.length);
}
$('check-files').onclick = async () => checkFiles(await call('pick_files'));
$('check-folder').onclick = async () => {
  const folder = await call('pick_folder', { current: settings.folder });
  if (folder) checkFiles([folder]);
};

// Dropped files go to the checker when it is open, otherwise to the converter.
const dropTarget = () => ($('check').hidden ? ['convert', 'drop', addFiles] : ['check', 'check-drop', checkFiles]);
const dropOver = on => ['drop', 'check-drop'].forEach(id => $(id).classList.toggle('over', on && id === dropTarget()[1]));
onEvent('tauri://drag-enter', e => { if (e.payload.paths?.length) { show(dropTarget()[0]); dropOver(true); } });
onEvent('tauri://drag-leave', () => dropOver(false));
onEvent('tauri://drag-drop', e => {
  const [screen, , add] = dropTarget();
  dropOver(false);
  show(screen);
  add(e.payload.paths);
});

// ---- This session ---------------------------------------------------------

const queueList = new TrackList('queue-list', { queue: 'downloads', plain: true });
watchJobs(() => {
  const all = [...jobs.values()].filter(j => j.queue === 'downloads');
  if (!all.length) return;
  queueList.add(all.filter(j => !queueList.rows.has(j.id)).map(j => ({ ...j, cover: '' })));
  const count = s => all.filter(j => j.state === s).length;
  const active = all.filter(isActive), finished = all.length - active.length;
  const again = all.filter(canRetry);
  const sum = all.reduce((n, j) => n + (isActive(j) ? j.percent : 100), 0) / all.length;
  $('queue-card').hidden = false;
  $('queue-title').textContent = active.length ? `Downloading ${finished + 1} of ${all.length}` : 'Finished';
  const notes = [
    count('done') && `${count('done')} saved`, count('skipped') && `${count('skipped')} already there`,
    count('failed') && `${count('failed')} failed`, count('stopped') && `${count('stopped')} stopped`,
  ].filter(Boolean).join(', ');
  $('queue-note').textContent = notes;
  $('queue-sub').textContent = notes || 'Nothing finished yet';
  $('queue-meter').style.width = sum + '%';
  const parts = [el('span', 'grow')];
  if (again.length) parts.push(button(`Retry ${again.length}`, () => call('retry_jobs', { queue: 'downloads', ids: again.map(j => j.id) })));
  if (active.length) parts.push(button('Stop all', () => call('stop_jobs', { queue: 'downloads', ids: null })));
  parts.push(button('Open music folder', () => reveal(settings.folder)));
  $('queue-bar').replaceChildren(...parts);
});

// ---- Settings -------------------------------------------------------------

segments('set-format', FORMATS, 'format');
segments('set-quality', QUALITIES, 'quality');
folderButton('set-folder', 'folder');
for (const [id, key] of [['set-playlists', 'playlistFolders'], ['set-tags', 'embedTags'], ['set-cover', 'embedCover']]) {
  $(id).onchange = () => change({ [key]: $(id).checked });
  watchSettings(() => { $(id).checked = settings[key]; });
}
const FORMAT_NOTES = {
  mp3: 'Plays everywhere.',
  m4a: 'Keeps YouTube’s own audio as it is, without converting it again.',
  flac: 'FLAC doesn’t improve YouTube audio. It only stops further loss, in a much bigger file.',
  wav: 'WAV doesn’t improve YouTube audio. It only stops further loss, in a much bigger file.',
};
async function previewTemplate(save) {
  const template = $('set-template').value;
  try {
    const name = await call('preview_name', { template });
    if (template !== $('set-template').value) return;
    say('template-preview', name + '.' + settings.format);
    if (save && template !== settings.template) await change({ template });
  } catch (e) {
    say('template-preview', problem(e), true);
  }
}
$('set-template').oninput = () => previewTemplate(true);
watchSettings(() => {
  if (document.activeElement !== $('set-template')) $('set-template').value = settings.template;
  $('quality-row').hidden = settings.format !== 'mp3';
  $('format-note').textContent = FORMAT_NOTES[settings.format];
  previewTemplate(false);
  if (downloadList.rows.size) drawDownloadBar();
});
$('ytdlp-update').onclick = async () => {
  $('ytdlp-update').disabled = true;
  say('ytdlp-note', 'Checking…');
  try {
    const version = await call('update_ytdlp');
    if (version) $('ytdlp-version').textContent = 'yt-dlp ' + version;
    say('ytdlp-note', version ? `Updated to ${version}.` : 'You have the newest version.');
  } catch (e) { say('ytdlp-note', problem(e), true); }
  $('ytdlp-update').disabled = false;
};

// ---- Updates of YTMusic ----------------------------------------------------

let installs = true;
const openSource = () => call('open_source_page');
$('source-page').onclick = openSource;

/** Quiet at start: being offline then is no reason to complain. */
async function checkAppUpdate(quiet) {
  $('app-update').disabled = true;
  if (!quiet) say('app-note', 'Checking…');
  try {
    const offer = await call('check_app_update');
    if (offer) {
      $('update-title').textContent = `YTMusic ${offer.version} is out`;
      $('update-note').textContent = offer.summary;
      $('update-install').textContent = offer.installs ? 'Install and restart' : 'Get the new source';
      installs = offer.installs;
      $('update-card').hidden = false;
    }
    if (offer || !quiet) say('app-note', offer ? `Version ${offer.version} is out, see the left.` : 'You have the newest version.');
  } catch (e) {
    if (!quiet) say('app-note', problem(e), true, e.detail);
  }
  $('app-update').disabled = false;
}
$('app-update').onclick = () => checkAppUpdate(false);
$('update-install').onclick = async () => {
  if (!installs) return openSource();
  $('update-install').disabled = true;
  $('update-meter').hidden = false;
  $('update-note').textContent = 'Downloading. YTMusic restarts by itself when it’s done.';
  try {
    await call('install_app_update');
  } catch (e) {
    $('update-note').textContent = problem(e);
    $('update-note').title = e.detail ?? '';
    $('update-meter').hidden = true;
    $('update-install').disabled = false;
  }
};
onEvent('app-update', e => { $('update-meter').firstElementChild.style.width = e.payload + '%'; });

// Nothing may fail quietly: whatever no screen handled itself is shown here.
window.addEventListener('unhandledrejection', e => banner(problem(e.reason)));
window.addEventListener('error', e => banner(problem(e.error ?? e.message)));

// ---- Start ----------------------------------------------------------------

window.addEventListener('contextmenu', e => { if (!e.target.closest('input[type=text]')) e.preventDefault(); });
await listenForJobs();
const first = await call('start');
$('ytdlp-version').textContent = 'yt-dlp ' + first.ytdlpVersion;
$('app-version').textContent = 'YTMusic ' + first.appVersion;
setSettings(first.settings);
if (first.notice) banner(first.notice);
show('download');
checkAppUpdate(true);
