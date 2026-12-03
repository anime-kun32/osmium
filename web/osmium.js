// osmium in the browser: the page side. The game (osmium.wasm, built for wasm32-wasip1-threads) runs in workers (`thread.js`, one per
// thread, all on one shared memory) with its files and network in `io.js`; this page may mount the player's osu! folder, turns DOM input into events
// for the game's window, shows the frames it draws and plays its audio (`audio.js`). Shared memory needs a cross-origin isolated page
// (served with COOP / COEP, see serve.py).
'use strict';

// the build's stamp (`?v=…` on this script's URL, set by build.sh), added to every file the page loads, so a cache (a CDN's, the
// browser's) can't hand a new build's game older scripts
const V = new URL(document.currentScript.src).search;
const $ = id => document.getElementById(id);
// the start window (index.html) is stable's updater: its "Hi!" (or the progress in percent), a progress bar and a status label, whose
// lines can be links (as stable's installer offers its choices); its wording from the game's English table where stable has it
let strings = {}, hi = 'Hi!';
const L = (key, fallback) => strings[key] || fallback;
const status = t => { $('status').textContent = t };
/// the status label's lines: text, or [text, on click] links
function lines(list) {
  const s = $('status');
  s.textContent = '';
  list.forEach((l, i) => {
    if (i) s.append('\n');
    if (typeof l === 'string') { s.append(l); return }
    const a = document.createElement('a');
    a.textContent = l[0]; a.onclick = l[1];
    s.append(a);
  });
}
function progress(p) { $('fill').style.width = `${Math.max(0, Math.min(100, p))}%`; $('hi').textContent = p > 0 ? `${Math.floor(p)}%` : hi }
const log = t => console.error(t);

// control block shared with every thread (layout mirrored in thread.js): [0] input ring write, [1] read (events), [2] last thread id,
// [3] last audio ring id, [4] audio on; f64 [8] audio rate, [9] latency ms; f64 [16..26] window info; f64 [512..] the ring, 4 per event;
// then the open files' positions (io.js / thread.js), [fd, position] per slot
const C = { RING_W: 0, RING_R: 1, NEXT_TID: 2, NEXT_AUDIO: 3, AUDIO_ON: 4, RATE: 8, LATENCY: 9, INFO: 16, RING: 512, RING_LEN: 4096, POS: 512 + 4096 * 4, POS_SLOTS: 4096 };
const EV = { KEY_DOWN: 1, KEY_UP: 2, TEXT: 3, MOVE: 4, BUTTON_DOWN: 5, BUTTON_UP: 6, WHEEL: 7, FOCUS: 8, INSIDE: 9, RESIZE: 10, DROP: 11, HIDDEN: 12, FULLSCREEN: 13, TOUCH_DOWN: 14, TOUCH_MOVE: 15, TOUCH_UP: 16 };
// (a plain buffer when the page isn't isolated: `main` then says so instead of the page failing here)
const ctl = new (self.SharedArrayBuffer || ArrayBuffer)((C.POS + C.POS_SLOTS * 2) * 8);
const ctlI = new Int32Array(ctl), ctlF = new Float64Array(ctl);

function send(kind, a = 0, b = 0, c = 0) {
  const w = Atomics.load(ctlI, C.RING_W);
  if (w - Atomics.load(ctlI, C.RING_R) >= C.RING_LEN) return; // the game stopped reading: dropped
  const at = C.RING + (w % C.RING_LEN) * 4;
  ctlF[at] = kind; ctlF[at + 1] = a; ctlF[at + 2] = b; ctlF[at + 3] = c;
  Atomics.store(ctlI, C.RING_W, w + 1);
}

let module, memory, io, audio = null;
const workers = new Map();
let stderr = [], running = false, ended = false, songsDone = null;

// ---- the canvas: always the whole page (the browser window, or the screen in fullscreen), resized with it

const canvas = $('game');
const view = canvas.getContext('bitmaprenderer');
let size = [0, 0];
function layout() {
  const dpr = devicePixelRatio || 1;
  const px = [Math.max(1, Math.round(innerWidth * dpr)), Math.max(1, Math.round(innerHeight * dpr))];
  canvas.style.width = innerWidth + 'px'; canvas.style.height = innerHeight + 'px';
  ctlF[C.INFO] = px[0]; ctlF[C.INFO + 1] = px[1];
  ctlF[C.INFO + 2] = Math.round(screen.width * dpr); ctlF[C.INFO + 3] = Math.round(screen.height * dpr);
  if (px[0] !== size[0] || px[1] !== size[1]) { size = px; canvas.width = px[0]; canvas.height = px[1]; send(EV.RESIZE, px[0], px[1]) }
}
addEventListener('resize', layout);
document.addEventListener('fullscreenchange', layout);
// fullscreen: the page's own (the game's Fullscreen option) or the browser's (F11, which only the display-mode query shows)
const isFullscreen = () => !!document.fullscreenElement || matchMedia('(display-mode: fullscreen)').matches;
// the browser's state as the game last knew it; changes by the player are sent as events (the game turns its Fullscreen option to match)
let fullscreen = null;
function fullscreenChanged() {
  const now = isFullscreen();
  ctlF[C.INFO + 9] = +now;
  if (fullscreen === null || now === fullscreen) return;
  fullscreen = now;
  send(EV.FULLSCREEN, +now);
}
document.addEventListener('fullscreenchange', fullscreenChanged);
addEventListener('resize', fullscreenChanged);
matchMedia('(display-mode: fullscreen)').addEventListener('change', fullscreenChanged);
// the game's Fullscreen option changed: the page's fullscreen on / off. The first request (the window opening) is ignored: the start click
// already made the page fullscreen (`go`), and the cfg follows the page; a request the browser refuses (no user gesture) turns the option
// back off.
function setDisplay(m) {
  const want = m.mode === 1 || m.mode === 2;
  // leave fullscreen (3) always does, even before the game's first display mode (a crash at start-up)
  if (m.mode === 3) { fullscreen = false; if (document.fullscreenElement) document.exitFullscreen().catch(() => {}); return }
  if (fullscreen === null) { fullscreen = isFullscreen(); return }
  if (want === fullscreen) return;
  fullscreen = want;
  if (want) document.documentElement.requestFullscreen().catch(() => { fullscreen = false; send(EV.FULLSCREEN, 0) });
  else if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
  // the browser's own fullscreen (F11) can't be left from a page
  else if (isFullscreen()) { fullscreen = true; send(EV.FULLSCREEN, 1) }
}

// the screen's refresh rate (the game's frame limiter options are multiples of it)
function measureRefresh() {
  let n = 0, t0 = 0;
  const tick = t => { if (!t0) t0 = t; if (++n < 60) return requestAnimationFrame(tick); const hz = 59 * 1000 / (t - t0); ctlF[C.INFO + 4] = [30, 50, 60, 75, 90, 100, 120, 144, 165, 240, 360].reduce((a, b) => Math.abs(b - hz) < Math.abs(a - hz) ? b : a) };
  requestAnimationFrame(tick);
}

// ---- input

let keyIndex = new Map();
const CODE_ALIAS = { MetaLeft: 'SuperLeft', MetaRight: 'SuperRight', OSLeft: 'SuperLeft', OSRight: 'SuperRight' };
const browserKeys = e => e.code === 'F11' || (e.ctrlKey && e.shiftKey && ['KeyI', 'KeyJ', 'KeyC'].includes(e.code));
addEventListener('keydown', e => {
  if (!running) return;
  if (browserKeys(e)) return;
  // a touch screen keyboard's keys (no key value, "229"): its text comes through the hidden input (`typing`)
  if (e.isComposing || e.keyCode === 229) return;
  e.preventDefault();
  const k = keyIndex.get(CODE_ALIAS[e.code] || e.code);
  if (k !== undefined) send(EV.KEY_DOWN, k, e.repeat ? 1 : 0);
  // typed text: printable keys (AltGr combinations included), with the browser's auto-repeat
  if ([...e.key].length === 1 && !(e.ctrlKey && !e.altKey) && !e.metaKey) for (const c of e.key) send(EV.TEXT, c.codePointAt(0));
});
// A touch screen's keyboard: a tap on one of the game's text boxes (their rects come with each change, `win_text_boxes`) focuses a hidden
// input in that same tap (iOS only shows the keyboard for a focus inside the gesture); any other tap focuses the canvas, which closes it.
// What the keyboard types is the change of the input's value: Backspaces for what went, text for what came (also mid-word, as keyboards
// compose words and autocorrect them); a one-space placeholder lets Backspace register in an empty box.
const keysInput = $('keys'), PLACEHOLDER = ' ';
let textBoxes = [], typed = PLACEHOLDER;
if (navigator.virtualKeyboard) navigator.virtualKeyboard.overlaysContent = true;
function onTextBox(x, y) { for (let i = 0; i + 3 < textBoxes.length; i += 4) if (x >= textBoxes[i] && x < textBoxes[i + 2] && y >= textBoxes[i + 1] && y < textBoxes[i + 3]) return true; return false }
function resetTyped() { keysInput.value = typed = PLACEHOLDER; keysInput.setSelectionRange(typed.length, typed.length) }
function showKeyboard() { resetTyped(); keysInput.focus({ preventScroll: true }) }
keysInput.addEventListener('input', e => {
  const v = keysInput.value;
  let same = 0;
  while (same < v.length && same < typed.length && v[same] === typed[same]) same++;
  const back = keyIndex.get('Backspace');
  for (let i = same; i < typed.length; i++) if (back !== undefined) { send(EV.KEY_DOWN, back, 0); send(EV.KEY_UP, back) }
  for (const c of v.slice(same)) send(EV.TEXT, c.codePointAt(0));
  typed = v;
  // back to the placeholder between words (a composing keyboard keeps its word in the input until it's done)
  if (!e.isComposing && v !== PLACEHOLDER) resetTyped();
});
keysInput.addEventListener('compositionend', () => resetTyped());
// the back button (a phone's back gesture, the browser's back, a mouse's back button) is Esc while the game runs: the page holds a history
// entry of its own, which a back press pops; it becomes an Esc press and the entry comes back
function holdBack() { if (!history.state?.osmium) history.pushState({ osmium: true }, '') }
addEventListener('popstate', () => {
  if (!running) return;
  const k = keyIndex.get('Escape');
  if (k !== undefined) { send(EV.KEY_DOWN, k, 0); send(EV.KEY_UP, k) }
  holdBack();
});
addEventListener('keyup', e => { if (!running) return; const k = keyIndex.get(CODE_ALIAS[e.code] || e.code); if (k !== undefined) send(EV.KEY_UP, k); if (!browserKeys(e)) e.preventDefault() });
// the cursor position in canvas pixels; while the pointer is locked ("Confine cursor") only movement arrives: added here, kept on the canvas
let at = [0, 0], confine = false, locked = false;
// the pointer's page position before the game runs (the start window's clicks), so the cursor starts where the pointer is, not at 0,0
let pagePointer = null;
for (const t of ['pointermove', 'pointerdown']) addEventListener(t, e => { pagePointer = [e.clientX, e.clientY] }, { capture: true, passive: true });
function moveTo(x, y) { at = [x, y]; send(EV.MOVE, x, y) }
function canvasAt(e) { const r = canvas.getBoundingClientRect(); return [(e.clientX - r.left) * canvas.width / r.width, (e.clientY - r.top) * canvas.height / r.height] }
function pointer(e) { if (!locked) moveTo(...canvasAt(e)) }
// touch screen fingers go to the game's touch handler (which finger the cursor follows, which button each one presses)
function touch(kind, e) { at = canvasAt(e); send(kind, at[0], at[1], e.pointerId) }
// only a mouse is confined: a locked touch screen or pen reports movement only, so it would steer the cursor like a trackpad (phones lock
// too since Chrome brought pointer lock to Android). A touch or pen lets go of the lock and points where it touches; a hovering pen too
// (it moves before it ever presses, and a lock taken by an earlier mouse click turned its moves into relative jumps).
let mouse = true;
for (const t of ['pointerdown', 'pointermove']) addEventListener(t, e => {
  if (e.pointerType === 'mouse') { if (t === 'pointerdown') mouse = true; return }
  mouse = false;
  if (locked) { document.exitPointerLock(); locked = false }
}, true);
function lock() { if (confine && running && mouse && document.pointerLockElement !== canvas) canvas.requestPointerLock()?.catch?.(() => {}) }
document.addEventListener('pointerlockchange', () => { locked = document.pointerLockElement === canvas });
canvas.addEventListener('pointermove', e => {
  if (e.pointerType === 'touch') { for (const c of e.getCoalescedEvents?.() || [e]) touch(EV.TOUCH_MOVE, c); return }
  if (!locked) { for (const c of e.getCoalescedEvents?.() || [e]) pointer(c); return }
  const r = canvas.getBoundingClientRect(), k = canvas.width / r.width;
  moveTo(Math.min(Math.max(at[0] + e.movementX * k, 0), canvas.width - 1), Math.min(Math.max(at[1] + e.movementY * k, 0), canvas.height - 1));
});
// (pointer capture throws while the pointer is locked, where every event comes here anyway)
canvas.addEventListener('pointerdown', e => {
  if (!locked) canvas.setPointerCapture(e.pointerId);
  const finger = e.pointerType === 'touch';
  if (finger) touch(EV.TOUCH_DOWN, e); else pointer(e);
  if (e.pointerType !== 'mouse' && onTextBox(at[0], at[1])) showKeyboard(); else canvas.focus();
  lock();
  if (!finger) send(EV.BUTTON_DOWN, e.button);
  e.preventDefault();
});
canvas.addEventListener('pointerup', e => { if (e.pointerType === 'touch') return touch(EV.TOUCH_UP, e); pointer(e); send(EV.BUTTON_UP, e.button) });
canvas.addEventListener('pointercancel', e => { if (e.pointerType === 'touch') touch(EV.TOUCH_UP, e) });
canvas.addEventListener('pointerenter', () => send(EV.INSIDE, 1));
canvas.addEventListener('pointerleave', () => send(EV.INSIDE, 0));
canvas.addEventListener('contextmenu', e => e.preventDefault());
// wheel notches (+ = up): Chromium's wheelDelta is 120 a notch on every platform; else lines (3 a notch) or pixels (100 a notch)
canvas.addEventListener('wheel', e => {
  e.preventDefault();
  const n = e.wheelDeltaY ? e.wheelDeltaY / 120 : e.deltaMode === 1 ? -e.deltaY / 3 : e.deltaMode === 2 ? -e.deltaY : -e.deltaY / 100;
  if (n) send(EV.WHEEL, n);
}, { passive: false });
addEventListener('focus', () => { ctlF[C.INFO + 5] = 1; send(EV.FOCUS, 1) });
addEventListener('blur', () => { ctlF[C.INFO + 5] = 0; send(EV.FOCUS, 0) });
document.addEventListener('visibilitychange', () => { ctlF[C.INFO + 6] = +document.hidden; send(EV.HIDDEN, +document.hidden) });
// dropped files: copied into the game's storage first (`/tmp/drop/<n>`), then handed to the game
let drops = 0;
addEventListener('dragover', e => e.preventDefault());
addEventListener('drop', e => {
  e.preventDefault();
  if (!running) return;
  const files = [...e.dataTransfer.files];
  if (files.length) io.postMessage({ type: 'drop', n: ++drops, files });
});

// ---- threads

// threads run in workers that are kept for the next thread when theirs ends (a new worker costs a fetch of thread.js and a start-up;
// the game starts many short threads: audio engines, loaders, decoders), a few started ahead
const idle = [], POOL = 16;
function worker(args, env) {
  const w = new Worker('thread.js' + V);
  // [flag, result], a read-ahead's position (f64), then its bytes (thread.js `AHEAD`)
  const chan = new SharedArrayBuffer(16 + (256 << 10));
  const ch = new MessageChannel();
  io.postMessage({ type: 'port', port: ch.port1, chan }, [ch.port1]);
  w.onmessage = ({ data: m }) => message(m, args, env);
  w.onerror = e => w.tid === 0 ? end(`osmium crashed: ${e.message}`) : console.warn(`osmium: thread ${w.tid}: ${e.message}`);
  w.postMessage({ module, memory, ctl, chan, io: ch.port2, args, env, renderer: new URLSearchParams(location.search).get('renderer') }, [ch.port2]);
  return w;
}
function spawn(tid, arg, args, env) {
  const w = (tid !== 0 && idle.pop()) || worker(args, env);
  w.tid = tid;
  workers.set(tid, w);
  w.postMessage({ tid, arg });
}
function prestart(args, env) { while (idle.length < 4) idle.push(worker(args, env)) }

function message(m, args, env) {
  switch (m.type) {
    case 'frame': view.transferFromImageBitmap(m.frame); break;
    case 'renderer': console.info(`osmium renders with ${m.name}`); break;
    case 'keys': keyIndex = new Map(m.names.map((n, i) => [n, i])); break;
    case 'title': document.title = m.title; break;
    case 'opacity': canvas.style.opacity = m.a; break;
    case 'display': setDisplay(m); break;
    case 'cursor': canvas.style.cursor = m.on ? 'default' : 'none'; break;
    // (no text box left on screen: the keyboard goes)
    case 'textboxes': textBoxes = m.rects; if (!textBoxes.length && document.activeElement === keysInput) canvas.focus(); break;
    // (locks now if the browser allows it without a click, e.g. the click that started the game; else on the next click)
    case 'confine': confine = m.on; if (confine) lock(); else if (locked) document.exitPointerLock(); break;
    case 'url': window.open(m.url, '_blank', 'noopener'); break;
    case 'download': {
      const a = document.createElement('a');
      a.href = URL.createObjectURL(new Blob([m.data]));
      a.download = m.name;
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 60000);
      break;
    }
    case 'spawn': spawn(m.tid, m.arg, args, env); break;
    case 'done': { const w = workers.get(m.tid); workers.delete(m.tid); if (w) { if (idle.length < POOL) idle.push(w); else w.terminate() } break }
    case 'stderr': stderr.push(m.line); if (stderr.length > 60) stderr.shift(); break;
    case 'audio-open': audio?.port.postMessage({ open: { id: m.id, ring: m.ring, frames: m.frames, counters: m.counters } }); break;
    case 'audio-close': audio?.port.postMessage({ close: m.id }); break;
    // like a native thread's panic, a thread other than the main one dies alone (e.g. one still sending to what the exiting game dropped)
    case 'crash':
      if (m.tid === 0) { end(`osmium crashed:\n${m.error}`); break }
      console.warn(`osmium: thread ${m.tid} stopped: ${m.error}`);
      workers.get(m.tid)?.terminate(); workers.delete(m.tid);
      break;
    // the game exited normally: back to the start screen
    case 'exit': end(m.code === 0 ? null : `osmium exited with code ${m.code}`); break;
  }
}

function end(error) {
  if (ended) return;
  ended = true; running = false;
  confine = false; if (locked) document.exitPointerLock();
  // the page's own history entry goes (`holdBack`)
  if (history.state?.osmium) history.back();
  for (const w of [...workers.values(), ...idle]) w.terminate();
  workers.clear(); idle.length = 0;
  if (audio) { clearInterval(audio.timer); audio.context.close(); audio = null }
  if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
  // the start window, which the game's exit faded out to (the game is gone: its canvas no longer takes the clicks)
  $('screen').hidden = true;
  // the last frame goes too (the crash window's is fully opaque): the next session's canvas would show it until the game's first frame
  canvas.style.opacity = 0; view.transferFromImageBitmap(null);
  document.title = 'osmium!';
  progress(0);
  // the whole message (and the game's last output) in the console, its first line here
  if (error) log(error + (stderr.length ? '\n\n' + stderr.join('\n') : ''));
  if (error) lines([error.split('\n')[0].slice(0, 160), ['Click here to start again.', () => location.reload()]]);
  else prompt();
}
// ---- start-up

/// The audio context, made right in the start click (browsers let a page's audio start only from a click; the start-up can outlast it).
function newAudio() { try { return new AudioContext({ latencyHint: 'interactive', sampleRate: 44100 }) } catch (e) { log(`no audio: ${e.message}`); return null } }
async function startAudio(context) {
  if (!context) return;
  try {
    await context.audioWorklet.addModule('audio.js' + V);
    const node = new AudioWorkletNode(context, 'osmium-output', { numberOfInputs: 0, outputChannelCount: [2] });
    node.connect(context.destination);
    node.port.postMessage({ memory });
    node.port.onmessage = ({ data: m }) => { if (m.underrun) console.warn(`osmium: audio underrun, ${m.underrun} frames of silence (the audio thread was late)`) };
    await context.resume();
    // the browser's own audio delay, which the game's clock follows (it is most of a hit sound's delay). Browsers report it in jumps (e.g.
    // 40 / 48 ms every other second on PipeWire): the clock gets a slow average, or the song time would sway by the jump
    let avg = null, shown = null;
    const latency = () => {
      const ms = ((context.baseLatency || 0) + (context.outputLatency || 0)) * 1000;
      avg = avg === null ? ms : avg + (ms - avg) * 0.05;
      ctlF[C.LATENCY] = avg;
      if (shown === null || Math.abs(avg - shown) >= 5) {
        shown = avg;
        console.info(`osmium: audio output latency ${avg.toFixed(1)} ms (base ${((context.baseLatency || 0) * 1000).toFixed(1)}, output ${((context.outputLatency || 0) * 1000).toFixed(1)}) at ${context.sampleRate} Hz`);
      }
    };
    latency();
    const timer = setInterval(latency, 250);
    ctlF[C.RATE] = context.sampleRate;
    Atomics.store(ctlI, C.AUDIO_ON, 1);
    audio = { context, port: node.port, timer };
  } catch (e) { log(`no audio: ${e.message}`) }
}

// the module asks for at most 4 GiB; a smaller maximum where the browser can't reserve that much
function makeMemory() {
  for (const maximum of [65536, 32768, 16384]) { try { return new WebAssembly.Memory({ initial: 1024, maximum, shared: true }) } catch (e) { } }
  throw new Error('not enough memory for osmium');
}

function posixTz() {
  // POSIX TZ: hours *west* of UTC; only the current offset (no DST rules)
  const east = -new Date().getTimezoneOffset(), m = Math.abs(east);
  return `LT${east > 0 ? '-' : '+'}${Math.floor(m / 60)}${m % 60 ? ':' + String(m % 60).padStart(2, '0') : ''}`;
}

async function start(useInstall, context) {
  await startAudio(context);
  // a new player's Songs folder gets the first-run beatmaps the page was built with (instead of the game's osu!direct downloads)
  if (!useInstall) {
    status('Copying beatmaps...');
    await new Promise(ok => { songsDone = ok; io.postMessage({ type: 'songs', dir: '/data/osmium/Songs' }) });
    progress(0);
  }
  // the game's canvas over the start window: it starts transparent and fades in (the game drives its opacity)
  $('screen').hidden = false;
  lines([]);
  running = true;
  holdBack();
  canvas.focus();
  layout();
  const p = pagePointer || [innerWidth / 2, innerHeight / 2], dpr = devicePixelRatio || 1;
  at = [Math.min(Math.round(p[0] * dpr), size[0] - 1), Math.min(Math.round(p[1] * dpr), size[1] - 1)];
  ctlF[C.INFO + 7] = at[0]; ctlF[C.INFO + 8] = at[1];
  ctlF[C.INFO + 5] = +document.hasFocus(); ctlF[C.INFO + 6] = +document.hidden; ctlF[C.INFO + 9] = +isFullscreen();
  const env = ['HOME=/home', 'XDG_DATA_HOME=/data', 'TMPDIR=/tmp', `LANG=${(navigator.language || 'en-US').replace('-', '_')}.UTF-8`, `TZ=${posixTz()}`,
    // osu!direct through hinai (CORS-enabled; io.js serves the first-run sets from the page's copies)
    'OSMIUM_MIRROR=https://mirror.hinamizawa.ai'];
  if (useInstall) env.push('OSU_PATH=/osu!(stable)', 'OSMIUM_DATA=/osu!(stable)');
  spawn(0, 0, ['osmium', '--no-copy'], env);
  prestart(['osmium', '--no-copy'], env);
}

// the picked folder survives reloads (Chromium keeps the handle; reading it again needs the player's permission)
const db = () => new Promise((ok, no) => { const r = indexedDB.open('osmium', 1); r.onupgradeneeded = () => r.result.createObjectStore('kv'); r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error) });
async function kv(key, value) {
  const d = await db();
  return new Promise((ok, no) => {
    const t = d.transaction('kv', value === undefined ? 'readonly' : 'readwrite').objectStore('kv');
    const r = value === undefined ? t.get(key) : t.put(value, key);
    r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error);
  });
}

/// The I/O worker for a session, on its memory and control block: answers once it is set up (or with the error that stopped it).
let mountReply = null;
/// the first session's start-up in the background (compile + I/O worker: its answer), and whether its progress is hidden (nobody waiting)
let booting = null, bootResult = null, quiet = false, bootProgress = 0;
/// Wait for the background start-up, showing the updater's text and progress meanwhile; false (with the error shown) if it failed.
async function booted() {
  quiet = false;
  if (!bootResult) { status(L('CommonUpdater_UpdatingGeneral', 'Your game client is being updated')); progress(bootProgress) }
  const r = await booting;
  progress(0);
  if (r.error) { status(r.error); return false }
  return true;
}
function bootIo() {
  if (io) io.terminate();
  io = new Worker('io.js' + V);
  return new Promise(ready => {
    io.onmessage = ({ data: m }) => {
      if (m.type === 'ready') ready(m);
      else if (m.type === 'progress') { bootProgress = m.done / m.total * 100; if (!quiet) progress(bootProgress) }
      else if (m.type === 'dropped') send(EV.DROP, m.n);
      else if (m.type === 'mounted' && mountReply) mountReply();
      else if (m.type === 'songs') songsDone();
    };
    io.postMessage({ type: 'init', memory, ctl });
  });
}

/// After the game exits: a fresh session in this page (new memory, control block and I/O worker; the compiled module is kept).
async function again() {
  const refresh = ctlF[C.INFO + 4];
  memory = makeMemory();
  ctlI.fill(0); ctlF.fill(0);
  ctlF[C.INFO + 4] = refresh;
  size = [0, 0]; fullscreen = null; stderr = []; ended = false; drops = 0;
  status(L('CommonUpdater_UpdatingGeneral', 'Your game client is being updated'));
  const ready = await bootIo();
  progress(0);
  if (ready.error) { status(ready.error); return false }
  if (install) await mount(install);
  return true;
}

// the osu! folder to play from (Chromium's File System Access API; the handle survives reloads, reading it needs permission again)
let install = null, saved = null, help = false, sessions = 0;
const mount = h => new Promise(ok => { mountReply = ok; io.postMessage({ type: 'mount', handle: h }) });
async function use(h) { if (!await booted()) return; await mount(h); install = h; prompt() }
async function choose() {
  const h = await window.showDirectoryPicker({ id: 'osu', mode: 'readwrite' }).catch(() => null);
  if (!h) return;
  await kv('install', h).catch(() => {});
  await use(h);
}
async function go() {
  // the game starts fullscreen (user request): asked for here, while the click still counts as a user gesture; the game's Fullscreen
  // option follows the page (a refusal, or iOS without element fullscreen, just leaves it windowed)
  if (!isFullscreen()) document.documentElement.requestFullscreen?.().catch(() => {});
  const context = newAudio();
  stopPrompt();
  if (sessions++ ? !await again() : !await booted()) { context?.close(); return }
  start(!!install, context);
}
function stopPrompt() { $('logo').classList.remove('go'); $('logo').onclick = null; $('help').onclick = null }
/// The start window's choices: start, and where the songs come from.
function prompt() {
  $('help').onclick = () => { help = !help; prompt() };
  $('logo').classList.add('go');
  $('logo').onclick = go;
  if (help) return lines(['osmium keeps its songs, skins and settings in this browser.', 'Choose your osu! folder to play from it instead (osmium writes to it).']);
  const list = [['Click here to start.', go]];
  if (install) list.push(`Playing from ${install.name}.`);
  else if (saved) list.push([`Click here to play from ${saved.name} again`, async () => { if (await saved.requestPermission({ mode: 'readwrite' }) === 'granted') await use(saved) }], ['or from another osu! folder.', choose]);
  else if (window.showDirectoryPicker) list.push(['Click here to play from your osu! folder.', choose]);
  lines(list);
}

/// Cross-origin isolation (shared memory) for a server that doesn't send the headers: coi.js adds them, then the page reloads once.
async function isolate() {
  if (crossOriginIsolated || !navigator.serviceWorker || !isSecureContext) return false;
  if (sessionStorage.getItem('osmium-isolating')) { sessionStorage.removeItem('osmium-isolating'); return false }
  try {
    await navigator.serviceWorker.register('coi.js');
    await navigator.serviceWorker.ready;
    sessionStorage.setItem('osmium-isolating', '1');
    location.reload();
    return true;
  } catch (e) { log(`coi.js: ${e.message}`); return false }
}

// osmium keeps its files in the Origin Private File System; private / incognito windows refuse it (or the API is off or missing)
const NO_STORAGE = "osmium can't use this browser's storage (OPFS is disabled or blocked). It won't work in a private / incognito window: open it in a normal one.";
async function storageWorks() {
  try {
    const root = await navigator.storage.getDirectory();
    await root.getFileHandle('.osmium-probe', { create: true });
    await root.removeEntry('.osmium-probe');
    return true;
  } catch (e) { log(`storage: ${e && e.message || e}`); return false }
}

async function main() {
  if (!crossOriginIsolated) {
    if (await isolate()) return;
    status('This page must be cross-origin isolated: serve it with the headers Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy: require-corp (web/serve.py does), or over HTTPS.');
    return;
  }
  sessionStorage.removeItem('osmium-isolating');
  if (typeof OffscreenCanvas === 'undefined') { status('This browser lacks the OffscreenCanvas osmium needs.'); return }
  if (!await storageWorks()) { status(NO_STORAGE); return }
  await navigator.storage.persist?.();
  memory = makeMemory();
  // streaming compilation wants the server's application/wasm type; from the bytes otherwise
  const compile = WebAssembly.compileStreaming(fetch('osmium.wasm' + V)).catch(async () => WebAssembly.compile(await (await fetch('osmium.wasm' + V)).arrayBuffer()));
  // compiling and the game files' copy run in the background behind the start choices; their progress shows only once the player is
  // waiting for them (`booted`). A failure replaces the choices.
  quiet = true;
  booting = Promise.all([compile.then(m => { module = m }), bootIo()]).then(([, ready]) => ready);
  booting.then(r => { bootResult = r; if (r.error) { stopPrompt(); quiet = false; progress(0); status(r.error) } });
  // the updater's wording, from the game's English table (the page's copy of the game files)
  const en = await fetch('assets/en.txt').then(r => r.ok ? r.text() : '', () => '');
  for (const l of en.split('\n')) { const i = l.indexOf('='); if (i > 0) strings[l.slice(0, i)] = l.slice(i + 1).trim() }
  hi = L('Maintenance_Hi', 'Hi!');
  progress(0);
  measureRefresh();
  saved = window.showDirectoryPicker ? await kv('install').catch(() => null) : null;
  prompt();
}

main().catch(e => { status('osmium could not start.'); log(String(e && e.stack || e)) });
