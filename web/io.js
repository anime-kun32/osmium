// osmium's file system and network, one worker for every game thread. The threads block on a shared flag while this worker runs their
// WASI file calls (and http) asynchronously on the browser's storage: the page's own storage (OPFS) holds everything, except the osu!
// folder the player may pick to play from, mounted at "/osu!(stable)" (read-write, File System Access API). Calls are made against the module's shared memory directly, with WASI's own argument layout.
'use strict';

const E = { SUCCESS: 0, ACCES: 2, BADF: 8, EXIST: 20, INVAL: 28, IO: 29, ISDIR: 31, NOENT: 44, NOSYS: 52, NOTDIR: 54, NOTEMPTY: 55, ROFS: 69, XDEV: 75 };
const FT = { CHAR: 2, DIR: 3, FILE: 4 };
const O = { CREAT: 1, DIRECTORY: 2, EXCL: 4, TRUNC: 8 };
const FD_APPEND = 1;
const RIGHT_WRITE = 1n << 6n;
const INSTALL = '/osu!(stable)';

let memory = null, u8 = null, dv = null;
function views() { if (!u8 || u8.buffer !== memory.buffer) { u8 = new Uint8Array(memory.buffer); dv = new DataView(memory.buffer) } }
const dec = new TextDecoder(), enc = new TextEncoder();
const str = (p, n) => { views(); return dec.decode(u8.slice(p, p + n)) };

class Err { constructor(code) { this.code = code } }
const fail = code => { throw new Err(code) };
/// DOMException → errno
function errno(e) {
  if (e instanceof Err) return e.code;
  switch (e && e.name) {
    case 'NotFoundError': return E.NOENT;
    case 'TypeMismatchError': return E.NOTDIR;
    case 'InvalidModificationError': return E.NOTEMPTY;
    case 'NoModificationAllowedError': case 'NotAllowedError': case 'SecurityError': return E.ACCES;
    case 'QuotaExceededError': return 51; // NOSPC
  }
  console.error('osmium io:', e);
  return E.IO;
}

/// "/a/./b/../c" → ["a", "c"]
function parts(path) {
  const out = [];
  for (const p of path.split('/')) { if (p === '' || p === '.') continue; if (p === '..') out.pop(); else out.push(p) }
  return out;
}
const join = ps => '/' + ps.join('/');

// ---- backends: a directory handle tree (OPFS, or a picked folder) and a read-only tree of uploaded files

class HandleFs {
  constructor(root, writable, opfs) { this.root = root; this.writable = writable; this.opfs = opfs; this.dirs = new Map([['', root]]); this.mtimes = new Map() }
  async dir(ps, create = false) {
    const key = ps.join('/');
    let d = this.dirs.get(key);
    if (d) return d;
    const parent = await this.dir(ps.slice(0, -1), create);
    d = await parent.getDirectoryHandle(ps[ps.length - 1], { create });
    this.dirs.set(key, d);
    return d;
  }
  forget(ps) { const key = ps.join('/'); for (const k of [...this.dirs.keys()]) if (k === key || k.startsWith(key + '/')) this.dirs.delete(k) }
  /// the handle at `ps` (null: none)
  async lookup(ps) {
    if (ps.length === 0) return this.root;
    let parent;
    try { parent = await this.dir(ps.slice(0, -1)) } catch (e) { if (e.name === 'NotFoundError' || e.name === 'TypeMismatchError') return null; throw e }
    const name = ps[ps.length - 1];
    try { return await this.dir(ps) } catch (e) { if (e.name !== 'TypeMismatchError' && e.name !== 'NotFoundError') throw e }
    try { return await parent.getFileHandle(name) } catch (e) { if (e.name === 'NotFoundError' || e.name === 'TypeMismatchError') return null; throw e }
  }
  async stat(ps) {
    const h = await this.lookup(ps);
    if (!h) return null;
    if (h.kind === 'directory') return { type: FT.DIR, size: 0, mtime: 0 };
    const open = files.get(this.key(ps));
    if (open) return { type: FT.FILE, size: open.size(), mtime: this.mtimes.get(ps.join('/')) || Date.now() };
    const f = await h.getFile();
    return { type: FT.FILE, size: f.size, mtime: this.mtimes.get(ps.join('/')) || f.lastModified };
  }
  key(ps) { return (this.opfs ? 'opfs:' : 'pick:') + ps.join('/') }
  async list(ps) { const d = await this.dir(ps); const out = []; for await (const [name, h] of d.entries()) out.push({ name, type: h.kind === 'directory' ? FT.DIR : FT.FILE }); return out }
  async mkdir(ps) {
    this.ro();
    if (await this.lookup(ps)) fail(E.EXIST);
    await this.dir(ps, true);
  }
  async create(ps, excl) {
    this.ro();
    const parent = await this.dir(ps.slice(0, -1));
    const name = ps[ps.length - 1];
    if (excl) { try { await parent.getFileHandle(name); fail(E.EXIST) } catch (e) { if (e instanceof Err) throw e } }
    return parent.getFileHandle(name, { create: true });
  }
  async remove(ps, dir) {
    this.ro();
    const h = await this.lookup(ps);
    if (!h) fail(E.NOENT);
    if (dir && h.kind !== 'directory') fail(E.NOTDIR);
    if (!dir && h.kind === 'directory') fail(E.ISDIR);
    if (!dir) await closeAll(this.key(ps));
    await (await this.dir(ps.slice(0, -1))).removeEntry(ps[ps.length - 1]);
    if (dir) this.forget(ps);
    this.mtimes.delete(ps.join('/'));
  }
  ro() { if (!this.writable) fail(E.ROFS) }
  /// an open file (shared by all its descriptors)
  async open(ps, h) {
    const key = this.key(ps);
    let f = files.get(key);
    if (!f) {
      f = this.opfs ? new SyncFile(await h.createSyncAccessHandle()) : new PickedFile(h, await h.getFile(), this.writable);
      f.key = key; f.refs = 0; f.touch = () => this.mtimes.set(ps.join('/'), Date.now());
      files.set(key, f);
    }
    f.refs++;
    return f;
  }
}

/// An OPFS file: synchronous reads / writes straight into the module's memory (through a copy where the browser won't take shared memory).
class SyncFile {
  constructor(h) { this.h = h }
  size() { return this.h.getSize() }
  read(at, p, n) {
    views();
    try { return this.h.read(u8.subarray(p, p + n), { at }) } catch (e) { if (e.name !== 'TypeError') throw e }
    const b = this.readBytes(at, n); views(); u8.set(b, p); return b.length;
  }
  write(at, p, n) { views(); this.touch(); try { return this.h.write(u8.subarray(p, p + n), { at }) } catch (e) { if (e.name !== 'TypeError') throw e } return this.writeBytes(at, u8.slice(p, p + n)) }
  readBytes(at, n) { const b = new Uint8Array(Math.max(0, Math.min(n, this.size() - at))); const got = this.h.read(b, { at }); return b.subarray(0, got) }
  writeBytes(at, b) { this.touch(); return this.h.write(b, { at }) }
  truncate(n) { this.touch(); this.h.truncate(n) }
  async flush() { this.h.flush() }
  async close() { this.h.close() }
}

/// A file of the picked folder: reads from the file as it was when opened, writes through a writable stream committed on close.
/// shortcut: reads don't see the descriptor's own writes before it is closed (nothing in the game reads back what it is writing)
class PickedFile {
  constructor(h, file, writable) { this.h = h; this.file = file; this.len = file.size; this.canWrite = writable; this.w = null }
  size() { return this.len }
  async readBytes(at, n) { return new Uint8Array(await this.file.slice(at, at + n).arrayBuffer()) }
  async read(at, p, n) { const b = await this.readBytes(at, n); views(); u8.set(b, p); return b.length }
  async writer() { if (!this.canWrite) fail(E.ROFS); if (!this.w) this.w = await this.h.createWritable({ keepExistingData: true }); return this.w }
  async writeBytes(at, b) {
    await (await this.writer()).write({ type: 'write', position: at, data: b });
    this.len = Math.max(this.len, at + b.length); this.touch();
    return b.length;
  }
  async write(at, p, n) { views(); return this.writeBytes(at, u8.slice(p, p + n)) }
  async truncate(n) { await (await this.writer()).truncate(n); this.len = n; this.touch() }
  async flush() {}
  async close() { if (this.w) { await this.w.close(); this.w = null } }
}

const files = new Map();
async function release(f) { if (--f.refs > 0) return; files.delete(f.key); await f.close() }
/// every descriptor of `key` closed (before a delete / rename: OPFS keeps open files locked)
async function closeAll(key) {
  const f = files.get(key);
  if (!f) return;
  for (const d of fds.values()) if (d.file === f) d.file = null;
  files.delete(key);
  await f.close();
}

let opfs;
const mounts = []; // [prefix parts, fs], longest first
function mount(prefix, fs) { const ps = parts(prefix); const i = mounts.findIndex(m => m[0].join('/') === ps.join('/')); if (i >= 0) mounts.splice(i, 1); mounts.push([ps, fs]); mounts.sort((a, b) => b[0].length - a[0].length) }
/// the file system holding `ps` and the path inside it
function where(ps) {
  for (const [pre, fs] of mounts) if (pre.every((p, i) => ps[i] === p) && ps.length >= pre.length) return [fs, ps.slice(pre.length)];
}

// ---- descriptors: 3 is the preopened "/", stdio stays in the threads

const fds = new Map([[3, { path: [], dir: true }]]);
let nextFd = 4;
// File positions are shared with the threads (thread.js reads ahead and seeks without asking): slot `fd % POS_SLOTS` of the control
// block holds [fd, position] (fd numbers are never reused); a descriptor whose slot is taken keeps its position here only
const POS = 512 + 4096 * 4, POS_SLOTS = 4096;
let ctlF = null;
function descriptor(fields) {
  const num = nextFd++;
  const s = POS + (num % POS_SLOTS) * 2;
  const slot = ctlF[s] === 0 ? s : -1;
  if (slot >= 0) { ctlF[slot] = num; ctlF[slot + 1] = 0 }
  return [num, { ...fields, slot, _pos: 0,
    get pos() { return this.slot >= 0 ? ctlF[this.slot + 1] : this._pos },
    set pos(v) { if (this.slot >= 0) ctlF[this.slot + 1] = v; else this._pos = v } }];
}
function unshare(d) { if (d.slot >= 0) { d._pos = ctlF[d.slot + 1]; ctlF[d.slot] = 0; d.slot = -1 } }
function fd(n) { const d = fds.get(n); if (!d) fail(E.BADF); return d }
function resolve(dirfd, p, n) { const d = fd(dirfd); if (!d.dir) fail(E.NOTDIR); return parts(join(d.path) + '/' + str(p, n)) }

function writeStat(buf, st, ps) {
  views();
  let ino = 0n; for (const c of ps.join('/')) ino = (ino * 31n + BigInt(c.codePointAt(0))) & 0xffffffffffffn;
  dv.setBigUint64(buf, 0n, true); dv.setBigUint64(buf + 8, ino, true);
  u8.fill(0, buf + 16, buf + 24); dv.setUint8(buf + 16, st.type);
  dv.setBigUint64(buf + 24, 1n, true); dv.setBigUint64(buf + 32, BigInt(st.size), true);
  const t = BigInt(Math.round(st.mtime)) * 1000000n;
  for (const o of [40, 48, 56]) dv.setBigUint64(buf + o, t, true);
}

function iovs(p, n) { views(); const out = []; for (let i = 0; i < n; i++) out.push([dv.getUint32(p + i * 8, true), dv.getUint32(p + i * 8 + 4, true)]); return out }
async function readv(d, list, at) {
  let total = 0;
  for (const [p, n] of list) {
    if (n === 0) continue;
    const got = await d.file.read(at + total, p, Math.min(n, Math.max(0, d.file.size() - at - total)));
    total += got;
    if (got < n) break;
  }
  return total;
}
async function writev(d, list, at) { let total = 0; for (const [p, n] of list) { await d.file.write(at + total, p, n); total += n } return total }
const out32 = (p, v) => { views(); dv.setUint32(p, v, true) };
const out64 = (p, v) => { views(); dv.setBigUint64(p, BigInt(v), true) };
const file = n => { const d = fd(n); if (d.dir) fail(E.ISDIR); if (!d.file) fail(E.BADF); return d };

async function copyTree(from, fsA, psA, fsB, psB) {
  if (from.type === FT.DIR) {
    await fsB.mkdir(psB).catch(e => { if (errno(e) !== E.EXIST) throw e });
    for (const e of await fsA.list(psA)) await copyTree(e, fsA, [...psA, e.name], fsB, [...psB, e.name]);
  } else {
    const src = await fsA.open(psA, await fsA.lookup(psA));
    const dst = await fsB.open(psB, await fsB.create(psB, false));
    try {
      await dst.truncate(0);
      const size = src.size();
      for (let at = 0; at < size; at += 1 << 20) await dst.writeBytes(at, await src.readBytes(at, Math.min(1 << 20, size - at)));
    } finally { await release(src); await release(dst) }
  }
}
async function removeTree(fs, ps, st) {
  if (st.type === FT.DIR) { for (const e of await fs.list(ps)) await removeTree(fs, [...ps, e.name], e); await fs.remove(ps, true) }
  else await fs.remove(ps, false);
}

const wasi = {
  async fd_close(n) { const d = fd(n); if (n === 3) fail(E.BADF); fds.delete(n); unshare(d); if (d.file) await release(d.file); return 0 },
  async fd_fdstat_get(n, buf) {
    const d = fd(n); views();
    u8.fill(0, buf, buf + 24);
    dv.setUint8(buf, d.dir ? FT.DIR : FT.FILE); dv.setUint16(buf + 2, d.append ? FD_APPEND : 0, true);
    dv.setBigUint64(buf + 8, 0xffffffffn, true); dv.setBigUint64(buf + 16, 0xffffffffn, true);
    return 0;
  },
  async fd_fdstat_set_flags(n, flags) { fd(n).append = !!(flags & FD_APPEND); return 0 },
  async fd_filestat_get(n, buf) {
    const d = fd(n);
    const st = n === 3 ? { type: FT.DIR, size: 0, mtime: 0 } : await d.fs.stat(d.inner);
    if (!st) fail(E.NOENT);
    writeStat(buf, st, d.path); return 0;
  },
  async fd_filestat_set_size(n, size) { await file(n).file.truncate(Number(size)); return 0 },
  async fd_filestat_set_times() { return 0 },
  async fd_advise() { return 0 },
  async fd_allocate(n, off, len) { const d = file(n); const want = Number(off + len); if (d.file.size() < want) await d.file.truncate(want); return 0 },
  async fd_sync(n) { const d = fd(n); if (d.file) await d.file.flush(); return 0 },
  async fd_datasync(n) { return wasi.fd_sync(n) },
  async fd_read(n, iov, len, nread) { const d = file(n); const got = await readv(d, iovs(iov, len), d.pos); d.pos += got; out32(nread, got); return 0 },
  async fd_pread(n, iov, len, off, nread) { const d = file(n); out32(nread, await readv(d, iovs(iov, len), Number(off))); return 0 },
  async fd_write(n, iov, len, nwritten) {
    const d = file(n);
    if (d.append) d.pos = d.file.size();
    const put = await writev(d, iovs(iov, len), d.pos); d.pos += put; out32(nwritten, put); return 0;
  },
  async fd_pwrite(n, iov, len, off, nwritten) { const d = file(n); out32(nwritten, await writev(d, iovs(iov, len), Number(off))); return 0 },
  async fd_seek(n, off, whence, newoff) {
    const d = file(n);
    const base = whence === 0 ? 0 : whence === 1 ? d.pos : d.file.size();
    const to = base + Number(off);
    if (to < 0) fail(E.INVAL);
    d.pos = to; out64(newoff, to); return 0;
  },
  async fd_tell(n, at) { out64(at, file(n).pos); return 0 },
  async fd_readdir(n, buf, len, cookie, used) {
    const d = fd(n);
    if (!d.dir) fail(E.NOTDIR);
    if (!d.entries || cookie === 0n) d.entries = await d.fs.list(d.inner);
    views();
    let at = 0;
    for (let i = Number(cookie); i < d.entries.length && at < len; i++) {
      const e = d.entries[i], name = enc.encode(e.name);
      const ent = new Uint8Array(24 + name.length), v = new DataView(ent.buffer);
      v.setBigUint64(0, BigInt(i + 1), true); v.setBigUint64(8, BigInt(i + 1), true); v.setUint32(16, name.length, true); v.setUint8(20, e.type);
      ent.set(name, 24);
      const k = Math.min(ent.length, len - at);
      u8.set(ent.subarray(0, k), buf + at);
      at += k;
    }
    out32(used, at); return 0;
  },
  async fd_renumber(from, to) {
    const d = fd(from), old = fds.get(to);
    if (old) { unshare(old); if (old.file) await release(old.file) }
    // the shared slot belongs to the old number
    unshare(d);
    fds.set(to, d); fds.delete(from); return 0;
  },
  async path_open(dirfd, _lookup, p, n, oflags, rights, _inherit, fdflags, out) {
    const ps = resolve(dirfd, p, n);
    const [fs, inner] = where(ps);
    let h = await fs.lookup(inner);
    const isDir = h && h.kind === 'directory';
    if (h && (oflags & O.CREAT) && (oflags & O.EXCL)) fail(E.EXIST);
    if (!h && !(oflags & O.CREAT)) fail(E.NOENT);
    if ((oflags & O.DIRECTORY) && h && !isDir) fail(E.NOTDIR);
    const write = (BigInt(rights) & RIGHT_WRITE) !== 0n;
    let fields;
    if (isDir) {
      if (write && !(oflags & O.DIRECTORY)) fail(E.ISDIR);
      fields = { path: ps, fs, inner, dir: true };
    } else {
      if (!h) h = await fs.create(inner, false);
      if (write && !fs.writable) fail(E.ROFS);
      const f = await fs.open(inner, h);
      fields = { path: ps, fs, inner, dir: false, file: f, append: !!(fdflags & FD_APPEND) };
      if (oflags & O.TRUNC) await f.truncate(0);
    }
    const [num, d] = descriptor(fields);
    fds.set(num, d); out32(out, num); return 0;
  },
  async path_filestat_get(dirfd, _flags, p, n, buf) {
    const ps = resolve(dirfd, p, n);
    const [fs, inner] = where(ps);
    const st = await fs.stat(inner);
    if (!st) fail(E.NOENT);
    writeStat(buf, st, ps); return 0;
  },
  async path_filestat_set_times() { return 0 },
  async path_create_directory(dirfd, p, n) { const [fs, inner] = where(resolve(dirfd, p, n)); await fs.mkdir(inner); return 0 },
  async path_remove_directory(dirfd, p, n) {
    const [fs, inner] = where(resolve(dirfd, p, n));
    if ((await fs.list(inner)).length) fail(E.NOTEMPTY);
    await fs.remove(inner, true); return 0;
  },
  async path_unlink_file(dirfd, p, n) { const [fs, inner] = where(resolve(dirfd, p, n)); await fs.remove(inner, false); return 0 },
  async path_rename(fdA, pA, nA, fdB, pB, nB) {
    const [psA, psB] = [resolve(fdA, pA, nA), resolve(fdB, pB, nB)];
    const [fsA, inA] = where(psA), [fsB, inB] = where(psB);
    const st = await fsA.stat(inA);
    if (!st) fail(E.NOENT);
    if (psA.join('/') === psB.join('/')) return 0;
    const dst = await fsB.stat(inB);
    if (dst) {
      if (dst.type === FT.DIR && st.type !== FT.DIR) fail(E.ISDIR);
      if (dst.type !== FT.DIR && st.type === FT.DIR) fail(E.NOTDIR);
      if (dst.type === FT.DIR && (await fsB.list(inB)).length) fail(E.NOTEMPTY);
      await fsB.remove(inB, dst.type === FT.DIR);
    }
    fsA.ro(); fsB.ro();
    // a file / folder handle's own move where the browser has it, else copied and deleted
    const h = fsA === fsB && fsA.opfs ? await fsA.lookup(inA) : null;
    if (h && h.move) {
      if (st.type !== FT.DIR) await closeAll(fsA.key(inA));
      try {
        await h.move(await fsB.dir(inB.slice(0, -1)), inB[inB.length - 1]);
        fsA.forget(inA);
        return 0;
      } catch (e) { fsA.forget(inA); if (!await fsA.stat(inA)) throw e }
    }
    await copyTree(st, fsA, inA, fsB, inB);
    await removeTree(fsA, inA, st);
    return 0;
  },
  async path_readlink() { return E.INVAL },
  async path_symlink() { return E.NOSYS },
  async path_link() { return E.NOSYS },
};

// ---- http: fetch, its body handed over as it arrives (not queued behind the file calls)

const responses = new Map();
/// set ids of the first-run beatmaps the page has (web/build.sh)
let mirrored = new Set();
let nextResponse = 1;
/// osu!'s own servers send no CORS headers, so the page can't read them: their images (thumbnails, covers, avatars) and audio previews
/// come through the beatmap mirror's CORS-safe routes instead, which answer with the same bytes
const MIRROR = 'https://mirror.hinamizawa.ai';
function corsSafe(url) {
  // the seasonal backgrounds list: the page's copy (web/build.sh), whose entries are the page's own images
  if (url === 'https://osu.ppy.sh/web/osu-getseasonal.php') return 'seasonal/list.json';
  let u;
  try { u = new URL(url) } catch { return url }
  const preview = u.hostname === 'b.ppy.sh' && /^\/preview\/(\d+)\.mp3$/.exec(u.pathname);
  if (preview) return `${MIRROR}/v3/osu/music/preview/${preview[1]}`;
  const image = u.hostname === 'a.ppy.sh' || (/^(b|i|assets)\.ppy\.sh$/.test(u.hostname) && /\.(jpe?g|png|gif)$/i.test(u.pathname));
  return image ? `${MIRROR}/v3/osu/beatmaps/proxy-image?url=${encodeURIComponent(url)}` : url;
}

const http = {
  async http_open(p, n, head) {
    try {
      // the first-run beatmaps' downloads get the copies built into the page (spares the mirror the same downloads from every visitor)
      const url = str(p, n), set = /^https:\/\/mirror\.hinamizawa\.ai\/api\/v1\/hinai\/d\/(\d+)n?$/.exec(url)?.[1];
      const r = await fetch(set && mirrored.has(set) ? `beatmaps/${set}.osz` : corsSafe(url));
      const id = nextResponse++;
      responses.set(id, { reader: r.body ? r.body.getReader() : null, chunk: null, off: 0 });
      views();
      dv.setFloat64(head, r.status, true);
      const len = r.headers.get('content-length');
      dv.setFloat64(head + 8, len === null ? -1 : Number(len), true);
      return id;
    } catch (e) { console.warn('osmium http:', e.message); return 0 }
  },
  async http_read(id, buf, cap) {
    const r = responses.get(id);
    if (!r) return -1;
    try {
      while (!r.chunk || r.off >= r.chunk.length) {
        if (!r.reader) return 0;
        const { done, value } = await r.reader.read();
        if (done) return 0;
        r.chunk = value; r.off = 0;
      }
      const k = Math.min(cap, r.chunk.length - r.off);
      views(); u8.set(r.chunk.subarray(r.off, r.off + k), buf);
      r.off += k;
      return k;
    } catch (e) { return -1 }
  },
  async http_close(id) { const r = responses.get(id); responses.delete(id); if (r && r.reader) r.reader.cancel().catch(() => {}); return 0 },
};

// ---- read-ahead for the threads (thread.js): big reads in place of many small ones (each call is a round trip between workers)

const ahead = {
  /// up to `cap` bytes at `at` into the caller's channel (after its 16-byte header); the descriptor's position doesn't move (the thread
  /// moves it in the shared table as it uses the bytes)
  async fd_pread_ahead(chan, n, at, cap) {
    const d = file(n);
    const b = await d.file.readBytes(at, Math.max(0, Math.min(cap, d.file.size() - at)));
    new Uint8Array(chan, 16, b.length).set(b);
    return b.length;
  },
};

// ---- requests

let queue = Promise.resolve();
function serve(port, chan) {
  const flag = new Int32Array(chan);
  port.onmessage = ({ data: [op, args] }) => {
    const run = async () => {
      let r;
      // read-ahead calls answer a count, so their errors are negative
      try { r = await (ahead[op] ? ahead[op](chan, ...args) : (wasi[op] || http[op])(...args)) } catch (e) { r = ahead[op] ? -errno(e) : errno(e) }
      Atomics.store(flag, 1, r | 0);
      Atomics.store(flag, 0, 1);
      Atomics.notify(flag, 0);
    };
    // file calls one at a time (descriptors and open files are shared); http doesn't wait behind them
    if (http[op]) run(); else queue = queue.then(run);
  };
}

/// The game files served with the page (made by web/build.sh) into storage's `/assets`, when they differ from the copy there.
async function syncAssets() {
  const get = async f => { const r = await fetch('assets/' + encodeURIComponent(f)); if (!r.ok) throw new Error(`the page has no assets/${f}: copy the assets folder from beside a desktop osmium into it, or build it with web/build.sh`); return new Uint8Array(await r.arrayBuffer()) };
  const source = await get('source.txt');
  const have = await readAll('/assets/source.txt').catch(() => null);
  const same = have && have.length === source.length && have.every((b, i) => b === source[i]);
  await opfs.dir(['assets'], true);
  // the crash window's picture (a build whose helper couldn't read it out has none: the window goes without)
  if (!same || !(await readAll('/assets/osu_crash.png').catch(() => null))) { const r = await fetch('assets/osu_crash.png'); if (r.ok) await writeAll('/assets/osu_crash.png', new Uint8Array(await r.arrayBuffer())) }
  if (same) return;
  const files = ['osu!gameplay.dll', 'osu!ui.dll', 'en.txt', 'version.txt'];
  for (const [i, f] of files.entries()) { self.postMessage({ type: 'progress', done: i, total: files.length }); await writeAll('/assets/' + f, await get(f)) }
  await writeAll('/assets/source.txt', source);
}
async function readAll(path) {
  const [fs, inner] = where(parts(path));
  const h = await fs.lookup(inner);
  if (!h) fail(E.NOENT);
  const f = await fs.open(inner, h);
  try { return await f.readBytes(0, f.size()) } finally { await release(f) }
}
async function writeAll(path, bytes) {
  const [fs, inner] = where(parts(path));
  const f = await fs.open(inner, await fs.lookup(inner) || await fs.create(inner, false));
  try { await f.truncate(0); await f.writeBytes(0, bytes) } finally { await release(f) }
}

async function clear(fs, ps) { for (const e of await fs.list(ps).catch(() => [])) await removeTree(fs, [...ps, e.name], e).catch(() => {}) }

self.onmessage = async ({ data: m }) => {
  if (m.type === 'init') {
    memory = m.memory;
    ctlF = new Float64Array(m.ctl);
    opfs = new HandleFs(await navigator.storage.getDirectory(), true, true);
    mount('/', opfs);
    for (const d of ['tmp', 'data', 'home']) await opfs.dir([d], true);
    await clear(opfs, ['tmp']);
    fds.get(3).fs = opfs; fds.get(3).inner = [];
    mirrored = new Set((await fetch('beatmaps/list.txt').then(r => r.ok ? r.text() : '', () => '')).split('\n').filter(Boolean).map(l => l.split('\t')[0]));
    try { await syncAssets() } catch (e) { self.postMessage({ type: 'ready', error: String(e.message || e) }); return }
    self.postMessage({ type: 'ready' });
  } else if (m.type === 'mount') {
    mount(INSTALL, new HandleFs(m.handle, true, false));
    self.postMessage({ type: 'mounted' });
  } else if (m.type === 'songs') {
    // the first-run beatmaps built into the page, into a Songs folder the game would otherwise fill with osu!direct downloads (stable
    // queues them while Songs has fewer than 6 entries); the game imports them at start like any .osz there
    const songs = parts(m.dir);
    await opfs.dir(songs, true);
    if ((await opfs.list(songs)).length < 6) {
      const list = (await fetch('beatmaps/list.txt').then(r => r.ok ? r.text() : '', () => '')).split('\n').filter(Boolean).map(l => l.split('\t'));
      for (const [i, [id, name]] of list.entries()) {
        self.postMessage({ type: 'progress', done: i, total: list.length });
        const r = await fetch(`beatmaps/${id}.osz`).catch(() => null);
        if (r && r.ok) await writeAll(join([...songs, name]), new Uint8Array(await r.arrayBuffer()));
      }
    }
    self.postMessage({ type: 'songs' });
  } else if (m.type === 'port') serve(m.port, m.chan);
  else if (m.type === 'drop') {
    // dropped files go into a folder of their own; the game is told its number once they are all there
    queue = queue.then(async () => {
      const dir = ['tmp', 'drop', String(m.n)];
      await opfs.dir(dir, true);
      for (const f of m.files) await writeAll(join([...dir, f.name]), new Uint8Array(await f.arrayBuffer())).catch(e => console.error('osmium drop:', e));
      self.postMessage({ type: 'dropped', n: m.n });
    });
  }
};
