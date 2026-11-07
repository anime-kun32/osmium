// Test of thread.js's file read-ahead, in Node: two threads (two copies of thread.js's code) share one file's position, as the game does
// when a file is opened and probed on one thread and read on another (`Music::open`); a fake io.js answers the calls.
// Run: node web/test/readahead.test.js
const vm = require('vm'), fs = require('fs'), assert = require('assert');
const src = fs.readFileSync(require('path').join(__dirname, '..', 'thread.js'), 'utf8');
const memory = new WebAssembly.Memory({ initial: 64, maximum: 64, shared: true });
const ctl = new SharedArrayBuffer((512 + 4096 * 4 + 4096 * 2) * 8), ctlF = new Float64Array(ctl);
const file = new Uint8Array(1 << 20).map((_, i) => (i * 7 + (i >> 8)) & 255);
const FD = 7, slot = 512 + 4096 * 4 + (FD % 4096) * 2;
ctlF[slot] = FD; ctlF[slot + 1] = 0;
let rpcs = 0;
function thread(name) {
  const chan = new SharedArrayBuffer(16 + (256 << 10));
  const ctx = { self: { postMessage() {} }, console, MessageChannel, TextDecoder, TextEncoder, SharedArrayBuffer, WebAssembly, Atomics, performance, crypto: globalThis.crypto, BigInt, DataView, Uint8Array, Int32Array, Float64Array, Float32Array, Uint32Array, Math, Object, Number, String, Array, Map, Set, Promise, Error };
  vm.createContext(ctx);
  vm.runInContext(src + `\n;globalThis.__t = { readAhead: (...a) => wasi.fd_read(...a), seek: (...a) => wasi.fd_seek(...a), tell: (...a) => wasi.fd_tell(...a), set: v => { ({ memory, ctl, chan } = v); ctlI = new Int32Array(ctl); ctlF = new Float64Array(ctl) }, setRpc: f => { rpc = f } }`, ctx);
  const t = ctx.__t;
  t.set({ memory, ctl, chan });
  // the fake io.js: reads at the shared position, read-ahead into the channel
  t.setRpc((op, a) => {
    rpcs++;
    const u8 = new Uint8Array(memory.buffer), dv = new DataView(memory.buffer);
    if (op === 'fd_pread_ahead') { const [n, at, cap] = a; const b = file.subarray(at, Math.min(file.length, at + cap)); new Uint8Array(chan, 16, b.length).set(b); return b.length }
    if (op === 'fd_read') { const [n, iov, len, nread] = a; let pos = ctlF[slot + 1], tot = 0; for (let i = 0; i < len; i++) { const p = dv.getUint32(iov + i * 8, true), k = Math.min(dv.getUint32(iov + i * 8 + 4, true), file.length - pos); u8.set(file.subarray(pos, pos + k), p); pos += k; tot += k } ctlF[slot + 1] = pos; dv.setUint32(nread, tot, true); return 0 }
    if (op === 'fd_seek') { const [n, off, whence, out] = a; const p = file.length + Number(off); ctlF[slot + 1] = p; dv.setBigUint64(out, BigInt(p), true); return 0 }
    throw new Error('unexpected ' + op);
  });
  // read `n` bytes through one iovec at heap offset 4096
  const read = n => { const dv = new DataView(memory.buffer); dv.setUint32(64, 4096, true); dv.setUint32(68, n, true); assert.strictEqual(t.readAhead(FD, 64, 1, 72), 0); const got = dv.getUint32(72, true); return new Uint8Array(memory.buffer).slice(4096, 4096 + got) };
  const seek = (off, whence) => { assert.strictEqual(t.seek(FD, BigInt(off), whence, 80), 0); return Number(new DataView(memory.buffer).getBigUint64(80, true)) };
  return { read, seek };
}
const A = thread('A'), B = thread('B');
assert.deepStrictEqual(A.read(100), file.subarray(0, 100));
// the file carries on on another thread from where A left it (not where A's read-ahead ended)
assert.deepStrictEqual(B.read(1000), file.subarray(100, 1100));
assert.deepStrictEqual(A.read(10), file.subarray(1100, 1110), 'A sees B moved the position');
assert.strictEqual(A.seek(50, 0), 50);
assert.deepStrictEqual(A.read(20), file.subarray(50, 70));
assert.strictEqual(B.seek(-20, 1), 50);
assert.deepStrictEqual(B.read(5), file.subarray(50, 55));
// past the fetched window: fetched again at the new position
assert.strictEqual(A.seek(700000, 0), 700000);
assert.deepStrictEqual(A.read(300), file.subarray(700000, 700300));
// a big read goes to io.js and moves the shared position
assert.deepStrictEqual(B.read(200000), file.subarray(700300, 900300));
assert.deepStrictEqual(A.read(16), file.subarray(900300, 900316));
// from the end
assert.strictEqual(A.seek(-10, 2), file.length - 10);
assert.deepStrictEqual(A.read(100), file.subarray(file.length - 10));
assert.strictEqual(A.read(100).length, 0, 'end of file');
console.log('ok, calls to io.js:', rpcs);
process.exit(0); // thread.js's MessageChannel would keep Node running
