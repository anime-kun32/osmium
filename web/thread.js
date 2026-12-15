// One thread of the game (the main one or a `std::thread`) at a time, in a worker the page keeps for the next thread when it ends: the module instantiated on the shared memory with its
// imports. Clocks, sleeps, stdio, arguments and the environment are answered here; file and http calls block on a shared flag while
// `io.js` runs them; the main thread also owns the WebGL context, the page's input ring and the frame hand-off.
'use strict';

let memory, u8, dv, ctl, ctlI, ctlF, chan, io, tid;
const dec = new TextDecoder(), enc = new TextEncoder();
function views() { if (!u8 || u8.buffer !== memory.buffer) { u8 = new Uint8Array(memory.buffer); dv = new DataView(memory.buffer) } }
const str = (p, n) => { views(); return dec.decode(u8.slice(p, p + n)) };
// control block layout (see osmium.js)
const C = { RING_W: 0, RING_R: 1, NEXT_TID: 2, NEXT_AUDIO: 3, AUDIO_ON: 4, RATE: 8, LATENCY: 9, INFO: 16, RING: 512, RING_LEN: 4096, POS: 512 + 4096 * 4, POS_SLOTS: 4096 };

class Exit { constructor(code) { this.code = code } }

/// a call run by io.js: this thread waits for its answer
function rpc(op, args) {
  const flag = new Int32Array(chan);
  Atomics.store(flag, 0, 0);
  io.postMessage([op, args]);
  Atomics.wait(flag, 0, 0);
  return Atomics.load(flag, 1);
}

// ---- read-ahead: small reads (zip entries, line by line parsing) are answered from 256 KiB fetched at once, seeks without asking.
// A file's position lives in the control block's table, shared by every thread and io.js, so a file opened and partly read on one thread
// carries on from the right place on another (`Music::open` probes on the caller, then decodes on a thread of its own); the bytes fetched
// are kept by absolute offset. shortcut: writes through *another* descriptor of the same file aren't seen by bytes already fetched (the
// game never does that)

const AHEAD = 256 << 10;
const fetched = new Map(); // fd -> { start, data }
/// the table index of the descriptor's position, −1 when it isn't shared (io.js then keeps it)
function posSlot(n) { const s = C.POS + (n % C.POS_SLOTS) * 2; return ctlF[s] === n ? s + 1 : -1 }
function readAhead(n, iov, len, nread) {
  const ps = posSlot(n);
  if (ps < 0) return rpc('fd_read', [n, iov, len, nread]);
  views();
  let want = 0;
  for (let i = 0; i < len; i++) want += dv.getUint32(iov + i * 8 + 4, true);
  const pos = ctlF[ps];
  let b = fetched.get(n);
  if (!b || pos < b.start || pos >= b.start + b.data.length) {
    // big reads go straight into the module's memory (io.js moves the position)
    if (want >= AHEAD / 4) return rpc('fd_read', [n, iov, len, nread]);
    const got = rpc('fd_pread_ahead', [n, pos, AHEAD]);
    if (got < 0) return -got;
    if (got === 0) { views(); dv.setUint32(nread, 0, true); return 0 }
    b = { start: pos, data: new Uint8Array(chan, 16, got).slice() };
    fetched.set(n, b);
  }
  views();
  let total = 0, off = pos - b.start;
  for (let i = 0; i < len && off < b.data.length; i++) {
    const p = dv.getUint32(iov + i * 8, true), k = Math.min(dv.getUint32(iov + i * 8 + 4, true), b.data.length - off);
    u8.set(b.data.subarray(off, off + k), p);
    off += k; total += k;
  }
  ctlF[ps] = pos + total;
  dv.setUint32(nread, total, true);
  return 0;
}
/// calls that change the file: what this thread fetched of it is dropped
const changing = names => Object.fromEntries(names.map(n => [n, (fd, ...a) => { fetched.delete(fd); return rpc(n, [fd, ...a]) }]));

// ---- WASI

const now = () => performance.timeOrigin + performance.now();
const lines = { 1: '', 2: '' };
function print(fd, text) {
  lines[fd] += text;
  let i;
  while ((i = lines[fd].indexOf('\n')) >= 0) {
    const line = lines[fd].slice(0, i);
    lines[fd] = lines[fd].slice(i + 1);
    (fd === 2 ? console.warn : console.log)(line);
    if (fd === 2) self.postMessage({ type: 'stderr', line });
  }
}
function strings(list, ptrs, buf) { views(); let at = buf; list.forEach((s, i) => { const b = enc.encode(s + '\0'); dv.setUint32(ptrs + i * 4, at, true); u8.set(b, at); at += b.length }); return 0 }
function sizes(list, count, size) { views(); dv.setUint32(count, list.length, true); dv.setUint32(size, list.reduce((n, s) => n + enc.encode(s).length + 1, 0), true); return 0 }
const sleeper = new Int32Array(new SharedArrayBuffer(4));
const forward = names => Object.fromEntries(names.map(n => [n, (...a) => rpc(n, a)]));
let args = [], env = [];

const wasi = {
  ...forward(['fd_filestat_get', 'fd_readdir', 'path_create_directory', 'path_filestat_get', 'path_filestat_set_times',
    'path_link', 'path_open', 'path_readlink', 'path_remove_directory', 'path_rename', 'path_symlink', 'path_unlink_file']),
  ...forward(['fd_advise', 'fd_datasync', 'fd_filestat_set_times', 'fd_pread', 'fd_sync', 'fd_fdstat_set_flags']),
  ...changing(['fd_allocate', 'fd_filestat_set_size', 'fd_pwrite']),
  fd_renumber(from, to) { fetched.delete(from); fetched.delete(to); return rpc('fd_renumber', [from, to]) },
  fd_seek(n, off, whence, out) {
    // from the start or from here: the shared position moves without a call (from the end needs the size: io.js)
    const ps = posSlot(n);
    if (ps < 0 || whence === 2) return rpc('fd_seek', [n, off, whence, out]);
    const pos = (whence === 0 ? 0 : ctlF[ps]) + Number(off);
    if (pos < 0) return 28;
    ctlF[ps] = pos;
    views(); dv.setBigUint64(out, BigInt(pos), true); return 0;
  },
  fd_tell(n, out) { const ps = posSlot(n); if (ps < 0) return rpc('fd_tell', [n, out]); views(); dv.setBigUint64(out, BigInt(ctlF[ps]), true); return 0 },
  args_get: (p, b) => strings(args, p, b), args_sizes_get: (c, s) => sizes(args, c, s),
  environ_get: (p, b) => strings(env, p, b), environ_sizes_get: (c, s) => sizes(env, c, s),
  clock_res_get(_id, out) { views(); dv.setBigUint64(out, 1000n, true); return 0 },
  clock_time_get(_id, _precision, out) { views(); dv.setBigUint64(out, BigInt(Math.round(now() * 1e6)), true); return 0 },
  fd_close: n => { if (n < 3) return 0; fetched.delete(n); return rpc('fd_close', [n]) },
  fd_fdstat_get(n, buf) {
    if (n >= 3) return rpc('fd_fdstat_get', [n, buf]);
    views(); u8.fill(0, buf, buf + 24); dv.setUint8(buf, 2); dv.setBigUint64(buf + 8, 0xffffffffn, true); return 0;
  },
  fd_prestat_get(n, buf) { if (n !== 3) return 8; views(); dv.setUint32(buf, 0, true); dv.setUint32(buf + 4, 1, true); return 0 },
  fd_prestat_dir_name(n, p, len) { if (n !== 3) return 8; views(); u8[p] = 47; return 0 },
  fd_read(n, iov, len, nread) { if (n >= 3) return readAhead(n, iov, len, nread); views(); dv.setUint32(nread, 0, true); return 0 },
  fd_write(n, iov, len, nwritten) {
    if (n >= 3) { fetched.delete(n); return rpc('fd_write', [n, iov, len, nwritten]) }
    views();
    let total = 0;
    for (let i = 0; i < len; i++) { const p = dv.getUint32(iov + i * 8, true), k = dv.getUint32(iov + i * 8 + 4, true); print(n === 1 ? 1 : 2, str(p, k)); total += k }
    dv.setUint32(nwritten, total, true); return 0;
  },
  poll_oneoff(subs, events, n, nevents) {
    // only clock subscriptions (sleeps): wait for the earliest
    views();
    let wait = Infinity, first = 0;
    for (let i = 0; i < n; i++) {
      const s = subs + i * 48;
      if (dv.getUint8(s + 8) !== 0) continue;
      const t = Number(dv.getBigUint64(s + 24, true)) / 1e6;
      const ms = dv.getUint16(s + 40, true) & 1 ? t - now() : t;
      if (ms < wait) { wait = ms; first = i }
    }
    if (wait === Infinity) return 28;
    if (wait > 0) Atomics.wait(sleeper, 0, 0, wait);
    views();
    const e = events, s = subs + first * 48;
    u8.fill(0, e, e + 32);
    dv.setBigUint64(e, dv.getBigUint64(s, true), true);
    dv.setUint8(e + 10, 0);
    dv.setUint32(nevents, 1, true);
    return 0;
  },
  proc_exit(code) { throw new Exit(code) },
  proc_raise() { throw new Exit(134) },
  random_get(p, n) { const b = new Uint8Array(n); for (let i = 0; i < n; i += 65536) crypto.getRandomValues(b.subarray(i, Math.min(n, i + 65536))); views(); u8.set(b, p); return 0 },
  sched_yield: () => 0,
  sock_accept: () => 52, sock_recv: () => 52, sock_send: () => 52, sock_shutdown: () => 52,
};

// ---- window (main thread only)

let canvas = null, gl = null, keyNames = null;
// WebGPU (webgpu.js) when the browser has it and JSPI, else WebGL: `gpuDevice` is set up before the main thread starts, `gpu` once its
// canvas works
let gpuDevice = null, gpu = null;
// one turn of this worker's event loop (WebGPU sends its work to the GPU there)
const tick = new MessageChannel();
let ticked = null;
tick.port1.onmessage = () => ticked && ticked();
const nextTask = () => new Promise(r => { ticked = r; tick.port2.postMessage(0) });
const win = {
  win_open(p, n) {
    const info = ctlF.subarray(C.INFO, C.INFO + 9);
    keyNames = str(p, n).split('\n');
    self.postMessage({ type: 'keys', names: keyNames });
    if (gpuDevice) {
      try {
        canvas = new OffscreenCanvas(Math.max(1, info[0]), Math.max(1, info[1]));
        gpu = self.createWebGPU(gpuDevice, canvas, { u8: () => { views(); return u8 }, str });
        self.postMessage({ type: 'renderer', name: 'WebGPU' });
        return 2;
      } catch (e) { console.warn('osmium: WebGPU failed, using WebGL:', e.message); gpu = null }
    }
    canvas = new OffscreenCanvas(Math.max(1, info[0]), Math.max(1, info[1]));
    // stable's window: no alpha, depth or multisampling of its own (slider bodies get a depth buffer of their own)
    gl = canvas.getContext('webgl', { alpha: false, depth: false, stencil: false, antialias: false, premultipliedAlpha: false, preserveDrawingBuffer: false, powerPreference: 'high-performance', desynchronized: true });
    if (!gl) return 0;
    self.postMessage({ type: 'renderer', name: 'WebGL' });
    // 1: WebGL because WebGPU isn't available, 3: because the page asked for it
    return renderer === 'webgl' ? 3 : 1;
  },
  win_info(out) { views(); for (let i = 0; i < 10; i++) dv.setFloat64(out + i * 8, ctlF[C.INFO + i], true) },
  win_poll(out, cap) {
    const r = Atomics.load(ctlI, C.RING_R), w = Atomics.load(ctlI, C.RING_W);
    const n = Math.min(cap, w - r);
    views();
    for (let i = 0; i < n; i++) {
      const at = C.RING + ((r + i) % C.RING_LEN) * 4;
      for (let k = 0; k < 4; k++) dv.setFloat64(out + (i * 4 + k) * 8, ctlF[at + k], true);
      // the canvas follows its page element's size
      if (ctlF[at] === 10 && canvas) { canvas.width = Math.max(1, ctlF[at + 1]); canvas.height = Math.max(1, ctlF[at + 2]) }
    }
    Atomics.store(ctlI, C.RING_R, r + n);
    return n;
  },
  win_present() {
    const behind = gpu && gpu.present();
    const frame = canvas.transferToImageBitmap();
    self.postMessage({ type: 'frame', frame }, [frame]);
    // WebGPU: the event loop has to run for the frame to reach the GPU, and the game waits while the GPU is two frames behind (it is
    // suspended meanwhile, see `jspi`)
    if (gpu) return behind ? behind.then(nextTask) : nextTask();
  },
  win_title(p, n) { self.postMessage({ type: 'title', title: str(p, n) }) },
  win_opacity(a) { self.postMessage({ type: 'opacity', a }) },
  win_display(mode, w, h) { self.postMessage({ type: 'display', mode, w, h }) },
  win_cursor(on) { self.postMessage({ type: 'cursor', on: !!on }) },
  win_confine(on) { self.postMessage({ type: 'confine', on: !!on }) },
  win_text_boxes(p, n) { self.postMessage({ type: 'textboxes', rects: Array.from(new Float32Array(memory.buffer, p, n * 4)) }) },
  http_open: (...a) => rpc('http_open', a), http_read: (...a) => rpc('http_read', a), http_close: (...a) => rpc('http_close', a),
  open_url(p, n) { self.postMessage({ type: 'url', url: str(p, n) }) },
  // a copy out of the shared memory (a Blob can't hold shared bytes)
  download(p, n, d, len) { views(); const data = u8.slice(d, d + len); self.postMessage({ type: 'download', name: str(p, n), data }, [data.buffer]) },
  // the page's audio player plays rings of this memory (see osm-audio's engine)
  audio_open(ring, frames, counters) {
    if (!Atomics.load(ctlI, C.AUDIO_ON)) return 0;
    const id = Atomics.add(ctlI, C.NEXT_AUDIO, 1) + 1;
    self.postMessage({ type: 'audio-open', id, ring, frames, counters });
    return id;
  },
  audio_close(id) { self.postMessage({ type: 'audio-close', id }) },
  audio_info(out) { views(); dv.setFloat64(out, ctlF[C.RATE], true); dv.setFloat64(out + 8, ctlF[C.LATENCY], true) },
};

// ---- WebGL 1 (numbered objects; 0 = none)

const objs = [null];
const add = o => { objs.push(o); return o ? objs.length - 1 : 0 };
const obj = id => id ? objs[id] : null;
const bytes = (p, n) => { views(); return p ? u8.subarray(p, p + n) : null };
const glImports = {
  create(kind, arg) { return add([() => gl.createProgram(), () => gl.createShader(arg), () => gl.createTexture(), () => gl.createBuffer(), () => gl.createFramebuffer(), () => gl.createRenderbuffer()][kind]()) },
  delete(kind, id) { const o = objs[id]; if (!o) return; ['deleteProgram', 'deleteShader', 'deleteTexture', 'deleteBuffer', 'deleteFramebuffer', 'deleteRenderbuffer'].forEach((f, k) => { if (k === kind) gl[f](o) }); objs[id] = null },
  bind_framebuffer: (t, id) => gl.bindFramebuffer(t, obj(id)),
  bind_texture: (t, id) => gl.bindTexture(t, obj(id)),
  bind_buffer: (t, id) => gl.bindBuffer(t, obj(id)),
  bind_renderbuffer: (t, id) => gl.bindRenderbuffer(t, obj(id)),
  use_program: id => gl.useProgram(obj(id)),
  enable: c => gl.enable(c), disable: c => gl.disable(c),
  get_uniform_location: (p, s, n) => add(gl.getUniformLocation(obj(p), str(s, n))),
  draw_arrays: (m, f, c) => gl.drawArrays(m, f, c),
  viewport: (x, y, w, h) => gl.viewport(x, y, w, h), scissor: (x, y, w, h) => gl.scissor(x, y, w, h),
  uniform_1_i32: (l, x) => gl.uniform1i(obj(l), x), uniform_1_f32: (l, x) => gl.uniform1f(obj(l), x),
  uniform_2_f32: (l, x, y) => gl.uniform2f(obj(l), x, y),
  uniform_3_f32: (l, x, y, z) => gl.uniform3f(obj(l), x, y, z),
  uniform_4_f32: (l, x, y, z, w) => gl.uniform4f(obj(l), x, y, z, w),
  uniform_matrix_4_f32: (l, t, p, n) => { views(); gl.uniformMatrix4fv(obj(l), !!t, new Float32Array(memory.buffer, p, n).slice()) },
  tex_parameter_i32: (t, k, v) => gl.texParameteri(t, k, v),
  tex_image_2d: (t, l, i, w, h, b, f, ty, p, n) => gl.texImage2D(t, l, i, w, h, b, f, ty, bytes(p, n)),
  tex_sub_image_2d: (t, l, x, y, w, h, f, ty, p, n) => gl.texSubImage2D(t, l, x, y, w, h, f, ty, bytes(p, n)),
  copy_tex_sub_image_2d: (t, l, xo, yo, x, y, w, h) => gl.copyTexSubImage2D(t, l, xo, yo, x, y, w, h),
  framebuffer_texture_2d: (t, a, tt, id, l) => gl.framebufferTexture2D(t, a, tt, obj(id), l),
  framebuffer_renderbuffer: (t, a, rt, id) => gl.framebufferRenderbuffer(t, a, rt, obj(id)),
  renderbuffer_storage: (t, f, w, h) => gl.renderbufferStorage(t, f, w, h),
  clear_color: (r, g, b, a) => gl.clearColor(r, g, b, a), clear_depth: d => gl.clearDepth(d), clear: m => gl.clear(m),
  depth_func: f => gl.depthFunc(f), active_texture: u => gl.activeTexture(u), pixel_store_i32: (k, v) => gl.pixelStorei(k, v),
  get_error: () => gl.getError(),
  blend_func_separate: (a, b, c, d) => gl.blendFuncSeparate(a, b, c, d),
  buffer_data: (t, p, n, u) => gl.bufferData(t, bytes(p, n), u),
  enable_vertex_attrib_array: i => gl.enableVertexAttribArray(i),
  vertex_attrib_pointer: (i, s, t, n, st, o) => gl.vertexAttribPointer(i, s, t, !!n, st, o),
  shader_source: (s, p, n) => gl.shaderSource(obj(s), str(p, n)),
  compile_shader: s => gl.compileShader(obj(s)),
  shader_status: s => gl.getShaderParameter(obj(s), gl.COMPILE_STATUS) ? 1 : 0,
  program_status: p => gl.getProgramParameter(obj(p), gl.LINK_STATUS) ? 1 : 0,
  info_log(kind, id, p, cap) { const b = enc.encode((kind === 0 ? gl.getProgramInfoLog(obj(id)) : gl.getShaderInfoLog(obj(id))) || ''); views(); u8.set(b.subarray(0, cap), p); return b.length },
  attach_shader: (p, s) => gl.attachShader(obj(p), obj(s)),
  bind_attrib_location: (p, i, s, n) => gl.bindAttribLocation(obj(p), i, str(s, n)),
  link_program: p => gl.linkProgram(obj(p)),
  read_pixels: (x, y, w, h, f, t, p, n) => gl.readPixels(x, y, w, h, f, t, bytes(p, n)),
  get_parameter_i32: k => gl.getParameter(k) | 0,
  flush: () => gl.flush(), finish: () => gl.finish(),
};

// A worker is set up once (`module` present) and then runs threads one after another (`tid`): the page keeps it for the next thread
let wasmModule = null, renderer = null;
self.onmessage = async ({ data: m }) => {
  if (m.module) {
    ({ memory, ctl, chan, io, args, env, renderer } = m);
    wasmModule = m.module;
    ctlI = new Int32Array(ctl); ctlF = new Float64Array(ctl);
  }
  if (m.tid !== undefined) await run(m.tid, m.arg);
};

async function run(t, arg) {
  tid = t;
  // the main thread renders with WebGPU when it can (`?renderer=webgl` on the page forces WebGL): it needs JSPI to wait on the GPU
  const jspiAvailable = typeof WebAssembly.Suspending === 'function' && typeof WebAssembly.promising === 'function';
  if (tid === 0 && renderer !== 'webgl' && self.navigator.gpu && jspiAvailable) {
    try {
      // (with this script's build stamp, see osmium.js)
      importScripts('glsl.js' + self.location.search, 'webgpu.js' + self.location.search);
      const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
      if (adapter) gpuDevice = await adapter.requestDevice({ requiredLimits: { maxTextureDimension2D: adapter.limits.maxTextureDimension2D } });
      if (gpuDevice) gpuDevice.lost.then(i => { if (i.reason !== 'destroyed') self.postMessage({ type: 'crash', tid, error: `the GPU device was lost: ${i.message}` }) });
    } catch (e) { console.warn('osmium: no WebGPU device, using WebGL:', e.message); gpuDevice = null }
  }
  const jspi = !!gpuDevice;
  // the `gl` imports go to whichever renderer `win_open` set up; with JSPI the two that wait are suspending (they always answer a promise)
  const gfx = Object.fromEntries(Object.keys(glImports).map(k => [k, (...a) => gpu ? gpu.imports[k](...a) : glImports[k](...a)]));
  const osm = { ...win };
  if (jspi) {
    const readPixels = gfx.read_pixels;
    gfx.read_pixels = new WebAssembly.Suspending(async (...a) => readPixels(...a));
    osm.win_present = new WebAssembly.Suspending(async () => win.win_present());
  }
  const imports = {
    env: { memory }, wasi_snapshot_preview1: wasi, osm, gl: gfx,
    wasi: { 'thread-spawn': a => { const t = Atomics.add(ctlI, C.NEXT_TID, 1) + 1; self.postMessage({ type: 'spawn', tid: t, arg: a }); return t } },
  };
  let code = 0;
  try {
    const inst = new WebAssembly.Instance(wasmModule, imports);
    if (tid !== 0) inst.exports.wasi_thread_start(tid, arg);
    else if (jspi) await WebAssembly.promising(inst.exports._start)();
    else inst.exports._start();
  } catch (e) {
    if (e instanceof Exit) code = e.code;
    else { for (const fd of [1, 2]) if (lines[fd]) print(fd, '\n'); self.postMessage({ type: 'crash', tid, error: String(e && e.stack || e) }); return }
  }
  for (const fd of [1, 2]) if (lines[fd]) print(fd, '\n');
  // what this thread fetched isn't the next one's (positions are shared, so nothing has to be handed back)
  fetched.clear();
  self.postMessage({ type: tid === 0 || code !== 0 ? 'exit' : 'done', tid, code });
}
