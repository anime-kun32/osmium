// Tests for the WebGPU renderer (web/webgpu.js) and its shader translator (web/glsl.js), in Node, without a GPU: a fake device checks the
// WebGPU rules the renderer could break while the renderer replays the GL call sequences of crates/osm-render/src/gpu.rs (sprites,
// slider bodies, bloom, video, letterboxing, read-back, resizing, overflowing the frame's buffers).
// Run: node web/test/webgpu.test.js   (with NAGA=<path to naga> the translated shaders are also validated by naga)
const assert = require('assert');
const dir = require('path').join(__dirname, '..');
const fail = m => { throw new Error('WEBGPU VALIDATION: ' + m) };
global.GPUTextureUsage = { COPY_SRC: 1, COPY_DST: 2, TEXTURE_BINDING: 4, STORAGE_BINDING: 8, RENDER_ATTACHMENT: 16 };
global.GPUBufferUsage = { MAP_READ: 1, MAP_WRITE: 2, COPY_SRC: 4, COPY_DST: 8, INDEX: 16, VERTEX: 32, UNIFORM: 64 };
global.GPUShaderStage = { VERTEX: 1, FRAGMENT: 2, COMPUTE: 4 };
global.GPUColorWrite = { ALL: 15 };
global.GPUMapMode = { READ: 1 };
Object.defineProperty(globalThis, 'navigator', { value: { gpu: { getPreferredCanvasFormat: () => 'bgra8unorm' } }, configurable: true });
const log = [];
let draws = 0, passes = 0, submits = 0, writeTex = 0;
class Tex {
  constructor(d) { this.d = d; this.w = d.size[0]; this.h = d.size[1]; this.format = d.format; this.usage = d.usage; this.dead = false }
  createView() { if (this.dead) fail('view of destroyed texture'); return { tex: this } }
  destroy() { this.dead = true }
}
class Buf {
  constructor(d) { this.size = d.size; this.usage = d.usage; this.dead = false; this.data = new Uint8Array(d.size) }
  destroy() { this.dead = true }
  async mapAsync() { if (!(this.usage & 1)) fail('map without MAP_READ') }
  getMappedRange() { return this.data.buffer }
  unmap() {}
}
const queue = {
  writeTexture(dst, data, layout, size) {
    writeTex++;
    const [w, h] = Array.isArray(size) ? size : [size.width, size.height];
    const t = dst.texture, o = dst.origin || { x: 0, y: 0 };
    if (t.dead) fail('writeTexture to destroyed');
    if (o.x + w > t.w || o.y + h > t.h) fail(`writeTexture out of bounds ${o.x}+${w}x${o.y}+${h} in ${t.w}x${t.h}`);
    const bpp = t.format === 'r8unorm' ? 1 : 4;
    if (layout.bytesPerRow < w * bpp) fail('bytesPerRow too small');
    if (data.length < layout.bytesPerRow * (h - 1) + w * bpp) fail(`writeTexture data too short ${data.length}`);
    if (data.buffer instanceof SharedArrayBuffer) fail('shared data');
  },
  writeBuffer(b, off, data, doff, size) {
    if (b.dead) fail('writeBuffer destroyed');
    if (off % 4 || size % 4) fail('writeBuffer alignment');
    if (off + size > b.size) fail(`writeBuffer overflow ${off}+${size} > ${b.size}`);
    if ((doff || 0) + size > data.length) fail('writeBuffer source short');
  },
  onSubmittedWorkDone: () => Promise.resolve(),
  submit(cbs) { submits++; for (const cb of cbs) { if (cb.used) fail('command buffer submitted twice'); cb.used = true; for (const t of cb.textures) if (t.dead) fail('submit uses destroyed texture'); for (const b of cb.buffers) if (b.dead) fail('submit uses destroyed buffer') } },
};
class Pass {
  constructor(enc, desc) {
    this.enc = enc; this.desc = desc; passes++;
    const c = desc.colorAttachments[0].view.tex;
    this.colour = c; this.depth = desc.depthStencilAttachment ? desc.depthStencilAttachment.view.tex : null;
    if (!(c.usage & 16)) fail('colour attachment without RENDER_ATTACHMENT');
    if (this.depth && (this.depth.w !== c.w || this.depth.h !== c.h)) fail('depth size != colour size');
    enc.textures.add(c); if (this.depth) enc.textures.add(this.depth);
    this.ended = false; this.pipeline = null; this.groups = []; this.vb = null;
  }
  chk() { if (this.ended) fail('pass used after end') }
  setPipeline(p) { this.chk(); this.pipeline = p;
    if (p.d.fragment.targets[0].format !== this.colour.format) fail(`pipeline format ${p.d.fragment.targets[0].format} vs target ${this.colour.format}`);
    if (!!p.d.depthStencil !== !!this.depth) fail('pipeline depth vs pass depth') }
  setBindGroup(i, g, offs = []) { this.chk(); this.groups[i] = g;
    const dyn = g.d.layout.d === 'auto' ? [] : g.d.layout.d.entries.filter(e => e.buffer && e.buffer.hasDynamicOffset);
    if (offs.length !== dyn.length) fail(`dynamic offsets ${offs.length} vs ${dyn.length}`);
    offs.forEach((o, k) => { if (o % 256) fail('dynamic offset alignment'); const e = g.d.entries.find(x => x.binding === dyn[k].binding); if (o + e.resource.size > e.resource.buffer.size) fail('dynamic offset overflow') });
    for (const e of g.d.entries) if (e.resource.tex) { if (e.resource.tex === this.colour) fail('sampling the render target'); this.enc.textures.add(e.resource.tex) } }
  setVertexBuffer(s, b, off, size) { this.chk(); if (off % 4) fail('vertex offset alignment'); if (off + size > b.size) fail('vertex range'); this.vb = b; this.enc.buffers.add(b) }
  setViewport(x, y, w, h) { this.chk(); if (x < 0 || y < 0 || x + w > this.colour.w || y + h > this.colour.h) fail(`viewport ${[x, y, w, h]} outside ${this.colour.w}x${this.colour.h}`) }
  setScissorRect(x, y, w, h) { this.chk(); if (x < 0 || y < 0 || x + w > this.colour.w || y + h > this.colour.h) fail(`scissor ${[x, y, w, h]} outside ${this.colour.w}x${this.colour.h}`) }
  draw(n) { this.chk(); draws++; if (!this.pipeline) fail('draw without pipeline'); if (!this.groups[0]) fail('draw without bind group');
    if (this.pipeline.d.vertex.buffers && this.pipeline.d.vertex.buffers.length && !this.vb) fail('draw without vertex buffer');
    if (this.groups[0].d.layout !== this.pipeline.bgl && !(this.pipeline.d.layout === 'auto')) fail('bind group layout mismatch');
    log.push(['draw', n]) }
  end() { this.chk(); this.ended = true; this.enc.pass = null }
}
class Enc {
  constructor() { this.pass = null; this.finished = false; this.textures = new Set(); this.buffers = new Set() }
  chk() { if (this.finished) fail('encoder used after finish'); if (this.pass) fail('encoder command during a pass') }
  beginRenderPass(d) { this.chk(); this.pass = new Pass(this, d); return this.pass }
  copyTextureToTexture(s, d, size) { this.chk(); if (s.texture.format !== d.texture.format) fail('copy format mismatch');
    const [w, h] = size; if ((s.origin.x + w > s.texture.w) || (s.origin.y + h > s.texture.h) || (d.origin.x + w > d.texture.w) || (d.origin.y + h > d.texture.h)) fail('copy out of bounds');
    this.textures.add(s.texture); this.textures.add(d.texture) }
  copyTextureToBuffer(s, d, size) { this.chk(); if (d.bytesPerRow % 256) fail('bytesPerRow 256'); this.textures.add(s.texture); this.buffers.add(d.buffer) }
  finish() { this.chk(); this.finished = true; return { textures: this.textures, buffers: this.buffers } }
}
const device = {
  limits: { minUniformBufferOffsetAlignment: 256, maxTextureDimension2D: 8192 },
  addEventListener() {}, queue,
  createTexture: d => { if (d.size[0] < 1 || d.size[1] < 1) fail('texture size'); return new Tex(d) },
  createBuffer: d => new Buf(d),
  createSampler: d => ({ d }),
  createShaderModule: d => ({ d }),
  createBindGroupLayout: d => ({ d }),
  createPipelineLayout: d => ({ d }),
  createBindGroup: d => { for (const e of d.entries) if (e.resource.tex && e.resource.tex.dead) fail('bind group with destroyed texture'); return { d } },
  createRenderPipeline: d => { const p = { d, bgl: d.layout === 'auto' ? null : d.layout.d.bindGroupLayouts[0], getBindGroupLayout: () => ({ d: 'auto' }) }; return p },
  createCommandEncoder: () => new Enc(),
};
global.self = global;
Object.assign(global, require(dir + '/glsl.js'));
const { createWebGPU } = require(dir + '/webgpu.js');
// the module's memory
const memory = new WebAssembly.Memory({ initial: 2048, maximum: 2048, shared: true });
let heap = 1024;
const u8 = () => new Uint8Array(memory.buffer);
const put = bytes => { const p = heap; u8().set(bytes, p); heap = (heap + bytes.length + 7) & ~7; return [p, bytes.length] };
const putStr = s => put(new TextEncoder().encode(s));
const canvas = { width: 800, height: 600, getContext: () => ({ configure() {}, getCurrentTexture: () => new Tex({ size: [canvas.width, canvas.height], format: 'bgra8unorm', usage: 16 }) }) };
const g = createWebGPU(device, canvas, { u8, str: (p, n) => new TextDecoder().decode(u8().slice(p, p + n)) });
const gl = g.imports;
const C = { ARRAY_BUFFER: 0x8892, BLEND: 0x0BE2, CULL_FACE: 0x0B44, DEPTH_TEST: 0x0B71, SCISSOR_TEST: 0x0C11, COLOR: 0x4000, DEPTH: 0x0100, TEXTURE0: 0x84C0, TEXTURE_2D: 0x0DE1,
  MIN: 0x2801, MAG: 0x2800, WS: 0x2802, WT: 0x2803, LINEAR: 0x2601, NEAREST: 0x2600, CLAMP: 0x812F, RGB: 0x1907, RGBA: 0x1908, LUM: 0x1909, UB: 0x1401, FLOAT: 0x1406,
  VS: 0x8B31, FS: 0x8B30, FRAMEBUFFER: 0x8D40, RENDERBUFFER: 0x8D41, COLOR_ATTACHMENT0: 0x8CE0, DEPTH_ATTACHMENT: 0x8D00, DEPTH16: 0x81A5, LEQUAL: 0x0203,
  SRC_ALPHA: 0x0302, ONE_MINUS: 0x0303, ONE: 1, ZERO: 0, STREAM: 0x88E0, TRIANGLES: 4, UNPACK: 0x0CF5, MAXTEX: 0x0D33 };

// test shaders with the interface gpu.rs expects (attribute / uniform / sampler names), exercising what the translator must handle:
// precision blocks, int literals in float maths, scalar-vector mixes in built-ins, a bool uniform, multi-component swizzle assignment,
// a user function taking a sampler, gl_FragCoord
const VS2 = `attribute vec2 m_Position; attribute vec4 m_Colour; attribute vec2 m_TexCoord;
varying vec4 v_Colour; varying vec2 v_TexCoord; uniform mat4 g_ProjMatrix;
void main() { gl_Position = g_ProjMatrix * vec4(m_Position, 1.0, 1.0); v_Colour = m_Colour; v_TexCoord = m_TexCoord; }`;
const VS3 = VS2.replace('attribute vec2 m_Position', 'attribute vec3 m_Position').replace('vec4(m_Position, 1.0, 1.0)', 'vec4(m_Position, 1.0)');
const FS = `#ifdef GL_ES
precision mediump float;
#endif
varying vec4 v_Colour; varying vec2 v_TexCoord; uniform sampler2D m_Sampler;
void main() { gl_FragColor = v_Colour * texture2D(m_Sampler, v_TexCoord); }`;
const BLOOM = `#ifdef GL_ES
precision mediump float;
#endif
varying vec4 v_Colour; varying vec2 v_TexCoord; uniform sampler2D m_Sampler;
uniform float mag; uniform float alpha; uniform float redtint; uniform bool hirange;
void main() {
  vec4 c = texture2D(m_Sampler, v_TexCoord) + texture2D(m_Sampler, v_TexCoord + vec2(0.5, -0.25) * mag);
  c = sqrt(c / 2);
  c.a = alpha;
  if (hirange) c.rgb = (c.rgb - 0.5) * 2.0;
  c.r += redtint;
  gl_FragColor = v_Colour * clamp(c, 0.0, 1.0);
}`;
const sh = { Texture2D_vs: VS2, Texture3D_vs: VS3, Texture_fs: FS, Bloom_fs: BLOOM };

// gpu.rs: program / link / texture / Gpu::new
function link(vs, fsrc) {
  const p = gl.create(0, 0);
  for (const [kind, src] of [[C.VS, vs], [C.FS, fsrc]]) { const s = gl.create(1, kind); gl.shader_source(s, ...putStr(src)); gl.compile_shader(s); assert(gl.shader_status(s)); gl.attach_shader(p, s) }
  ['m_Position', 'm_Colour', 'm_TexCoord'].forEach((n, i) => gl.bind_attrib_location(p, i, ...putStr(n)));
  gl.link_program(p);
  if (!gl.program_status(p)) { const [b] = put(new Uint8Array(4096)); const n = gl.info_log(0, p, b, 4096); fail('link: ' + new TextDecoder().decode(u8().slice(b, b + n))) }
  gl.use_program(p);
  if (process.env.NAGA) {
    const f = require('path').join(require('os').tmpdir(), `osmium-test-${p}.wgsl`);
    require('fs').writeFileSync(f, global.glslToWgsl(vs, fsrc, new Map([['m_Position', 0], ['m_Colour', 1], ['m_TexCoord', 2]])).code);
    require('child_process').execFileSync(process.env.NAGA, [f], { stdio: 'inherit' });
  }
  return p;
}
const uloc = (p, n) => gl.get_uniform_location(p, ...putStr(n));
function program(vs, fsrc) { const p = link(vs, fsrc); const s = uloc(p, 'm_Sampler'); if (s) gl.uniform_1_i32(s, 0); return { id: p, proj: uloc(p, 'g_ProjMatrix') } }
function texture(w, h, rgba) {
  const t = gl.create(2, 0); gl.bind_texture(C.TEXTURE_2D, t);
  const [p, n] = rgba ? put(rgba) : [0, 0];
  gl.tex_image_2d(C.TEXTURE_2D, 0, C.RGBA, w, h, 0, C.RGBA, C.UB, p, n);
  for (const [k, v] of [[C.MIN, C.LINEAR], [C.MAG, C.LINEAR], [C.WS, C.CLAMP], [C.WT, C.CLAMP]]) gl.tex_parameter_i32(C.TEXTURE_2D, k, v);
  return t;
}
const p2 = program(sh.Texture2D_vs, sh.Texture_fs), p3 = program(sh.Texture3D_vs, sh.Texture_fs), bp = program(sh.Texture2D_vs, sh.Bloom_fs);
const bu = ['mag', 'alpha', 'redtint', 'hirange'].map(n => uloc(bp.id, n));
assert(bu.every(Boolean), 'bloom uniforms');
const white = texture(1, 1, new Uint8Array([255, 255, 255, 255])), grad = texture(128, 1, null);
const vbo = gl.create(3, 0); gl.bind_buffer(C.ARRAY_BUFFER, vbo);
const yuvFs = `#ifdef GL_ES\nprecision highp float;\n#endif\nuniform sampler2D u_Y; uniform sampler2D u_U; uniform sampler2D u_V; uniform vec4 u_Size;\nfloat texel(sampler2D s, vec2 at) { return floor(texture2D(s, at).r * 255.0 + 0.5); }\nvoid main(void) {\n vec2 p = floor(gl_FragCoord.xy);\n vec2 c = (floor(p / 2.0) + 0.5) / u_Size.zw;\n float y = (texel(u_Y, (p + 0.5) / u_Size.xy) - 16.0) * 1192.0;\n float cb = texel(u_U, c) - 128.0, cr = texel(u_V, c) - 128.0;\n vec3 add = vec3(1634.0 * cr, -401.0 * cb - 832.0 * cr, 2066.0 * cb);\n gl_FragColor = vec4(clamp(floor((y + add + 512.0) / 1024.0), 0.0, 255.0) / 255.0, 1.0);\n}\n`;
const yuv = link('attribute vec2 m_Position;\nvoid main(void) { gl_Position = vec4(m_Position, 0.0, 1.0); }\n', yuvFs);
['u_Y', 'u_U', 'u_V'].forEach((n, i) => gl.uniform_1_i32(uloc(yuv, n), i));
const ysize = uloc(yuv, 'u_Size');
assert.strictEqual(gl.get_parameter_i32(C.MAXTEX), 8192);

const ortho = (w, h) => new Float32Array([2 / w, 0, 0, 0, 0, -2 / h, 0, 0, 0, 0, -1, 0, -1, 1, 0, 1]);
function upload(v, sizes) {
  const stride = sizes.reduce((a, b) => a + b);
  gl.bind_buffer(C.ARRAY_BUFFER, vbo);
  const [p, n] = put(new Uint8Array(new Float32Array(v).buffer)); gl.buffer_data(C.ARRAY_BUFFER, p, n, C.STREAM);
  let off = 0; sizes.forEach((s, i) => { gl.enable_vertex_attrib_array(i); gl.vertex_attrib_pointer(i, s, C.FLOAT, 0, stride * 4, off * 4); off += s });
}
function tris2(tex, v, additive) {
  gl.use_program(p2.id); gl.blend_func_separate(C.SRC_ALPHA, additive ? C.ONE : C.ONE_MINUS, C.ZERO, C.ONE); gl.bind_texture(C.TEXTURE_2D, tex);
  upload(v, [2, 4, 2]); gl.draw_arrays(C.TRIANGLES, 0, v.length / 8);
}
const quad = (x0, y0, x1, y1) => { const q = (x, y, u, v) => [x, y, 1, 1, 1, 1, u, v]; const a = q(x0, y0, 0, 0), b = q(x1, y0, 1, 0), c = q(x1, y1, 1, 1), d = q(x0, y1, 0, 1); return [...a, ...b, ...c, ...a, ...c, ...d] };
function setProj(w, h) { const [mp] = put(new Uint8Array(ortho(w, h).buffer)); for (const p of [p2, p3, bp]) { gl.use_program(p.id); gl.uniform_matrix_4_f32(p.proj, 0, mp, 16) } }
function frameStart(w, h) { heap = 1 << 20; gl.viewport(0, 0, w, h); gl.clear_color(0, 0, 0, 1); gl.clear(C.COLOR); setProj(w, h); gl.enable(C.BLEND); gl.disable(C.CULL_FACE); gl.disable(C.SCISSOR_TEST) }

// --- a frame of sprites (merged into one draw)
const spr = texture(64, 64, new Uint8Array(64 * 64 * 4).fill(200));
draws = 0;
frameStart(800, 600);
for (let i = 0; i < 50; i++) tris2(spr, quad(i, i, i + 10, i + 10), false);
tris2(white, quad(0, 0, 5, 5), true);
g.present();
console.log('sprites: draws recorded', draws, '(51 GL draws; expect 2 + present blit)');
assert(draws <= 3);

// --- slider body: target with depth, scissored clear, depth-tested cone, composite
draws = 0;
frameStart(800, 600);
const bt = texture(800, 600, null), bf = gl.create(4, 0), rb = gl.create(5, 0);
gl.bind_renderbuffer(C.RENDERBUFFER, rb); gl.renderbuffer_storage(C.RENDERBUFFER, C.DEPTH16, 800, 600);
gl.bind_framebuffer(C.FRAMEBUFFER, bf); gl.framebuffer_texture_2d(C.FRAMEBUFFER, C.COLOR_ATTACHMENT0, C.TEXTURE_2D, bt, 0); gl.framebuffer_renderbuffer(C.FRAMEBUFFER, C.DEPTH_ATTACHMENT, C.RENDERBUFFER, rb);
gl.bind_framebuffer(C.FRAMEBUFFER, 0);
for (let s = 0; s < 3; s++) {
  gl.enable(C.SCISSOR_TEST); gl.scissor(100, 100 + s, 200, 150);
  gl.bind_texture(C.TEXTURE_2D, grad); const [gp, gn] = put(new Uint8Array(128 * 4).fill(s * 50)); gl.tex_sub_image_2d(C.TEXTURE_2D, 0, 0, 0, 128, 1, C.RGBA, C.UB, gp, gn);
  gl.bind_framebuffer(C.FRAMEBUFFER, bf); gl.clear_color(0, 0, 0, 0); gl.clear_depth(1); gl.clear(C.COLOR | C.DEPTH);
  gl.disable(C.BLEND); gl.enable(C.DEPTH_TEST); gl.depth_func(C.LEQUAL); gl.use_program(p3.id);
  upload(new Array(9 * 300).fill(0).map((_, i) => i % 9 === 2 ? (i % 2) : 100 + (i % 7)), [3, 4, 2]); gl.draw_arrays(C.TRIANGLES, 0, 300);
  gl.disable(C.DEPTH_TEST); gl.enable(C.BLEND); gl.bind_framebuffer(C.FRAMEBUFFER, 0);
  gl.scissor(0, 0, 800, 600);
  tris2(bt, quad(100, 100, 300, 250), false);
}
// a scissor box larger than the target is clamped
gl.enable(C.SCISSOR_TEST); gl.scissor(-10, -10, 2000, 2000); tris2(spr, quad(0, 0, 9, 9), false); gl.disable(C.SCISSOR_TEST);
g.present();
console.log('slider bodies: draws', draws, 'passes', passes);

// --- bloom: copy the frame, draw it back through the bloom shader (back-to-back passes share one copy)
frameStart(800, 600);
tris2(spr, quad(0, 0, 800, 600), false);
const frameTex = texture(1, 1, null);
gl.tex_image_2d(C.TEXTURE_2D, 0, C.RGB, 800, 600, 0, C.RGB, C.UB, 0, 0);
gl.bind_texture(C.TEXTURE_2D, frameTex); gl.copy_tex_sub_image_2d(C.TEXTURE_2D, 0, 0, 0, 0, 0, 800, 600);
gl.use_program(bp.id); for (const [l, v] of [[bu[0], 0.004], [bu[1], 0.5], [bu[2], 0]]) gl.uniform_1_f32(l, v); gl.uniform_1_i32(bu[3], 0);
gl.blend_func_separate(C.SRC_ALPHA, C.ONE, C.ZERO, C.ONE); upload(quad(0, 0, 800, 600), [2, 4, 2]); gl.draw_arrays(C.TRIANGLES, 0, 6);
g.present();

// --- video: three LUMINANCE planes (unpack alignment 1, odd widths), converted in their own target, then drawn
frameStart(800, 600);
const planes = [[33, 17], [17, 9], [17, 9]].map(([w, h]) => { const t = texture(1, 1, null); gl.tex_parameter_i32(C.TEXTURE_2D, C.MIN, C.NEAREST); gl.tex_image_2d(C.TEXTURE_2D, 0, C.LUM, w, h, 0, C.LUM, C.UB, 0, 0); return [t, w, h] });
const vrgba = texture(33, 17, null), vfbo = gl.create(4, 0);
gl.bind_framebuffer(C.FRAMEBUFFER, vfbo); gl.framebuffer_texture_2d(C.FRAMEBUFFER, C.COLOR_ATTACHMENT0, C.TEXTURE_2D, vrgba, 0); gl.bind_framebuffer(C.FRAMEBUFFER, 0);
gl.pixel_store_i32(C.UNPACK, 1);
planes.forEach(([t, w, h], i) => { gl.active_texture(C.TEXTURE0 + i); gl.bind_texture(C.TEXTURE_2D, t); const [p, n] = put(new Uint8Array(w * h).fill(100)); gl.tex_sub_image_2d(C.TEXTURE_2D, 0, 0, 0, w, h, C.LUM, C.UB, p, n) });
gl.pixel_store_i32(C.UNPACK, 4);
assert.strictEqual(gl.get_error(), 0);
gl.bind_framebuffer(C.FRAMEBUFFER, vfbo); gl.viewport(0, 0, 33, 17); gl.disable(C.BLEND); gl.disable(C.SCISSOR_TEST); gl.use_program(yuv); gl.uniform_4_f32(ysize, 33, 17, 17, 9);
upload([-1, -1, 0, 0, 0, 0, 0, 0, 1, -1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, -1, -1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, -1, 1, 0, 0, 0, 0, 0, 0], [2, 4, 2]); gl.draw_arrays(C.TRIANGLES, 0, 6);
gl.bind_framebuffer(C.FRAMEBUFFER, 0); gl.active_texture(C.TEXTURE0);
gl.viewport(0, 0, 800, 600); gl.enable(C.BLEND); tris2(vrgba, quad(0, 0, 330, 170), false);
g.present();

// --- letterboxing: the game into its own target, then onto the window at an offset; a screenshot read back
const gt = texture(640, 480, null), gf = gl.create(4, 0);
gl.bind_framebuffer(C.FRAMEBUFFER, gf); gl.framebuffer_texture_2d(C.FRAMEBUFFER, C.COLOR_ATTACHMENT0, C.TEXTURE_2D, gt, 0);
frameStart(640, 480); tris2(spr, quad(0, 0, 640, 480), false);
gl.bind_framebuffer(C.FRAMEBUFFER, 0); gl.viewport(0, 0, 800, 600); gl.disable(C.SCISSOR_TEST); gl.clear_color(0, 0, 0, 1); gl.clear(C.COLOR);
gl.use_program(p2.id); setProj(800, 600); gl.disable(C.BLEND); tris2(gt, quad(80, 60, 720, 540), false); gl.enable(C.BLEND);
gl.bind_framebuffer(C.FRAMEBUFFER, gf);
(async () => {
  const [px, pn] = put(new Uint8Array(640 * 480 * 4));
  await gl.read_pixels(0, 0, 640, 480, C.RGBA, C.UB, px, pn);
  gl.bind_framebuffer(C.FRAMEBUFFER, 0);
  g.present();
  // a resized window: the window's framebuffer follows the canvas
  canvas.width = 1024; canvas.height = 768;
  frameStart(1024, 768); tris2(spr, quad(0, 0, 10, 10), false); g.present();
  // deleting a texture pending commands use, then submitting
  frameStart(1024, 768); tris2(spr, quad(0, 0, 10, 10), false); gl.delete(2, spr); g.present();
  // many draws: the frame's vertex buffer fills and is submitted early
  frameStart(1024, 768);
  const big = quad(0, 0, 1, 1).concat(...Array(5000).fill(quad(0, 0, 1, 1)));
  for (let i = 0; i < 120; i++) { gl.use_program(p2.id); gl.uniform_matrix_4_f32(p2.proj, 0, put(new Uint8Array(ortho(1024 + i, 768).buffer))[0], 16); tris2(white, big, i % 2 === 0) }
  g.present();
  console.log('ok: submits', submits, 'texture uploads', writeTex);
})().catch(e => { console.error(e); process.exit(1) });
