// A list of tracks with check boxes, live progress and one action per row.
import { $, button, call, canRetry, clock, el, icon, iconButton, isActive, jobOf, reveal, watchJobs } from './core.js';

export class TrackList {
  /**
   * queue: which job queue the rows belong to
   * plain: no check boxes
   * covers: load a picture for each row
   * ticked: whether new rows start selected
   * idle:  makes the action for a row with no job yet
   * again: called to download a track that was saved before
   * art:, detail:, done: what a row with a finished job shows, for lists that don't save files
   * onChange: called when the selection or any row's state changed
   */
  constructor(id, { queue, plain = false, covers = true, ticked = true, idle, again, art, detail, done, onChange = () => {} }) {
    Object.assign(this, { ul: $(id), queue, plain, covers, ticked, idle, again, art, detail, done, onChange });
    this.ul.classList.toggle('plain', plain);
    this.clear();
    watchJobs(keys => {
      let hit = false;
      for (const key of keys) {
        const row = key.startsWith(queue + ':') && this.rows.get(key.slice(queue.length + 1));
        if (row) { this.paint(row); hit = true; }
      }
      if (hit) this.onChange();
    });
  }

  clear() {
    this.rows = new Map();
    this.lastTicked = null;
    this.ul.replaceChildren();
  }

  /** saved: video ID → path, for tracks downloaded in the past. */
  add(tracks, saved = {}) {
    for (const track of tracks) {
      if (this.rows.has(track.id)) continue;
      const li = el('li');
      const art = el('div', 'art');
      const row = { track, li, art, saved: saved[track.id], ticked: this.ticked };
      if (!this.plain) {
        row.box = el('input');
        row.box.type = 'checkbox';
        row.box.setAttribute('aria-label', 'Select ' + track.title);
        row.box.onclick = e => this.tick(row, e.shiftKey);
        li.append(row.box);
      }
      art.append(icon('file'));
      if (this.covers) {
        const img = el('img');
        img.loading = 'lazy';
        img.alt = '';
        img.onload = () => art.replaceChildren(img);
        img.src = track.cover || `https://i.ytimg.com/vi/${track.id}/mqdefault.jpg`;
        // A lazy image only loads once it is in the page.
        img.style.position = 'absolute';
        img.style.opacity = 0;
        img.addEventListener('load', () => { img.style = ''; });
        art.append(img);
      }
      row.title = el('div', 't');
      row.artist = el('div', 'a');
      row.status = el('div', 'status');
      row.fill = el('div', 'fill');
      const name = el('div', 'name');
      name.append(row.title, row.artist);
      li.append(art, name, el('div', 'time', clock(track.seconds)), row.status, row.fill);
      this.rows.set(track.id, row);
      this.paint(row);
      this.ul.append(li);
    }
    this.onChange();
  }

  remove(id) {
    this.rows.get(id)?.li.remove();
    this.rows.delete(id);
    this.onChange();
  }

  tick(row, range) {
    row.ticked = row.box.checked;
    if (range && this.lastTicked) {
      const all = [...this.rows.values()];
      const [a, b] = [all.indexOf(this.lastTicked), all.indexOf(row)].sort((x, y) => x - y);
      all.slice(a, b + 1).filter(r => this.open(r)).forEach(r => { r.ticked = r.box.checked = row.ticked; });
    }
    this.lastTicked = row;
    this.onChange();
  }

  tickAll(on) {
    for (const r of this.rows.values()) if (this.open(r)) r.ticked = r.box.checked = on;
    this.onChange();
  }

  /** Still to be downloaded, so it can be ticked. */
  open(row) {
    const j = jobOf(this.queue, row.track.id);
    return j ? canRetry(j) : !row.saved;
  }

  get openRows() { return [...this.rows.values()].filter(r => this.open(r)); }
  get picked() { return this.openRows.filter(r => r.ticked).map(r => r.track); }
  get jobs() { return [...this.rows.keys()].map(id => jobOf(this.queue, id)).filter(Boolean); }

  paint(row) {
    const { track } = row, j = jobOf(this.queue, track.id);
    const state = j?.state ?? (row.saved ? 'have' : 'idle');
    row.title.textContent = j?.title || track.title;
    row.artist.textContent = state === 'failed' ? j.error : (state === 'done' && this.detail?.(j)) || j?.artist || track.artist;
    row.artist.className = state === 'failed' ? 'a bad' : 'a';
    row.artist.title = state === 'failed' ? j.detail : '';
    row.title.title = row.title.textContent;
    row.fill.style.transform = `scaleX(${isActive(j) ? j.percent / 100 : 0})`;
    if (row.box) {
      row.box.disabled = !this.open(row);
      row.box.checked = row.ticked && !row.box.disabled;
      row.box.style.visibility = row.box.disabled ? 'hidden' : '';
    }
    // Rebuilding the buttons on every percent would lose hover and focus.
    if (row.state !== state) {
      row.li.className = state;
      row.status.replaceChildren(...this.status(row, state, j));
      if (state === 'done' && this.art) row.art.replaceChildren(this.art(j));
      row.state = state;
    }
    if (row.label) row.label.textContent = this.label(state, j);
  }

  label(state, j) {
    return { waiting: 'Waiting', downloading: j?.percent ? j.percent + '%' : 'Starting', converting: this.queue === 'checks' ? 'Checking' : 'Converting', stopped: 'Stopped' }[state];
  }

  status(row, state, j) {
    const ids = [row.track.id];
    row.label = null;
    const retry = () => button('Retry', () => call('retry_jobs', { queue: this.queue, ids }), 'link');
    if (isActive(j)) {
      row.label = el('span');
      return [row.label, iconButton('x', 'Stop this one', () => call('stop_jobs', { queue: this.queue, ids }))];
    }
    if (state === 'stopped') { row.label = el('span'); return [row.label, retry()]; }
    if (state === 'failed') return [retry()];
    if (state === 'done' && this.done) return this.done(j);
    if (state === 'done' || state === 'skipped' || state === 'have') {
      const path = j?.path ?? row.saved;
      const saved = el('span', 'saved');
      saved.append(icon('check'), state === 'done' ? 'Saved' : 'Already have it');
      const show = iconButton('folder', 'Show in folder', () => reveal(path));
      if (state === 'done' || !this.again) return [saved, show];
      return [saved, show, iconButton('download', 'Download anyway', () => this.again(row.track))];
    }
    return this.idle ? [this.idle(row.track)] : [];
  }
}
