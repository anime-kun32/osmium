// GLSL ES 1.00 (WebGL 1 / OpenGL ES 2.0 shaders: stable's, read from its DLLs at run time, and the renderer's own) → WGSL, for the WebGPU
// renderer (webgpu.js). A small compiler for the language's common subset: it parses, infers each expression's type (WGSL has no implicit
// scalar → vector conversion in calls, nor multi-component swizzle assignment) and emits one module with a `vs` and an `fs` entry point.
// Rendering keeps GL's conventions: clip-space depth −1..1 is mapped to WebGPU's 0..1, and Y is flipped so a render target's rows are in
// GL's order (row 0 at the bottom): viewports, scissors, gl_FragCoord, pixel copies and read-backs then need no conversion.
'use strict';

(function (root) {
  const TYPES = new Set(['void', 'float', 'int', 'bool', 'vec2', 'vec3', 'vec4', 'ivec2', 'ivec3', 'ivec4', 'bvec2', 'bvec3', 'bvec4', 'mat2', 'mat3', 'mat4', 'sampler2D']);
  const QUALS = new Set(['attribute', 'varying', 'uniform', 'const', 'in', 'out', 'inout', 'highp', 'mediump', 'lowp', 'invariant']);
  const PRECISIONS = new Set(['highp', 'mediump', 'lowp']);

  // ---- preprocessor: GL_ES is defined; #ifdef / #ifndef / #if 0|1 / #else / #endif, object-like #define, the rest dropped

  function preprocess(src) {
    const defs = new Map([['GL_ES', '1']]), out = [], stack = [];
    const active = () => stack.every(s => s);
    for (const raw of src.replace(/\r/g, '').split('\n')) {
      const line = raw.trim();
      const m = /^#\s*(\w+)\s*(.*)$/.exec(line);
      if (!m) { out.push(active() ? raw : ''); continue }
      const [, d, rest] = m;
      if (d === 'ifdef') stack.push(defs.has(rest.trim()));
      else if (d === 'ifndef') stack.push(!defs.has(rest.trim()));
      else if (d === 'if') stack.push(!/^\s*0\s*$/.test(rest) && !(/^\s*defined\s*\(?\s*(\w+)/.test(rest) && !defs.has(/defined\s*\(?\s*(\w+)/.exec(rest)[1])));
      else if (d === 'else') stack.push(!stack.pop());
      else if (d === 'endif') stack.pop();
      else if (d === 'define' && active()) { const [name, ...v] = rest.split(/\s+/); defs.set(name, v.join(' ')) }
      out.push('');
    }
    let text = out.join('\n');
    for (const [k, v] of defs) if (k !== 'GL_ES' && v !== '') text = text.replace(new RegExp(`\\b${k}\\b`, 'g'), v);
    return text;
  }

  // ---- tokens

  const OPS = ['<<=', '>>=', '++', '--', '+=', '-=', '*=', '/=', '==', '!=', '<=', '>=', '&&', '||', '^^', '<<', '>>', '+', '-', '*', '/', '%', '<', '>', '=', '!', '?', ':', ',', ';', '.', '(', ')', '[', ']', '{', '}', '&', '|', '^', '~'];
  function tokenize(src) {
    const toks = [];
    let i = 0;
    while (i < src.length) {
      const c = src[i];
      if (/\s/.test(c)) { i++; continue }
      if (src.startsWith('//', i)) { while (i < src.length && src[i] !== '\n') i++; continue }
      if (src.startsWith('/*', i)) { const e = src.indexOf('*/', i + 2); i = e < 0 ? src.length : e + 2; continue }
      let m;
      if ((m = /^(\d+\.\d*|\.\d+|\d+)([eE][+-]?\d+)?/.exec(src.slice(i))) && /[\d.]/.test(c)) {
        const t = m[0];
        toks.push({ t: 'num', v: t, float: /[.eE]/.test(t) });
        i += t.length; continue;
      }
      if ((m = /^[A-Za-z_]\w*/.exec(src.slice(i)))) { toks.push({ t: 'id', v: m[0] }); i += m[0].length; continue }
      const op = OPS.find(o => src.startsWith(o, i));
      if (!op) throw new Error(`unexpected '${c}'`);
      toks.push({ t: 'op', v: op }); i += op.length;
    }
    toks.push({ t: 'eof', v: '' });
    return toks;
  }

  // ---- parser

  function parse(src) {
    const toks = tokenize(preprocess(src));
    let p = 0;
    const peek = (k = 0) => toks[p + k], next = () => toks[p++];
    const is = v => peek().v === v && peek().t !== 'num';
    const eat = v => { if (!is(v)) throw new Error(`expected '${v}' near '${peek().v}'`); return next() };
    const isType = t => t.t === 'id' && TYPES.has(t.v);

    function type() { const t = next(); if (!isType(t)) throw new Error(`expected a type near '${t.v}'`); return t.v }
    // expressions, by precedence
    const BIN = [['||'], ['^^'], ['&&'], ['==', '!='], ['<', '>', '<=', '>='], ['+', '-'], ['*', '/', '%']];
    function expr() { return assign() }
    function assign() {
      const l = ternary();
      if (['=', '+=', '-=', '*=', '/='].includes(peek().v) && peek().t === 'op') { const op = next().v; return { k: 'assign', op, l, r: assign() } }
      return l;
    }
    function ternary() {
      const c = binary(0);
      if (is('?')) { next(); const a = assign(); eat(':'); const b = assign(); return { k: 'ternary', c, a, b } }
      return c;
    }
    function binary(level) {
      if (level === BIN.length) return unary();
      let l = binary(level + 1);
      while (peek().t === 'op' && BIN[level].includes(peek().v)) { const op = next().v; l = { k: 'bin', op, l, r: binary(level + 1) } }
      return l;
    }
    function unary() {
      if (peek().t === 'op' && ['-', '+', '!', '++', '--'].includes(peek().v)) { const op = next().v; const e = unary(); return op === '++' || op === '--' ? { k: 'pre', op, e } : { k: 'unary', op, e } }
      return postfix();
    }
    function postfix() {
      let e = primary();
      for (;;) {
        if (is('.')) { next(); e = { k: 'member', e, f: next().v } }
        else if (is('[')) { next(); const i = expr(); eat(']'); e = { k: 'index', e, i } }
        else if (is('++') || is('--')) e = { k: 'post', op: next().v, e };
        else return e;
      }
    }
    function primary() {
      const t = next();
      if (t.t === 'num') return { k: 'num', v: t.v, float: t.float };
      if (t.t === 'id') {
        if (t.v === 'true' || t.v === 'false') return { k: 'bool', v: t.v };
        if (is('(')) {
          next();
          const args = [];
          if (is('void') && peek(1).v === ')') next();
          while (!is(')')) { args.push(assign()); if (!is(')')) eat(',') }
          eat(')');
          return { k: 'call', f: t.v, args };
        }
        return { k: 'id', v: t.v };
      }
      if (t.v === '(') { const e = expr(); eat(')'); return e }
      throw new Error(`unexpected '${t.v}'`);
    }
    // statements
    function declarators(ty, quals) {
      const names = [];
      do {
        const name = next().v;
        let size = null, init = null;
        if (is('[')) { next(); size = expr(); eat(']') }
        if (is('=')) { next(); init = assign() }
        names.push({ name, size, init });
      } while (is(',') && next());
      eat(';');
      return { k: 'decl', type: ty, quals, names };
    }
    function statement() {
      if (is('{')) return block();
      if (is(';')) { next(); return { k: 'empty' } }
      if (is('if')) { next(); eat('('); const c = expr(); eat(')'); const a = statement(); let b = null; if (is('else')) { next(); b = statement() } return { k: 'if', c, a, b } }
      if (is('for')) {
        next(); eat('(');
        const init = is(';') ? (next(), null) : statement();
        const c = is(';') ? null : expr(); eat(';');
        const step = is(')') ? null : expr(); eat(')');
        return { k: 'for', init, c, step, body: statement() };
      }
      if (is('while')) { next(); eat('('); const c = expr(); eat(')'); return { k: 'while', c, body: statement() } }
      if (is('return')) { next(); const e = is(';') ? null : expr(); eat(';'); return { k: 'return', e } }
      if (is('discard') || is('break') || is('continue')) { const v = next().v; eat(';'); return { k: v } }
      const quals = [];
      while (peek().t === 'id' && QUALS.has(peek().v)) quals.push(next().v);
      if (isType(peek()) && peek(1).t === 'id') return declarators(type(), quals);
      const e = expr(); eat(';');
      return { k: 'expr', e };
    }
    function block() { eat('{'); const body = []; while (!is('}')) body.push(statement()); eat('}'); return { k: 'block', body } }
    // globals
    const globals = [];
    while (peek().t !== 'eof') {
      if (is(';')) { next(); continue }
      if (is('precision')) { while (!is(';')) next(); next(); continue }
      const quals = [];
      while (peek().t === 'id' && QUALS.has(peek().v)) quals.push(next().v);
      const ty = type();
      const name = next().v;
      if (is('(')) {
        next();
        const params = [];
        if (is('void') && peek(1).v === ')') next();
        while (!is(')')) {
          const pq = [];
          while (peek().t === 'id' && QUALS.has(peek().v)) pq.push(next().v);
          const pt = type();
          const pn = peek().t === 'id' ? next().v : `_p${params.length}`;
          params.push({ type: pt, name: pn, out: pq.includes('out') || pq.includes('inout') });
          if (!is(')')) eat(',');
        }
        eat(')');
        if (is(';')) { next(); continue } // a prototype
        globals.push({ k: 'fn', ret: ty, name, params, body: block() });
      } else {
        p--;
        globals.push({ ...declarators(ty, quals.filter(q => !PRECISIONS.has(q))), global: true });
      }
    }
    return globals;
  }

  // ---- types

  const comps = t => ({ float: 1, int: 1, bool: 1, vec2: 2, vec3: 3, vec4: 4, ivec2: 2, ivec3: 3, ivec4: 4, bvec2: 2, bvec3: 3, bvec4: 4 })[t] || 0;
  const base = t => t.startsWith('i') ? 'int' : t.startsWith('b') ? 'bool' : 'float';
  const vecOf = (b, n) => n === 1 ? b : ({ float: 'vec', int: 'ivec', bool: 'bvec' })[b] + n;
  const isVec = t => /^[ib]?vec\d$/.test(t), isMat = t => /^mat\d$/.test(t);
  function wgslType(t) {
    if (t === 'float') return 'f32';
    if (t === 'int') return 'i32';
    if (t === 'bool') return 'bool';
    if (isVec(t)) { const n = t.slice(-1); return t[0] === 'i' ? `vec${n}<i32>` : t[0] === 'b' ? `vec${n}<bool>` : `vec${n}<f32>` }
    if (isMat(t)) { const n = t.slice(-1); return `mat${n}x${n}<f32>` }
    throw new Error(`type ${t} not supported`);
  }
  // uniform buffer layout (WGSL's uniform address space): [align, size]
  const LAYOUT = { float: [4, 4], int: [4, 4], bool: [4, 4], vec2: [8, 8], vec3: [16, 12], vec4: [16, 16], ivec2: [8, 8], ivec3: [16, 12], ivec4: [16, 16], mat2: [8, 16], mat3: [16, 48], mat4: [16, 64] };
  const GENTYPE_SAME = new Set(['radians', 'degrees', 'sin', 'cos', 'tan', 'asin', 'acos', 'exp', 'log', 'exp2', 'log2', 'sqrt', 'inversesqrt', 'abs', 'sign', 'floor', 'ceil', 'fract', 'normalize', 'pow', 'mod', 'min', 'max', 'clamp', 'mix', 'step', 'smoothstep', 'atan', 'reflect', 'faceforward']);
  const RENAME = { inversesqrt: 'inverseSqrt', dFdx: 'dpdx', dFdy: 'dpdy' };

  /// Translate a linked program. `attribs`: name → location (bindAttribLocation); unbound attributes get the next free ones.
  function translate(vsSrc, fsSrc, attribs = new Map()) {
    const stages = { vs: parse(vsSrc), fs: parse(fsSrc) };
    const uniforms = new Map(), samplers = [], varyings = new Map(), attributes = new Map();
    for (const [stage, g] of Object.entries(stages)) for (const d of g) {
      if (d.k !== 'decl') continue;
      for (const n of d.names) {
        if (d.quals.includes('uniform')) {
          if (n.size) throw new Error(`uniform array ${n.name} not supported`);
          if (d.type === 'sampler2D') { if (!samplers.includes(n.name)) samplers.push(n.name) } else uniforms.set(n.name, d.type);
        } else if (d.quals.includes('varying')) varyings.set(n.name, d.type);
        else if (d.quals.includes('attribute') && stage === 'vs') attributes.set(n.name, d.type);
      }
    }
    // uniform block
    const ulayout = new Map();
    let off = 0;
    for (const [name, t] of uniforms) {
      const [align, size] = LAYOUT[t] || (() => { throw new Error(`uniform type ${t} not supported`) })();
      off = Math.ceil(off / align) * align;
      ulayout.set(name, { offset: off, type: t });
      off += size;
    }
    const usize = Math.max(16, Math.ceil(off / 16) * 16);
    // attribute locations
    const locs = new Map();
    const used = new Set([...attribs.values()]);
    let free = 0;
    for (const name of attributes.keys()) {
      if (attribs.has(name)) locs.set(name, attribs.get(name));
      else { while (used.has(free)) free++; locs.set(name, free); used.add(free) }
    }

    const out = [];
    if (uniforms.size) {
      out.push('struct U {');
      for (const [name, t] of uniforms) out.push(`  _${name}: ${t === 'bool' ? 'u32' : wgslType(t)},`);
      out.push('}', '@group(0) @binding(0) var<uniform> u: U;');
    }
    samplers.forEach((s, i) => out.push(`@group(0) @binding(${1 + i * 2}) var T_${s}: texture_2d<f32>;`, `@group(0) @binding(${2 + i * 2}) var S_${s}: sampler;`));
    for (const [name, t] of attributes) out.push(`var<private> _${name}: ${wgslType(t)};`);
    for (const [name, t] of varyings) out.push(`var<private> _${name}: ${wgslType(t)};`);
    out.push('var<private> gl_Position: vec4<f32>;', 'var<private> gl_FragColor: vec4<f32>;', 'var<private> gl_FragCoord: vec4<f32>;', 'var<private> gl_PointSize: f32;');

    for (const [stage, g] of Object.entries(stages)) {
      const fns = new Map(g.filter(d => d.k === 'fn').map(d => [d.name, d]));
      if (!fns.has('main')) throw new Error(`${stage}: no main`);
      // module-scope: stage globals (plain and const) as private / const
      const globalVars = new Map();
      for (const d of g) if (d.k === 'decl' && !d.quals.some(q => ['uniform', 'varying', 'attribute'].includes(q))) for (const n of d.names) globalVars.set(n.name, d.type);
      const ctx = { stage, fns, globalVars, uniforms, varyings, attributes, samplers, scopes: [] };
      for (const d of g) if (d.k === 'decl' && globalVars.has(d.names[0].name)) {
        for (const n of d.names) {
          const init = n.init ? ` = ${emitAs(ctx, n.init, d.type)}` : '';
          out.push(d.quals.includes('const') ? `const ${stage}__${n.name}: ${wgslType(d.type)}${init};` : `var<private> ${stage}__${n.name}: ${wgslType(d.type)}${init};`);
        }
      }
      for (const f of fns.values()) {
        ctx.scopes = [new Map(f.params.map(p => [p.name, p.type]))];
        ctx.ret = f.ret;
        if (f.params.some(p => p.out)) throw new Error(`${stage}: out parameters not supported`);
        const params = f.params.map(p => p.type === 'sampler2D' ? `T_${p.name}: texture_2d<f32>, S_${p.name}: sampler` : `p_${p.name}: ${wgslType(p.type)}`);
        out.push(`fn ${stage}_${f.name}(${params.join(', ')})${f.ret === 'void' ? '' : ` -> ${wgslType(f.ret)}`} {`);
        // GLSL parameters are mutable locals
        for (const p of f.params) if (p.type !== 'sampler2D') out.push(`  var _${p.name}: ${wgslType(p.type)} = p_${p.name};`);
        for (const s of f.body.body) out.push(...stmt(ctx, s, '  '));
        out.push('}');
      }
    }
    // entry points
    out.push('struct VIn {');
    for (const [name, t] of attributes) out.push(`  @location(${locs.get(name)}) a_${name}: ${wgslType(t)},`);
    if (!attributes.size) out.push('  @builtin(vertex_index) vi: u32,');
    out.push('}', 'struct VOut {', '  @builtin(position) pos: vec4<f32>,');
    [...varyings].forEach(([name, t], i) => out.push(`  @location(${i}) v_${name}: ${wgslType(t)},`));
    out.push('}');
    out.push('@vertex fn vs(i: VIn) -> VOut {');
    for (const name of attributes.keys()) out.push(`  _${name} = i.a_${name};`);
    out.push('  vs_main();', '  var o: VOut;',
      // GL's clip space (depth −1..1) to WebGPU's (0..1), Y flipped (see the top)
      '  o.pos = vec4<f32>(gl_Position.x, -gl_Position.y, (gl_Position.z + gl_Position.w) * 0.5, gl_Position.w);');
    for (const name of varyings.keys()) out.push(`  o.v_${name} = _${name};`);
    out.push('  return o;', '}');
    out.push('@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {', '  gl_FragCoord = i.pos;');
    for (const name of varyings.keys()) out.push(`  _${name} = i.v_${name};`);
    out.push('  fs_main();', '  return gl_FragColor;', '}');
    return { code: out.join('\n'), uniforms: ulayout, uniformSize: usize, samplers, attributes: new Map([...attributes].map(([n, t]) => [n, { location: locs.get(n), type: t }])) };
  }

  // ---- statements

  function lookup(ctx, name) {
    for (let i = ctx.scopes.length - 1; i >= 0; i--) if (ctx.scopes[i].has(name)) return { kind: 'local', type: ctx.scopes[i].get(name) };
    if (ctx.globalVars.has(name)) return { kind: 'global', type: ctx.globalVars.get(name) };
    if (ctx.uniforms.has(name)) return { kind: 'uniform', type: ctx.uniforms.get(name) };
    if (ctx.samplers.includes(name)) return { kind: 'sampler', type: 'sampler2D' };
    if (ctx.varyings.has(name)) return { kind: 'private', type: ctx.varyings.get(name) };
    if (ctx.attributes.has(name)) return { kind: 'private', type: ctx.attributes.get(name) };
    const builtin = { gl_Position: 'vec4', gl_FragColor: 'vec4', gl_FragCoord: 'vec4', gl_PointSize: 'float' }[name];
    if (builtin) return { kind: 'builtin', type: builtin };
    throw new Error(`${ctx.stage}: unknown '${name}'`);
  }

  function stmt(ctx, s, ind) {
    const inner = ind + '  ';
    const body = b => b.k === 'block' ? scoped(ctx, () => b.body.flatMap(x => stmt(ctx, x, inner))) : scoped(ctx, () => stmt(ctx, b, inner));
    switch (s.k) {
      case 'block': return [`${ind}{`, ...scoped(ctx, () => s.body.flatMap(x => stmt(ctx, x, inner))), `${ind}}`];
      case 'empty': return [];
      case 'decl': {
        const lines = [];
        for (const n of s.names) {
          if (n.size) throw new Error(`${ctx.stage}: local arrays not supported`);
          const init = n.init ? ` = ${emitAs(ctx, n.init, s.type)}` : '';
          ctx.scopes[ctx.scopes.length - 1].set(n.name, s.type);
          lines.push(`${ind}${s.quals.includes('const') && n.init ? 'let' : 'var'} _${n.name}: ${wgslType(s.type)}${init};`);
        }
        return lines;
      }
      case 'if': {
        const lines = [`${ind}if (${emitAs(ctx, s.c, 'bool')}) {`, ...body(s.a), `${ind}}`];
        if (s.b) lines.push(`${ind}else {`, ...body(s.b), `${ind}}`);
        return lines;
      }
      case 'for': {
        return scoped(ctx, () => {
          const init = s.init ? stmt(ctx, s.init, '').join(' ').replace(/;$/, '') : '';
          const c = s.c ? emitAs(ctx, s.c, 'bool') : '';
          const step = s.step ? exprStmt(ctx, s.step).replace(/;$/, '') : '';
          return [`${ind}for (${init}; ${c}; ${step}) {`, ...body(s.body), `${ind}}`];
        });
      }
      case 'while': return [`${ind}while (${emitAs(ctx, s.c, 'bool')}) {`, ...body(s.body), `${ind}}`];
      case 'return': return [`${ind}return${s.e ? ' ' + emitAs(ctx, s.e, ctx.ret) : ''};`];
      case 'discard': case 'break': case 'continue': return [`${ind}${s.k};`];
      case 'expr': return [ind + exprStmt(ctx, s.e)];
    }
    throw new Error(`statement ${s.k}`);
  }
  function scoped(ctx, f) { ctx.scopes.push(new Map()); try { return f() } finally { ctx.scopes.pop() } }

  /// an expression used as a statement: assignments (multi-component swizzle targets rebuilt whole), ++ / --, calls
  function exprStmt(ctx, e) {
    if (e.k === 'post' || e.k === 'pre') { const t = typeOf(ctx, e.e); return `${lvalue(ctx, e.e)} ${e.op[0]}= ${t === 'int' ? '1' : '1.0'};` }
    if (e.k !== 'assign') return typeOf(ctx, e) === 'void' ? `${emit(ctx, e)};` : `_ = ${emit(ctx, e)};`;
    const lt = typeOf(ctx, e.l);
    const rhs = e.op === '=' ? emitAs(ctx, e.r, lt) : emitAs(ctx, { k: 'bin', op: e.op[0], l: e.l, r: e.r }, lt);
    if (e.l.k === 'member' && e.l.f.length > 1 && comps(typeOf(ctx, e.l.e))) {
      // v.rgb = x → v = vecN(x.x, x.y, x.z, v.w)
      const vt = typeOf(ctx, e.l.e), target = lvalue(ctx, e.l.e), sw = swizzleIndices(e.l.f);
      const parts = [...Array(comps(vt)).keys()].map(c => { const k = sw.indexOf(c); return k >= 0 ? `_sw.${'xyzw'[k]}` : `${target}.${'xyzw'[c]}` });
      return `{ let _sw = ${rhs}; ${target} = ${wgslType(vt)}(${parts.join(', ')}); }`;
    }
    return `${lvalue(ctx, e.l)} = ${rhs};`;
  }
  function lvalue(ctx, e) {
    if (e.k === 'id') {
      const v = lookup(ctx, e.v);
      if (v.kind === 'uniform' || v.kind === 'sampler') throw new Error(`${ctx.stage}: assignment to uniform ${e.v}`);
      return name(ctx, e.v, v);
    }
    if (e.k === 'member') return `${lvalue(ctx, e.e)}.${swizzleIndices(e.f).map(i => 'xyzw'[i]).join('')}`;
    if (e.k === 'index') return `${lvalue(ctx, e.e)}[${emitAs(ctx, e.i, 'int')}]`;
    throw new Error(`${ctx.stage}: not assignable`);
  }
  function name(ctx, n, v) {
    if (v.kind === 'local') return `_${n}`;
    if (v.kind === 'global') return `${ctx.stage}__${n}`;
    if (v.kind === 'private') return `_${n}`;
    if (v.kind === 'builtin') return n;
    if (v.kind === 'uniform') return v.type === 'bool' ? `(u._${n} != 0u)` : `u._${n}`;
    throw new Error(`${ctx.stage}: '${n}' used as a value`);
  }
  const swizzleIndices = f => [...f].map(c => { for (const set of ['xyzw', 'rgba', 'stpq']) { const i = set.indexOf(c); if (i >= 0) return i } throw new Error(`bad swizzle ${f}`) });

  // ---- expressions

  function typeOf(ctx, e) {
    switch (e.k) {
      case 'num': return e.float ? 'float' : 'int';
      case 'bool': return 'bool';
      case 'id': return lookup(ctx, e.v).type;
      case 'member': { const t = typeOf(ctx, e.e); if (!comps(t)) throw new Error(`${ctx.stage}: .${e.f} on ${t}`); return vecOf(base(t), e.f.length) }
      case 'index': { const t = typeOf(ctx, e.e); return isMat(t) ? 'vec' + t.slice(-1) : isVec(t) ? base(t) : t }
      case 'unary': return e.op === '!' ? 'bool' : typeOf(ctx, e.e);
      case 'pre': case 'post': return typeOf(ctx, e.e);
      case 'ternary': return typeOf(ctx, e.a);
      case 'assign': return typeOf(ctx, e.l);
      case 'bin': {
        if (['==', '!=', '<', '>', '<=', '>=', '&&', '||', '^^'].includes(e.op)) return 'bool';
        const a = typeOf(ctx, e.l), b = typeOf(ctx, e.r);
        if (isMat(a) && isMat(b)) return a;
        if (isMat(a)) return isVec(b) ? 'vec' + a.slice(-1) : a;
        if (isMat(b)) return isVec(a) ? 'vec' + b.slice(-1) : b;
        return comps(a) >= comps(b) ? (a === 'int' && b === 'float' ? 'float' : a) : b;
      }
      case 'call': {
        if (TYPES.has(e.f)) return e.f;
        if (e.f === 'texture2D' || e.f === 'texture2DLod' || e.f === 'texture2DProj') return 'vec4';
        if (['length', 'distance', 'dot'].includes(e.f)) return 'float';
        if (e.f === 'cross') return 'vec3';
        if (['lessThan', 'lessThanEqual', 'greaterThan', 'greaterThanEqual', 'equal', 'notEqual'].includes(e.f)) return vecOf('bool', comps(typeOf(ctx, e.args[0])));
        if (e.f === 'any' || e.f === 'all') return 'bool';
        if (GENTYPE_SAME.has(e.f)) return e.args.map(a => typeOf(ctx, a)).reduce((w, t) => comps(t) > comps(w) ? t : w);
        const f = ctx.fns.get(e.f);
        if (f) return f.ret;
        throw new Error(`${ctx.stage}: unknown function ${e.f}`);
      }
    }
    throw new Error(`expression ${e.k}`);
  }
  /// `e` as type `t` (a scalar where a vector is wanted is splatted)
  function emitAs(ctx, e, t) {
    const s = emit(ctx, e), et = typeOf(ctx, e);
    if (et !== t && comps(et) === 1 && comps(t) > 1) return `${wgslType(t)}(${s})`;
    if (et === 'int' && t === 'float') return e.k === 'num' ? `${e.v}.0` : `f32(${s})`;
    return s;
  }
  function emit(ctx, e) {
    switch (e.k) {
      case 'num': return e.v.startsWith('.') ? '0' + e.v : e.v.endsWith('.') ? e.v + '0' : e.v;
      case 'bool': return e.v;
      case 'id': return name(ctx, e.v, lookup(ctx, e.v));
      case 'member': return `${emit(ctx, e.e)}.${swizzleIndices(e.f).map(i => 'xyzw'[i]).join('')}`;
      case 'index': return `${emit(ctx, e.e)}[${emitAs(ctx, e.i, 'int')}]`;
      case 'unary': return `(${e.op}${emit(ctx, e.e)})`;
      case 'pre': case 'post': throw new Error(`${ctx.stage}: ${e.op} inside an expression not supported`);
      case 'assign': throw new Error(`${ctx.stage}: assignment inside an expression not supported`);
      case 'ternary': { const t = typeOf(ctx, e); return `select(${emitAs(ctx, e.b, t)}, ${emitAs(ctx, e.a, t)}, ${emitAs(ctx, e.c, 'bool')})` }
      case 'bin': {
        const a = typeOf(ctx, e.l), b = typeOf(ctx, e.r);
        // int literals next to floats become floats (WGSL won't mix them)
        const l = a === 'int' && base(b) === 'float' && !isMat(b) ? emitAs(ctx, e.l, 'float') : emit(ctx, e.l);
        const r = b === 'int' && base(a) === 'float' && !isMat(a) ? emitAs(ctx, e.r, 'float') : emit(ctx, e.r);
        if (e.op === '^^') return `(${l} != ${r})`;
        if (e.op === '%') throw new Error(`${ctx.stage}: % not supported`);
        return `(${l} ${e.op} ${r})`;
      }
      case 'call': return call(ctx, e);
    }
    throw new Error(`expression ${e.k}`);
  }
  function samplerArg(ctx, a) {
    if (a.k !== 'id') throw new Error(`${ctx.stage}: sampler expression not supported`);
    return `T_${a.v}, S_${a.v}`;
  }
  function call(ctx, e) {
    const args = e.args;
    if (TYPES.has(e.f)) {
      const t = e.f;
      if (isMat(t) && args.length === 1 && comps(typeOf(ctx, args[0])) === 1) throw new Error(`${ctx.stage}: diagonal matrix constructor not supported`);
      const b = isMat(t) ? 'float' : base(t);
      const conv = a => { const at = typeOf(ctx, a); return base(at) !== b && comps(at) === 1 ? `${wgslType(b)}(${emit(ctx, a)})` : base(at) !== b ? `${wgslType(vecOf(b, comps(at)))}(${emit(ctx, a)})` : emit(ctx, a) };
      return `${wgslType(t)}(${args.map(conv).join(', ')})`;
    }
    if (e.f === 'texture2D' || e.f === 'texture2DLod') {
      const uv = emitAs(ctx, args[1], 'vec2');
      if (e.f === 'texture2DLod' || ctx.stage === 'vs') return `textureSampleLevel(${samplerArg(ctx, args[0])}, ${uv}, ${args[2] ? emitAs(ctx, args[2], 'float') : '0.0'})`;
      return args[2] ? `textureSampleBias(${samplerArg(ctx, args[0])}, ${uv}, ${emitAs(ctx, args[2], 'float')})` : `textureSample(${samplerArg(ctx, args[0])}, ${uv})`;
    }
    const user = ctx.fns.get(e.f);
    if (user) return `${ctx.stage}_${e.f}(${args.map((a, i) => user.params[i].type === 'sampler2D' ? samplerArg(ctx, a) : emitAs(ctx, a, user.params[i].type)).join(', ')})`;
    const t = typeOf(ctx, e);
    // generic functions take one type: scalars next to vectors are splatted (GLSL allows clamp(vec3, float, float), WGSL doesn't),
    // except mix's and smoothstep's / step's scalar forms WGSL has too
    const want = a => emitAs(ctx, a, comps(t) > 1 ? vecOf(base(typeOf(ctx, a)) === 'int' ? 'float' : base(t), comps(t)) : (typeOf(ctx, a) === 'int' ? 'float' : typeOf(ctx, a)));
    if (e.f === 'mod') { const x = want(args[0]), y = want(args[1]); return `(${x} - ${y} * floor(${x} / ${y}))` }
    if (e.f === 'atan' && args.length === 2) return `atan2(${want(args[0])}, ${want(args[1])})`;
    if (GENTYPE_SAME.has(e.f)) return `${RENAME[e.f] || e.f}(${args.map(want).join(', ')})`;
    const n = RENAME[e.f] || e.f;
    if (['lessThan', 'lessThanEqual', 'greaterThan', 'greaterThanEqual', 'equal', 'notEqual'].includes(e.f)) {
      const op = { lessThan: '<', lessThanEqual: '<=', greaterThan: '>', greaterThanEqual: '>=', equal: '==', notEqual: '!=' }[e.f];
      return `(${emit(ctx, args[0])} ${op} ${emit(ctx, args[1])})`;
    }
    return `${n}(${args.map(a => emit(ctx, a)).join(', ')})`;
  }

  const api = { glslToWgsl: translate };
  if (typeof module !== 'undefined' && module.exports) module.exports = api; else Object.assign(root, api);
})(typeof self !== 'undefined' ? self : globalThis);
