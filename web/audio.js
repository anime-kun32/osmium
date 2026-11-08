// osmium's audio output: every running engine queues stereo frames in a ring of the module's shared memory (osm-audio's engine), and
// this worklet plays their sum, like the system mixer sums native osmium's streams. A ring's counters are [read, write, closed] frames.
'use strict';

class Output extends AudioWorkletProcessor {
  constructor() {
    super();
    this.rings = new Map();
    this.missed = 0; this.reported = currentTime;
    this.port.onmessage = ({ data: m }) => {
      if (m.memory) this.memory = m.memory;
      if (m.open) this.rings.set(m.open.id, m.open);
      if (m.close !== undefined) {
        const r = this.rings.get(m.close);
        this.rings.delete(m.close);
        if (r) { this.views(); Atomics.store(this.u32, (r.counters >> 2) + 2, 1) }
      }
    };
  }
  views() { if (!this.f32 || this.f32.buffer !== this.memory.buffer) { this.f32 = new Float32Array(this.memory.buffer); this.u32 = new Uint32Array(this.memory.buffer) } }
  process(_inputs, outputs) {
    const [l, r] = outputs[0];
    if (!this.memory || !this.rings.size) return true;
    this.views();
    const { f32, u32 } = this;
    for (const ring of this.rings.values()) {
      const c = ring.counters >> 2, base = ring.ring >> 2;
      const rd = Atomics.load(u32, c), wr = Atomics.load(u32, c + 1);
      // an underrun plays silence for the missing frames
      const k = Math.min(l.length, (wr - rd) >>> 0);
      if (wr) this.missed += l.length - k;
      for (let i = 0; i < k; i++) {
        const at = base + ((rd + i) >>> 0) % ring.frames * 2;
        l[i] += f32[at]; r[i] += f32[at + 1];
      }
      Atomics.store(u32, c, (rd + k) >>> 0);
    }
    // underruns are reported at most once a second, for the page's console
    if (this.missed && currentTime - this.reported >= 1) { this.port.postMessage({ underrun: this.missed }); this.missed = 0; this.reported = currentTime }
    return true;
  }
}

registerProcessor('osmium-output', Output);
