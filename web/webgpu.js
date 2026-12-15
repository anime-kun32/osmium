// The renderer's OpenGL ES 2.0 calls (the `gl` imports of crates/osm-render/src/web/gl.rs: the slice gpu.rs uses) on WebGPU. thread.js
// picks this over WebGL when the browser has WebGPU and JavaScript Promise Integration: presenting a frame and reading pixels back wait on
// the GPU, which a WebGPU page can only do by letting its event loop run (JSPI suspends the game meanwhile).
// Shaders are translated by glsl.js. Draws are recorded into one command encoder per frame; back-to-back draws with the same pipeline,
// bindings and uniforms over contiguous vertices become one. Render targets keep GL's row order (row 0 at the bottom, see glsl.js), the
// window's framebuffer is a texture of its own, copied flipped onto the canvas when the frame is presented.
'use strict';

(function (root) {
  const GL = {
    ARRAY_BUFFER: 0x8892, BLEND: 0x0BE2, CULL_FACE: 0x0B44, DEPTH_TEST: 0x0B71, SCISSOR_TEST: 0x0C11, COLOR_BUFFER_BIT: 0x4000, DEPTH_BUFFER_BIT: 0x0100,
    TEXTURE0: 0x84C0, TEXTURE_2D: 0x0DE1, TEXTURE_MIN_FILTER: 0x2801, TEXTURE_MAG_FILTER: 0x2800, TEXTURE_WRAP_S: 0x2802, TEXTURE_WRAP_T: 0x2803,
    NEAREST: 0x2600, LINEAR: 0x2601, NEAREST_MIPMAP_NEAREST: 0x2700, LINEAR_MIPMAP_NEAREST: 0x2701, NEAREST_MIPMAP_LINEAR: 0x2702, LINEAR_MIPMAP_LINEAR: 0x2703,
    REPEAT: 0x2901, CLAMP_TO_EDGE: 0x812F, MIRRORED_REPEAT: 0x8370, RGB: 0x1907, RGBA: 0x1908, LUMINANCE: 0x1909, ALPHA: 0x1906, UNSIGNED_BYTE: 0x1401, FLOAT: 0x1406,
    VERTEX_SHADER: 0x8B31, FRAGMENT_SHADER: 0x8B30, UNPACK_ALIGNMENT: 0x0CF5, PACK_ALIGNMENT: 0x0D05, MAX_TEXTURE_SIZE: 0x0D33,
    POINTS: 0, LINES: 1, LINE_STRIP: 3, TRIANGLES: 4, TRIANGLE_STRIP: 5,
  };
  const BLEND_FACTORS = { 0: 'zero', 1: 'one', 0x0300: 'src', 0x0301: 'one-minus-src', 0x0302: 'src-alpha', 0x0303: 'one-minus-src-alpha', 0x0304: 'dst-alpha',
    0x0305: 'one-minus-dst-alpha', 0x0306: 'dst', 0x0307: 'one-minus-dst', 0x0308: 'src-alpha-saturated' };
  const COMPARE = { 0x0200: 'never', 0x0201: 'less', 0x0202: 'equal', 0x0203: 'less-equal', 0x0204: 'greater', 0x0205: 'not-equal', 0x0206: 'greater-equal', 0x0207: 'always' };
  const TOPOLOGY = { [GL.POINTS]: 'point-list', [GL.LINES]: 'line-list', [GL.LINE_STRIP]: 'line-strip', [GL.TRIANGLES]: 'triangle-list', [GL.TRIANGLE_STRIP]: 'triangle-strip' };
  const align = (n, a) => Math.ceil(n / a) * a;

  // the window's framebuffer onto the canvas: GL rows (bottom first) to screen rows (top first)
  const BLIT = `@group(0) @binding(0) var src: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0); }
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
  let d = vec2<i32>(textureDimensions(src));
  return vec4<f32>(textureLoad(src, vec2<i32>(i32(p.x), d.y - 1 - i32(p.y)), 0).rgb, 1.0);
}`;
  // a clear inside the scissor box (GL clears respect it; a render pass's clear covers the whole target)
  const CLEAR = `struct C { colour: vec4<f32>, depth: f32 }
@group(0) @binding(0) var<uniform> c: C;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, c.depth, 1.0); }
@fragment fn fs() -> @location(0) vec4<f32> { return c.colour; }`;

  /// `mem`: { u8() (the module's memory now), str(ptr, len) }. Returns the `gl` imports (`read_pixels` async) and `present()`, which
  /// answers a promise to wait on when too many frames are queued on the GPU.
  function createWebGPU(device, canvas, mem) {
    const context = canvas.getContext('webgpu');
    if (!context) throw new Error('no webgpu canvas context');
    const canvasFormat = navigator.gpu.getPreferredCanvasFormat();
    context.configure({ device, format: canvasFormat, alphaMode: 'opaque', usage: GPUTextureUsage.RENDER_ATTACHMENT });
    const UALIGN = device.limits.minUniformBufferOffsetAlignment || 256;
    const TEX_USAGE = GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.COPY_SRC | GPUTextureUsage.RENDER_ATTACHMENT;
    let errors = 0;
    device.addEventListener('uncapturederror', e => { if (errors++ < 20) console.error('osmium webgpu:', e.error.message) });

    const objs = [null];
    const add = o => { objs.push(o); return objs.length - 1 };
    const obj = id => (id && objs[id]) || null;
    const st = { program: 0, abuf: 0, unit: 0, units: [], fb: 0, rb: 0, blend: false, bfunc: [1, 0, 1, 0], depthTest: false, depthFunc: 0x0201, scissorTest: false,
      scissor: [0, 0, 0, 0], viewport: [0, 0, canvas.width, canvas.height], clearColour: [0, 0, 0, 0], clearDepth: 1, unpackAlign: 4, attribs: [] };

    // ---- textures: GL's texture objects with a GPU texture behind them once they have a size
    const back = { kind: 'texture', tex: null, w: 0, h: 0, fmt: 'rgba8unorm', gen: 0, min: GL.NEAREST, mag: GL.NEAREST, wrapS: GL.CLAMP_TO_EDGE, wrapT: GL.CLAMP_TO_EDGE };
    let destroyLater = [];
    const usedTextures = new Set(); // GPU textures the unsubmitted commands use
    function release(tex) { if (!tex) return; if (usedTextures.has(tex)) destroyLater.push(tex); else tex.destroy() }
    function allocate(t, w, h, fmt) {
      w = Math.max(1, w); h = Math.max(1, h);
      if (t.tex && t.w === w && t.h === h && t.fmt === fmt) return;
      release(t.tex);
      t.tex = device.createTexture({ size: [w, h], format: fmt, usage: TEX_USAGE });
      Object.assign(t, { w, h, fmt }); t.gen++;
    }
    const black = { kind: 'texture', tex: null, gen: 0, min: GL.NEAREST, mag: GL.NEAREST, wrapS: GL.CLAMP_TO_EDGE, wrapT: GL.CLAMP_TO_EDGE };
    allocate(black, 1, 1, 'rgba8unorm');
    device.queue.writeTexture({ texture: black.tex }, new Uint8Array([0, 0, 0, 255]), { bytesPerRow: 4 }, [1, 1]);
    const samplers = new Map();
    function sampler(t) {
      const filter = f => (f === GL.LINEAR || f === GL.LINEAR_MIPMAP_NEAREST || f === GL.LINEAR_MIPMAP_LINEAR) ? 'linear' : 'nearest';
      const wrap = w => w === GL.CLAMP_TO_EDGE ? 'clamp-to-edge' : w === GL.MIRRORED_REPEAT ? 'mirror-repeat' : 'repeat';
      const key = `${filter(t.min)}|${filter(t.mag)}|${wrap(t.wrapS)}|${wrap(t.wrapT)}`;
      let s = samplers.get(key);
      if (!s) { s = device.createSampler({ minFilter: filter(t.min), magFilter: filter(t.mag), addressModeU: wrap(t.wrapS), addressModeV: wrap(t.wrapT) }); samplers.set(key, s) }
      return s;
    }
    /// GL pixel rows (UNPACK_ALIGNMENT-padded) into what the texture format takes, with its row pitch
    function pixels(src, w, h, format) {
      const inBpp = format === GL.RGBA ? 4 : format === GL.RGB ? 3 : 1;
      const pitch = align(w * inBpp, st.unpackAlign);
      if (format === GL.RGB) {
        const out = new Uint8Array(w * h * 4);
        for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const i = y * pitch + x * 3, o = (y * w + x) * 4; out[o] = src[i]; out[o + 1] = src[i + 1]; out[o + 2] = src[i + 2]; out[o + 3] = 255 }
        return { data: out, bytesPerRow: w * 4 };
      }
      return { data: src.slice(0, pitch * (h - 1) + w * inBpp), bytesPerRow: pitch };
    }
    function upload(t, x, y, w, h, format, src) {
      if (!src || w <= 0 || h <= 0) return;
      // GL order: draws already recorded with this texture see its old content
      if (usedTextures.has(t.tex)) submit();
      const { data, bytesPerRow } = pixels(src, w, h, format);
      device.queue.writeTexture({ texture: t.tex, origin: { x, y } }, data, { bytesPerRow, rowsPerImage: h }, { width: w, height: h });
    }
    const boundTexture = () => obj(st.units[st.unit]);

    // ---- frame recording
    let encoder = null, pass = null, passTarget = null, pendingClear = null, pendingDraw = null;
    let vcap = 16 << 20, vbuf = device.createBuffer({ size: vcap, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST });
    let vdata = new Uint8Array(1 << 20), vlen = 0;
    const ucap = 4 << 20, ubuf = device.createBuffer({ size: ucap, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
    let udata = new Uint8Array(1 << 16), ulen = 0, frame = 0;

    function target(fb) {
      if (!fb) {
        allocate(back, canvas.width, canvas.height, 'rgba8unorm');
        return { colour: back, depth: null, key: `back|${back.gen}` };
      }
      const f = obj(fb);
      const colour = obj(f && f.colour), depth = obj(f && f.depth);
      if (!colour || !colour.tex) return null;
      return { colour, depth: depth && depth.tex ? depth : null, key: `${fb}|${colour.gen}|${depth ? depth.gen : 0}` };
    }
    function beginPass() {
      if (pass) return true;
      const t = target(st.fb);
      if (!t) return false;
      encoder ??= device.createCommandEncoder();
      const c = pendingClear || {};
      const desc = { colorAttachments: [{ view: t.colour.tex.createView(), loadOp: c.colour ? 'clear' : 'load', storeOp: 'store', clearValue: c.colour || [0, 0, 0, 0] }] };
      if (t.depth) desc.depthStencilAttachment = { view: t.depth.tex.createView(), depthLoadOp: c.depth !== undefined ? 'clear' : 'load', depthStoreOp: 'store', depthClearValue: c.depth ?? 1 };
      pass = encoder.beginRenderPass(desc);
      passTarget = t;
      pendingClear = null;
      usedTextures.add(t.colour.tex);
      if (t.depth) usedTextures.add(t.depth.tex);
      return true;
    }
    function recordDraw() {
      const d = pendingDraw;
      if (!d) return;
      pendingDraw = null;
      pass.setPipeline(d.pipeline);
      pass.setBindGroup(0, d.bindGroup, d.uoff === null ? [] : [d.uoff]);
      pass.setVertexBuffer(0, vbuf, d.voff, d.vend - d.voff);
      pass.setViewport(...d.vp, 0, 1);
      pass.setScissorRect(...d.sc);
      pass.draw(d.count);
    }
    function endPass() {
      recordDraw();
      // a clear with nothing drawn after it still happens
      if (!pass && pendingClear) beginPass();
      if (pass) { pass.end(); pass = null; passTarget = null }
    }
    function submit() {
      endPass();
      if (!encoder) return;
      if (vlen) device.queue.writeBuffer(vbuf, 0, vdata, 0, align(vlen, 4));
      if (ulen) device.queue.writeBuffer(ubuf, 0, udata, 0, align(ulen, 4));
      device.queue.submit([encoder.finish()]);
      encoder = null; vlen = 0; ulen = 0; frame++;
      usedTextures.clear();
      for (const t of destroyLater) t.destroy();
      destroyLater = [];
    }
    /// room in this frame's vertex and uniform buffers, else the frame so far is submitted first (before anything of this draw is put)
    function reserve(vbytes, ubytes) {
      if (align(vlen, 4) + vbytes <= vcap && align(ulen, UALIGN) + ubytes <= ucap) return;
      submit();
      if (vbytes > vcap) { vbuf.destroy(); vcap = 1 << Math.ceil(Math.log2(vbytes)); vbuf = device.createBuffer({ size: vcap, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }) }
      beginPass();
    }
    function putVertices(bytes) {
      const n = bytes.length;
      vlen = align(vlen, 4);
      if (vlen + n > vdata.length) { const d = new Uint8Array(Math.max(vdata.length * 2, vlen + n)); d.set(vdata.subarray(0, vlen)); vdata = d }
      vdata.set(bytes, vlen);
      const off = vlen;
      vlen += n;
      return off;
    }
    function putUniforms(bytes) {
      ulen = align(ulen, UALIGN);
      if (ulen + bytes.length > udata.length) { const d = new Uint8Array(Math.max(udata.length * 2, ulen + bytes.length)); d.set(udata.subarray(0, ulen)); udata = d }
      udata.set(bytes, ulen);
      const off = ulen;
      ulen += bytes.length;
      return off;
    }
    const clampRect = (r, t) => {
      const x0 = Math.min(Math.max(r[0], 0), t.colour.w), y0 = Math.min(Math.max(r[1], 0), t.colour.h);
      const x1 = Math.min(Math.max(r[0] + r[2], 0), t.colour.w), y1 = Math.min(Math.max(r[1] + r[3], 0), t.colour.h);
      return [x0, y0, Math.max(0, x1 - x0), Math.max(0, y1 - y0)];
    };

    // ---- programs: linked = translated to one WGSL module; uniforms live in a per-program block copied into the frame's uniform buffer
    const pipelines = new Map();
    function link(p) {
      const vs = p.shaders.map(obj).find(s => s.type === GL.VERTEX_SHADER), fs = p.shaders.map(obj).find(s => s.type === GL.FRAGMENT_SHADER);
      try {
        const r = root.glslToWgsl(vs.source, fs.source, p.attribLocs);
        p.linked = r;
        p.module = device.createShaderModule({ code: r.code });
        const entries = [];
        if (r.uniforms.size) entries.push({ binding: 0, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: 'uniform', hasDynamicOffset: true, minBindingSize: r.uniformSize } });
        r.samplers.forEach((_, i) => entries.push({ binding: 1 + i * 2, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, texture: { sampleType: 'float' } },
          { binding: 2 + i * 2, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, sampler: { type: 'filtering' } }));
        p.bgl = device.createBindGroupLayout({ entries });
        p.layout = device.createPipelineLayout({ bindGroupLayouts: [p.bgl] });
        p.ublock = new ArrayBuffer(r.uniformSize);
        p.uf32 = new Float32Array(p.ublock); p.ui32 = new Int32Array(p.ublock); p.uu32 = new Uint32Array(p.ublock);
        p.uoff = null; p.uframe = -1;
        p.units = new Map(r.samplers.map(s => [s, 0]));
        p.groups = new Map();
        p.ok = true; p.log = '';
      } catch (e) { p.ok = false; p.log = String(e.message || e); p.linked = null }
    }
    function pipeline(p, t, layoutKey, buffers, topology) {
      const blend = st.blend ? st.bfunc.join(',') : '-';
      const depth = t.depth ? (st.depthTest ? st.depthFunc : 'off') : '-';
      const key = `${p.id}|${blend}|${depth}|${layoutKey}|${topology}`;
      let pl = pipelines.get(key);
      if (pl) return pl;
      const factor = f => BLEND_FACTORS[f] || 'one';
      const target = { format: 'rgba8unorm', writeMask: GPUColorWrite.ALL };
      if (st.blend) target.blend = { color: { srcFactor: factor(st.bfunc[0]), dstFactor: factor(st.bfunc[1]), operation: 'add' }, alpha: { srcFactor: factor(st.bfunc[2]), dstFactor: factor(st.bfunc[3]), operation: 'add' } };
      const desc = { layout: p.layout, vertex: { module: p.module, entryPoint: 'vs', buffers }, fragment: { module: p.module, entryPoint: 'fs', targets: [target] },
        primitive: { topology, cullMode: 'none' } };
      // GL writes depth only while testing it
      if (t.depth) desc.depthStencil = { format: 'depth16unorm', depthWriteEnabled: st.depthTest, depthCompare: st.depthTest ? COMPARE[st.depthFunc] : 'always' };
      pl = device.createRenderPipeline(desc);
      pipelines.set(key, pl);
      return pl;
    }
    function bindGroup(p) {
      const texes = p.linked.samplers.map(s => { const t = obj(st.units[p.units.get(s)]); return t && t.tex ? t : black });
      const key = texes.map(t => `${t.id || 0}:${t.gen}:${t.min}:${t.mag}:${t.wrapS}:${t.wrapT}`).join(';');
      let g = p.groups.get(key);
      if (!g) {
        if (p.groups.size > 256) p.groups.clear();
        const entries = [];
        if (p.linked.uniforms.size) entries.push({ binding: 0, resource: { buffer: ubuf, size: p.linked.uniformSize } });
        texes.forEach((t, i) => entries.push({ binding: 1 + i * 2, resource: t.tex.createView() }, { binding: 2 + i * 2, resource: sampler(t) }));
        g = device.createBindGroup({ layout: p.bgl, entries });
        p.groups.set(key, g);
      }
      for (const t of texes) usedTextures.add(t.tex);
      return g;
    }

    function draw(mode, first, count) {
      const p = obj(st.program);
      if (!p || !p.ok || count <= 0) return;
      const topology = TOPOLOGY[mode];
      if (!topology) { if (errors++ < 20) console.error('osmium webgpu: unsupported primitive', mode); return }
      // the vertex layout: every attribute the shader reads, all from one buffer with one stride (what the renderer does)
      let buf = null, stride = 0;
      const attrs = [];
      for (const [, a] of p.linked.attributes) {
        const s = st.attribs[a.location];
        if (!s || !s.enabled) { if (errors++ < 20) console.error('osmium webgpu: attribute', a.location, 'not enabled'); return }
        const size = s.size, norm = s.norm;
        const format = s.type === GL.FLOAT ? (size === 1 ? 'float32' : `float32x${size}`) : s.type === GL.UNSIGNED_BYTE && norm && size === 4 ? 'unorm8x4' : null;
        if (!format) { if (errors++ < 20) console.error('osmium webgpu: attribute format', s.type, size); return }
        const sStride = s.stride || size * (s.type === GL.FLOAT ? 4 : 1);
        if (buf !== null && (s.buffer !== buf || sStride !== stride)) { if (errors++ < 20) console.error('osmium webgpu: attributes from several buffers'); return }
        buf = s.buffer; stride = sStride;
        attrs.push({ shaderLocation: a.location, offset: s.offset, format });
      }
      const data = obj(buf) && obj(buf).data;
      if (!data || (first + count) * stride > data.length) return;
      if (!beginPass()) return;
      const t = passTarget;
      const layoutKey = `${stride}:${attrs.map(a => `${a.shaderLocation}@${a.offset}${a.format}`).join(',')}`;
      const pl = pipeline(p, t, layoutKey, [{ arrayStride: stride, attributes: attrs }], topology);
      const vbytes = count * stride;
      reserve(vbytes, p.linked.uniformSize);
      // uniforms: the program's block as of this draw (copied again only after a change, or into a new frame)
      if (p.linked.uniforms.size && (p.udirty || p.uframe !== frame)) {
        p.uoff = putUniforms(new Uint8Array(p.ublock));
        p.uframe = frame; p.udirty = false;
      }
      const g = bindGroup(p);
      const voff = putVertices(data.subarray(first * stride, first * stride + vbytes));
      const vp = clampRect(st.viewport, t), sc = st.scissorTest ? clampRect(st.scissor, t) : [0, 0, t.colour.w, t.colour.h];
      const uoff = p.linked.uniforms.size ? p.uoff : null;
      const d = pendingDraw;
      const list = topology.endsWith('-list');
      if (d && list && d.pipeline === pl && d.bindGroup === g && d.uoff === uoff && d.vend === voff && d.vp.join() === vp.join() && d.sc.join() === sc.join()) { d.count += count; d.vend = voff + count * stride; return }
      recordDraw();
      pendingDraw = { pipeline: pl, bindGroup: g, uoff, voff, vend: voff + count * stride, count, vp, sc };
    }

    // scissored clears are drawn
    const clearModule = device.createShaderModule({ code: CLEAR });
    const clearBgl = device.createBindGroupLayout({ entries: [{ binding: 0, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: 'uniform', hasDynamicOffset: true, minBindingSize: 32 } }] });
    const clearLayout = device.createPipelineLayout({ bindGroupLayouts: [clearBgl] });
    let clearGroup = null;
    function clearQuad(colour, depth) {
      if (!beginPass()) return;
      const t = passTarget;
      const key = `clear|${colour}|${depth && !!t.depth}|${!!t.depth}`;
      let pl = pipelines.get(key);
      if (!pl) {
        const desc = { layout: clearLayout, vertex: { module: clearModule, entryPoint: 'vs' }, fragment: { module: clearModule, entryPoint: 'fs', targets: [{ format: 'rgba8unorm', writeMask: colour ? GPUColorWrite.ALL : 0 }] }, primitive: { topology: 'triangle-list' } };
        if (t.depth) desc.depthStencil = { format: 'depth16unorm', depthWriteEnabled: depth, depthCompare: 'always' };
        pl = device.createRenderPipeline(desc);
        pipelines.set(key, pl);
      }
      clearGroup ??= device.createBindGroup({ layout: clearBgl, entries: [{ binding: 0, resource: { buffer: ubuf, size: 32 } }] });
      recordDraw();
      reserve(0, 32);
      const u = new Float32Array([...st.clearColour, st.clearDepth, 0, 0, 0]);
      const off = putUniforms(new Uint8Array(u.buffer));
      const sc = clampRect(st.scissor, t);
      pass.setPipeline(pl);
      pass.setBindGroup(0, clearGroup, [off]);
      pass.setViewport(0, 0, t.colour.w, t.colour.h, 0, 1);
      pass.setScissorRect(...sc);
      pass.draw(3);
    }

    // presenting: the window's framebuffer onto the canvas
    const blitModule = device.createShaderModule({ code: BLIT });
    const blitPipeline = device.createRenderPipeline({ layout: 'auto', vertex: { module: blitModule, entryPoint: 'vs' }, fragment: { module: blitModule, entryPoint: 'fs', targets: [{ format: canvasFormat }] }, primitive: { topology: 'triangle-list' } });
    function present() {
      endPass();
      allocate(back, canvas.width, canvas.height, 'rgba8unorm');
      encoder ??= device.createCommandEncoder();
      const p = encoder.beginRenderPass({ colorAttachments: [{ view: context.getCurrentTexture().createView(), loadOp: 'clear', storeOp: 'store', clearValue: [0, 0, 0, 1] }] });
      p.setPipeline(blitPipeline);
      p.setBindGroup(0, device.createBindGroup({ layout: blitPipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: back.tex.createView() }] }));
      p.draw(3);
      p.end();
      usedTextures.add(back.tex);
      submit();
      // at most two frames queued on the GPU (WebGPU has no backpressure of its own: the game can present far faster than the GPU draws)
      inflight.push(device.queue.onSubmittedWorkDone());
      return inflight.length > 2 ? inflight.shift() : null;
    }
    const inflight = [];

    async function readPixels(x, y, w, h, format, type, ptr, len) {
      const t = target(st.fb);
      if (!t || w <= 0 || h <= 0) return;
      endPass();
      const rect = clampRect([x, y, w, h], t);
      const pitch = align(rect[2] * 4, 256);
      const buf = device.createBuffer({ size: Math.max(4, pitch * rect[3]), usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
      encoder ??= device.createCommandEncoder();
      if (rect[2] && rect[3]) encoder.copyTextureToBuffer({ texture: t.colour.tex, origin: { x: rect[0], y: rect[1] } }, { buffer: buf, bytesPerRow: pitch, rowsPerImage: rect[3] }, [rect[2], rect[3]]);
      submit();
      await buf.mapAsync(GPUMapMode.READ);
      const src = new Uint8Array(buf.getMappedRange());
      const u8 = mem.u8();
      // rows bottom first (GL's order, which the targets keep); RGBA bytes, or RGB
      const bpp = format === GL.RGB ? 3 : 4, pack = align(w * bpp, 4);
      for (let r = 0; r < rect[3]; r++) for (let c = 0; c < rect[2]; c++) {
        const i = r * pitch + c * 4, o = ptr + (r + rect[1] - y) * pack + (c + rect[0] - x) * bpp;
        if (o + bpp > ptr + len) continue;
        u8[o] = src[i]; u8[o + 1] = src[i + 1]; u8[o + 2] = src[i + 2];
        if (bpp === 4) u8[o + 3] = t.colour.fmt === 'r8unorm' ? 255 : src[i + 3];
        if (t.colour.fmt === 'r8unorm') { u8[o + 1] = src[i]; u8[o + 2] = src[i] }
      }
      buf.unmap(); buf.destroy();
    }

    const KINDS = ['program', 'shader', 'texture', 'buffer', 'framebuffer', 'renderbuffer'];
    const bytes = (p, n) => p ? mem.u8().subarray(p, p + n) : null;
    const uloc = (id, f) => { const l = obj(id); if (l && l.prog.ok) { f(l, l.prog); l.prog.udirty = true } };
    const imports = {
      create(kind, arg) {
        const o = { kind: KINDS[kind] };
        if (o.kind === 'shader') { o.type = arg; o.source = '' }
        if (o.kind === 'program') { o.shaders = []; o.attribLocs = new Map(); o.ok = false; o.log = '' }
        if (o.kind === 'texture') Object.assign(o, { tex: null, w: 0, h: 0, fmt: 'rgba8unorm', gen: 0, min: GL.NEAREST_MIPMAP_LINEAR, mag: GL.LINEAR, wrapS: GL.REPEAT, wrapT: GL.REPEAT });
        if (o.kind === 'buffer') o.data = null;
        if (o.kind === 'framebuffer') { o.colour = 0; o.depth = 0 }
        if (o.kind === 'renderbuffer') Object.assign(o, { tex: null, w: 0, h: 0, fmt: 'depth16unorm', gen: 0 });
        const id = add(o);
        o.id = id;
        return id;
      },
      delete(kind, id) {
        const o = objs[id];
        if (!o) return;
        if (o.kind === 'texture' || o.kind === 'renderbuffer') release(o.tex);
        objs[id] = null;
      },
      bind_framebuffer(t, id) { if (id !== st.fb) { endPass(); st.fb = id } },
      bind_texture(t, id) { st.units[st.unit] = id },
      bind_buffer(t, id) { if (t === GL.ARRAY_BUFFER) st.abuf = id },
      bind_renderbuffer(t, id) { st.rb = id },
      use_program(id) { st.program = id },
      enable(c) { if (c === GL.BLEND) st.blend = true; else if (c === GL.DEPTH_TEST) st.depthTest = true; else if (c === GL.SCISSOR_TEST) st.scissorTest = true },
      disable(c) { if (c === GL.BLEND) st.blend = false; else if (c === GL.DEPTH_TEST) st.depthTest = false; else if (c === GL.SCISSOR_TEST) st.scissorTest = false },
      get_uniform_location(pid, p, n) {
        const prog = obj(pid), name = mem.str(p, n).replace(/\[0\]$/, '');
        if (!prog || !prog.ok) return 0;
        if (prog.units.has(name)) return add({ kind: 'uloc', prog, sampler: name });
        const u = prog.linked.uniforms.get(name);
        return u ? add({ kind: 'uloc', prog, u }) : 0;
      },
      draw_arrays: draw,
      viewport(x, y, w, h) { st.viewport = [x, y, w, h] },
      scissor(x, y, w, h) { st.scissor = [x, y, w, h] },
      uniform_1_i32(id, x) { uloc(id, (l, p) => { if (l.sampler) p.units.set(l.sampler, x); else if (l.u.type === 'bool') p.uu32[l.u.offset >> 2] = x ? 1 : 0; else if (l.u.type === 'int') p.ui32[l.u.offset >> 2] = x; else p.uf32[l.u.offset >> 2] = x }) },
      uniform_1_f32(id, x) { uloc(id, (l, p) => { if (l.u) { if (l.u.type === 'bool') p.uu32[l.u.offset >> 2] = x ? 1 : 0; else p.uf32[l.u.offset >> 2] = x } }) },
      uniform_2_f32(id, x, y) { uloc(id, (l, p) => { if (l.u) p.uf32.set([x, y], l.u.offset >> 2) }) },
      uniform_3_f32(id, x, y, z) { uloc(id, (l, p) => { if (l.u) p.uf32.set([x, y, z], l.u.offset >> 2) }) },
      uniform_4_f32(id, x, y, z, w) { uloc(id, (l, p) => { if (l.u) p.uf32.set([x, y, z, w], l.u.offset >> 2) }) },
      uniform_matrix_4_f32(id, transpose, ptr, n) {
        uloc(id, (l, p) => {
          if (!l.u) return;
          const m = new Float32Array(mem.u8().buffer, ptr, Math.min(n, 16)).slice();
          if (transpose) for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) p.uf32[(l.u.offset >> 2) + c * 4 + r] = m[r * 4 + c];
          else p.uf32.set(m, l.u.offset >> 2);
        });
      },
      tex_parameter_i32(_target, k, v) {
        const t = boundTexture();
        if (!t) return;
        if (k === GL.TEXTURE_MIN_FILTER) t.min = v; else if (k === GL.TEXTURE_MAG_FILTER) t.mag = v; else if (k === GL.TEXTURE_WRAP_S) t.wrapS = v; else if (k === GL.TEXTURE_WRAP_T) t.wrapT = v;
      },
      tex_image_2d(_target, level, internal, w, h, border, format, type, p, n) {
        const t = boundTexture();
        if (!t || level > 0) return;
        // a texture recorded commands still use keeps its old content for them: they run first
        if (t.tex && usedTextures.has(t.tex)) submit();
        allocate(t, w, h, format === GL.LUMINANCE || format === GL.ALPHA ? 'r8unorm' : 'rgba8unorm');
        upload(t, 0, 0, w, h, format, bytes(p, n));
      },
      tex_sub_image_2d(_target, level, x, y, w, h, format, type, p, n) { const t = boundTexture(); if (t && t.tex && level === 0) upload(t, x, y, w, h, format, bytes(p, n)) },
      copy_tex_sub_image_2d(_target, level, xoff, yoff, x, y, w, h) {
        const dst = boundTexture(), src = target(st.fb);
        if (!dst || !dst.tex || !src || src.colour.fmt !== dst.fmt) return;
        endPass();
        const r = clampRect([x, y, w, h], src);
        const cw = Math.min(r[2], dst.w - xoff - (r[0] - x)), ch = Math.min(r[3], dst.h - yoff - (r[1] - y));
        if (cw <= 0 || ch <= 0) return;
        encoder ??= device.createCommandEncoder();
        encoder.copyTextureToTexture({ texture: src.colour.tex, origin: { x: r[0], y: r[1] } }, { texture: dst.tex, origin: { x: xoff + r[0] - x, y: yoff + r[1] - y } }, [cw, ch]);
        usedTextures.add(src.colour.tex); usedTextures.add(dst.tex);
      },
      framebuffer_texture_2d(t, attachment, tt, id) { const f = obj(st.fb); if (f) { endPass(); f.colour = id } },
      framebuffer_renderbuffer(t, attachment, rt, id) { const f = obj(st.fb); if (f) { endPass(); f.depth = id } },
      renderbuffer_storage(t, fmt, w, h) {
        const rb = obj(st.rb);
        if (!rb) return;
        if (rb.tex && usedTextures.has(rb.tex)) submit();
        release(rb.tex);
        rb.tex = device.createTexture({ size: [Math.max(1, w), Math.max(1, h)], format: 'depth16unorm', usage: GPUTextureUsage.RENDER_ATTACHMENT });
        Object.assign(rb, { w, h }); rb.gen++;
      },
      clear_color(r, g, b, a) { st.clearColour = [r, g, b, a] },
      clear_depth(d) { st.clearDepth = d },
      clear(mask) {
        const t = target(st.fb);
        if (!t) return;
        const colour = !!(mask & GL.COLOR_BUFFER_BIT), depth = !!(mask & GL.DEPTH_BUFFER_BIT) && !!t.depth;
        if (!colour && !depth) return;
        const sc = st.scissorTest ? clampRect(st.scissor, t) : null;
        if (sc && !(sc[0] === 0 && sc[1] === 0 && sc[2] === t.colour.w && sc[3] === t.colour.h)) return clearQuad(colour, depth);
        // the whole target: the next pass starts cleared
        endPass();
        pendingClear = { colour: colour ? [...st.clearColour] : undefined, depth: depth ? st.clearDepth : undefined };
      },
      depth_func(f) { st.depthFunc = f },
      active_texture(u) { st.unit = u - GL.TEXTURE0 },
      pixel_store_i32(k, v) { if (k === GL.UNPACK_ALIGNMENT) st.unpackAlign = v },
      // WebGPU reports its errors asynchronously (logged by the uncapturederror handler above)
      get_error() { return 0 },
      blend_func_separate(a, b, c, d) { st.bfunc = [a, b, c, d] },
      buffer_data(t, p, n) {
        if (t !== GL.ARRAY_BUFFER) return;
        const b = obj(st.abuf);
        if (!b) return;
        // draws copy what they use, so the buffer can be rewritten at once
        if (!b.data || b.data.buffer.byteLength < n) b.data = new Uint8Array(Math.max(n, 4096)).subarray(0, n); else b.data = new Uint8Array(b.data.buffer, 0, n);
        b.data.set(mem.u8().subarray(p, p + n));
      },
      enable_vertex_attrib_array(i) { st.attribs[i] = { ...(st.attribs[i] || {}), enabled: true } },
      vertex_attrib_pointer(i, size, type, norm, stride, offset) { st.attribs[i] = { ...(st.attribs[i] || {}), size, type, norm: !!norm, stride, offset, buffer: st.abuf } },
      shader_source(s, p, n) { const o = obj(s); if (o) o.source = mem.str(p, n) },
      compile_shader() {},
      shader_status() { return 1 },
      program_status(p) { const o = obj(p); return o && o.ok ? 1 : 0 },
      info_log(kind, id, p, cap) { const o = obj(id); const b = new TextEncoder().encode(o && o.log || ''); mem.u8().set(b.subarray(0, cap), p); return b.length },
      attach_shader(p, s) { const o = obj(p); if (o) o.shaders.push(s) },
      bind_attrib_location(p, i, s, n) { const o = obj(p); if (o) o.attribLocs.set(mem.str(s, n), i) },
      link_program(p) { const o = obj(p); if (o) link(o) },
      read_pixels: readPixels,
      get_parameter_i32(k) { return k === GL.MAX_TEXTURE_SIZE ? device.limits.maxTextureDimension2D : 0 },
      flush() {}, finish() { submit() },
    };
    return { imports, present };
  }

  const api = { createWebGPU };
  if (typeof module !== 'undefined' && module.exports) module.exports = api; else Object.assign(root, api);
})(typeof self !== 'undefined' ? self : globalThis);
