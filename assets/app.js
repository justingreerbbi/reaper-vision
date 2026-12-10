/* Reaper Vision dashboard. Plain JavaScript, no build step. */
'use strict';

// ---------------------------------------------------------------- helpers

// Let replaceChildren take the same optional/nested children as h().
const nativeReplace = Element.prototype.replaceChildren;
Element.prototype.replaceChildren = function (...kids) {
  return nativeReplace.apply(this, kids.flat(Infinity).filter((k) => k != null && k !== false));
};

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

/** Tiny element builder: h('div.card#x', {onclick}, children...) */
function h(spec, attrs, ...children) {
  if (attrs == null || typeof attrs !== 'object' || attrs instanceof Node || Array.isArray(attrs)) {
    if (attrs != null) children.unshift(attrs);
    attrs = {};
  }
  const [, tag = 'div', rest = ''] = spec.match(/^([a-z0-9-]*)(.*)$/i);
  const el = document.createElement(tag || 'div');
  for (const part of rest.match(/[.#][^.#]+/g) || []) {
    if (part[0] === '.') el.classList.add(part.slice(1));
    else el.id = part.slice(1);
  }
  for (const [key, value] of Object.entries(attrs)) {
    if (value == null || value === false) continue;
    if (key.startsWith('on')) el.addEventListener(key.slice(2), value);
    else if (key === 'class') el.className += ' ' + value;
    else if (key === 'style' && typeof value === 'object') Object.assign(el.style, value);
    else if (key === 'html') el.innerHTML = value;
    else if (key in el && key !== 'list' && key !== 'form') el[key] = value;
    else el.setAttribute(key, value === true ? '' : value);
  }
  append(el, children);
  return el;
}
function append(el, children) {
  for (const child of children.flat(Infinity)) {
    if (child == null || child === false) continue;
    el.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return el;
}

const ICONS = {
  grid: '<rect x="3" y="3" width="7.5" height="7.5" rx="2"/><rect x="13.5" y="3" width="7.5" height="7.5" rx="2"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="2"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="2"/>',
  film: '<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M7 4v16M17 4v16M3 9h4M3 15h4M17 9h4M17 15h4"/>',
  bell: '<path d="M6 16V11a6 6 0 1 1 12 0v5l1.5 2h-15z"/><path d="M10 20a2 2 0 0 0 4 0"/>',
  camera: '<path d="M3 8.5A2.5 2.5 0 0 1 5.5 6h2l1.5-2h6l1.5 2h2A2.5 2.5 0 0 1 21 8.5v9a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z"/><circle cx="12" cy="13" r="3.5"/>',
  sliders: '<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>',
  up: '<path d="m6 15 6-6 6 6"/>', down: '<path d="m6 9 6 6 6-6"/>', left: '<path d="m15 6-6 6 6 6"/>', right: '<path d="m9 6 6 6-6 6"/>',
  stop: '<rect x="8" y="8" width="8" height="8" rx="1.5"/>',
  plus: '<path d="M12 5v14M5 12h14"/>', minus: '<path d="M5 12h14"/>',
  back: '<path d="M15 5 8 12l7 7"/>',
  close: '<path d="M6 6l12 12M18 6 6 18"/>',
  snap: '<path d="M3 8.5A2.5 2.5 0 0 1 5.5 6h2l1.5-2h6l1.5 2h2A2.5 2.5 0 0 1 21 8.5v9a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z"/><circle cx="12" cy="13" r="3.5"/>',
  rec: '<circle cx="12" cy="12" r="6" fill="currentColor" stroke="none"/>',
  light: '<path d="M9 18h6M10 21h4M12 3a6 6 0 0 0-3.5 10.9c.6.4 1 1.1 1 1.8V16h5v-.3c0-.7.4-1.4 1-1.8A6 6 0 0 0 12 3z"/>',
  siren: '<path d="M7 18v-6a5 5 0 0 1 10 0v6"/><path d="M5 18h14v3H5zM12 3v2M4.2 6.2l1.4 1.4M19.8 6.2l-1.4 1.4"/>',
  moon: '<path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/>',
  power: '<path d="M12 3v8M6.3 7a8 8 0 1 0 11.4 0"/>',
  expand: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
  download: '<path d="M12 4v11M7 10l5 5 5-5M5 20h14"/>',
  trash: '<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13"/>',
  edit: '<path d="M4 20h4L19 9l-4-4L4 16z"/>',
  search: '<circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.5 4.5"/>',
  wifi: '<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0"/><circle cx="12" cy="19" r="1" fill="currentColor"/>',
  motion: '<circle cx="13" cy="4.5" r="2"/><path d="m9 21 2.5-6.5 3 3V21M6.5 12l2.5-4 4 1 2.5 3 3 1M11.5 14.5 10 8.5"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7.5v.5"/>',
  warn: '<path d="M12 3 2 20h20z"/><path d="M12 10v4M12 17v.5"/>',
  check: '<path d="m5 12 5 5 9-10"/>',
  home: '<path d="M4 11 12 4l8 7v9h-5v-6H9v6H4z"/>',
  shield: '<path d="M12 3 4 6v6c0 5 3.5 8 8 9 4.5-1 8-4 8-9V6z"/>',
  zoom: '<circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.5 4.5M8.5 11h5M11 8.5v5"/>',
  focus: '<circle cx="12" cy="12" r="3"/><path d="M4 8V4h4M20 8V4h-4M4 16v4h4M20 16v4h-4"/>',
  play: '<path d="M8 5v14l11-7z" fill="currentColor"/>',
  hd: '<rect x="3" y="5" width="18" height="14" rx="3"/><path d="M7 9v6M11 9v6M7 12h4M14 9h2a3 3 0 0 1 0 6h-2z"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>',
  terminal: '<rect x="3" y="4" width="18" height="16" rx="3"/><path d="m7 9 3 3-3 3M13 15h4"/>',
};
function icon(name, cls = 'icon') {
  const span = h('span.' + cls);
  span.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${ICONS[name] || ''}</svg>`;
  return span;
}
$$('[data-icon]').forEach((el) => el.replaceChildren(icon(el.dataset.icon).firstChild));

const fmt = {
  bytes(n) {
    if (!n) return '0 B';
    const u = ['B', 'KB', 'MB', 'GB', 'TB'];
    const i = Math.min(u.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
    return (n / 1024 ** i).toFixed(i > 1 ? 1 : 0) + ' ' + u[i];
  },
  time(t) { return new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' }); },
  short(t) { return new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }); },
  day(t) {
    const d = new Date(t);
    const today = new Date();
    const y = new Date(); y.setDate(today.getDate() - 1);
    if (d.toDateString() === today.toDateString()) return 'Today';
    if (d.toDateString() === y.toDateString()) return 'Yesterday';
    return d.toLocaleDateString([], { weekday: 'long', month: 'short', day: 'numeric' });
  },
  dayKey(key) { return fmt.day(key + 'T12:00:00'); },
  dur(s) {
    if (s == null) return '';
    s = Math.max(0, Math.round(s));
    const m = Math.floor(s / 60), sec = s % 60;
    return m >= 60 ? `${Math.floor(m / 60)}:${String(m % 60).padStart(2, '0')}:${String(sec).padStart(2, '0')}` : `${m}:${String(sec).padStart(2, '0')}`;
  },
  ago(t) {
    const s = (Date.now() - new Date(t)) / 1000;
    if (s < 60) return 'just now';
    if (s < 3600) return Math.floor(s / 60) + ' min ago';
    if (s < 86400) return Math.floor(s / 3600) + ' h ago';
    return Math.floor(s / 86400) + ' d ago';
  },
  uptime(s) {
    const d = Math.floor(s / 86400), hr = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
    return (d ? d + 'd ' : '') + (hr ? hr + 'h ' : '') + m + 'm';
  },
};
const esc = (s) => encodeURIComponent(s);

// ---------------------------------------------------------------- api

class ApiError extends Error {}
async function api(path, options = {}) {
  const opts = { headers: {}, ...options };
  if (opts.body && typeof opts.body !== 'string') {
    opts.body = JSON.stringify(opts.body);
    opts.headers['Content-Type'] = 'application/json';
  }
  let res;
  try {
    res = await fetch('/api' + path, opts);
  } catch {
    throw new ApiError('Cannot reach Reaper Vision. Is it still running?');
  }
  if (res.status === 401 && !path.startsWith('/login')) {
    showLogin();
    throw new ApiError('Sign in first');
  }
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new ApiError(data.error || `Request failed (${res.status})`);
  return data;
}
const post = (path, body = {}) => api(path, { method: 'POST', body });

async function run(button, task, success) {
  if (button) button.disabled = true;
  try {
    const result = await task();
    if (success) toast(success, 'good');
    return result;
  } catch (err) {
    toast(err.message, 'bad');
  } finally {
    if (button) button.disabled = false;
  }
}

function toast(message, kind = '', onclick) {
  const el = h('div.toast', { class: kind, onclick, style: onclick ? { cursor: 'pointer' } : {} },
    icon(kind === 'bad' ? 'warn' : kind === 'motion' ? 'motion' : kind === 'good' ? 'check' : 'info'),
    h('span', message));
  $('#toasts').append(el);
  setTimeout(() => el.remove(), kind === 'bad' || onclick ? 7000 : 4000);
}

// ---------------------------------------------------------------- downloads

/** Running inside the Reaper Vision app window rather than a browser. */
const inApp = typeof window.ipc?.postMessage === 'function';
const fileManager = /Mac/i.test(navigator.platform) ? 'Show in Finder' : /Win/i.test(navigator.platform) ? 'Show in folder' : 'Open folder';

/**
 * Download a file the server sends as an attachment. A hidden frame does the
 * fetching, so an error never replaces the dashboard; it is shown as a toast.
 */
function download(url, busyMessage) {
  if (busyMessage) toast(busyMessage);
  const frame = h('iframe', { hidden: true, src: url + (url.includes('?') ? '&' : '?') + 't=' + Date.now() });
  // A frame only loads when the server did not send a file: that is an error.
  frame.onload = () => {
    let message = 'Download failed';
    try { message = JSON.parse(frame.contentDocument.body.innerText).error || message; } catch { /* not JSON */ }
    toast(message, 'bad');
    frame.remove();
  };
  document.body.append(frame);
  setTimeout(() => frame.remove(), 120000);
}

/** The app window calls this when it has saved a file. */
window.rvDownloaded = (r) => {
  if (!r?.ok) { toast('Download failed', 'bad'); return; }
  toast(`Saved ${r.name} to Downloads · ${fileManager}`, 'good',
    () => reveal(r.path));
};

/** Show a saved file in Finder or Explorer (app window only). */
function reveal(path) { window.ipc.postMessage(JSON.stringify({ reveal: path })); }

// ---------------------------------------------------------------- state

const state = {
  cameras: [],
  system: null,
  events: [],
  listeners: new Set(),
  layout: localStorage.getItem('rv.layout') || 'auto',
};
const cam = (id) => state.cameras.find((c) => c.id === id);
function notify(kind) { for (const fn of state.listeners) fn(kind); }

async function refreshCameras() {
  const data = await api('/cameras');
  state.cameras = data.cameras;
  notify('cameras');
}

let source;
function connectEvents() {
  source?.close();
  source = new EventSource('/api/events/stream');
  const dot = $('#conn-dot');
  source.onopen = () => { dot.className = 'conn-dot ok'; dot.title = 'Connected'; };
  source.onerror = () => { dot.className = 'conn-dot bad'; dot.title = 'Reconnecting…'; };
  source.onmessage = (msg) => {
    const ev = JSON.parse(msg.data);
    if (ev.kind === 'cameras') {
      state.cameras = ev.data.cameras;
      notify('cameras');
      return;
    }
    if (ev.id) {
      state.events.unshift(ev);
      state.events.length = Math.min(state.events.length, 500);
      notify('event');
    }
    if (ev.kind === 'motion' && ev.data?.active && ev.id) {
      const c = cam(ev.camera);
      if (!location.hash.startsWith('#/camera/' + ev.camera)) {
        toast(`${c?.name || ev.camera}: ${ev.message}`, 'motion', () => go('#/camera/' + ev.camera));
      }
    }
    if (ev.kind === 'status' || ev.kind === 'motion') refreshCameras().catch(() => {});
  };
}

// ---------------------------------------------------------------- router

let current = null;
function go(hash) { if (location.hash === hash) route(); else location.hash = hash; }
function route() {
  const hash = location.hash || '#/live';
  const [path, query = ''] = hash.slice(2).split('?');
  const parts = path.split('/');
  const params = Object.fromEntries(new URLSearchParams(query));
  current?.destroy?.();
  state.listeners.clear();
  const view = $('#view');
  view.replaceChildren();
  view.scrollTop = 0;
  const name = parts[0] || 'live';
  $$('.rail-item').forEach((a) => a.classList.toggle('is-active', a.dataset.view === (name === 'camera' ? 'live' : name)));
  const views = { live: LiveView, camera: CameraView, recordings: RecordingsView, events: EventsView, cameras: CamerasView, settings: SettingsView };
  current = (views[name] || LiveView)(view, parts.slice(1), params) || null;
  view.focus({ preventScroll: true });
}
window.addEventListener('hashchange', route);

// ---------------------------------------------------------------- shared pieces

function stateChip(c) {
  const s = c.status.state;
  const map = { online: ['good', 'Live'], connecting: ['warn', 'Connecting'], offline: ['bad', 'Offline'], auth: ['bad', 'Login failed'], disabled: ['', 'Disabled'] };
  const [kind, label] = map[s] || ['', s];
  return h('span.chip', { class: kind, title: c.status.message }, h('span.dot', { class: kind }), label);
}
function recChip(c) {
  if (!c.recorder?.recording) return null;
  return h('span.chip.rec', h('span.dot.rec', { style: { background: '#fff' } }), 'REC');
}
function motionChip(c) {
  if (!c.motion?.active) return null;
  return h('span.chip.warn', icon('motion'), (c.motion.kinds || []).filter((k) => k !== 'motion').join(', ') || 'Motion');
}
function streamLabel(c, which = 'sub') {
  const s = c.streams?.[which];
  if (!s?.stats?.running) return '';
  const info = s.info || {};
  const res = info.width ? `${info.width}×${info.height}` : '';
  return [res, info.codec?.toUpperCase(), s.stats.fps ? Math.round(s.stats.fps) + ' fps' : '', s.stats.kbps ? s.stats.kbps + ' kb/s' : ''].filter(Boolean).join(' · ');
}
const isLive = (c) => c.status.state === 'online' && c.config.enabled;

function modal(title, body, { wide = false, onclose } = {}) {
  const close = () => { backdrop.remove(); document.removeEventListener('keydown', onKey); onclose?.(); };
  const onKey = (e) => { if (e.key === 'Escape') close(); };
  const backdrop = h('div.modal-backdrop', { onclick: (e) => { if (e.target === backdrop) close(); } },
    h('div.modal', { class: wide ? 'wide' : '', role: 'dialog', 'aria-label': title },
      h('div.modal-head', h('h2', title), h('button.round.compact.ghost', { onclick: close, 'aria-label': 'Close' }, icon('close'))),
      body));
  document.addEventListener('keydown', onKey);
  $('#modal-root').append(backdrop);
  return close;
}

function confirmBox(title, text, action = 'Confirm', danger = true) {
  return new Promise((resolve) => {
    let done = false;
    const close = modal(title, h('div.stack',
      h('p.muted', text),
      h('div.row', { style: { justifyContent: 'flex-end' } },
        h('button.ghost', { onclick: () => close() }, 'Cancel'),
        h('button', { class: danger ? 'danger' : 'primary', onclick: () => { done = true; close(); resolve(true); } }, action))),
    { onclose: () => { if (!done) resolve(false); } });
  });
}

/** Live picture element: MJPEG when few streams are open, polled stills otherwise. */
function feed(c, { stream = 'sub', poll = false } = {}) {
  const img = h('img.feed', { alt: c.name, draggable: false });
  let timer = null, alive = true;
  const start = () => {
    if (!alive) return;
    if (!poll) {
      img.src = `/api/cameras/${esc(c.id)}/live.mjpg?stream=${stream}&t=${Date.now()}`;
      return;
    }
    const tick = () => {
      if (!alive) return;
      const next = new Image();
      next.onload = () => { img.src = next.src; timer = setTimeout(tick, 900); };
      next.onerror = () => { timer = setTimeout(tick, 3000); };
      next.src = `/api/cameras/${esc(c.id)}/snapshot.jpg?t=${Date.now()}`;
    };
    tick();
  };
  img.onerror = () => { if (!poll && alive) setTimeout(start, 3000); };
  start();
  img.stop = () => { alive = false; clearTimeout(timer); img.removeAttribute('src'); };
  return img;
}

// ---------------------------------------------------------------- live

function LiveView(root) {
  const tiles = new Map();
  const grid = h('div.grid');
  const counter = h('span.chip');
  const layoutSeg = h('div.seg', ['auto', '1', '2', '3', '4'].map((n) =>
    h('button', { class: state.layout === n ? 'is-active' : '', onclick: (e) => {
      state.layout = n; localStorage.setItem('rv.layout', n);
      $$('button', layoutSeg).forEach((b) => b.classList.toggle('is-active', b === e.currentTarget));
      render();
    } }, n === 'auto' ? 'Auto' : n + '×')));
  const head = h('div.view-head', h('h1', 'Live'), counter, layoutSeg,
    h('button.compact', { onclick: () => go('#/cameras') }, icon('plus'), 'Add camera'));
  const body = h('div');
  root.append(head, body);

  function render() {
    const cams = state.cameras;
    if (!cams.length) {
      head.hidden = true;
      if (!body.querySelector('.hero')) body.replaceChildren(Onboarding());
      return;
    }
    head.hidden = false;
    const online = cams.filter(isLive).length;
    counter.className = 'chip ' + (online === cams.length ? 'good' : online ? 'warn' : 'bad');
    counter.replaceChildren(h('span.dot', { class: online ? 'good' : 'bad' }), `${online} of ${cams.length} online`);
    const cols = state.layout === 'auto' ? (cams.length <= 1 ? 1 : cams.length <= 4 ? 2 : cams.length <= 9 ? 3 : 4) : Number(state.layout);
    grid.style.setProperty('--cols', cols);
    if (!body.contains(grid)) body.replaceChildren(grid);
    const poll = cams.filter(isLive).length > 4;
    for (const [id, tile] of tiles) {
      if (!cam(id)) { tile.destroy(); tiles.delete(id); }
    }
    cams.forEach((c, i) => {
      let tile = tiles.get(c.id);
      if (!tile) { tile = Tile(c); tiles.set(c.id, tile); }
      tile.update(c, poll);
      if (grid.children[i] !== tile.el) grid.insertBefore(tile.el, grid.children[i] || null);
    });
  }
  state.listeners.add(render);
  render();
  return { destroy() { tiles.forEach((t) => t.destroy()); } };
}

function Tile(c) {
  let img = null, mode = null;
  const top = h('div.top'), bottom = h('div.bottom'), stateBox = h('div.state');
  const el = h('div.tile', { tabindex: 0, role: 'link', onclick: () => go('#/camera/' + c.id), onkeydown: (e) => { if (e.key === 'Enter') go('#/camera/' + c.id); } },
    stateBox, h('div.shade'), top, bottom);
  function update(c, poll) {
    const live = isLive(c);
    const wanted = live ? (poll ? 'poll' : 'mjpeg') : null;
    if (wanted !== mode) {
      img?.stop(); img?.remove(); img = null; mode = wanted;
      if (wanted) { img = feed(c, { poll }); el.prepend(img); }
    }
    stateBox.hidden = live && !!img?.complete && img.naturalWidth > 0;
    if (img && !img.dataset.bound) {
      img.dataset.bound = 1;
      img.addEventListener('load', () => { stateBox.hidden = true; });
    }
    const msg = { connecting: 'Connecting…', offline: c.status.message || 'Offline', auth: 'Login rejected — check the password', disabled: 'Disabled' }[c.status.state];
    stateBox.replaceChildren(h('div', live ? h('div.spinner') : null, live ? 'Starting video…' : msg));
    el.classList.toggle('motion', !!c.motion?.active);
    top.replaceChildren(h('span.name', c.name), motionChip(c), recChip(c), live ? null : stateChip(c));
    bottom.replaceChildren(h('span', streamLabel(c)), h('span.grow'), h('span', c.config.record_mode !== 'off' ? `● ${c.config.record_mode}` : ''));
  }
  return { el, update, destroy() { img?.stop(); el.remove(); } };
}

function Onboarding() {
  return h('div.stack', { style: { gap: '18px' } },
    h('section.hero',
      h('span.chip.new', 'REAPER VISION'),
      h('h1', { style: { marginTop: '18px' } }, 'See everything. ', h('em', 'Own every frame.')),
      h('p', 'Connect the Reolink cameras on your network, watch them live, steer them, and record straight to this computer. No cloud, no subscription, no accounts.'),
      h('div.row',
        h('button.primary', { onclick: () => go('#/cameras?scan=1') }, icon('search'), 'Scan my network'),
        h('button', { onclick: () => cameraForm() }, icon('plus'), 'Add by IP address'))),
    h('div.cols',
      featureCard('wifi', 'Native Reolink protocol', 'Uses the camera’s own protocol on port 9000. Nothing to switch on in the Reolink app.'),
      featureCard('rec', 'Motion & 24/7 recording', 'Pre-roll buffer, AI person/vehicle events, crash-safe files, automatic retention.'),
      featureCard('sliders', 'Full control', 'Pan, tilt, zoom, presets, floodlight, siren, IR, image and encoder settings.')));
}
function featureCard(ic, title, text) {
  return h('div.card', h('div.row', { style: { marginBottom: '10px', color: 'var(--accent)' } }, icon(ic)), h('h3', title), h('p.muted.small', { style: { marginTop: '6px' } }, text));
}

// ---------------------------------------------------------------- camera focus

function CameraView(root, [id]) {
  let c = cam(id);
  if (!c) {
    root.append(h('div.empty', h('h2', 'Camera not found'), h('button', { onclick: () => go('#/live') }, 'Back to live')));
    return;
  }
  let stream = localStorage.getItem('rv.stream.' + id) || 'sub';
  let img = null;
  let tab = 'control';
  const stage = h('div.stage');
  const hud = h('div.stage-hud');
  const stateBox = h('div.tile-state');
  const headChips = h('div.row');
  const title = h('h1', c.name);
  const head = h('div.view-head',
    h('button.round.compact', { onclick: () => history.length > 1 ? history.back() : go('#/live'), 'aria-label': 'Back' }, icon('back')),
    h('div', { style: { marginRight: 'auto' } }, h('div.eyebrow', 'Camera'), title),
    headChips);

  const hdBtn = h('button.compact', { onclick: () => { stream = stream === 'main' ? 'sub' : 'main'; localStorage.setItem('rv.stream.' + id, stream); restart(); } });
  const recBtn = h('button.compact', { onclick: (e) => run(e.currentTarget, () => post(`/cameras/${esc(id)}/record`, { on: !c.manual_record })).then(refreshCameras) });
  const bar = h('div.stage-bar',
    hdBtn,
    h('button.compact', { onclick: () => download(`/api/cameras/${esc(id)}/snapshot.jpg?hd=true&download=true`, 'Taking snapshot…') }, icon('download'), 'Snapshot'),
    h('button.compact', { onclick: (e) => run(e.currentTarget, async () => {
      const saved = await post(`/cameras/${esc(id)}/snapshot/save`);
      if (inApp && saved.path) toast(`Still saved with the recordings · ${fileManager}`, 'good', () => reveal(saved.path));
      else toast('Still saved with the recordings', 'good', () => window.open(saved.file, '_blank'));
    }) }, icon('snap'), 'Save still'),
    recBtn,
    h('span.grow'),
    h('span.small.faint.mono', { id: 'stream-label' }),
    h('button.round.compact', { title: 'Fullscreen', onclick: () => stage.requestFullscreen?.() }, icon('expand')));
  stage.append(stateBox, hud);

  const tabs = h('div.tabs');
  const panelBody = h('div.stack');
  const panel = h('div.panel', tabs, panelBody);
  root.append(head, h('div.focus', h('div', stage, bar), panel));

  function restart() {
    img?.stop(); img?.remove(); img = null;
    if (isLive(c)) {
      img = feed(c, { stream });
      img.addEventListener('load', () => { stateBox.hidden = true; });
      stage.prepend(img);
      stateBox.hidden = false;
    }
    hdBtn.replaceChildren(icon('hd'), stream === 'main' ? 'HD' : 'SD');
    hdBtn.classList.toggle('is-active', stream === 'main');
  }

  function update() {
    const prev = c;
    c = cam(id) || c;
    title.textContent = c.name;
    headChips.replaceChildren(stateChip(c), c.status.device?.model ? h('span.chip', c.status.device.model) : null);
    hud.replaceChildren(recChip(c), motionChip(c));
    const msg = { connecting: 'Connecting…', offline: c.status.message || 'Offline', auth: 'The camera rejected the login. Edit the camera to fix the password.', disabled: 'Camera disabled' }[c.status.state];
    stateBox.replaceChildren(h('div', { style: { textAlign: 'center' } }, isLive(c) ? h('div.spinner', { style: { margin: '0 auto 10px' } }) : icon('camera'), h('div', isLive(c) ? 'Starting video…' : msg)));
    if (isLive(c) !== isLive(prev) || (!img && isLive(c))) restart();
    if (!isLive(c)) stateBox.hidden = false;
    $('#stream-label', bar).textContent = streamLabel(c, stream);
    recBtn.className = 'compact' + (c.manual_record ? ' is-rec' : '');
    recBtn.replaceChildren(icon('rec'), c.manual_record ? 'Stop recording' : 'Record');
    renderTabs();
    if (active?.update) active.update(c); else if (tab === 'info') renderPanel();
  }

  const tabList = [['control', 'Control'], ['image', 'Settings'], ['info', 'Info'], ['events', 'Events']];
  function renderTabs() {
    tabs.replaceChildren(...tabList.map(([key, label]) =>
      h('button', { class: tab === key ? 'is-active' : '', onclick: () => { tab = key; renderTabs(); renderPanel(); } }, label)));
  }
  let active = null;
  function renderPanel() {
    const content = { control: ControlPanel, image: SettingsPanel, info: InfoPanel, events: CameraEvents }[tab](c);
    active = content instanceof Node ? null : content;
    panelBody.replaceChildren(active ? active.el : content);
  }

  state.listeners.add((kind) => { if (kind === 'cameras') update(); if (kind === 'event' && tab === 'events') renderPanel(); });
  restart();
  update();
  renderPanel();
  return { destroy() { img?.stop(); } };
}

// ---- camera settings store (native protocol) ----

const arr = (x) => (x == null || x === '' ? [] : Array.isArray(x) ? x : [x]);
function dig(obj, path) {
  let node = obj;
  for (const part of path.split('.')) {
    if (node == null) return undefined;
    const m = part.match(/^([^[]+)(?:\[(\d+)\])?$/);
    node = node[m[1]];
    if (m[2] != null) node = arr(node)[Number(m[2])];
  }
  return node;
}

/** Reads the camera's setting groups once and writes changes back one group at a time. */
function settingsStore(id, onState) {
  const groups = {};
  let saving = 0;
  return {
    groups,
    async load() {
      const data = await api(`/cameras/${esc(id)}/native`);
      for (const key of Object.keys(groups)) delete groups[key];
      Object.assign(groups, data.groups);
      return groups;
    },
    get(group, path) { return groups[group] == null ? undefined : dig(groups[group], path); },
    has(group, path) { const v = this.get(group, path); return v != null && typeof v !== 'object'; },
    /** Apply changes; resolves true on success. Shows the camera's error otherwise. */
    async set(group, changes) {
      saving += 1; onState?.('saving');
      try {
        groups[group] = await post(`/cameras/${esc(id)}/native/${group}`, changes);
        saving -= 1; if (!saving) onState?.('saved');
        return true;
      } catch (err) {
        saving -= 1; onState?.('error');
        toast(err.message, 'bad');
        return false;
      }
    },
  };
}

/** Controls bound to a settings store. Each returns null when the camera lacks the setting. */
function boundControls(store) {
  /** A select whose choices map to an on/off flag plus a mode value. */
  const modeSelect = (group, base, valueKey, label, options) => {
    if (!store.has(group, base + valueKey)) return null;
    const current = () => (store.get(group, base + 'enable') === '1' ? store.get(group, base + valueKey) : 'off');
    const input = h('select', { onchange: async () => {
      const v = input.value;
      const changes = v === 'off' ? { [base + 'enable']: 0 } : { [base + 'enable']: 1, [base + valueKey]: v };
      input.disabled = true;
      if (!await store.set(group, changes)) input.value = current();
      input.disabled = false;
    } }, [['off', 'Off'], ...options].map(([v, l]) => h('option', { value: v, selected: v === current() }, l)));
    return h('label.field', h('span', label), input);
  };
  return {
    modeSelect,
    slider(group, path, label, { min = 0, max = 255, show = (v) => v, toValue = (v) => v, fromValue = (v) => v, also } = {}) {
      if (!store.has(group, path)) return null;
      const current = () => fromValue(Number(store.get(group, path)));
      const out = h('output', show(current()));
      const input = h('input', { type: 'range', min, max, value: current(),
        oninput: (e) => { out.textContent = show(Number(e.target.value)); },
        onchange: async (e) => {
          const value = toValue(Number(e.target.value));
          const changes = { [path]: value, ...(also ? also(value) : {}) };
          if (!await store.set(group, changes)) { input.value = current(); out.textContent = show(current()); }
        } });
      return h('label.slider', h('span', label), input, out);
    },
    toggle(group, path, label, hint, { on = '1', off = '0', also } = {}) {
      if (!store.has(group, path)) return null;
      // A value that is neither on nor off is not a switch: leave it alone.
      if (![on, off].includes(store.get(group, path))) return null;
      const input = h('input', { type: 'checkbox', checked: store.get(group, path) === on,
        onchange: async () => {
          input.disabled = true;
          const value = input.checked ? on : off;
          if (!await store.set(group, { [path]: value, ...(also ? also(value) : {}) })) input.checked = store.get(group, path) === on;
          input.disabled = false;
        } });
      return h('label.switch-row', h('div.label', h('span', label), hint ? h('span.small.faint', hint) : null), input);
    },
    select(group, path, label, options, { changes, confirm } = {}) {
      if (!store.has(group, path)) return null;
      const value = store.get(group, path);
      const known = options.some(([v]) => v === value);
      const input = h('select', { onchange: async () => {
        const next = input.value;
        if (confirm && !await confirm(next)) { input.value = store.get(group, path); return; }
        input.disabled = true;
        if (!await store.set(group, changes ? changes(next) : { [path]: next })) input.value = store.get(group, path);
        input.disabled = false;
      } }, (known ? options : [[value, value], ...options]).map(([v, l]) => h('option', { value: v, selected: v === value }, l)));
      return h('label.field', h('span', label), input);
    },
    seg(group, path, options) {
      if (!store.has(group, path)) return null;
      const box = h('div.seg.wide');
      const paint = () => box.replaceChildren(...options.map(([v, l]) => h('button', { type: 'button', class: store.get(group, path) === v ? 'is-active' : '',
        onclick: async () => { box.classList.add('busy'); await store.set(group, { [path]: v }); box.classList.remove('busy'); paint(); } }, l)));
      paint();
      return box;
    },
    text(group, path, label, { maxLength = 31 } = {}) {
      if (!store.has(group, path)) return null;
      const input = h('input', { value: store.get(group, path), maxLength,
        onkeydown: (e) => { if (e.key === 'Enter') input.blur(); },
        onchange: async () => { if (!await store.set(group, { [path]: input.value })) input.value = store.get(group, path); } });
      return h('label.field', h('span', label), input);
    },
    /** A comma-separated list setting shown as one switch per item. */
    flags(group, path, items) {
      if (!store.has(group, path)) return [];
      const selected = () => new Set(store.get(group, path).split(',').map((s) => s.trim()).filter(Boolean));
      return items.map(([key, label]) => {
        const input = h('input', { type: 'checkbox', checked: selected().has(key), onchange: async () => {
          const next = selected();
          if (input.checked) next.add(key); else next.delete(key);
          if (!next.size) { input.checked = true; toast('Keep at least one type switched on', 'bad'); return; }
          const order = items.map(([k]) => k).filter((k) => next.has(k));
          if (!await store.set(group, { [path]: order.join(',') })) input.checked = selected().has(key);
        } });
        return h('label.switch-row', h('span', label), input);
      });
    },
  };
}

const NIGHT_MODES = [['auto', 'Auto (colour by day, black & white at night)'], ['color', 'Always colour'], ['blackAndWhite', 'Always black & white']];
const IR_MODES = [['auto', 'Auto'], ['open', 'On'], ['close', 'Off']];

function ControlPanel(first) {
  const id = first.id;
  let c = first;
  let signature = '';
  const root = h('div.stack', { style: { gap: '20px' } });
  let floodBtn = null, sirenBtn = null;

  const speed = h('input', { type: 'range', min: 1, max: 64, value: localStorage.getItem('rv.speed') || 32, oninput: (e) => localStorage.setItem('rv.speed', e.target.value) });
  const ptz = (command) => post(`/cameras/${esc(id)}/ptz`, { command, speed: Number(speed.value) }).catch((err) => toast(err.message, 'bad'));
  const hold = (button, onStart, onEnd) => {
    let active = false;
    const start = (e) => { e.preventDefault(); active = true; button.classList.add('pressed'); button.setPointerCapture?.(e.pointerId); onStart(); };
    const end = () => { if (!active) return; active = false; button.classList.remove('pressed'); onEnd(); };
    button.addEventListener('pointerdown', start);
    button.addEventListener('pointerup', end);
    button.addEventListener('pointercancel', end);
    button.addEventListener('lostpointercapture', end);
    return button;
  };
  const dir = (name, ic, cls = '') => hold(h('button', { 'aria-label': name, class: cls }, icon(ic)), () => ptz(name), () => ptz('stop'));
  const lens = (what, direction) => post(`/cameras/${esc(id)}/lens`, { what, direction }).catch((err) => toast(err.message, 'bad'));
  const lensRow = (what, label) => h('div.lens',
    hold(h('button.round.compact', { 'aria-label': `${label} out` }, icon('minus')), () => lens(what, 'out'), () => lens(what, 'stop')),
    h('span', label),
    hold(h('button.round.compact', { 'aria-label': `${label} in` }, icon('plus')), () => lens(what, 'in'), () => lens(what, 'stop')));

  function presetsSection() {
    const box = h('div.presets', h('span.small.faint', 'Loading saved positions…'));
    const load = () => api(`/cameras/${esc(id)}/presets`).then(({ presets }) => {
      box.replaceChildren(...(presets.length ? presets.map((p) =>
        h('button.compact', { onclick: (e) => run(e.currentTarget, () => post(`/cameras/${esc(id)}/presets`, { id: p.id })) }, p.name || `Position ${p.id}`))
        : [h('span.small.faint', 'None yet. Aim the camera, then choose “Save current”.')]));
    }).catch(() => box.replaceChildren(h('span.small.faint', 'Saved positions are unavailable right now.')));
    const save = () => {
      const pid = h('input', { type: 'number', min: 1, max: 64, value: 1 });
      const name = h('input', { placeholder: 'e.g. Driveway', maxLength: 31 });
      const close = modal('Save position', h('div.stack',
        h('p.muted.small', 'Saves where the camera is pointing now. Using an existing number replaces that position.'),
        h('label.field', h('span', 'Number'), pid), h('label.field', h('span', 'Name'), name),
        h('button.primary', { onclick: (e) => run(e.currentTarget, async () => {
          await post(`/cameras/${esc(id)}/presets`, { id: Number(pid.value), save_as: name.value || `Position ${pid.value}` });
          close(); load();
        }, 'Position saved') }, 'Save position')));
    };
    load();
    return h('section', h('div.spread', h('h3', 'Saved positions'), h('button.compact.ghost', { onclick: save }, icon('plus'), 'Save current')), box);
  }

  function paintToggle(button, on, label, pending = false) {
    if (!button) return;
    button.classList.toggle('is-on', !!on);
    button.classList.toggle('busy', pending);
    button.replaceChildren(icon(label === 'Siren' ? 'siren' : 'light'), h('span.grow', label), h('span.state', on ? 'On' : 'Off'));
  }
  function sync() {
    paintToggle(floodBtn, c.floodlight, 'Floodlight');
    paintToggle(sirenBtn, c.siren, 'Siren');
  }

  function build() {
    floodBtn = sirenBtn = null;
    if (!isLive(c)) {
      root.replaceChildren(h('div.notice', icon('warn'), h('span', 'Controls are available once the camera is online.')));
      return;
    }
    const caps = c.capabilities || {};
    const store = settingsStore(id);
    const ui = boundControls(store);
    const extras = { tracking: h('div'), flood: h('div'), lights: h('div.stack') };

    if (caps.floodlight) {
      floodBtn = h('button.tile-btn', { onclick: () => {
        const on = !c.floodlight;
        paintToggle(floodBtn, on, 'Floodlight', true);
        post(`/cameras/${esc(id)}/floodlight`, { on }).then(refreshCameras).catch((err) => { toast(err.message, 'bad'); sync(); });
      } });
    }
    if (caps.siren) {
      sirenBtn = h('button.tile-btn', { onclick: async () => {
        const on = !c.siren;
        if (on && !await confirmBox('Sound the siren?', 'The camera plays its alarm until you switch it off here.', 'Sound siren')) return;
        paintToggle(sirenBtn, on, 'Siren', true);
        post(`/cameras/${esc(id)}/siren`, { on }).then(refreshCameras).catch((err) => { toast(err.message, 'bad'); sync(); });
      } });
    }

    root.replaceChildren(
      caps.ptz ? h('section', h('h3', 'Pan & tilt'),
        h('div.pad',
          dir('leftUp', 'up', 'diag nw'), dir('up', 'up'), dir('rightUp', 'up', 'diag ne'),
          dir('left', 'left'), h('button.center', { 'aria-label': 'Stop', onclick: () => ptz('stop') }, icon('stop')), dir('right', 'right'),
          dir('leftDown', 'down', 'diag sw'), dir('down', 'down'), dir('rightDown', 'down', 'diag se')),
        h('label.slider', h('span', 'Speed'), speed, h('output')),
        extras.tracking) : null,
      caps.zoom ? h('section', h('h3', 'Lens'), lensRow('zoom', 'Zoom'), lensRow('focus', 'Focus')) : null,
      caps.ptz && caps.presets ? presetsSection() : null,
      floodBtn || sirenBtn ? h('section', h('h3', 'Light & siren'), h('div.toggle-grid', floodBtn, sirenBtn), extras.flood) : null,
      caps.led ? h('section', h('h3', 'Night vision'), extras.lights) : null,
      h('section', h('h3', 'Device'),
        h('div.row',
          h('button.compact', { onclick: () => cameraForm(c) }, icon('edit'), 'Edit camera'),
          h('button.compact.ghost', { onclick: async (e) => { if (await confirmBox('Reboot camera?', 'It will be offline for about a minute.', 'Reboot')) run(e.currentTarget, () => post(`/cameras/${esc(id)}/reboot`), 'Reboot requested'); } }, icon('power'), 'Reboot'))));
    sync();

    if (!caps.settings) return;
    store.load().then(() => {
      extras.tracking.replaceChildren(ui.toggle('ai', 'AiCfg.smartTrack', 'Auto-tracking', 'Follow what the camera detects'));
      extras.flood.replaceChildren(ui.slider('floodlight', 'FloodlightTask.brightness_cur', 'Brightness', {
        min: Number(store.get('floodlight', 'FloodlightTask.brightness_min') || 1),
        max: Number(store.get('floodlight', 'FloodlightTask.brightness_max') || 100), show: (v) => v + '%' }));
      extras.lights.replaceChildren(
        store.has('led', 'LedState.state') ? h('div.field', h('span', 'Infrared lights'), ui.seg('led', 'LedState.state', IR_MODES)) : null,
        ui.select('image', 'InputAdvanceCfg.DayNight.mode', 'Picture at night', NIGHT_MODES),
        ui.toggle('led', 'LedState.lightState', 'Status light', 'The small LED on the camera body', { on: 'open', off: 'close' }));
    }).catch(() => {});
  }

  function update(next) {
    c = next;
    const sig = JSON.stringify([isLive(c), c.capabilities]);
    if (sig !== signature) { signature = sig; build(); } else sync();
  }
  update(first);
  return { el: root, update };
}

function InfoPanel(c) {
  const d = c.status.device || {};
  const row = (k, v) => v == null || v === '' ? [] : [h('dt', k), h('dd', v)];
  const s = (which) => {
    const st = c.streams[which];
    return st.stats.running ? `${st.info.width}×${st.info.height} ${st.info.codec?.toUpperCase() || ''} · ${Math.round(st.stats.fps)} fps · ${st.stats.kbps} kb/s` : 'idle (starts on demand)';
  };
  const r = c.recorder || {};
  return h('div.stack',
    h('dl.kv',
      row('Status', c.status.message),
      row('Since', new Date(c.status.since).toLocaleString()),
      row('Model', d.model), row('Device name', d.name), row('Firmware', d.firmware), row('Hardware', d.hardware),
      row('Serial', d.serial), row('Build', d.build), row('Encryption', d.encryption),
      row('Address', c.config.kind === 'baichuan' ? `${c.config.host}:${c.config.port}` : c.config.kind.toUpperCase()),
      row('Main stream', s('main')), row('Sub stream', s('sub')),
      row('Recording mode', c.config.record_mode + (c.config.record_mode === 'motion' ? ` (${c.config.pre_roll_secs}s before, ${c.config.post_roll_secs}s after)` : '')),
      row('Recording now', r.recording ? `${r.reason} since ${fmt.time(r.since)}` : 'no'),
      row('Last motion', c.motion?.last_seen ? fmt.ago(c.motion.last_seen) : 'none yet')),
    r.error ? h('div.notice', icon('warn'), h('span', r.error)) : null,
    h('button.compact', { onclick: () => go(`#/recordings?camera=${esc(c.id)}`) }, icon('film'), 'View recordings'));
}

function CameraEvents(c) {
  const list = state.events.filter((e) => e.camera === c.id).slice(0, 40);
  if (!list.length) return h('p.muted.small', 'No events for this camera yet.');
  return h('div.timeline', list.map(eventRow));
}

// ---- camera settings ----

function SettingsPanel(first) {
  const id = first.id;
  let c = first;
  let wasLive = null;
  const saveState = h('span.save-state');
  const box = h('div.stack', { style: { gap: '22px' } });
  const root = h('div.stack', h('div.spread', h('span.small.muted', 'Changes apply to the camera right away.'), saveState), box);
  let fade = null;
  const store = settingsStore(id, (s) => {
    clearTimeout(fade);
    saveState.className = 'save-state ' + s;
    saveState.replaceChildren(s === 'saving' ? 'Saving…' : s === 'saved' ? [icon('check'), 'Saved'] : 'Not saved');
    if (s !== 'saving') fade = setTimeout(() => saveState.replaceChildren(), 2500);
  });
  const ui = boundControls(store);

  async function load() {
    if (c.config.kind !== 'baichuan') {
      box.replaceChildren(h('div.notice.info', icon('info'), h('span', 'Camera settings are available for cameras connected with the Reolink protocol. This camera is connected over RTSP, which only carries video.')));
      return;
    }
    if (!isLive(c)) {
      box.replaceChildren(h('div.notice', icon('warn'), h('span', 'Settings are available once the camera is online.')));
      return;
    }
    box.replaceChildren(h('div.row', h('div.spinner'), h('span.muted', 'Reading camera settings…')));
    try {
      await store.load();
      box.replaceChildren(...settingsSections(c, store, ui, load));
    } catch (err) {
      box.replaceChildren(h('div.notice', icon('warn'), h('span', err.message)), h('button.compact', { onclick: load }, 'Try again'));
    }
  }
  function update(next) {
    c = next;
    const live = isLive(c);
    if (live !== wasLive) { wasLive = live; load(); }
  }
  update(first);
  return { el: root, update };
}

function settingsSections(c, store, ui, reload) {
  const id = c.id;
  const section = (title, ...kids) => {
    const body = kids.flat(Infinity).filter(Boolean);
    return body.length ? h('section', h('h3', title), ...body) : null;
  };
  const restartNote = 'The camera restarts its video for about 40 seconds after this change.';
  const confirmRestart = () => confirmBox('Change this setting?', restartNote, 'Change', false);
  const out = [];

  // Picture
  const pictureKeys = ['bright', 'contrast', 'saturation', 'sharpen', 'hue'].filter((k) => store.has('image', 'VideoInput.' + k));
  const resetPicture = pictureKeys.length ? h('div.row', h('button.compact.ghost', { onclick: (e) => run(e.currentTarget, async () => {
    if (await store.set('image', Object.fromEntries(pictureKeys.map((k) => ['VideoInput.' + k, 128])))) await reload();
  }) }, 'Reset picture')) : null;
  out.push(section('Picture',
    ui.slider('image', 'VideoInput.bright', 'Brightness'),
    ui.slider('image', 'VideoInput.contrast', 'Contrast'),
    ui.slider('image', 'VideoInput.saturation', 'Saturation'),
    ui.slider('image', 'VideoInput.sharpen', 'Sharpness'),
    ui.slider('image', 'VideoInput.hue', 'Hue'),
    resetPicture));

  out.push(section('Orientation',
    ui.toggle('image', 'InputAdvanceCfg.flip', 'Flip top to bottom'),
    ui.toggle('image', 'InputAdvanceCfg.mirror', 'Mirror left to right'),
    store.has('image', 'InputAdvanceCfg.flip') ? h('p.small.faint', 'Camera mounted upside down? Switch on both.') : null));

  // Positions come from their own endpoint: see src/osd.rs.
  let positions = null;
  const painters = [];
  const readPositions = () => (positions ??= api(`/cameras/${esc(id)}/osd-position`));
  const position = (overlay, tag, label) => {
    if (!store.has('osd', tag + '.topLeftX')) return null;
    const input = h('select', { disabled: true }, h('option', 'Reading…'));
    const paint = (data) => {
      const cur = data[overlay]?.position;
      input.replaceChildren(...(cur ? [] : [h('option', { value: '', selected: true, disabled: true }, 'Custom')]),
        ...data.positions.map((p) => h('option', { value: p, selected: p === cur }, p)));
      input.disabled = false;
    };
    painters.push(paint);
    readPositions().then(paint).catch(() => input.replaceChildren(h('option', 'Not available')));
    input.onchange = async () => {
      input.disabled = true;
      const data = await run(null, () => post(`/cameras/${esc(id)}/osd-position`, { overlay, position: input.value }), `${label}: ${input.value}`);
      // The camera may move the other overlay too: show both as it reports them.
      if (data) { positions = Promise.resolve(data); painters.forEach((fn) => fn(data)); } else { positions = null; readPositions().then(paint); }
      input.disabled = false;
    };
    return h('label.field', h('span', label), input);
  };
  out.push(section('On-screen text & logo',
    ui.toggle('osd', 'OsdChannelName.enWatermark', 'Reolink logo', 'The watermark in the corner of the picture'),
    ui.toggle('osd', 'OsdChannelName.enable', 'Show camera name'),
    ui.text('osd', 'OsdChannelName.name', 'Name shown on the picture'),
    position('name', 'OsdChannelName', 'Name position'),
    ui.toggle('osd', 'OsdDatetime.enable', 'Show date and time'),
    position('time', 'OsdDatetime', 'Date and time position'),
    ui.toggle('osd', 'OsdChannelName.enBgcolor', 'Dark background behind text', 'Easier to read on bright scenes'),

    ui.select('general', 'SystemGeneral.osdFormat', 'Date format', [['MDY', 'Month / Day / Year'], ['DMY', 'Day / Month / Year'], ['YMD', 'Year / Month / Day']]),
    ui.toggle('general', 'SystemGeneral.timeFormat', '12-hour clock')));

  const hasThreshold = store.has('daynight', 'DayNightThreshold.thresholdval.cur');
  out.push(section('Day & night',
    ui.select('image', 'InputAdvanceCfg.DayNight.mode', 'Picture mode', NIGHT_MODES),
    store.has('led', 'LedState.state') ? h('div.field', h('span', 'Infrared lights'), ui.seg('led', 'LedState.state', IR_MODES)) : null,
    ui.slider('daynight', 'DayNightThreshold.thresholdval.cur', 'Switch point', {
      min: Number(store.get('daynight', 'DayNightThreshold.thresholdval.min') || 0),
      max: Number(store.get('daynight', 'DayNightThreshold.thresholdval.max') || 100) }),
    hasThreshold ? h('p.small.faint', 'How dark it must get before the camera switches to night mode.') : null,
    ui.toggle('led', 'LedState.lightState', 'Status light', 'The small LED on the camera body', { on: 'open', off: 'close' })));

  out.push(section('Exposure & light',
    ui.modeSelect('image', 'InputAdvanceCfg.PowerLineFrequency.', 'mode', 'Anti-flicker', [['50hz', '50 Hz lighting'], ['60hz', '60 Hz lighting'], ['outdoor', 'Outdoor']]),
    ui.modeSelect('image', 'InputAdvanceCfg.BLC.', 'mode', 'Backlight', [['backLight', 'Backlight compensation'], ['dynamicRange', 'Wide dynamic range']]),
    ui.modeSelect('image', 'InputAdvanceCfg.nr3d.', 'value', 'Noise reduction', [['low', 'Low'], ['medium', 'Medium'], ['high', 'High']]),
    ui.select('image', 'InputAdvanceCfg.Exposure.mode', 'Exposure', [['auto', 'Auto'], ['lownoise', 'Low noise (darker scenes)'], ['antismearing', 'Anti-smear (fast motion)']]),
    ui.select('image', 'InputAdvanceCfg.Scene.mode', 'White balance', [['auto', 'Auto'], ['manual', 'Manual']]),
    ...['Redgain', 'Bluegain'].map((k) => ui.slider('image', `InputAdvanceCfg.Scene.${k}.cur`, k === 'Redgain' ? 'Red gain (manual white balance)' : 'Blue gain (manual white balance)', {
      min: Number(store.get('image', `InputAdvanceCfg.Scene.${k}.min`) || 0),
      max: Number(store.get('image', `InputAdvanceCfg.Scene.${k}.max`) || 255) }))));

  out.push(encoderSection(store, ui, confirmRestart, restartNote));

  const sensPath = 'MD.sensInfoNew.sensitivityDefault';
  const windows = arr(store.get('motion', 'MD.sensitivityInfoList.sensitivityInfo'));
  out.push(section('Detection',
    ui.slider('motion', sensPath, 'Motion sensitivity', { min: 1, max: 50,
      fromValue: (v) => 51 - v, toValue: (v) => 51 - v,
      also: (value) => Object.fromEntries(windows.map((_, i) => [`MD.sensitivityInfoList.sensitivityInfo[${i}].sensitivity`, value])) }),
    store.has('motion', sensPath) ? h('p.small.faint', 'Higher picks up smaller movements.') : null,
    store.has('ai', 'AiCfg.detectType') ? h('div.small.muted', 'Smart detection') : null,
    ui.flags('ai', 'AiCfg.detectType', [['people', 'People'], ['vehicle', 'Vehicles'], ['dog_cat', 'Animals']]),
    ui.toggle('ai', 'AiCfg.smartTrack', 'Auto-tracking', 'The camera turns to follow what it detects')));

  out.push(section('Floodlight',
    ui.toggle('floodlight', 'FloodlightTask.enable', 'Turn on at night when something is detected'),
    ui.flags('floodlight', 'FloodlightTask.detectType', [['people', 'For people'], ['vehicle', 'For vehicles'], ['dog_cat', 'For animals']]),
    ui.toggle('floodlight', 'FloodlightTask.preview_auto', 'Turn on at night while watching live'),
    ui.slider('floodlight', 'FloodlightTask.brightness_cur', 'Brightness', {
      min: Number(store.get('floodlight', 'FloodlightTask.brightness_min') || 1),
      max: Number(store.get('floodlight', 'FloodlightTask.brightness_max') || 100), show: (v) => v + '%' }),
    ui.select('floodlight', 'FloodlightTask.duration', 'Stay on for', [['30', '30 seconds'], ['60', '1 minute'], ['180', '3 minutes'], ['300', '5 minutes'], ['600', '10 minutes']])));

  out.push(section('Sound',
    ui.toggle('encoder', 'Compression.mainStream.audio', 'Record sound', 'Microphone audio in the video streams',
      { also: (v) => (store.has('encoder', 'Compression.subStream.audio') ? { 'Compression.subStream.audio': v } : {}) }),
    ui.slider('audio', 'audioCfg.volume', 'Speaker volume', { min: 0, max: 100, show: (v) => v + '%' })));

  // What the camera does by itself: its own SD card and alerts.
  const delays = arr(store.get('recordcfg', 'RecordCfg.timeList.time')).map(String);
  out.push(section('Camera’s own recording (SD card)',
    ui.toggle('record', 'Record.enable', 'Record to the camera’s SD card', 'Separate from recording in Reaper Vision'),
    ui.toggle('recordcfg', 'RecordCfg.cycle', 'Overwrite the oldest when full'),
    delays.length ? ui.select('recordcfg', 'RecordCfg.recordDelayTime', 'Keep recording after an event', delays.map((v) => [v, `${v} seconds`])) : null));

  out.push(section('Alerts from the camera',
    ui.toggle('push', 'PushTask.enable', 'Phone notifications', 'Sent by the Reolink app'),
    ui.toggle('email', 'EmailTask.enable', 'Email alerts', 'Uses the email server set in the Reolink app'),
    ui.toggle('ftp', 'FtpTask.enable', 'FTP upload'),
    ui.toggle('alarmsound', 'AudioTask.enable', 'Sound the siren on detection'),
    ui.toggle('pir', 'rfAlarmCfg.enable', 'PIR motion sensor', 'Heat sensor that helps detect people and animals'),
    ui.slider('pir', 'rfAlarmCfg.sensiValue', 'PIR sensitivity', { min: 1, max: 100 }),
    ui.toggle('pir', 'rfAlarmCfg.reduceFalseAlarm', 'Reduce false PIR alarms')));

  const g = (k) => store.get('general', 'SystemGeneral.' + k);
  const pad2 = (v) => String(v).padStart(2, '0');
  let clock = null;
  if (store.has('general', 'SystemGeneral.year')) {
    const tz = -Number(g('timeZone') || 0) / 3600;
    clock = `${g('year')}-${pad2(g('month'))}-${pad2(g('day'))} ${pad2(g('hour'))}:${pad2(g('minute'))} (UTC${tz >= 0 ? '+' : ''}${tz})`;
  }
  const net = store.get('network', 'Ip') || {};
  out.push(section('Camera',
    ui.text('general', 'SystemGeneral.deviceName', 'Device name'),
    clock ? h('div.switch-row', h('div.label', h('span', 'Camera clock'), h('span.small.faint.mono', clock)),
      h('button.compact', { onclick: (e) => run(e.currentTarget, async () => { await post(`/cameras/${esc(id)}/native/sync-time`); await reload(); }, 'Camera clock set from this computer') }, 'Set from this computer')) : null,
    net.ip ? h('dl.kv', h('dt', 'IP address'), h('dd', net.ip), net.mac ? [h('dt', 'MAC address'), h('dd.mono', net.mac)] : null, net.gateway ? [h('dt', 'Gateway'), h('dd', net.gateway)] : null) : null));

  // Optional services for other apps
  const servicesBox = h('div.stack', h('span.small.faint', 'Reading…'));
  const loadServices = () => api(`/cameras/${esc(id)}/services`).then((services) => {
    const labels = { rtsp: ['RTSP', 'Video for other players and recorders'], onvif: ['ONVIF', 'Discovery and control by third-party recorders'], http: ['HTTP', 'Reolink web page'], https: ['HTTPS', 'Encrypted Reolink web page'], rtmp: ['RTMP', 'Older streaming format'] };
    servicesBox.replaceChildren(...Object.entries(labels).filter(([k]) => services[k]).map(([k, [label, hint]]) => {
      const input = h('input', { type: 'checkbox', checked: !!services[k].enabled, onchange: async () => {
        input.disabled = true;
        const ok = await run(null, () => post(`/cameras/${esc(id)}/services`, { [k]: input.checked }), `${label} ${input.checked ? 'on' : 'off'}`);
        if (!ok) input.checked = !input.checked;
        input.disabled = false;
      } });
      return h('label.switch-row', h('div.label', h('span', `${label} · port ${services[k].port ?? '?'}`), h('span.small.faint', hint)), input);
    }));
  }).catch(() => servicesBox.replaceChildren(h('span.small.faint', 'Not available on this camera.')));
  out.push(h('details.adv', { ontoggle: (e) => { if (e.currentTarget.open && !servicesBox.dataset.loaded) { servicesBox.dataset.loaded = 1; loadServices(); } } },
    h('summary', icon('wifi'), 'Connections for other apps'),
    h('div.stack', h('p.small.muted', 'Reaper Vision does not need any of these. Switch one on only if another app or recorder needs it.'), servicesBox)));

  // Protocol console
  const msg = h('input', { type: 'number', value: 208, min: 1 });
  const body = h('textarea', { rows: 4, placeholder: 'Optional XML body' });
  const result = h('pre.console', 'The reply appears here.');
  out.push(h('details.adv', h('summary', icon('terminal'), 'Protocol console'),
    h('div.stack',
      h('p.small.muted', 'Send one native-protocol message to the camera. For example 208 reads the light state and 26 reads the picture settings.'),
      h('label.field', h('span', 'Message number'), msg), body,
      h('button.compact', { onclick: (e) => run(e.currentTarget, async () => {
        const reply = await post(`/cameras/${esc(id)}/bc`, { msg_id: Number(msg.value), body: body.value });
        result.textContent = reply.timeout ? 'No reply.' : `code ${reply.code}\n${reply.xml || ''}`;
      }) }, 'Send'), result)));

  const shown = out.filter(Boolean);
  if (shown.length <= 2) shown.unshift(h('div.notice', icon('info'), h('span', 'This camera did not report any settings.')));
  return shown;
}

function encoderSection(store, ui, confirmRestart, restartNote) {
  const comp = store.get('encoder', 'Compression');
  if (!comp?.mainStream) return null;
  const infos = arr(store.get('streams', 'StreamInfoList.StreamInfo'));
  const tableOf = (info, type) => arr(info?.encodeTable).find((t) => t.type === type);
  const mainTables = infos.map((info) => tableOf(info, 'mainStream')).filter(Boolean);
  const main = comp.mainStream, sub = comp.subStream;
  const mainTable = mainTables.find((t) => t.resolution?.width === main.width && t.resolution?.height === main.height);
  const info = infos.find((i) => tableOf(i, 'mainStream') === mainTable) || infos[0];
  const subTable = tableOf(info, 'subStream');
  const list = (table, key, current) => {
    const values = (table?.[key] || '').split(',').map((s) => s.trim()).filter(Boolean);
    return values.includes(current) || !current ? values : [current, ...values];
  };
  const codecs = (table) => arr(table?.videoEncTypeList?.videoEncType);
  const codecName = (v) => (v === '1' ? 'H.265 (smaller files)' : 'H.264 (most compatible)');
  const p = (stream, key) => `Compression.${stream}.${key}`;
  const size = (t) => `${t.resolution.width}*${t.resolution.height}`;

  const resolution = mainTables.length > 1 ? ui.select('encoder', p('mainStream', 'resolutionName'), 'Resolution',
    mainTables.map((t) => [size(t), `${t.resolution.width} × ${t.resolution.height}`]), {
      confirm: confirmRestart,
      changes: (next) => {
        const t = mainTables.find((x) => size(x) === next);
        const changes = { [p('mainStream', 'resolutionName')]: next, [p('mainStream', 'width')]: t.resolution.width, [p('mainStream', 'height')]: t.resolution.height };
        if (!list(t, 'framerateTable').includes(main.frame)) changes[p('mainStream', 'frame')] = t.defaultFramerate;
        if (!list(t, 'bitrateTable').includes(main.bitRate)) changes[p('mainStream', 'bitRate')] = t.defaultBitrate;
        return changes;
      } }) : null;
  const kbps = (v) => (Number(v) >= 1024 ? `${(Number(v) / 1024).toFixed(Number(v) % 1024 ? 1 : 0)} Mb/s` : `${v} kb/s`);
  // Keyframe interval, as a multiple of the frame rate (Reolink's "I-frame interval").
  const gop = (stream) => {
    const min = Number(store.get('encoder', p(stream, 'gop.min'))), max = Number(store.get('encoder', p(stream, 'gop.max')));
    if (!store.has('encoder', p(stream, 'gop.cur')) || !(max > min)) return null;
    const choices = Array.from({ length: max - min + 1 }, (_, i) => String(min + i));
    return ui.select('encoder', p(stream, 'gop.cur'), 'Keyframe interval', choices.map((v) => [v, `${v}× frame rate`]));
  };
  const rows = (stream, cur, table) => [
    ui.select('encoder', p(stream, 'frame'), 'Frame rate', list(table, 'framerateTable', cur.frame).map((v) => [v, `${v} fps`])),
    ui.select('encoder', p(stream, 'bitRate'), 'Quality (bitrate)', list(table, 'bitrateTable', cur.bitRate).map((v) => [v, kbps(v)])),
    codecs(table).length > 1 ? ui.select('encoder', p(stream, 'videoEncType'), 'Compression', codecs(table).map((v) => [v, codecName(v)]), { confirm: confirmRestart }) : null,
    ui.select('encoder', p(stream, 'encoderType'), 'Bitrate mode', [['cbr', 'Constant (steady quality)'], ['vbr', 'Variable (smaller files)']]),
    ui.select('encoder', p(stream, 'encoderProfile'), 'Encoder profile', [['high', 'High'], ['main', 'Main'], ['base', 'Baseline']]),
    gop(stream),
  ];
  return h('section', h('h3', 'Video streams'),
    h('div.small.muted', 'HD stream (recording and HD view)'),
    resolution, ...rows('mainStream', main, mainTable),
    sub ? h('div.small.muted', { style: { marginTop: '6px' } }, 'SD stream (live grid and quick view)') : null,
    ...(sub ? rows('subStream', sub, subTable) : []),
    h('p.small.faint', 'Changing resolution or compression restarts the camera’s video for about 40 seconds.'));
}

// ---------------------------------------------------------------- recordings

function RecordingsView(root, _parts, params) {
  let camera = params.camera || '';
  let day = params.date || '';
  let selecting = false;
  const selected = new Set();
  let clips = [];
  const camSelect = h('select', { onchange: (e) => { camera = e.target.value; day = ''; load(); } },
    h('option', { value: '' }, 'All cameras'), state.cameras.map((c) => h('option', { value: c.id, selected: c.id === camera }, c.name)));
  const selectBtn = h('button.compact.ghost', { onclick: () => { selecting = !selecting; selected.clear(); render(); } });
  const deleteBtn = h('button.compact.danger', { onclick: deleteSelected });
  const days = h('div.day-chips');
  const grid = h('div.clips');
  const summary = h('span.chip');
  root.append(h('div.view-head', h('h1', 'Recordings'), summary, selectBtn, deleteBtn),
    h('div.filters', camSelect), days, grid);

  async function load() {
    const q = `camera=${esc(camera)}`;
    const [{ days: list }] = await Promise.all([api('/recordings/days?' + q)]);
    if (!day || !list.includes(day)) day = list[0] || '';
    days.replaceChildren(...list.map((d) => h('button', { class: d === day ? 'is-active' : '', onclick: () => { day = d; load(); } }, fmt.dayKey(d))));
    const data = day ? await api(`/recordings?${q}&date=${esc(day)}`) : { recordings: [] };
    clips = data.recordings;
    render();
  }

  function render() {
    selectBtn.textContent = selecting ? 'Cancel' : 'Select';
    selectBtn.hidden = !clips.length;
    deleteBtn.hidden = !selecting || !selected.size;
    deleteBtn.replaceChildren(icon('trash'), `Delete ${selected.size}`);
    const total = clips.reduce((n, r) => n + r.size, 0);
    summary.textContent = clips.length ? `${clips.length} clips · ${fmt.bytes(total)}` : 'No clips';
    if (!clips.length) {
      grid.replaceChildren(h('div.empty', { style: { gridColumn: '1 / -1' } }, icon('film'), h('h2', 'Nothing recorded yet'),
        h('p', 'Set a camera to record on motion or continuously, or press Record in its live view.'),
        h('button', { onclick: () => go('#/cameras') }, 'Recording settings')));
      return;
    }
    grid.replaceChildren(...clips.map((r, i) => {
      const c = cam(r.camera);
      const thumb = h('div.thumb', { style: r.thumb ? { backgroundImage: `url("${r.thumb}")` } : {} },
        r.thumb ? null : icon(r.status === 'recording' ? 'rec' : 'film'),
        h('span.chip', { class: r.status === 'recording' ? 'rec' : '' }, r.status === 'recording' ? 'Recording' : r.reason),
        r.duration_secs != null ? h('span.dur', fmt.dur(r.duration_secs)) : null);
      const card = h('div.clip', { class: selected.has(r.id) ? 'selected' : '', onclick: () => {
        if (selecting) { selected.has(r.id) ? selected.delete(r.id) : selected.add(r.id); render(); return; }
        if (r.video) player(i);
      } },
        selecting ? h('input.pick', { type: 'checkbox', checked: selected.has(r.id), onclick: (e) => e.preventDefault() }) : null,
        thumb,
        h('div.meta', h('strong', fmt.short(r.start) + (r.end ? ' – ' + fmt.short(r.end) : '')),
          h('span.small.muted', `${c?.name || r.camera} · ${fmt.bytes(r.size)}${r.status === 'raw' ? ' · .ts' : ''}`)));
      return card;
    }));
  }

  function player(index) {
    const r = clips[index];
    const video = h('video', { src: r.video, controls: true, autoplay: true, playsInline: true });
    const c = cam(r.camera);
    const close = modal(`${c?.name || r.camera} · ${new Date(r.start).toLocaleString()}`, h('div.stack',
      video,
      r.codec === 'h265' ? h('p.small.faint', 'H.265 video: if it does not play here, download it and open it in VLC.') : null,
      h('div.row',
        h('button.compact', { disabled: index >= clips.length - 1, onclick: () => { close(); player(index + 1); } }, icon('left'), 'Earlier'),
        h('button.compact', { disabled: index <= 0, onclick: () => { close(); player(index - 1); } }, 'Later', icon('right')),
        h('span.grow'),
        h('button.compact', { onclick: () => download(r.video + '?download=1', 'Downloading…') }, icon('download'), 'Download'),
        h('button.compact.danger', { onclick: async () => {
          if (!(await confirmBox('Delete this clip?', 'The file is removed from disk.', 'Delete'))) return;
          await run(null, () => post('/recordings/delete', { ids: [r.id] }), 'Clip deleted');
          close(); load();
        } }, icon('trash'), 'Delete'))), { wide: true, onclose: () => video.pause() });
  }

  async function deleteSelected() {
    if (!(await confirmBox(`Delete ${selected.size} clips?`, 'The files are removed from disk and cannot be recovered.', 'Delete'))) return;
    await run(deleteBtn, () => post('/recordings/delete', { ids: [...selected] }), 'Clips deleted');
    selecting = false; selected.clear(); load();
  }

  state.listeners.add((kind) => {
    if (kind === 'event' && state.events[0]?.kind === 'recording') setTimeout(load, 4000);
  });
  load().catch((err) => toast(err.message, 'bad'));
}

// ---------------------------------------------------------------- events

function eventRow(e) {
  const ic = { motion: 'motion', recording: 'rec', camera: 'camera', snapshot: 'snap', system: 'info' }[e.kind] || 'info';
  const c = cam(e.camera);
  return h('div.event', { class: e.kind, onclick: e.camera && c ? () => go('#/camera/' + e.camera) : null, style: { cursor: e.camera && c ? 'pointer' : 'default' } },
    h('div.ico', icon(ic)),
    h('div.what', h('strong', e.message), h('span', c?.name || e.camera || 'Reaper Vision')),
    h('time', { datetime: e.time, title: new Date(e.time).toLocaleString() }, fmt.time(e.time)));
}

function EventsView(root) {
  let kind = '';
  let camera = '';
  const list = h('div');
  const kinds = [['', 'All'], ['motion', 'Motion'], ['recording', 'Recording'], ['camera', 'Camera'], ['system', 'System']];
  const seg = h('div.seg', kinds.map(([k, l]) => h('button', { class: k === kind ? 'is-active' : '', onclick: (e) => {
    kind = k; $$('button', seg).forEach((b) => b.classList.toggle('is-active', b === e.currentTarget)); render();
  } }, l)));
  const camSelect = h('select', { style: { width: 'auto', minWidth: '180px', minHeight: 'var(--touch-compact)' }, onchange: (e) => { camera = e.target.value; render(); } },
    h('option', { value: '' }, 'All cameras'), state.cameras.map((c) => h('option', { value: c.id }, c.name)));
  root.append(h('div.view-head', h('h1', 'Events'), seg, camSelect), list);

  function render() {
    const events = state.events.filter((e) => (!kind || e.kind === kind) && (!camera || e.camera === camera));
    if (!events.length) {
      list.replaceChildren(h('div.empty', icon('bell'), h('h2', 'Quiet so far'), h('p', 'Motion, recordings and camera changes appear here as they happen.')));
      return;
    }
    const out = [];
    let lastDay = '';
    for (const e of events.slice(0, 300)) {
      const d = fmt.day(e.time);
      if (d !== lastDay) { out.push(h('div.day-label', d)); lastDay = d; }
      out.push(eventRow(e));
    }
    list.replaceChildren(h('div.timeline', out));
  }
  state.listeners.add((k) => { if (k === 'event') render(); });
  render();
}

// ---------------------------------------------------------------- cameras

function CamerasView(root, _parts, params) {
  const list = h('div.cam-list');
  const scanBox = h('div');
  const scanBtn = h('button.compact', { onclick: () => scan() }, icon('search'), 'Scan network');
  root.append(
    h('div.view-head', h('h1', 'Cameras'), scanBtn,
      h('button.compact.primary', { onclick: () => cameraForm() }, icon('plus'), 'Add camera')),
    scanBox, list);

  function render() {
    if (!state.cameras.length) {
      list.replaceChildren(h('div.empty', icon('camera'), h('h2', 'No cameras yet'),
        h('p', 'Scan the network to find Reolink cameras, or add one by IP address.')));
      return;
    }
    list.replaceChildren(...state.cameras.map((c) => {
      const enabled = h('input', { type: 'checkbox', checked: c.config.enabled, title: 'Enabled',
        onchange: (e) => run(null, () => api(`/cameras/${esc(c.id)}`, { method: 'PUT', body: { ...c.config, password: '', enabled: e.target.checked } })).then(refreshCameras) });
      const thumb = h('div.thumb', isLive(c) ? h('img', { src: `/api/cameras/${esc(c.id)}/snapshot.jpg?t=${Math.floor(Date.now() / 60000)}`, alt: '', loading: 'lazy', onerror: (e) => e.target.remove() }) : null);
      return h('div.cam-row',
        thumb,
        h('div.info',
          h('div.row', h('strong', c.name), stateChip(c), recChip(c)),
          h('span.small.muted', [
            c.config.kind === 'baichuan' ? `${c.config.host}:${c.config.port}` : 'RTSP',
            c.status.device?.model, `records: ${c.config.record_mode}`,
          ].filter(Boolean).join(' · ')),
          c.status.state !== 'online' && c.status.message ? h('span.small.faint', c.status.message) : null),
        h('div.row',
          enabled,
          h('button.compact', { onclick: () => go('#/camera/' + c.id) }, 'Open'),
          h('button.round.compact', { title: 'Edit', onclick: () => cameraForm(c) }, icon('edit')),
          h('button.round.compact.ghost', { title: 'Remove', onclick: async () => {
            if (!(await confirmBox(`Remove ${c.name}?`, 'Its recordings stay on disk.', 'Remove'))) return;
            await run(null, () => api(`/cameras/${esc(c.id)}`, { method: 'DELETE' }), 'Camera removed');
            refreshCameras();
          } }, icon('trash'))));
    }));
  }

  async function scan() {
    scanBtn.disabled = true;
    scanBox.replaceChildren(h('div.card', { style: { marginBottom: '16px' } }, h('div.row', h('div.spinner'),
      h('div', h('strong', 'Scanning your network…'), h('p.small.muted', 'Looking for Reolink broadcasts, ONVIF devices and the Reolink port on your subnet. Takes about 10 seconds.')))));
    try {
      const { devices } = await post('/discover');
      const cards = devices.map((d) => h('div.found',
        h('div', h('div.row', h('strong', d.name || d.ip), d.reolink ? h('span.chip.good', 'Reolink') : h('span.chip', 'Device'), d.added ? h('span.chip', 'Added') : null),
          h('p.small.muted', [d.ip, d.model, d.mac, d.ports?.length ? 'ports ' + d.ports.join(', ') : ''].filter(Boolean).join(' · '))),
        d.added ? h('button.compact.ghost', { onclick: () => go('#/camera/' + d.added) }, 'Open')
          : h('button.compact.primary', { onclick: () => cameraForm(null, { name: d.name || `Camera ${d.ip.split('.').pop()}`, host: d.ip, https: !d.ports?.includes(80) && d.ports?.includes(443), http_port: d.ports?.includes(80) ? 80 : 443 }) }, icon('plus'), 'Add')));
      scanBox.replaceChildren(h('div.card', { style: { marginBottom: '16px' } },
        h('div.card-head', h('h2', `Found ${devices.length} device${devices.length === 1 ? '' : 's'}`), h('button.round.compact.ghost', { onclick: () => scanBox.replaceChildren() }, icon('close'))),
        devices.length ? cards : h('p.muted', 'Nothing answered. Make sure the cameras are powered and on the same network as this computer, or add one by IP address.')));
    } catch (err) {
      scanBox.replaceChildren();
      toast(err.message, 'bad');
    } finally {
      scanBtn.disabled = false;
    }
  }

  state.listeners.add((k) => { if (k === 'cameras' && !document.querySelector('.modal')) render(); });
  render();
  if (params.scan) scan();
}

function cameraForm(existing, preset = {}) {
  const c = existing ? { ...existing.config } : {
    name: '', kind: 'baichuan', host: '', port: 9000, channel: 0, username: 'admin', password: '', enabled: true,
    http_enabled: false, http_port: 80, https: false, rtsp_main: '', rtsp_sub: '', record_mode: 'motion', record_stream: 'main',
    pre_roll_secs: 5, post_roll_secs: 20, ...preset,
  };
  const input = (key, attrs = {}) => h('input', { value: c[key] ?? '', ...attrs, oninput: (e) => { c[key] = attrs.type === 'number' ? Number(e.target.value) : e.target.value; } });
  const check = (key) => h('input', { type: 'checkbox', checked: !!c[key], onchange: (e) => { c[key] = e.target.checked; sync(); } });
  const kindSeg = h('div.seg', [['baichuan', 'Reolink'], ['rtsp', 'RTSP']].map(([k, l]) =>
    h('button', { type: 'button', class: c.kind === k ? 'is-active' : '', onclick: (e) => { c.kind = k; $$('button', kindSeg).forEach((b) => b.classList.toggle('is-active', b === e.currentTarget)); sync(); } }, l)));
  const modeSeg = h('div.seg', [['off', 'Off'], ['motion', 'On motion'], ['continuous', '24/7']].map(([k, l]) =>
    h('button', { type: 'button', class: c.record_mode === k ? 'is-active' : '', onclick: (e) => { c.record_mode = k; $$('button', modeSeg).forEach((b) => b.classList.toggle('is-active', b === e.currentTarget)); sync(); } }, l)));

  const reolink = h('div.stack',
    h('div.form-grid',
      h('label.field', h('span', 'IP address'), input('host', { placeholder: '192.168.1.50', inputMode: 'decimal' })),
      h('label.field', h('span', 'User name'), input('username', { autocomplete: 'off' })),
      h('label.field', h('span', 'Password'), h('input', { type: 'password', autocomplete: 'new-password', placeholder: existing?.config.has_password ? 'Unchanged' : 'Camera password', oninput: (e) => { c.password = e.target.value; } }))),
    h('details.adv',
      h('summary', 'Advanced'),
      h('div.stack',
        h('div.form-grid',
          h('label.field', h('span', 'Port'), input('port', { type: 'number' })),
          h('label.field', h('span', 'Channel (NVR only)'), input('channel', { type: 'number', min: 0 }))))));
  const rtsp = h('div.stack',
    h('label.field', h('span', 'Main stream URL'), input('rtsp_main', { placeholder: 'rtsp://user:pass@192.168.1.50:554/h264Preview_01_main' })),
    h('label.field', h('span', 'Sub stream URL (optional)'), input('rtsp_sub', { placeholder: 'rtsp://user:pass@192.168.1.50:554/h264Preview_01_sub' })));
  const motionOpts = h('div.form-grid',
    h('label.field', h('span', 'Seconds before motion'), input('pre_roll_secs', { type: 'number', min: 0, max: 30 })),
    h('label.field', h('span', 'Seconds after motion'), input('post_roll_secs', { type: 'number', min: 0, max: 600 })));
  const recStream = h('label.field', h('span', 'Record from'), h('select', { onchange: (e) => { c.record_stream = e.target.value; } },
    h('option', { value: 'main', selected: c.record_stream === 'main' }, 'Main stream (full quality)'),
    h('option', { value: 'sub', selected: c.record_stream === 'sub' }, 'Sub stream (small files)')));
  const result = h('div');
  function sync() {
    reolink.hidden = c.kind !== 'baichuan';
    rtsp.hidden = c.kind !== 'rtsp';
    motionOpts.hidden = c.record_mode !== 'motion';
    recStream.hidden = c.record_mode === 'off';
  }
  const save = h('button.primary', { type: 'submit' }, existing ? 'Save changes' : 'Add camera');
  const test = h('button', { type: 'button', onclick: async () => {
    result.replaceChildren(h('div.row', h('div.spinner'), h('span.muted', 'Connecting…')));
    try {
      const r = await post('/cameras/test', { ...c, password: c.password || '' });
      result.replaceChildren(h('div.notice.info', icon('check'), h('div.stack', { style: { gap: '4px' } },
        h('strong', 'Connected' + (r.model ? ` to ${r.model}` : '')),
        r.firmware ? h('span.small', `Firmware ${r.firmware}`) : null,
        null)));
      if (!c.name && r.name) { c.name = r.name; $('input', form).value = r.name; }
    } catch (err) {
      result.replaceChildren(h('div.notice', icon('warn'), h('span', err.message + (existing?.config.has_password && !c.password ? ' (enter the password to test)' : ''))));
    }
  } }, 'Test connection');
  const form = h('form.stack', { onsubmit: async (e) => {
    e.preventDefault();
    const saved = await run(save, () => existing
      ? api(`/cameras/${esc(existing.id)}`, { method: 'PUT', body: c })
      : post('/cameras', c), existing ? 'Camera saved' : 'Camera added');
    if (saved) { close(); await refreshCameras(); if (!existing && saved.id) go('#/camera/' + saved.id); }
  } },
    h('label.field', h('span', 'Name'), input('name', { placeholder: 'Front door', required: true, maxLength: 60 })),
    h('label.field', h('span', 'Connection'), kindSeg),
    reolink, rtsp,
    h('div.stack', h('h3', { style: { marginTop: '6px' } }, 'Recording'), modeSeg, motionOpts, recStream),
    existing ? h('div.switch-row', h('span', 'Enabled'), check('enabled')) : null,
    result,
    h('div.row', { style: { justifyContent: 'flex-end' } }, test, save));
  const close = modal(existing ? `Edit ${existing.name}` : 'Add a camera', form);
  sync();
  setTimeout(() => $('input', form)?.focus(), 50);
}

// ---------------------------------------------------------------- settings

function SettingsView(root) {
  const body = h('div.cols');
  root.append(h('div.view-head', h('h1', 'Settings')), body);
  api('/system').then((sys) => {
    state.system = sys;
    const st = { ...sys.storage.config };
    const field = (key, label, attrs = {}) => h('label.field', h('span', label), h('input', { value: st[key], ...attrs, oninput: (e) => { st[key] = attrs.type === 'number' ? Number(e.target.value) : e.target.value; } }));
    const total = sys.storage.used_bytes;
    const storage = h('div.card',
      h('div.card-head', h('h2', 'Recording storage'), h('span.chip', fmt.bytes(total))),
      h('div.stack',
        field('path', 'Folder'),
        h('p.small.faint.mono', sys.storage.path_absolute),
        h('div.form-grid',
          field('retention_days', 'Keep recordings (days, 0 = forever)', { type: 'number', min: 0 }),
          field('max_gb', 'Size limit (GB, 0 = none)', { type: 'number', min: 0, step: 1 }),
          field('segment_minutes', 'Minutes per file', { type: 'number', min: 1, max: 60 })),
        sys.storage.per_camera.length ? h('div.stack', { style: { gap: '8px' } }, sys.storage.per_camera.map((p) => h('div.stack', { style: { gap: '4px' } },
          h('div.spread.small', h('span', cam(p.camera)?.name || p.camera), h('span.muted', fmt.bytes(p.bytes))),
          h('div.bar', h('i', { style: { width: (total ? (p.bytes / total) * 100 : 0) + '%' } }))))) : null,
        h('button.compact', { onclick: (e) => run(e.currentTarget, () => api('/system/storage', { method: 'PUT', body: st }), 'Storage settings saved') }, 'Save')));

    const pw = h('input', { type: 'password', placeholder: sys.password_set ? 'New password' : 'Choose a password', autocomplete: 'new-password' });
    const security = h('div.card',
      h('div.card-head', h('h2', 'Dashboard access'), sys.password_set ? h('span.chip.good', icon('shield'), 'Protected') : h('span.chip.warn', 'Open')),
      h('div.stack',
        h('p.small.muted', sys.password_set ? 'Anyone opening the dashboard must enter this password.' : `No password. Fine while Reaper Vision only listens on this computer (${sys.bind}); set one before opening it to your network.`),
        pw,
        h('div.row',
          h('button.compact', { onclick: (e) => run(e.currentTarget, () => post('/system/password', { password: pw.value }), 'Password saved').then(() => route()) }, sys.password_set ? 'Change password' : 'Set password'),
          sys.password_set ? h('button.compact.ghost', { onclick: async (e) => { if (await confirmBox('Remove the password?', 'The dashboard will open without signing in.', 'Remove')) run(e.currentTarget, () => post('/system/password', { password: '' }), 'Password removed').then(() => route()); } }, 'Remove password') : null,
          sys.password_set ? h('button.compact.ghost', { onclick: () => post('/logout').then(() => location.reload()) }, 'Sign out') : null)));

    const about = h('div.card',
      h('div.card-head', h('h2', 'System')),
      h('dl.kv',
        h('dt', 'Version'), h('dd', 'Reaper Vision ' + sys.version),
        h('dt', 'Running for'), h('dd', fmt.uptime(sys.uptime_secs)),
        h('dt', 'Listening on'), h('dd.mono', sys.bind),
        h('dt', 'Config file'), h('dd.mono', sys.config_path),
        h('dt', 'ffmpeg'), h('dd', sys.ffmpeg ? h('span.small', sys.ffmpeg.replace('ffmpeg version ', '')) : h('span', { style: { color: 'var(--bad)' } }, 'Not found — live view and recording need ffmpeg'))),
      h('p.small.faint', { style: { marginTop: '18px' } }, 'Reaper Vision is open-source software (MIT). It is not affiliated with Reolink.'));
    body.replaceChildren(storage, h('div', security, about));
  }).catch((err) => toast(err.message, 'bad'));
}

// ---------------------------------------------------------------- boot

function showLogin() {
  $('#app').hidden = true;
  $('#login').hidden = false;
  source?.close();
  setTimeout(() => $('#login-password').focus(), 50);
}
$('#login-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const err = $('#login-error');
  err.hidden = true;
  try {
    await post('/login', { password: $('#login-password').value });
    $('#login-password').value = '';
    boot();
  } catch (ex) {
    err.textContent = ex.message;
    err.hidden = false;
  }
});

async function boot() {
  const session = await fetch('/api/session').then((r) => r.json()).catch(() => null);
  if (session && !session.logged_in) { showLogin(); return; }
  $('#login').hidden = true;
  $('#app').hidden = false;
  try {
    await refreshCameras();
    const { events } = await api('/events?limit=300');
    state.events = events;
  } catch (err) {
    toast(err.message, 'bad');
  }
  connectEvents();
  route();
}
boot();
