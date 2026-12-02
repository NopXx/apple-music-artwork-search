const byId = (id) => document.getElementById(id);

const el = {
  searchInput: byId('searchInput'),
  searchInputNav: byId('searchInputNav'),
  searchClear: byId('searchClear'),
  searchClearNav: byId('searchClearNav'),
  searchGo: byId('searchGo'),
  heroSection: byId('heroSection'),
  status: byId('status'),
  resultsSection: byId('results-section'),
  resultCount: byId('resultCount'),
  filterSeg: byId('filterSeg'),
  grid: byId('grid'),
  modal: byId('modal'),
  detail: byId('detail'),
  stage: byId('stage'),
  backdropImg: byId('backdropImg'),
  art: byId('modalArtwork'),
  artMode: byId('artMode'),
  mini: byId('mini'),
  playBtn: byId('playBtn'),
  seekBar: byId('seekBar'),
  curTime: byId('curTime'),
  durTime: byId('durTime'),
  previewAudio: byId('previewAudio'),
  mKind: byId('mKind'),
  mTitle: byId('mTitle'),
  mArtist: byId('mArtist'),
  topCopyBtn: byId('topCopyBtn'),
  closeBtn: byId('modalCloseBtn'),
  qualityBadges: byId('qualityBadges'),
  metaGrid: byId('metaGrid'),
  dlCount: byId('dlCount'),
  dlTabs: byId('dlTabs'),
  dlList: byId('dlList'),
  prevBtn: byId('prevBtn'),
  nextBtn: byId('nextBtn'),
  appleBtn: byId('appleBtn'),
  dlBtn: byId('dlBtn'),
  dlMainLabel: byId('dlMainLabel'),
  toast: byId('toast'),
};

const ICON_PLAY = '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M8 5v14l11-7z"/></svg>';
const ICON_PAUSE = '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M6 5h4v14H6zm8 0h4v14h-4z"/></svg>';
const ICON_DL = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v12M7 10l5 5 5-5M4 21h16"/></svg>';
const ICON_COPY = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="12" height="12" rx="2.5"/><path d="M5 15H4.5A1.5 1.5 0 0 1 3 13.5v-9A1.5 1.5 0 0 1 4.5 3h9A1.5 1.5 0 0 1 15 4.5V5"/></svg>';

el.playBtn.innerHTML = ICON_PLAY;

let lastResults = [];
let shownOrder = [];       // lastResults indices, in displayed (filtered) order
let currentShownPos = -1;  // position within shownOrder for the open modal
let currentFilter = 'all';
let current = null;        // the open result
let modes = [];            // [{ key: 'still' | 'square' | 'tall', label, files: [{ label, sub, url, name }] }]
let currentMode = 'still';
let currentFile = null;    // the size picked in the download dropdown
let warmer = null;         // detached <video> pre-buffering the motion file
// Remembered artwork mode, applied when opening the next release.
let motionOn = (() => { try { return localStorage.getItem('motion') === 'on'; } catch { return false; } })();
let tallPref = (() => { try { return localStorage.getItem('motionTall') === 'on'; } catch { return false; } })();

function savePref(key, on) {
  try { localStorage.setItem(key, on ? 'on' : 'off'); } catch {}
}

function escapeHtml(s) {
  return String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

function urlForSize(it, size) {
  if (!it.artworkSmall) return it.artwork;
  return it.artworkSmall.replace(/\/\d+x\d+bb\.(jpg|png)/i, `/${size}x${size}bb.$1`);
}

function hexRgb(h) { h = h.replace('#', ''); return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)]; }

async function search() {
  const term = el.searchInputNav.value.trim() || el.searchInput.value.trim();
  if (!term) return;

  el.searchInput.value = term;
  el.searchInputNav.value = term;
  syncClearButtons();

  document.body.classList.add('has-results');
  el.heroSection.classList.add('hidden');
  el.resultsSection.hidden = true;
  el.status.hidden = false;
  el.status.className = 'loading';
  el.status.textContent = 'Searching…';

  try {
    const r = await fetch('/api/search?term=' + encodeURIComponent(term));
    const data = await r.json();
    lastResults = data.results || [];
    setAmbient(lastResults);

    if (!lastResults.length) {
      el.status.className = '';
      el.status.textContent = 'No results found. Try a different keyword.';
      return;
    }

    renderGrid();
  } catch (e) {
    el.status.className = '';
    el.status.textContent = 'Something went wrong: ' + e.message;
  }
}

// Map Apple's audioTraits into display badges (highest lossless tier + Atmos).
function qualityBadges(traits) {
  if (!Array.isArray(traits)) return [];
  const b = [];
  if (traits.includes('hi-res-lossless')) b.push('Hi-Res Lossless');
  else if (traits.includes('lossless')) b.push('Lossless');
  if (traits.includes('atmos')) b.push('Dolby Atmos');
  return b;
}

function hasMotion(it) {
  return !!(it.animation && (it.animation.best || it.animation.bestTall));
}

// Tint the page's ambient backdrop with the most colourful cover palettes in
// the results (greys and near-black/white covers would just muddy it). Slots
// with no good colour fall back to the theme's default blobs.
function setAmbient(results) {
  const scored = [];
  for (const r of results) {
    const hex = r.colors && r.colors.bg;
    if (!hex) continue;
    const [R, G, B] = hexRgb(hex).map(v => v / 255);
    const max = Math.max(R, G, B), min = Math.min(R, G, B);
    const l = (max + min) / 2;
    const s = max === min ? 0 : (max - min) / (1 - Math.abs(2 * l - 1));
    if (s < 0.25 || l < 0.15 || l > 0.85) continue;
    if (scored.some(x => x.hex === hex)) continue;
    scored.push({ hex, score: s * (1 - Math.abs(l - 0.5)) });
  }
  scored.sort((a, b) => b.score - a.score);
  const root = document.documentElement.style;
  ['--amb1', '--amb2', '--amb3'].forEach((v, k) => {
    if (scored[k]) root.setProperty(v, scored[k].hex);
    else root.removeProperty(v);
  });
}

function renderGrid() {
  // Keep original indices so openModal(lastResults[i]) stays correct after filtering.
  const shown = lastResults
    .map((it, i) => ({ it, i }))
    .filter(({ it }) =>
      currentFilter === 'motion' ? hasMotion(it) :
      currentFilter === 'static' ? !hasMotion(it) : true);

  shownOrder = shown.map(({ i }) => i);

  el.grid.innerHTML = shown.map(({ it, i }, n) => `
    <div class="card" data-index="${i}" style="animation-delay:${Math.min(n * 40, 400)}ms">
      <div class="card-art-wrap">
        <img class="card-art" src="${it.artwork}" loading="lazy" alt="${escapeHtml(it.track)}">
        ${hasMotion(it) ? '<span class="motion-badge"><span class="motion-dot"></span>Motion</span>' : ''}
      </div>
      <div class="card-meta">
        <div class="card-title">${escapeHtml(it.track)}</div>
        <div class="card-artist">${escapeHtml(it.artist)}</div>
      </div>
    </div>
  `).join('');

  el.resultCount.textContent = `${shown.length} result${shown.length !== 1 ? 's' : ''}`;
  el.resultsSection.hidden = false;
  el.status.hidden = true;

  el.grid.querySelectorAll('.card').forEach(card => {
    card.addEventListener('click', () => openModal(Number(card.dataset.index)));
  });
}

// ── Preview audio ──
function fmtTime(s) {
  if (!isFinite(s) || s < 0) s = 0;
  const m = Math.floor(s / 60);
  return m + ':' + String(Math.floor(s % 60)).padStart(2, '0');
}

function setProgress(pct) {
  el.seekBar.value = pct;
  el.seekBar.style.setProperty('--pct', pct + '%');
}

function resetPreview() {
  el.previewAudio.pause();
  el.playBtn.innerHTML = ICON_PLAY;
  setProgress(0);
  el.curTime.textContent = '0:00';
}

function setupPreview(it) {
  resetPreview();
  const has = !!it.previewUrl;
  el.mini.hidden = !has;
  if (has) {
    el.previewAudio.src = it.previewUrl;
    el.durTime.textContent = '-0:30';
  } else {
    el.previewAudio.removeAttribute('src');
  }
}

// ── Motion files ──
const byHeightAsc = (map) => Object.keys(map).sort((a, b) => parseInt(a, 10) - parseInt(b, 10));

// Smallest variant that still looks sharp in the modal (~420px square or
// ~480px-tall 9:16, on a 2x screen); downloads keep the full-size files.
function displayVariant(map, tall) {
  const keys = byHeightAsc(map);
  const minH = tall ? 960 : 720;
  const k = keys.find(k => parseInt(k, 10) >= minH) || keys[keys.length - 1];
  return map[k];
}

function warmVideo(url) {
  if (warmer) { warmer.removeAttribute('src'); warmer.load(); }
  warmer = null;
  if (!url) return;
  warmer = document.createElement('video');
  warmer.muted = true;
  warmer.preload = 'auto';
  warmer.src = url;
}

function fileBase(it) {
  return (it.track || 'artwork').replace(/[\\/:*?"<>|]+/g, '').trim() || 'artwork';
}

// The modes this release offers, each with its downloadable files (smallest first;
// the last one is the best and is what the main Download button takes).
function buildModes(it) {
  const base = fileBase(it);
  const ext = /\.png$/i.test(it.artworkSmall || '') ? 'png' : 'jpg';
  const out = [{
    key: 'still', label: 'Still', tab: 'Still',
    files: [600, 1000, 3000].map(s => ({
      label: `${s} × ${s}`, short: `${s} px`, sub: ext.toUpperCase(),
      url: urlForSize(it, s), name: `${base}-${s}.${ext}`,
    })),
  }];
  const a = it.animation || {};
  for (const [key, label, tab, suffix] of [['square', '1:1', 'Motion 1:1', ''], ['tall', '9:16', 'Motion 9:16', '-tall']]) {
    const map = a[key] || {};
    const keys = byHeightAsc(map);
    if (!keys.length) continue;
    out.push({
      key, label, tab, map,
      files: keys.map(k => ({
        label: k, short: key === 'tall' ? `9:16 ${k}` : k, sub: 'MP4',
        url: map[k], name: `${base}-${k}${suffix}.mp4`,
      })),
    });
  }
  return out;
}

const modeOf = (key) => modes.find(m => m.key === key);
const bestFile = (m) => m.files[m.files.length - 1];

// ── Modal ──
function openModal(i) {
  const it = lastResults[i];
  if (!it) return;
  current = it;
  currentShownPos = shownOrder.indexOf(i);
  modes = buildModes(it);

  el.detail.style.setProperty('--c-bg', (it.colors && it.colors.bg) || '#2a3140');
  el.backdropImg.src = urlForSize(it, 600);

  const isTrack = !!it.trackId;
  const year = it.releaseDate ? new Date(it.releaseDate).getFullYear() : null;
  el.mKind.textContent = [isTrack ? 'Song' : 'Album', year].filter(Boolean).join(' · ');
  el.mTitle.textContent = it.track;
  el.mArtist.textContent = it.artist;
  el.appleBtn.href = it.trackViewUrl || it.collectionViewUrl || '#';

  const chips = qualityBadges(it.audioTraits).map(b => `<span class="d-chip q">${b}</span>`);
  const motion = modes.filter(m => m.key !== 'still').map(m => m.label);
  if (motion.length) chips.push(`<span class="d-chip">Motion ${motion.join(' + ')}</span>`);
  el.qualityBadges.innerHTML = chips.join('');

  renderMeta(it);
  setupPreview(it);

  // Prev/next browse within the currently shown (filtered) results.
  el.prevBtn.disabled = currentShownPos <= 0;
  el.nextBtn.disabled = currentShownPos < 0 || currentShownPos >= shownOrder.length - 1;

  const toggles = modes.length > 1
    ? modes.map(m => `<button data-mode="${m.key}">${m.label}</button>`).join('')
    : '';
  el.artMode.innerHTML = toggles;
  el.artMode.hidden = !toggles;
  el.dlTabs.innerHTML = modes.length > 1
    ? modes.map(m => `<button data-mode="${m.key}">${m.tab}</button>`).join('')
    : '';
  el.dlTabs.hidden = modes.length < 2;

  // Open in the remembered mode when this release has it; otherwise buffer the
  // motion file that mode would play, so switching doesn't wait on Apple's CDN.
  const motionKey = (tallPref && modeOf('tall')) ? 'tall' : (modeOf('square') ? 'square' : (modeOf('tall') ? 'tall' : null));
  warmVideo(null);
  if (motionOn && motionKey) {
    setMode(motionKey);
  } else {
    setMode('still');
    if (motionKey) warmVideo(displayVariant(modeOf(motionKey).map, motionKey === 'tall'));
  }

  el.detail.scrollTop = 0;
  el.detail.querySelector('.d-scroll').scrollTop = 0;
  if (!el.modal.classList.contains('open')) {
    el.modal.classList.add('open');
    document.body.style.overflow = 'hidden';
  }
}

function renderMeta(it) {
  const rows = [];
  if (it.releaseDate) {
    const d = new Date(it.releaseDate);
    rows.push(['Released', d.toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' })]);
  }
  const cc = (it.trackViewUrl || it.collectionViewUrl || '').match(/music\.apple\.com\/([a-z]{2})\//i);
  if (cc) rows.push(['Storefront', cc[1].toUpperCase()]);
  if (it.trackId && it.album && it.album !== it.track) rows.push(['Album', it.album, 'wide']);
  if (it.trackId) rows.push(['Track ID', it.trackId, 'mono']);
  if (it.collectionId) rows.push(['Album ID', it.collectionId, 'mono']);
  // Two columns: a last cell that would sit alone spans the full row, so no
  // empty cell is left over.
  let col = 0;
  rows.forEach((r, k) => {
    const wide = r[2] === 'wide' || (k === rows.length - 1 && col === 0);
    r.wide = wide;
    col = wide ? 0 : (col + 1) % 2;
  });
  el.metaGrid.innerHTML = rows.map(r =>
    `<div class="${r.wide ? 'wide' : ''}"><dt>${r[0]}</dt><dd class="${r[2] === 'mono' ? 'mono' : ''}" title="${escapeHtml(r[1])}">${escapeHtml(r[1])}</dd></div>`
  ).join('');
}

// Switch the artwork and the download list to one mode. Both the stage toggle
// and the download tabs call this, so they always agree.
function setMode(key, fromUser = false) {
  const m = modeOf(key) || modes[0];
  currentMode = m.key;
  if (fromUser) {
    motionOn = m.key !== 'still';
    savePref('motion', motionOn);
    if (motionOn) { tallPref = m.key === 'tall'; savePref('motionTall', tallPref); }
  }
  for (const box of [el.artMode, el.dlTabs]) {
    box.querySelectorAll('button').forEach(b => b.classList.toggle('on', b.dataset.mode === m.key));
  }
  renderArt(m);
  renderDownloads(m);
}

function renderArt(m) {
  const art = el.art;
  const best = bestFile(m);
  const res = m.key === 'still' ? '3000×3000' : best.label;
  const badges = `<span class="d-badge res">${res}</span>` +
    (m.key !== 'still' ? '<span class="d-badge live"><i></i>MOTION</span>' : '');
  art.classList.toggle('tall', m.key === 'tall');
  art.style.removeProperty('--vr');

  if (m.key === 'still') {
    art.classList.remove('loading');
    art.innerHTML = `<img src="${urlForSize(current, 1000)}" alt="">` + badges;
    return;
  }
  // Keep the still cover underneath until the video has a frame: Apple's CDN
  // can take seconds on a cold file, which otherwise shows a blank box.
  art.innerHTML =
    `<img class="poster" src="${urlForSize(current, 1000)}" alt="">` +
    `<video src="${displayVariant(m.map, m.key === 'tall')}" autoplay loop muted playsinline></video>` + badges;
  art.classList.add('loading');
  const video = art.querySelector('video');
  const ready = () => { if (art.contains(video)) art.classList.remove('loading'); };
  video.addEventListener('loadeddata', ready, { once: true });
  video.addEventListener('error', ready, { once: true });
  // Size the box to the video's own ratio, so 'cover' never crops it.
  video.addEventListener('loadedmetadata', () => {
    if (art.contains(video) && video.videoWidth) art.style.setProperty('--vr', `${video.videoWidth} / ${video.videoHeight}`);
  }, { once: true });
}

// One row per mode: a size dropdown (best first, preselected) plus copy and
// download for whichever size is picked. The main Download button follows it.
function renderDownloads(m) {
  const n = m.files.length;
  el.dlCount.textContent = `${n} size${n !== 1 ? 's' : ''}`;
  const options = m.files.map((f, k) => ({ f, k })).reverse().map(({ f, k }) =>
    `<option value="${k}">${f.label} · ${f.sub}${k === n - 1 ? ' · best' : ''}</option>`).join('');
  el.dlList.innerHTML = `
    <div class="d-row">
      <img class="d-thumb ${m.key === 'tall' ? 'tall' : ''}" src="${urlForSize(current, 100)}" alt="" loading="lazy">
      <label class="d-select">
        <select id="dlSelect" aria-label="Size">${options}</select>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 9l6 6 6-6"/></svg>
      </label>
      <div class="act">
        <button class="d-ic" id="dlRowCopy" aria-label="Copy URL" title="Copy URL">${ICON_COPY}</button>
        <a class="d-ic primary" id="dlRowGet" href="#" target="_blank" rel="noopener" aria-label="Download" title="Download">${ICON_DL}</a>
      </div>
    </div>`;
  selectFile(m, n - 1);
}

function selectFile(m, k) {
  const f = m.files[k];
  currentFile = f;
  const get = byId('dlRowGet');
  get.href = f.url;
  get.download = f.name;
  get.setAttribute('aria-label', `Download ${f.label}`);
  el.dlBtn.href = f.url;
  el.dlBtn.download = f.name;
  el.dlMainLabel.textContent = `Download ${f.short}`;
}

function closeModal() {
  if (!el.modal.classList.contains('open')) return;
  el.modal.classList.remove('open');
  document.body.style.overflow = '';
  resetPreview();
  warmVideo(null);
  el.art.innerHTML = ''; // stops the motion video
}

function step(delta) {
  const pos = currentShownPos + delta;
  if (pos >= 0 && pos < shownOrder.length) openModal(shownOrder[pos]);
}

let toastTimer = 0;
function toast(msg) {
  el.toast.textContent = msg;
  el.toast.classList.add('show');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.toast.classList.remove('show'), 1600);
}

async function copyText(text, msg = 'Link copied') {
  try {
    await navigator.clipboard.writeText(text);
    toast(msg);
  } catch {
    toast('Could not copy');
  }
}

// ── Events ──
el.searchInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') search(); });
el.searchInputNav.addEventListener('keydown', (e) => { if (e.key === 'Enter') search(); });

el.searchGo.addEventListener('click', search);

// Each search field shows its clear (×) only while it has text.
const searchFields = [[el.searchInput, el.searchClear], [el.searchInputNav, el.searchClearNav]];
function syncClearButtons() {
  for (const [input, clear] of searchFields) clear.classList.toggle('show', input.value.length > 0);
}
for (const [input, clear] of searchFields) {
  input.addEventListener('input', syncClearButtons);
  clear.addEventListener('click', () => {
    input.value = '';
    syncClearButtons();
    input.focus();
  });
}

el.filterSeg.querySelectorAll('button').forEach(b => {
  b.addEventListener('click', () => {
    el.filterSeg.querySelectorAll('button').forEach(x => { x.classList.remove('active'); x.classList.remove('on'); });
    b.classList.add('active');
    b.classList.add('on');
    currentFilter = b.dataset.filter;
    renderGrid();
  });
});

el.modal.addEventListener('click', (e) => { if (e.target === el.modal) closeModal(); });
el.closeBtn.addEventListener('click', closeModal);
el.topCopyBtn.addEventListener('click', () => copyText(currentFile.url));
el.dlList.addEventListener('click', (e) => {
  if (e.target.closest('#dlRowCopy')) copyText(currentFile.url, 'URL copied');
});
el.dlList.addEventListener('change', (e) => {
  if (e.target.id === 'dlSelect') selectFile(modeOf(currentMode), Number(e.target.value));
});
for (const box of [el.artMode, el.dlTabs]) {
  box.addEventListener('click', (e) => {
    const key = e.target.closest('button')?.dataset.mode;
    if (key && key !== currentMode) setMode(key, true);
  });
}
el.prevBtn.addEventListener('click', () => step(-1));
el.nextBtn.addEventListener('click', () => step(1));

// Phones: swipe the artwork sideways for prev/next, or pull the sheet down
// (from its top) to close it.
let touch = null;
el.stage.addEventListener('touchstart', (e) => {
  if (e.touches.length !== 1 || e.target.closest('input, button')) return;
  touch = { x: e.touches[0].clientX, y: e.touches[0].clientY, top: el.detail.scrollTop };
}, { passive: true });
el.stage.addEventListener('touchend', (e) => {
  if (!touch) return;
  const dx = e.changedTouches[0].clientX - touch.x;
  const dy = e.changedTouches[0].clientY - touch.y;
  const atTop = touch.top <= 0;
  touch = null;
  if (Math.abs(dx) > 60 && Math.abs(dx) > Math.abs(dy) * 1.5) step(dx < 0 ? 1 : -1);
  else if (dy > 90 && atTop && Math.abs(dy) > Math.abs(dx) * 1.5 && matchMedia('(max-width: 760px)').matches) closeModal();
}, { passive: true });

// Preview playback wiring
el.playBtn.addEventListener('click', () => {
  if (el.previewAudio.paused) el.previewAudio.play().catch(() => {});
  else el.previewAudio.pause();
});
el.previewAudio.addEventListener('play', () => { el.playBtn.innerHTML = ICON_PAUSE; el.playBtn.setAttribute('aria-label', 'Pause preview'); });
el.previewAudio.addEventListener('pause', () => { el.playBtn.innerHTML = ICON_PLAY; el.playBtn.setAttribute('aria-label', 'Play preview'); });
el.previewAudio.addEventListener('ended', () => { setProgress(0); });
el.previewAudio.addEventListener('loadedmetadata', () => {
  if (isFinite(el.previewAudio.duration)) el.durTime.textContent = '-' + fmtTime(el.previewAudio.duration);
});
el.previewAudio.addEventListener('timeupdate', () => {
  const a = el.previewAudio;
  const d = a.duration || 0;
  if (d) {
    setProgress((a.currentTime / d) * 100);
    el.durTime.textContent = '-' + fmtTime(d - a.currentTime);
  }
  el.curTime.textContent = fmtTime(a.currentTime);
});
el.seekBar.addEventListener('input', () => {
  const d = el.previewAudio.duration;
  el.seekBar.style.setProperty('--pct', el.seekBar.value + '%');
  if (isFinite(d)) el.previewAudio.currentTime = (el.seekBar.value / 100) * d;
});

document.addEventListener('keydown', (e) => {
  if (!el.modal.classList.contains('open')) return;
  if (e.key === 'Escape') closeModal();
  else if (e.target.closest?.('input, textarea')) return; // e.g. arrows on the seek bar
  else if (e.key === 'ArrowLeft') step(-1);
  else if (e.key === 'ArrowRight') step(1);
});

byId('themeToggle').addEventListener('click', () => {
  const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
  document.documentElement.dataset.theme = next;
  localStorage.setItem('theme', next);
});

// GitHub star count beside the nav's GitHub mark (served and cached by /api/stars).
(async () => {
  try {
    const { stars } = await (await fetch('/api/stars')).json();
    if (typeof stars !== 'number') return;
    byId('ghStarCount').textContent = stars >= 1000 ? (stars / 1000).toFixed(1).replace(/\.0$/, '') + 'k' : String(stars);
    byId('ghStars').hidden = false;
    const link = document.querySelector('.github-link');
    link.classList.add('has-stars');
    link.setAttribute('aria-label', `GitHub, ${stars} star${stars === 1 ? '' : 's'}`);
  } catch {}
})();
