//! The Wii U build's GL: the part of glow's API `gpu` uses (like the browser build's `web::gl`), on GX2. GL's behaviour is kept: every
//! render target is stored bottom row first (`glsl` flips y in the vertex shaders), so scissor boxes, copies and read-backs take GL's
//! coordinates as they are, and the finished frame is flipped once on its way to the screens (`present`). GX2 runs commands later than
//! they are recorded, so CPU-side writes never touch memory a recorded command still reads: per-draw data (vertices, uniforms) goes to a
//! per-frame arena, a texture rewritten after use this frame gets new storage, and freed memory waits for the frame's end.
//! Shaders are compiled on the console by CafeGLSL (`glslcompiler.rpl`) when the program links.
#![allow(clippy::missing_safety_doc, clippy::too_many_arguments)]
use super::glsl;
use cafe_sys::coreinit::{cache, dynload, mem as heap, mem::frm_heap};
use cafe_sys::gx2::{
    self,
    enums::*,
    sampler::Sampler,
    shader::{AttribStream, Component, ComponentSelection, FetchShader, PixelShader, VertexShader},
    surface::{ColorBuffer, DepthBuffer, Surface, SurfaceUsage},
    texture::Texture as GxTexture,
};
use std::{
    alloc::Layout,
    cell::RefCell,
    collections::HashMap,
    ffi::{c_char, c_void, CStr, CString},
};

pub const ARRAY_BUFFER: u32 = 0x8892;
pub const BLEND: u32 = 0x0BE2;
pub const CLAMP_TO_EDGE: u32 = 0x812F;
pub const COLOR_ATTACHMENT0: u32 = 0x8CE0;
pub const COLOR_BUFFER_BIT: u32 = 0x4000;
pub const CULL_FACE: u32 = 0x0B44;
pub const DEPTH_ATTACHMENT: u32 = 0x8D00;
pub const DEPTH_BUFFER_BIT: u32 = 0x0100;
pub const DEPTH_COMPONENT16: u32 = 0x81A5;
pub const DEPTH_TEST: u32 = 0x0B71;
pub const FLOAT: u32 = 0x1406;
pub const FRAGMENT_SHADER: u32 = 0x8B30;
pub const FRAMEBUFFER: u32 = 0x8D40;
pub const FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
pub const LEQUAL: u32 = 0x0203;
pub const LINEAR: u32 = 0x2601;
pub const LUMINANCE: u32 = 0x1909;
pub const MAX_TEXTURE_SIZE: u32 = 0x0D33;
pub const NEAREST: u32 = 0x2600;
pub const NO_ERROR: u32 = 0;
pub const ONE: u32 = 1;
pub const ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
pub const RENDERBUFFER: u32 = 0x8D41;
pub const RGB: u32 = 0x1907;
pub const RGBA: u32 = 0x1908;
pub const RGBA16F: u32 = 0x881A;
pub const SCISSOR_TEST: u32 = 0x0C11;
pub const SRC_ALPHA: u32 = 0x0302;
pub const STREAM_DRAW: u32 = 0x88E0;
pub const TEXTURE0: u32 = 0x84C0;
pub const TEXTURE_2D: u32 = 0x0DE1;
pub const TEXTURE_MAG_FILTER: u32 = 0x2800;
pub const TEXTURE_MIN_FILTER: u32 = 0x2801;
pub const TEXTURE_WRAP_S: u32 = 0x2802;
pub const TEXTURE_WRAP_T: u32 = 0x2803;
pub const TRIANGLES: u32 = 0x0004;
pub const UNPACK_ALIGNMENT: u32 = 0x0CF5;
pub const UNSIGNED_BYTE: u32 = 0x1401;
pub const VERTEX_SHADER: u32 = 0x8B31;
pub const ZERO: u32 = 0;
const ALWAYS: u32 = 0x0207;

macro_rules! handles { ($($t:ident),*) => { $(
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct $t(u32);
)* } }
handles!(
    Program,
    Shader,
    Texture,
    Buffer,
    Framebuffer,
    Renderbuffer,
    UniformLocation
);

pub enum PixelUnpackData<'a> {
    BufferOffset(u32),
    Slice(Option<&'a [u8]>),
}
pub enum PixelPackData<'a> {
    BufferOffset(u32),
    Slice(Option<&'a mut [u8]>),
}

/// GL object ids are small sequential numbers: one multiply spreads them (std's SipHash costs a lot per lookup on the console's CPU,
/// and a draw does several).
#[derive(Default)]
struct IdHash(u64);
impl std::hash::Hasher for IdHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for &x in b {
            self.0 = (self.0.rotate_left(8) ^ x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        }
    }
    fn write_u32(&mut self, x: u32) {
        self.0 = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }
}
type Map<V> = HashMap<u32, V, std::hash::BuildHasherDefault<IdHash>>;

/// GPU-visible memory (MEM2, from the default heap), freed on drop.
struct Mem {
    ptr: *mut u8,
    layout: Layout,
}
impl Mem {
    fn new(size: usize, align: usize) -> Mem {
        let layout = Layout::from_size_align(size.max(1), align.max(64)).expect("gpu allocation");
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        if ptr.is_null() {
            std::alloc::handle_alloc_error(layout)
        }
        Mem { ptr, layout }
    }
}
impl Drop for Mem {
    fn drop(&mut self) {
        unsafe { std::alloc::dealloc(self.ptr, self.layout) }
    }
}

/// Per-frame memory for what draws read later (vertices, uniform blocks, texture rewrites), reset once the GPU has finished the frame.
struct Arena {
    mem: Mem,
    used: usize,
    /// bumped each time the arena starts over (copies made before are gone)
    gen: u64,
}
const ARENA: usize = 48 << 20;

fn invalidate(mode: InvalidateMode, p: *const u8, size: usize) {
    unsafe { gx2::mem::invalidate(mode, p as *mut c_void, size as u32) }
}
fn modes(a: InvalidateMode, b: InvalidateMode) -> InvalidateMode {
    InvalidateMode(a.0 | b.0)
}

struct Tex {
    gx: GxTexture,
    mem: Option<Mem>,
    w: u32,
    h: u32,
    luminance: bool,
    min: u32,
    mag: u32,
    wrap: [u32; 2],
    /// a colour buffer on the same memory, once the texture is a framebuffer's attachment
    cb: Option<ColorBuffer>,
    /// the frame it was last read or written by a recorded command, and GPU writes not yet flushed out of the colour cache
    used: u64,
    gpu_written: bool,
}

struct Rb {
    db: DepthBuffer,
    _mem: Mem,
}

#[derive(Default, Clone, Copy)]
struct Fb {
    color: Option<u32>,
    depth: Option<u32>,
}

struct ShaderObj {
    kind: u32,
    src: String,
}

/// A loose uniform: where it is in each stage's block (32-bit words), how many words.
struct Uniform {
    name: String,
    vs: Option<usize>,
    ps: Option<usize>,
    sampler: Option<u32>,
    unit: u32,
}

struct Linked {
    vs: *mut VertexShader,
    ps: *mut PixelShader,
    uniforms: Vec<Uniform>,
    vs_block: Option<Block>,
    ps_block: Option<Block>,
    /// the attribute locations the vertex shader reads (bit per location)
    locs: u8,
    /// fetch shaders by vertex layout (each location's size and offset)
    fetch: Vec<(Layout8, FetchShader, Mem)>,
}

/// A vertex layout: each attribute location's component count and offset (None: not read).
type Layout8 = [Option<(i32, i32)>; 8];

/// A stage's uniform block: its buffer location, size in bytes and current values (little-endian, as GX2 reads them), and where
/// those values were last copied for the GPU (the arena's generation and address): reused by later draws until a value changes.
struct Block {
    loc: u32,
    size: usize,
    data: Vec<u32>,
    at: Option<(u64, usize)>,
}

/// The GX2 state the last draw set (`State::draw` skips what is unchanged); `Default` = unknown, everything is set again. Forgotten
/// wherever GX2 is set outside `draw` (the screens, surface copies, the foreground).
#[derive(Default, PartialEq, Clone, Copy)]
struct Sent {
    color: Option<(usize, u32, u32)>,
    depth: Option<usize>,
    viewport: Option<[i32; 4]>,
    scissor: Option<[u32; 4]>,
    blend: Option<([u32; 4], bool)>,
    depth_test: Option<(bool, u32)>,
    fixed: bool,
    shaders: Option<(usize, usize, usize)>,
}

#[derive(Default)]
struct Prog {
    shaders: Vec<u32>,
    attribs: Vec<(String, u32)>,
    linked: Option<Linked>,
    log: String,
}

#[derive(Default, Clone, Copy)]
struct Attrib {
    size: i32,
    stride: i32,
    offset: i32,
    buffer: u32,
}

/// The screens: their colour buffers (what the frame is flipped into) and scan buffers (foreground memory, given back while the HOME
/// menu or another app has the foreground).
struct Screens {
    tv: (ColorBuffer, Mem),
    drc: (ColorBuffer, Mem),
    /// each screen's depth buffer, for what draws over the frame (the system keyboard)
    depth: [(DepthBuffer, Mem); 2],
    scan: Option<(*mut c_void, *mut c_void)>,
    tv_size: u32,
    drc_size: u32,
    shown: bool,
}

/// Everything the context tracks (GL objects, bindings, GX2's memory).
pub struct State {
    next: u32,
    textures: Map<Tex>,
    buffers: Map<Option<(usize, usize)>>,
    shaders: Map<ShaderObj>,
    programs: Map<Prog>,
    fbs: Map<Fb>,
    rbs: Map<Rb>,
    /// bound objects: texture per unit, buffer, framebuffer (0 = the window: `screen`), program, active unit
    units: [u32; 8],
    unit: usize,
    buffer: u32,
    fb: u32,
    program: u32,
    renderbuffer: u32,
    attribs: [Option<Attrib>; 8],
    blend: bool,
    scissor_on: bool,
    depth_test: bool,
    depth_func: u32,
    blend_func: [u32; 4],
    viewport: [i32; 4],
    scissor: [i32; 4],
    clear_color: [f32; 4],
    clear_depth: f32,
    unpack_align: i32,
    /// the window's framebuffer: a texture the size of the game
    screen: u32,
    arena: Arena,
    retired: Vec<Mem>,
    frame: u64,
    sent: Sent,
    clear_prog: u32,
    blit_prog: u32,
    ctx: (*mut gx2::context::ContextState, Mem),
    _cmd: Mem,
    screens: Screens,
}

/// The GX2 device, its screens and the GL objects on it: one for the whole run (every `Context` is a handle to it, so the crash
/// window draws with the game's). Single-threaded: made and used on the main thread (GX2's core).
pub struct Context(&'static RefCell<State>);

/// CafeGLSL's entry points (`glslcompiler.rpl`, loaded once).
struct Compiler {
    vs: unsafe extern "C" fn(*const c_char, *mut c_char, i32, u32) -> *mut VertexShader,
    ps: unsafe extern "C" fn(*const c_char, *mut c_char, i32, u32) -> *mut PixelShader,
}

fn compiler() -> Result<&'static Compiler, String> {
    static C: std::sync::OnceLock<Result<Compiler, String>> = std::sync::OnceLock::new();
    C.get_or_init(|| unsafe {
        let mut m = dynload::Module(std::ptr::null_mut());
        let ok = ["glslcompiler", "~/wiiu/libs/glslcompiler.rpl"].iter().any(|n| {
            let n = CString::new(*n).unwrap();
            dynload::acquire(n.as_ptr(), &mut m) == dynload::Error::SUCCESS
        });
        if !ok { return Err("glslcompiler.rpl (CafeGLSL 0.2) not found: put it in sd:/wiiu/libs/ (Cemu: in its cafeLibs folder)".into()) }
        let find = |name: &str| {
            let (n, mut p) = (CString::new(name).unwrap(), std::ptr::null_mut());
            dynload::find_export(m, dynload::ExportType::Func, n.as_ptr(), &mut p);
            if p.is_null() { Err(format!("glslcompiler.rpl has no {name}")) } else { Ok(p) }
        };
        let init: unsafe extern "C" fn() = std::mem::transmute(find("InitGLSLCompiler")?);
        init();
        Ok(Compiler { vs: std::mem::transmute(find("CompileVertexShader")?), ps: std::mem::transmute(find("CompilePixelShader")?) })
    }).as_ref().map_err(String::clone)
}

const CLEAR_VS: &str = "attribute vec2 m_Position;\nuniform float u_Depth;\nvoid main(void) { gl_Position = vec4(m_Position, u_Depth * 2.0 - 1.0, 1.0); }\n";
const CLEAR_FS: &str = "uniform vec4 u_Colour;\nvoid main(void) { gl_FragColor = u_Colour; }\n";
const BLIT_VS: &str = "attribute vec2 m_Position;\nattribute vec2 m_TexCoord;\nvarying vec2 v_TexCoord;\nvoid main(void) { gl_Position = vec4(m_Position, 0.0, 1.0); v_TexCoord = m_TexCoord; }\n";
const BLIT_FS: &str = "uniform sampler2D m_Sampler;\nvarying vec2 v_TexCoord;\nvoid main(void) { gl_FragColor = texture2D(m_Sampler, v_TexCoord); }\n";

fn surface(w: u32, h: u32, format: SurfaceFormat, use_: SurfaceUse, tile: TileMode) -> Surface {
    let mut s: Surface = unsafe { std::mem::zeroed() };
    s.dim = SurfaceDim::TEXTURE_2D;
    (s.width, s.height, s.depth, s.mip_levels) = (w.max(1), h.max(1), 1, 1);
    s.format = format;
    s.aa = AaMode::MODE1X;
    s.usage = SurfaceUsage { use_ };
    s.tile_mode = tile;
    unsafe { gx2::surface::calc_size_and_alignment(&mut s) };
    s
}

fn color_buffer(s: &Surface) -> ColorBuffer {
    let mut cb = ColorBuffer {
        surface: *s,
        view_num_slices: 1,
        ..Default::default()
    };
    unsafe { gx2::surface::init_color_buffer_regs(&mut cb) };
    cb
}

/// A `w` x `h` 32-bit float depth buffer.
fn depth_buffer(w: u32, h: u32) -> (DepthBuffer, Mem) {
    let mut sf = surface(
        w,
        h,
        SurfaceFormat::FLOAT_R32,
        SurfaceUse::DEPTH_BUFFER,
        TileMode::DEFAULT,
    );
    let mem = Mem::new(sf.image_size as usize, sf.alignment as usize);
    sf.image = mem.ptr.cast();
    let mut db = DepthBuffer {
        surface: sf,
        view_num_slices: 1,
        depth_clear: 1.0,
        ..Default::default()
    };
    unsafe {
        gx2::surface::init_depth_buffer_regs(&mut db);
        gx2::surface::init_depth_buffer_hi_z_enable(&mut db, 0)
    };
    (db, mem)
}

/// A screen's colour buffer, `w` x `h`, stored top row first as the scan-out wants.
fn screen_buffer(w: u32, h: u32) -> (ColorBuffer, Mem) {
    let mut s = surface(
        w,
        h,
        SurfaceFormat::UNORM_R8_G8_B8_A8,
        SurfaceUse(SurfaceUse::TEXTURE.0 | SurfaceUse::COLOR_BUFFER.0),
        TileMode::DEFAULT,
    );
    let mem = Mem::new(s.image_size as usize, s.alignment as usize);
    s.image = mem.ptr.cast();
    (color_buffer(&s), mem)
}

impl Context {
    /// GX2 on this core, the TV at 720p (scaled by the console for other modes) and the GamePad, and a `w` x `h` window framebuffer.
    /// Only once (the console has one GPU and one pair of screens).
    pub(crate) unsafe fn new(w: u32, h: u32) -> Result<Self, String> {
        let made = MADE.load(std::sync::atomic::Ordering::Relaxed);
        if made != 0 {
            return Ok(Context(&*(made as *const RefCell<State>)));
        }
        compiler()?;
        let cmd = Mem::new(0x40_0000, 0x40);
        let mut attrs = [
            InitAttributes::CMD_BUF_BASE.0,
            cmd.ptr as u32,
            InitAttributes::CMD_BUF_POOL_SIZE.0,
            0x40_0000,
            InitAttributes::END.0,
        ];
        gx2::state::init(attrs.as_mut_ptr());
        let ctx_mem = Mem::new(std::mem::size_of::<gx2::context::ContextState>(), 0x100);
        let ctx = ctx_mem.ptr as *mut gx2::context::ContextState;
        gx2::context::setup_context_state_ex(ctx, 1);
        gx2::context::set_context_state(ctx);
        let (mut tv_size, mut drc_size, mut scale) = (0, 0, 0);
        gx2::display::calc_tv_size(
            TvRenderMode::Wide720p,
            SurfaceFormat::UNORM_R8_G8_B8_A8,
            BufferingMode::Double,
            &mut tv_size,
            &mut scale,
        );
        gx2::display::calc_drc_size(
            DrcRenderMode::SINGLE,
            SurfaceFormat::UNORM_R8_G8_B8_A8,
            BufferingMode::Double,
            &mut drc_size,
            &mut scale,
        );
        let screens = Screens {
            tv: screen_buffer(1280, 720),
            drc: screen_buffer(854, 480),
            depth: [depth_buffer(1280, 720), depth_buffer(854, 480)],
            scan: None,
            tv_size,
            drc_size,
            shown: false,
        };
        gx2::swap::set_swap_interval(1);
        // GL's clip space: depth -1..1 maps to 0..1
        #[allow(deprecated)]
        gx2::registers::set_rasterizer_clip_control_half_z(1, 1, 0);
        let st = State {
            next: 1,
            textures: Map::default(),
            buffers: Map::default(),
            shaders: Map::default(),
            programs: Map::default(),
            fbs: Map::default(),
            rbs: Map::default(),
            units: [0; 8],
            unit: 0,
            buffer: 0,
            fb: 0,
            program: 0,
            renderbuffer: 0,
            attribs: [None; 8],
            blend: false,
            scissor_on: false,
            depth_test: false,
            depth_func: LEQUAL,
            blend_func: [ONE, ZERO, ONE, ZERO],
            viewport: [0, 0, w as i32, h as i32],
            scissor: [0, 0, w as i32, h as i32],
            clear_color: [0.0; 4],
            clear_depth: 1.0,
            unpack_align: 4,
            screen: 0,
            arena: Arena {
                mem: Mem::new(ARENA, 0x100),
                used: 0,
                gen: 0,
            },
            retired: vec![],
            frame: 1,
            sent: Sent::default(),
            clear_prog: 0,
            blit_prog: 0,
            ctx: (ctx, ctx_mem),
            _cmd: cmd,
            screens,
        };
        let cell: &'static RefCell<State> = Box::leak(Box::new(RefCell::new(st)));
        MADE.store(
            cell as *const _ as usize,
            std::sync::atomic::Ordering::Relaxed,
        );
        let c = Context(cell);
        c.acquire_foreground();
        let screen = c.create_texture()?;
        c.bind_texture(TEXTURE_2D, Some(screen));
        c.tex_image_2d(
            TEXTURE_2D,
            0,
            RGBA as i32,
            w as i32,
            h as i32,
            0,
            RGBA,
            UNSIGNED_BYTE,
            PixelUnpackData::Slice(None),
        );
        c.bind_texture(TEXTURE_2D, None);
        let clear = c.internal_program(CLEAR_VS, CLEAR_FS)?;
        let blit = c.internal_program(BLIT_VS, BLIT_FS)?;
        {
            let mut s = c.0.borrow_mut();
            (s.screen, s.clear_prog, s.blit_prog) = (screen.0, clear.0, blit.0)
        }
        Ok(c)
    }

    unsafe fn internal_program(&self, vs: &str, fs: &str) -> Result<Program, String> {
        let p = self.create_program()?;
        for (kind, src) in [(VERTEX_SHADER, vs), (FRAGMENT_SHADER, fs)] {
            let s = self.create_shader(kind)?;
            self.shader_source(s, src);
            self.attach_shader(p, s);
        }
        self.bind_attrib_location(p, 0, "m_Position");
        self.bind_attrib_location(p, 2, "m_TexCoord");
        self.link_program(p);
        if !self.get_program_link_status(p) {
            return Err(self.get_program_info_log(p));
        }
        Ok(p)
    }

    /// The scan buffers back in foreground memory (at start, and when the game gets the foreground back).
    pub(crate) fn acquire_foreground(&self) {
        let mut s = self.0.borrow_mut();
        s.sent = Sent::default();
        let sc = &mut s.screens;
        if sc.scan.is_some() {
            return;
        }
        unsafe {
            let fg = heap::get_base_heap_handle(heap::BaseHeapType::FG);
            let tv = frm_heap::alloc_ex(fg, sc.tv_size, 0x1000);
            let drc = frm_heap::alloc_ex(fg, sc.drc_size, 0x1000);
            invalidate(InvalidateMode::CPU, tv.cast(), sc.tv_size as usize);
            invalidate(InvalidateMode::CPU, drc.cast(), sc.drc_size as usize);
            gx2::display::set_tv_buffer(
                tv,
                sc.tv_size,
                TvRenderMode::Wide720p,
                SurfaceFormat::UNORM_R8_G8_B8_A8,
                BufferingMode::Double,
            );
            gx2::display::set_drc_buffer(
                drc,
                sc.drc_size,
                DrcRenderMode::SINGLE,
                SurfaceFormat::UNORM_R8_G8_B8_A8,
                BufferingMode::Double,
            );
            gx2::display::set_tv_scale(1280, 720);
            gx2::display::set_drc_scale(854, 480);
            sc.scan = Some((tv, drc));
            sc.shown = false;
        }
    }

    /// Give the scan buffers' foreground memory back (the HOME menu or another app takes the foreground).
    pub(crate) fn release_foreground(&self) {
        let mut s = self.0.borrow_mut();
        unsafe { gx2::event::draw_done() };
        if s.screens.scan.take().is_some() {
            unsafe {
                gx2::display::set_tv_enable(0);
                gx2::display::set_drc_enable(0);
                frm_heap::free(
                    heap::get_base_heap_handle(heap::BaseHeapType::FG),
                    frm_heap::FreeMode::ALL,
                );
            }
        }
    }

    /// The window's frame onto the TV and the GamePad (flipped to top row first, the GamePad's scaled), `overlay(tv)` drawn over each
    /// (its colour and a cleared depth buffer bound), shown at the next vsync once the previous frame has been; then the GPU's frame is
    /// waited for and the per-frame memory reused.
    pub(crate) fn present(&self, overlay: &dyn Fn(bool)) {
        unsafe {
            // the previous swap has reached the screens (at most one frame queued)
            loop {
                let (mut swaps, mut flips, mut t0, mut t1) =
                    (0, 0, Default::default(), Default::default());
                gx2::swap::get_swap_status(&mut swaps, &mut flips, &mut t0, &mut t1);
                if flips >= swaps {
                    break;
                }
                gx2::event::wait_for_vsync();
            }
            let has_scan = self.0.borrow().screens.scan.is_some();
            if has_scan {
                for tv in [true, false] {
                    self.flip_to_screen(tv);
                    let mut s = self.0.borrow_mut();
                    let db = &mut s.screens.depth[!tv as usize].0;
                    gx2::clear::clear_depth_stencil_ex(db, 1.0, 0, ClearFlags::BOTH);
                    let ctx = s.ctx.0;
                    gx2::context::set_context_state(ctx);
                    gx2::surface::set_color_buffer(
                        if tv {
                            &s.screens.tv.0
                        } else {
                            &s.screens.drc.0
                        },
                        RenderTarget::TARGET_0,
                    );
                    gx2::surface::set_depth_buffer(&s.screens.depth[!tv as usize].0);
                    let (w, h) = if tv { (1280.0, 720.0) } else { (854.0, 480.0) };
                    gx2::registers::set_viewport(0.0, 0.0, w, h, 0.0, 1.0);
                    gx2::registers::set_scissor(0, 0, w as u32, h as u32);
                    drop(s);
                    overlay(tv);
                    gx2::context::set_context_state(ctx);
                }
                let s = self.0.borrow();
                gx2::swap::copy_color_buffer_to_scan_buffer(&s.screens.tv.0, ScanTarget::Tv0);
                gx2::swap::copy_color_buffer_to_scan_buffer(&s.screens.drc.0, ScanTarget::Drc0);
                gx2::context::set_context_state(s.ctx.0);
                gx2::swap::swap_scan_buffers();
            }
            gx2::state::flush();
            gx2::event::draw_done();
            let mut s = self.0.borrow_mut();
            if has_scan && !s.screens.shown {
                gx2::display::set_tv_enable(1);
                gx2::display::set_drc_enable(1);
                s.screens.shown = true
            }
            s.end_frame();
        }
    }

    /// The window's framebuffer drawn into a screen's colour buffer, its bottom-first rows turned top-first.
    unsafe fn flip_to_screen(&self, tv: bool) {
        let mut s = self.0.borrow_mut();
        // `present` sets the screens' targets itself between flips
        s.sent = Sent::default();
        let screen = s.screen;
        let cb = if tv { s.screens.tv.0 } else { s.screens.drc.0 };
        let (w, h) = (cb.surface.width as i32, cb.surface.height as i32);
        // the screens scan out top row first, and the vertex shader's flip puts y = -1 there: it gets v = 1, the frame's last row (its top)
        let v: [f32; 24] = [
            -1.0, -1.0, 0.0, 1.0, 1.0, -1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0,
            1.0, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0, 0.0,
        ];
        let saved = (
            s.units[0],
            s.program,
            s.blend,
            s.scissor_on,
            s.depth_test,
            s.attribs,
            s.viewport,
        );
        s.units[0] = screen;
        s.program = s.blit_prog;
        (s.blend, s.scissor_on, s.depth_test) = (false, false, false);
        s.attribs = [None; 8];
        s.attribs[0] = Some(Attrib {
            size: 2,
            stride: 16,
            offset: 0,
            buffer: u32::MAX,
        });
        s.attribs[2] = Some(Attrib {
            size: 2,
            stride: 16,
            offset: 8,
            buffer: u32::MAX,
        });
        s.viewport = [0, 0, w, h];
        let verts = s.arena_copy(bytes(&v), 0x40, InvalidateMode::CPU_ATTRIBUTE_BUFFER);
        s.draw(TRIANGLES, 0, 6, Some(verts), Target::Screen(cb));
        (
            s.units[0],
            s.program,
            s.blend,
            s.scissor_on,
            s.depth_test,
            s.attribs,
            s.viewport,
        ) = saved;
    }
}

/// The one GPU state (`Context::new`), 0 until it is made.
static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `Context::release_foreground` on the GPU state if there is one (for exits outside the window's update).
pub(crate) fn release_foreground() {
    let made = MADE.load(std::sync::atomic::Ordering::Relaxed);
    if made != 0 {
        Context(unsafe { &*(made as *const RefCell<State>) }).release_foreground()
    }
}

/// A copy of `data` in this frame's arena, flushed to the GPU (`mode`); waits for the GPU and starts over when the arena is full.
fn arena_copy(
    arena: &mut Arena,
    retired: &mut Vec<Mem>,
    data: &[u8],
    align: usize,
    mode: InvalidateMode,
) -> (usize, usize) {
    let mut start = arena.used.next_multiple_of(align);
    if start + data.len() > ARENA {
        unsafe {
            gx2::state::flush();
            gx2::event::draw_done();
        }
        retired.clear();
        (arena.used, start) = (0, 0);
        arena.gen += 1;
    }
    let p = unsafe { arena.mem.ptr.add(start) };
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len()) };
    invalidate(mode, p, data.len());
    arena.used = start + data.len();
    (p as usize, data.len())
}

fn bytes(v: &[f32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), v.len() * 4) }
}

/// Where a draw goes: the bound framebuffer, or one of the screens' colour buffers (`present`).
enum Target {
    Bound,
    Screen(ColorBuffer),
}

impl State {
    fn id(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }

    /// A copy of `data` in this frame's arena, flushed to the GPU (`mode`); waits for the GPU and starts over when the arena is full.
    fn arena_copy(&mut self, data: &[u8], align: usize, mode: InvalidateMode) -> (usize, usize) {
        arena_copy(&mut self.arena, &mut self.retired, data, align, mode)
    }

    fn end_frame(&mut self) {
        self.retired.clear();
        self.arena.used = 0;
        self.arena.gen += 1;
        self.frame += 1;
        self.sent = Sent::default();
    }

    /// The colour target of the bound framebuffer: its texture id.
    fn target_tex(&self) -> Option<u32> {
        if self.fb == 0 {
            Some(self.screen)
        } else {
            self.fbs.get(&self.fb)?.color
        }
    }

    /// Make sure a texture's storage is not read by this frame's recorded commands before the CPU writes it: else it moves to new memory
    /// (`keep`: with the old contents).
    fn writable(&mut self, id: u32, keep: bool) {
        let frame = self.frame;
        let Some(t) = self.textures.get_mut(&id) else {
            return;
        };
        if t.used != frame || t.mem.is_none() {
            return;
        }
        let old = t.mem.take().unwrap();
        let new = Mem::new(old.layout.size(), old.layout.align());
        if keep {
            unsafe { std::ptr::copy_nonoverlapping(old.ptr, new.ptr, old.layout.size()) }
        }
        t.gx.surface.image = new.ptr.cast();
        unsafe { gx2::texture::init_texture_regs(&mut t.gx) };
        if let Some(cb) = &mut t.cb {
            cb.surface.image = new.ptr.cast();
            unsafe { gx2::surface::init_color_buffer_regs(cb) }
        }
        t.mem = Some(new);
        self.retired.push(old);
    }

    /// GPU writes to texture `id` out of the colour cache and its texture cache dropped, before it is sampled, copied or read.
    fn settle(&mut self, id: u32) {
        let Some(t) = self.textures.get_mut(&id) else {
            return;
        };
        if !t.gpu_written {
            return;
        }
        t.gpu_written = false;
        let (p, n) = (
            t.gx.surface.image as *const u8,
            t.gx.surface.image_size as usize,
        );
        invalidate(InvalidateMode::COLOR_BUFFER, p, n);
        invalidate(InvalidateMode::TEXTURE, p, n);
    }

    /// Record a draw of `count` vertices from `first` with the current state (vertices: the bound buffer's, or `verts`).
    unsafe fn draw(
        &mut self,
        _mode: u32,
        first: i32,
        count: i32,
        verts: Option<(usize, usize)>,
        target: Target,
    ) {
        if self
            .programs
            .get(&self.program)
            .and_then(|p| p.linked.as_ref())
            .is_none()
        {
            return;
        }
        // the colour target
        let (cb, depth) = match target {
            Target::Screen(cb) => (cb, None),
            Target::Bound => {
                let Some(tid) = self.target_tex() else { return };
                let depth = if self.fb == 0 {
                    None
                } else {
                    self.fbs.get(&self.fb).and_then(|f| f.depth)
                };
                let frame = self.frame;
                let t = self.textures.get_mut(&tid).unwrap();
                if t.cb.is_none() {
                    t.cb = Some(color_buffer(&t.gx.surface))
                }
                (t.used, t.gpu_written) = (frame, true);
                (
                    t.cb.unwrap(),
                    depth.and_then(|d| self.rbs.get(&d)).map(|r| r.db),
                )
            }
        };
        let (tw, th) = (cb.surface.width as i32, cb.surface.height as i32);
        let [sx, sy, sw, sh] = if self.scissor_on {
            self.scissor
        } else {
            [0, 0, tw, th]
        };
        let (x0, y0) = (sx.clamp(0, tw), sy.clamp(0, th));
        let (x1, y1) = ((sx + sw).clamp(x0, tw), (sy + sh).clamp(y0, th));
        if x1 == x0 || y1 == y0 {
            return;
        }
        // GX2 keeps what was set: only changes are sent (each set is command-buffer writes, and draws come by the hundred)
        let sent = &mut self.sent;
        let color = Some((
            cb.surface.image as usize,
            cb.surface.width,
            cb.surface.height,
        ));
        if sent.color != color {
            gx2::surface::set_color_buffer(&cb, RenderTarget::TARGET_0);
            sent.color = color
        }
        if let Some(db) = &depth {
            let d = Some(db.surface.image as usize);
            if sent.depth != d {
                gx2::surface::set_depth_buffer(db);
                sent.depth = d
            }
        }
        if sent.viewport != Some(self.viewport) {
            let [vx, vy, vw, vh] = self.viewport;
            gx2::registers::set_viewport(vx as f32, vy as f32, vw as f32, vh as f32, 0.0, 1.0);
            sent.viewport = Some(self.viewport);
        }
        let scissor = [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32];
        if sent.scissor != Some(scissor) {
            gx2::registers::set_scissor(scissor[0], scissor[1], scissor[2], scissor[3]);
            sent.scissor = Some(scissor)
        }
        if sent.blend != Some((self.blend_func, self.blend)) {
            let f = |g: u32| match g {
                ZERO => BlendMode::ZERO,
                ONE => BlendMode::ONE,
                SRC_ALPHA => BlendMode::SRC_ALPHA,
                ONE_MINUS_SRC_ALPHA => BlendMode::INV_SRC_ALPHA,
                _ => BlendMode::ONE,
            };
            let [a, b, c, d] = self.blend_func;
            gx2::registers::set_blend_control(
                RenderTarget::TARGET_0,
                f(a),
                f(b),
                BlendCombineMode::ADD,
                1,
                f(c),
                f(d),
                BlendCombineMode::ADD,
            );
            gx2::registers::set_color_control(LogicOp::COPY, self.blend as u8, 0, 1);
            sent.blend = Some((self.blend_func, self.blend));
        }
        let depth_on = self.depth_test && depth.is_some();
        if sent.depth_test != Some((depth_on, self.depth_func)) {
            let func = match self.depth_func {
                LEQUAL => CompareFunction::LEQUAL,
                ALWAYS => CompareFunction::ALWAYS,
                _ => CompareFunction::LEQUAL,
            };
            gx2::registers::set_depth_only_control(depth_on as i32, depth_on as i32, func);
            sent.depth_test = Some((depth_on, self.depth_func));
        }
        if !sent.fixed {
            gx2::registers::set_cull_only_control(FrontFace::CCW, 0, 0);
            gx2::shader::set_shader_mode_ex(ShaderMode::UNIFORM_BLOCK, 48, 64, 0, 0, 200, 192);
            sent.fixed = true;
        }
        let stride = self.attribs.iter().flatten().next().map_or(0, |a| a.stride);
        let src = verts.or_else(|| {
            self.attribs
                .iter()
                .flatten()
                .next()
                .and_then(|a| self.buffers.get(&a.buffer).copied().flatten())
        });
        let Some((vptr, vlen)) = src else { return };
        let Some(l) = self
            .programs
            .get_mut(&self.program)
            .and_then(|p| p.linked.as_mut())
        else {
            return;
        };
        // the vertex layout's fetch shader
        let key: Layout8 = std::array::from_fn(|i| {
            self.attribs[i]
                .filter(|_| l.locs & 1 << i != 0)
                .map(|a| (a.size, a.offset))
        });
        let fetch = match l.fetch.iter().position(|f| f.0 == key) {
            Some(i) => &l.fetch[i].1,
            None => {
                let streams: Vec<AttribStream> = key
                    .iter()
                    .enumerate()
                    .filter_map(|(loc, a)| a.map(|(size, off)| (loc as u32, size, off)))
                    .map(|(loc, size, off)| {
                        let (format, mask) = match size {
                            1 => (
                                AttribFormat(
                                    AttribFormat::FLAG_SCALED.0 | AttribFormat::TYPE_32_FLOAT.0,
                                ),
                                ComponentSelection::new(
                                    Component::X,
                                    Component::Zero,
                                    Component::Zero,
                                    Component::One,
                                ),
                            ),
                            2 => (
                                AttribFormat::FORMAT_FLOAT_32_32,
                                ComponentSelection::new(
                                    Component::X,
                                    Component::Y,
                                    Component::Zero,
                                    Component::One,
                                ),
                            ),
                            3 => (
                                AttribFormat::FORMAT_FLOAT_32_32_32,
                                ComponentSelection::new(
                                    Component::X,
                                    Component::Y,
                                    Component::Z,
                                    Component::One,
                                ),
                            ),
                            _ => (
                                AttribFormat::FORMAT_FLOAT_32_32_32_32,
                                ComponentSelection::new(
                                    Component::X,
                                    Component::Y,
                                    Component::Z,
                                    Component::W,
                                ),
                            ),
                        };
                        AttribStream {
                            location: loc,
                            buffer: 0,
                            offset: off as u32,
                            format,
                            mask,
                            endian_swap: EndianSwapMode::DEFAULT,
                            ..Default::default()
                        }
                    })
                    .collect();
                let size = gx2::shader::calc_fetch_shader_size_ex(
                    streams.len() as u32,
                    FetchShaderType::NONE,
                    TessellationMode::Discrete,
                );
                let mem = Mem::new(size as usize, 0x100);
                let mut fs: FetchShader = std::mem::zeroed();
                gx2::shader::init_fetch_shader_ex(
                    &mut fs,
                    mem.ptr.cast(),
                    streams.len() as u32,
                    streams.as_ptr(),
                    FetchShaderType::NONE,
                    TessellationMode::Discrete,
                );
                invalidate(InvalidateMode::CPU_SHADER, mem.ptr, size as usize);
                l.fetch.push((key, fs, mem));
                &l.fetch.last().unwrap().1
            }
        };
        let shaders = Some((
            l.vs as usize,
            l.ps as usize,
            fetch as *const FetchShader as usize,
        ));
        if sent.shaders != shaders {
            gx2::shader::set_fetch_shader(fetch);
            gx2::shader::set_vertex_shader(l.vs);
            gx2::shader::set_pixel_shader(l.ps);
            sent.shaders = shaders;
        }
        gx2::draw::set_attrib_buffer(0, vlen as u32, stride as u32, vptr as *const c_void);
        // uniform blocks: copied for the GPU when a value changed since their last copy (or that copy's arena started over)
        for (vertex, block) in [(true, &mut l.vs_block), (false, &mut l.ps_block)] {
            let Some(b) = block else { continue };
            let p = match b.at {
                Some((gen, p)) if gen == self.arena.gen => p,
                _ => {
                    let bytes = std::slice::from_raw_parts(b.data.as_ptr().cast::<u8>(), b.size);
                    let (p, _) = arena_copy(
                        &mut self.arena,
                        &mut self.retired,
                        bytes,
                        0x100,
                        modes(InvalidateMode::CPU, InvalidateMode::UNIFORM_BLOCK),
                    );
                    b.at = Some((self.arena.gen, p));
                    p
                }
            };
            if vertex {
                gx2::shader::set_vertex_uniform_block(b.loc, b.size as u32, p as *const c_void)
            } else {
                gx2::shader::set_pixel_uniform_block(b.loc, b.size as u32, p as *const c_void)
            }
        }
        let mut samplers = [(0u32, 0u32); 8];
        let mut n = 0;
        for u in &l.uniforms {
            if let (Some(slot), true) = (u.sampler, n < 8) {
                samplers[n] = (slot, u.unit);
                n += 1
            }
        }
        for &(slot, unit) in &samplers[..n] {
            let id = self.units[unit as usize % 8];
            self.settle(id);
            let frame = self.frame;
            let Some(t) = self.textures.get_mut(&id) else {
                continue;
            };
            t.used = frame;
            let mut smp = Sampler::default();
            let clamp = |w: u32| {
                if w == CLAMP_TO_EDGE {
                    TexClampMode::Clamp
                } else {
                    TexClampMode::Wrap
                }
            };
            let filt = |f: u32| {
                if f == NEAREST {
                    TexXYFilterMode::Point
                } else {
                    TexXYFilterMode::Linear
                }
            };
            gx2::sampler::init_sampler(&mut smp, clamp(t.wrap[0]), filt(t.min));
            gx2::sampler::init_sampler_xy_filter(
                &mut smp,
                filt(t.mag),
                filt(t.min),
                TexAnisoRatio::None,
            );
            gx2::sampler::init_sampler_clamping(
                &mut smp,
                clamp(t.wrap[0]),
                clamp(t.wrap[1]),
                TexClampMode::Clamp,
            );
            gx2::texture::set_pixel_texture(&t.gx, slot);
            gx2::sampler::set_pixel_sampler(&smp, slot);
        }
        gx2::draw::draw_ex(PrimitiveMode::Triangles, count as u32, first as u32, 1);
    }

    /// Clear the bound framebuffer's colour and / or depth, within the scissor box when it is on (GL's clear), as a quad.
    unsafe fn clear(&mut self, mask: u32) {
        let saved = (
            self.program,
            self.blend,
            self.depth_test,
            self.depth_func,
            self.attribs,
            self.viewport,
        );
        let Some(tid) = self.target_tex() else { return };
        let (w, h) = self
            .textures
            .get(&tid)
            .map_or((0, 0), |t| (t.w as i32, t.h as i32));
        self.program = self.clear_prog;
        let (c, d) = (self.clear_color, self.clear_depth);
        if let Some(l) = self
            .programs
            .get_mut(&self.clear_prog)
            .and_then(|p| p.linked.as_mut())
        {
            set_uniform(l, "u_Colour", &[c[0], c[1], c[2], c[3]]);
            set_uniform(l, "u_Depth", &[d]);
        }
        let color = mask & COLOR_BUFFER_BIT != 0;
        let depth = mask & DEPTH_BUFFER_BIT != 0;
        self.blend = false;
        (self.depth_test, self.depth_func) = (depth, ALWAYS);
        self.attribs = [None; 8];
        self.attribs[0] = Some(Attrib {
            size: 2,
            stride: 8,
            offset: 0,
            buffer: u32::MAX,
        });
        self.viewport = [0, 0, w, h];
        let v: [f32; 12] = [
            -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0,
        ];
        let verts = self.arena_copy(bytes(&v), 0x40, InvalidateMode::CPU_ATTRIBUTE_BUFFER);
        let m = if color {
            ChannelMask::RGBA
        } else {
            ChannelMask(0)
        };
        let z = ChannelMask(0);
        gx2::registers::set_target_channel_masks(m, z, z, z, z, z, z, z);
        self.draw(TRIANGLES, 0, 6, Some(verts), Target::Bound);
        gx2::registers::set_target_channel_masks(ChannelMask::RGBA, z, z, z, z, z, z, z);
        (
            self.program,
            self.blend,
            self.depth_test,
            self.depth_func,
            self.attribs,
            self.viewport,
        ) = saved;
    }

    fn link(&mut self, p: u32) -> Result<Linked, String> {
        let prog = self.programs.get(&p).ok_or("no program")?;
        let src = |kind: u32| {
            prog.shaders
                .iter()
                .filter_map(|s| self.shaders.get(s))
                .find(|s| s.kind == kind)
                .map(|s| s.src.clone())
                .ok_or("a shader is missing")
        };
        let (vsrc, fsrc) = (src(VERTEX_SHADER)?, src(FRAGMENT_SHADER)?);
        let mut varyings = vec![];
        let vs_text = CString::new(glsl::translate(&vsrc, true, &prog.attribs, &mut varyings))
            .map_err(|e| e.to_string())?;
        let fs_text = CString::new(glsl::translate(&fsrc, false, &prog.attribs, &mut varyings))
            .map_err(|e| e.to_string())?;
        let c = compiler()?;
        let mut log = vec![0u8; 4096];
        let log_str = |l: &[u8]| {
            String::from_utf8_lossy(&l[..l.iter().position(|&b| b == 0).unwrap_or(l.len())])
                .into_owned()
        };
        let vs = unsafe {
            (c.vs)(
                vs_text.as_ptr(),
                log.as_mut_ptr().cast(),
                log.len() as i32,
                0,
            )
        };
        if vs.is_null() {
            return Err(format!("vertex shader: {}", log_str(&log)));
        }
        let ps = unsafe {
            (c.ps)(
                fs_text.as_ptr(),
                log.as_mut_ptr().cast(),
                log.len() as i32,
                0,
            )
        };
        if ps.is_null() {
            return Err(format!("fragment shader: {}", log_str(&log)));
        }
        unsafe {
            invalidate(
                InvalidateMode::CPU_SHADER,
                (*vs).program.cast(),
                (*vs).size as usize,
            );
            invalidate(
                InvalidateMode::CPU_SHADER,
                (*ps).program.cast(),
                (*ps).size as usize,
            );
        }
        Ok(unsafe { linked(vs, ps) })
    }
}

/// The uniform buffer CafeGLSL reads loose (not in a block) uniforms from, and its type id of a mat4.
const LOOSE_UNIFORMS: u32 = 15;
const MAT4: u32 = 29;

/// The program's uniform table and blocks from the compiled shaders' variable lists.
unsafe fn linked(vs: *mut VertexShader, ps: *mut PixelShader) -> Linked {
    let name = |p: *const c_char| CStr::from_ptr(p).to_string_lossy().into_owned();
    let mut uniforms: Vec<Uniform> = vec![];
    fn entry(uniforms: &mut Vec<Uniform>, n: String) -> &mut Uniform {
        let i = uniforms
            .iter()
            .position(|u| u.name == n)
            .unwrap_or_else(|| {
                uniforms.push(Uniform {
                    name: n,
                    vs: None,
                    ps: None,
                    sampler: None,
                    unit: 0,
                });
                uniforms.len() - 1
            });
        &mut uniforms[i]
    }
    // CafeGLSL puts loose uniforms in a block it doesn't list, read from buffer 15: their offsets are in bytes, each at least a vec4 apart
    // (a mat4 is 64 bytes); the block's size covers the last of them
    let block = |vars: &[gx2::shader::UniformVar]| {
        (!vars.is_empty()).then(|| {
            let size = vars
                .iter()
                .map(|v| v.offset as usize + if v.kind.0 == MAT4 { 64 } else { 16 })
                .max()
                .unwrap_or(0)
                .next_multiple_of(256);
            Block {
                loc: LOOSE_UNIFORMS,
                size,
                data: vec![0u32; size / 4],
                at: None,
            }
        })
    };
    let vs_vars = std::slice::from_raw_parts((*vs).uniform_vars, (*vs).uniform_var_count as usize);
    let ps_vars = std::slice::from_raw_parts((*ps).uniform_vars, (*ps).uniform_var_count as usize);
    for v in vs_vars {
        entry(&mut uniforms, name(v.name)).vs = Some(v.offset as usize / 4)
    }
    for v in ps_vars {
        entry(&mut uniforms, name(v.name)).ps = Some(v.offset as usize / 4)
    }
    for k in 0..(*ps).sampler_var_count as usize {
        let v = &*(*ps).sampler_vars.add(k);
        entry(&mut uniforms, name(v.name)).sampler = Some(v.location)
    }
    let locs = (0..(*vs).attrib_var_count as usize)
        .map(|k| (*(*vs).attrib_vars.add(k)).location)
        .filter(|&l| l < 8)
        .fold(0u8, |m, l| m | 1 << l);
    Linked {
        vs,
        ps,
        vs_block: block(vs_vars),
        ps_block: block(ps_vars),
        locs,
        uniforms,
        fetch: vec![],
    }
}

/// `v` into the uniform `name`'s place in each stage's block (offsets in 32-bit words).
fn set_uniform(l: &mut Linked, name: &str, v: &[f32]) {
    let Some(u) = l.uniforms.iter().find(|u| u.name == name) else {
        return;
    };
    let (vo, po) = (u.vs, u.ps);
    put(l, vo, po, v);
}

fn put(l: &mut Linked, vo: Option<usize>, po: Option<usize>, v: &[f32]) {
    for (off, block) in [(vo, &mut l.vs_block), (po, &mut l.ps_block)] {
        let (Some(o), Some(b)) = (off, block.as_mut()) else {
            continue;
        };
        for (i, x) in v.iter().enumerate() {
            // GX2 reads uniform blocks little-endian
            let le = x.to_bits().swap_bytes();
            if let Some(w) = b.data.get_mut(o + i) {
                if *w != le {
                    *w = le;
                    b.at = None
                }
            }
        }
    }
}

fn surface_of(st: &State, id: u32) -> Option<Surface> {
    st.textures.get(&id).map(|t| t.gx.surface)
}

/// glow's trait, so `gpu`'s `use glow::HasContext` keeps working.
pub trait HasContext {
    fn st(&self) -> std::cell::RefMut<'_, State>;
    unsafe fn create_program(&self) -> Result<Program, String> {
        let mut s = self.st();
        let id = s.id();
        s.programs.insert(id, Prog::default());
        Ok(Program(id))
    }
    unsafe fn create_shader(&self, kind: u32) -> Result<Shader, String> {
        let mut s = self.st();
        let id = s.id();
        s.shaders.insert(
            id,
            ShaderObj {
                kind,
                src: String::new(),
            },
        );
        Ok(Shader(id))
    }
    unsafe fn create_texture(&self) -> Result<Texture, String> {
        let mut s = self.st();
        let id = s.id();
        s.textures.insert(
            id,
            Tex {
                gx: GxTexture::default(),
                mem: None,
                w: 0,
                h: 0,
                luminance: false,
                min: LINEAR,
                mag: LINEAR,
                wrap: [0x2901; 2],
                cb: None,
                used: 0,
                gpu_written: false,
            },
        );
        Ok(Texture(id))
    }
    unsafe fn create_buffer(&self) -> Result<Buffer, String> {
        let mut s = self.st();
        let id = s.id();
        s.buffers.insert(id, None);
        Ok(Buffer(id))
    }
    unsafe fn create_framebuffer(&self) -> Result<Framebuffer, String> {
        let mut s = self.st();
        let id = s.id();
        s.fbs.insert(id, Fb::default());
        Ok(Framebuffer(id))
    }
    unsafe fn create_renderbuffer(&self) -> Result<Renderbuffer, String> {
        let mut s = self.st();
        let id = s.id();
        Ok(Renderbuffer(id))
    }
    // (its two compiled shaders stay allocated: only a failed set-up deletes a program)
    unsafe fn delete_program(&self, p: Program) {
        let mut s = self.st();
        if let Some(l) = s.programs.remove(&p.0).and_then(|p| p.linked) {
            s.retired.extend(l.fetch.into_iter().map(|f| f.2))
        }
    }
    unsafe fn delete_texture(&self, t: Texture) {
        let mut s = self.st();
        if let Some(mem) = s.textures.remove(&t.0).and_then(|t| t.mem) {
            s.retired.push(mem)
        }
    }
    unsafe fn delete_framebuffer(&self, f: Framebuffer) {
        self.st().fbs.remove(&f.0);
    }
    unsafe fn delete_renderbuffer(&self, r: Renderbuffer) {
        let mut s = self.st();
        if let Some(rb) = s.rbs.remove(&r.0) {
            s.retired.push(rb._mem)
        }
    }
    // no half-float targets here (only HDR / the brightness dim, neither on this target, ask): reported incomplete, so 8-bit is used
    unsafe fn check_framebuffer_status(&self, _target: u32) -> u32 {
        0
    }
    unsafe fn bind_framebuffer(&self, _target: u32, f: Option<Framebuffer>) {
        self.st().fb = f.map_or(0, |f| f.0)
    }
    unsafe fn bind_texture(&self, _target: u32, t: Option<Texture>) {
        let mut s = self.st();
        let u = s.unit;
        s.units[u] = t.map_or(0, |t| t.0)
    }
    unsafe fn bind_buffer(&self, _target: u32, b: Option<Buffer>) {
        self.st().buffer = b.map_or(0, |b| b.0)
    }
    unsafe fn bind_renderbuffer(&self, _target: u32, r: Option<Renderbuffer>) {
        self.st().renderbuffer = r.map_or(0, |r| r.0)
    }
    unsafe fn use_program(&self, p: Option<Program>) {
        self.st().program = p.map_or(0, |p| p.0)
    }
    unsafe fn enable(&self, cap: u32) {
        self.set_cap(cap, true)
    }
    unsafe fn disable(&self, cap: u32) {
        self.set_cap(cap, false)
    }
    unsafe fn set_cap(&self, cap: u32, on: bool) {
        let mut s = self.st();
        match cap {
            BLEND => s.blend = on,
            SCISSOR_TEST => s.scissor_on = on,
            DEPTH_TEST => s.depth_test = on,
            _ => {}
        }
    }
    unsafe fn get_uniform_location(&self, p: Program, name: &str) -> Option<UniformLocation> {
        let s = self.st();
        let l = s.programs.get(&p.0)?.linked.as_ref()?;
        l.uniforms
            .iter()
            .position(|u| u.name == name)
            .map(|i| UniformLocation(i as u32 + 1))
    }
    unsafe fn draw_arrays(&self, mode: u32, first: i32, count: i32) {
        self.st().draw(mode, first, count, None, Target::Bound)
    }
    unsafe fn viewport(&self, x: i32, y: i32, w: i32, h: i32) {
        self.st().viewport = [x, y, w, h]
    }
    unsafe fn scissor(&self, x: i32, y: i32, w: i32, h: i32) {
        self.st().scissor = [x, y, w, h]
    }
    unsafe fn uniform_1_i32(&self, l: Option<&UniformLocation>, x: i32) {
        let mut s = self.st();
        let p = s.program;
        let Some(l) = l else { return };
        let Some(link) = s.programs.get_mut(&p).and_then(|p| p.linked.as_mut()) else {
            return;
        };
        let Some(u) = link.uniforms.get_mut(l.0 as usize - 1) else {
            return;
        };
        if u.sampler.is_some() {
            u.unit = x as u32;
            return;
        }
        let (vo, po) = (u.vs, u.ps);
        // ints and bools are whole 32-bit words in the block
        put(link, vo, po, &[f32::from_bits(x as u32)]);
    }
    unsafe fn uniform_1_f32(&self, l: Option<&UniformLocation>, x: f32) {
        self.uniform_f32(l, &[x])
    }
    unsafe fn uniform_2_f32(&self, l: Option<&UniformLocation>, x: f32, y: f32) {
        self.uniform_f32(l, &[x, y])
    }
    unsafe fn uniform_3_f32(&self, l: Option<&UniformLocation>, x: f32, y: f32, z: f32) {
        self.uniform_f32(l, &[x, y, z])
    }
    unsafe fn uniform_4_f32(&self, l: Option<&UniformLocation>, x: f32, y: f32, z: f32, w: f32) {
        self.uniform_f32(l, &[x, y, z, w])
    }
    unsafe fn uniform_matrix_4_f32_slice(
        &self,
        l: Option<&UniformLocation>,
        _transpose: bool,
        v: &[f32],
    ) {
        self.uniform_f32(l, v)
    }
    unsafe fn uniform_f32(&self, l: Option<&UniformLocation>, v: &[f32]) {
        let mut s = self.st();
        let p = s.program;
        let Some(l) = l else { return };
        let Some(link) = s.programs.get_mut(&p).and_then(|p| p.linked.as_mut()) else {
            return;
        };
        let Some(u) = link.uniforms.get(l.0 as usize - 1) else {
            return;
        };
        let (vo, po) = (u.vs, u.ps);
        put(link, vo, po, v);
    }
    unsafe fn tex_parameter_i32(&self, _target: u32, parameter: u32, value: i32) {
        let mut s = self.st();
        let id = s.units[s.unit];
        let Some(t) = s.textures.get_mut(&id) else {
            return;
        };
        match parameter {
            TEXTURE_MIN_FILTER => t.min = value as u32,
            TEXTURE_MAG_FILTER => t.mag = value as u32,
            TEXTURE_WRAP_S => t.wrap[0] = value as u32,
            TEXTURE_WRAP_T => t.wrap[1] = value as u32,
            _ => {}
        }
    }
    unsafe fn tex_image_2d(
        &self,
        _target: u32,
        _level: i32,
        _internal: i32,
        w: i32,
        h: i32,
        _border: i32,
        format: u32,
        _ty: u32,
        px: PixelUnpackData,
    ) {
        let mut s = self.st();
        let id = s.units[s.unit];
        let luminance = format == LUMINANCE;
        let fmt = if luminance {
            SurfaceFormat::UNORM_R8
        } else {
            SurfaceFormat::UNORM_R8_G8_B8_A8
        };
        let mut sf = surface(
            w as u32,
            h as u32,
            fmt,
            SurfaceUse(SurfaceUse::TEXTURE.0 | SurfaceUse::COLOR_BUFFER.0),
            TileMode::LINEAR_ALIGNED,
        );
        let mem = Mem::new(sf.image_size as usize, sf.alignment as usize);
        sf.image = mem.ptr.cast();
        let Some(t) = s.textures.get_mut(&id) else {
            return;
        };
        let old = t.mem.replace(mem);
        t.gx = GxTexture {
            surface: sf,
            view_num_mips: 1,
            view_num_slices: 1,
            ..Default::default()
        };
        t.gx.comp_map = if luminance {
            ComponentSelection::new(Component::X, Component::X, Component::X, Component::One)
        } else {
            ComponentSelection::new(Component::X, Component::Y, Component::Z, Component::W)
        };
        gx2::texture::init_texture_regs(&mut t.gx);
        (t.w, t.h, t.luminance, t.cb, t.gpu_written) = (w as u32, h as u32, luminance, None, false);
        if let Some(old) = old {
            s.retired.push(old)
        }
        drop(s);
        if let PixelUnpackData::Slice(Some(data)) = px {
            self.tex_sub_image_2d(
                TEXTURE_2D,
                0,
                0,
                0,
                w,
                h,
                format,
                UNSIGNED_BYTE,
                PixelUnpackData::Slice(Some(data)),
            )
        } else {
            let s = self.st();
            if let Some(t) = s.textures.get(&id) {
                invalidate(
                    InvalidateMode::CPU_TEXTURE,
                    t.gx.surface.image as *const u8,
                    t.gx.surface.image_size as usize,
                )
            }
        }
    }
    unsafe fn tex_sub_image_2d(
        &self,
        _target: u32,
        _level: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: u32,
        _ty: u32,
        px: PixelUnpackData,
    ) {
        let PixelUnpackData::Slice(Some(data)) = px else {
            return;
        };
        let mut s = self.st();
        let id = s.units[s.unit];
        let whole = x == 0
            && y == 0
            && s.textures
                .get(&id)
                .is_some_and(|t| (t.w, t.h) == (w as u32, h as u32));
        s.writable(id, !whole);
        let align = s.unpack_align.max(1) as usize;
        let Some(t) = s.textures.get_mut(&id) else {
            return;
        };
        let src_bpp = match format {
            LUMINANCE => 1,
            RGB => 3,
            _ => 4,
        };
        let dst_bpp = if t.luminance { 1 } else { 4 };
        let src_row = (w as usize * src_bpp).next_multiple_of(align);
        let (pitch, base) = (
            t.gx.surface.pitch as usize * dst_bpp,
            t.gx.surface.image as *mut u8,
        );
        for row in 0..h as usize {
            let src = &data[row * src_row..][..w as usize * src_bpp];
            let dst = std::slice::from_raw_parts_mut(
                base.add((y as usize + row) * pitch + x as usize * dst_bpp),
                w as usize * dst_bpp,
            );
            if src_bpp == dst_bpp {
                dst.copy_from_slice(src)
            } else {
                for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(3)) {
                    d.copy_from_slice(&[s[0], s[1], s[2], 255])
                }
            }
        }
        invalidate(
            InvalidateMode::CPU_TEXTURE,
            base,
            t.gx.surface.image_size as usize,
        );
    }
    unsafe fn copy_tex_sub_image_2d(
        &self,
        _target: u32,
        _level: i32,
        xoff: i32,
        yoff: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) {
        let mut s = self.st();
        let (dst, Some(src)) = (s.units[s.unit], s.target_tex()) else {
            return;
        };
        s.settle(src);
        let (Some(from), Some(mut to)) = (surface_of(&s, src), surface_of(&s, dst)) else {
            return;
        };
        let rect = gx2::surface::Rect {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let at = gx2::surface::Point { x: xoff, y: yoff };
        gx2::surface::copy_ex(&from, 0, 0, &mut to, 0, 0, 1, &rect, &at);
        gx2::context::set_context_state(s.ctx.0);
        s.sent = Sent::default();
        let frame = s.frame;
        for id in [src, dst] {
            if let Some(t) = s.textures.get_mut(&id) {
                t.used = frame
            }
        }
        if let Some(t) = s.textures.get_mut(&dst) {
            t.gpu_written = true
        }
    }
    unsafe fn framebuffer_texture_2d(
        &self,
        _target: u32,
        _attachment: u32,
        _textarget: u32,
        t: Option<Texture>,
        _level: i32,
    ) {
        let mut s = self.st();
        let fb = s.fb;
        if let Some(f) = s.fbs.get_mut(&fb) {
            f.color = t.map(|t| t.0)
        }
    }
    unsafe fn framebuffer_renderbuffer(
        &self,
        _target: u32,
        _attachment: u32,
        _rbtarget: u32,
        r: Option<Renderbuffer>,
    ) {
        let mut s = self.st();
        let fb = s.fb;
        if let Some(f) = s.fbs.get_mut(&fb) {
            f.depth = r.map(|r| r.0)
        }
    }
    unsafe fn renderbuffer_storage(&self, _target: u32, _internal: u32, w: i32, h: i32) {
        let mut s = self.st();
        let id = s.renderbuffer;
        let mut sf = surface(
            w as u32,
            h as u32,
            SurfaceFormat::UNORM_R16,
            SurfaceUse::DEPTH_BUFFER,
            TileMode::DEFAULT,
        );
        let mem = Mem::new(sf.image_size as usize, sf.alignment as usize);
        sf.image = mem.ptr.cast();
        let mut db = DepthBuffer {
            surface: sf,
            view_num_slices: 1,
            depth_clear: 1.0,
            ..Default::default()
        };
        gx2::surface::init_depth_buffer_regs(&mut db);
        gx2::surface::init_depth_buffer_hi_z_enable(&mut db, 0);
        invalidate(InvalidateMode::CPU, mem.ptr, sf.image_size as usize);
        if let Some(old) = s.rbs.insert(id, Rb { db, _mem: mem }) {
            s.retired.push(old._mem)
        }
    }
    unsafe fn clear_color(&self, r: f32, g: f32, b: f32, a: f32) {
        self.st().clear_color = [r, g, b, a]
    }
    unsafe fn clear_depth_f32(&self, d: f32) {
        self.st().clear_depth = d
    }
    unsafe fn clear(&self, mask: u32) {
        self.st().clear(mask)
    }
    unsafe fn depth_func(&self, f: u32) {
        self.st().depth_func = f
    }
    unsafe fn active_texture(&self, unit: u32) {
        self.st().unit = (unit - TEXTURE0) as usize % 8
    }
    unsafe fn pixel_store_i32(&self, parameter: u32, value: i32) {
        if parameter == UNPACK_ALIGNMENT {
            self.st().unpack_align = value
        }
    }
    unsafe fn get_error(&self) -> u32 {
        NO_ERROR
    }
    unsafe fn blend_func(&self, src: u32, dst: u32) {
        self.blend_func_separate(src, dst, src, dst)
    }
    unsafe fn blend_func_separate(&self, src_rgb: u32, dst_rgb: u32, src_a: u32, dst_a: u32) {
        self.st().blend_func = [src_rgb, dst_rgb, src_a, dst_a]
    }
    unsafe fn buffer_data_u8_slice(&self, _target: u32, data: &[u8], _usage: u32) {
        let mut s = self.st();
        let b = s.buffer;
        let at = s.arena_copy(data, 0x40, InvalidateMode::CPU_ATTRIBUTE_BUFFER);
        s.buffers.insert(b, Some(at));
    }
    unsafe fn enable_vertex_attrib_array(&self, _index: u32) {}
    unsafe fn vertex_attrib_pointer_f32(
        &self,
        index: u32,
        size: i32,
        _ty: u32,
        _normalized: bool,
        stride: i32,
        offset: i32,
    ) {
        let mut s = self.st();
        let buffer = s.buffer;
        if let Some(a) = s.attribs.get_mut(index as usize) {
            *a = Some(Attrib {
                size,
                stride,
                offset,
                buffer,
            })
        }
    }
    unsafe fn shader_source(&self, sh: Shader, src: &str) {
        if let Some(x) = self.st().shaders.get_mut(&sh.0) {
            x.src = src.to_string()
        }
    }
    /// Compiled with the program (`link_program`), once the attribute slots are known.
    unsafe fn compile_shader(&self, _s: Shader) {}
    unsafe fn get_shader_compile_status(&self, _s: Shader) -> bool {
        true
    }
    unsafe fn get_shader_info_log(&self, _s: Shader) -> String {
        String::new()
    }
    unsafe fn attach_shader(&self, p: Program, sh: Shader) {
        if let Some(x) = self.st().programs.get_mut(&p.0) {
            x.shaders.push(sh.0)
        }
    }
    unsafe fn bind_attrib_location(&self, p: Program, index: u32, name: &str) {
        if let Some(x) = self.st().programs.get_mut(&p.0) {
            x.attribs.push((name.to_string(), index))
        }
    }
    unsafe fn link_program(&self, p: Program) {
        let mut s = self.st();
        let r = s.link(p.0);
        if let Some(x) = s.programs.get_mut(&p.0) {
            match r {
                Ok(l) => x.linked = Some(l),
                Err(e) => x.log = e,
            }
        }
    }
    unsafe fn get_program_link_status(&self, p: Program) -> bool {
        self.st()
            .programs
            .get(&p.0)
            .is_some_and(|x| x.linked.is_some())
    }
    unsafe fn get_program_info_log(&self, p: Program) -> String {
        self.st()
            .programs
            .get(&p.0)
            .map_or_else(String::new, |x| x.log.clone())
    }
    unsafe fn read_pixels(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        _format: u32,
        _ty: u32,
        px: PixelPackData,
    ) {
        let PixelPackData::Slice(Some(out)) = px else {
            return;
        };
        let mut s = self.st();
        let Some(id) = s.target_tex() else { return };
        s.settle(id);
        gx2::state::flush();
        gx2::event::draw_done();
        let Some(t) = s.textures.get(&id) else { return };
        let (base, pitch, size) = (
            t.gx.surface.image as *mut u8,
            t.gx.surface.pitch as usize * 4,
            t.gx.surface.image_size,
        );
        cache::dc_invalidate_range(base.cast(), size);
        for row in 0..h as usize {
            let src = std::slice::from_raw_parts(
                base.add((y as usize + row) * pitch + x as usize * 4),
                w as usize * 4,
            );
            if let Some(dst) = out.get_mut(row * w as usize * 4..(row + 1) * w as usize * 4) {
                dst.copy_from_slice(src)
            }
        }
    }
    unsafe fn get_parameter_i32(&self, parameter: u32) -> i32 {
        if parameter == MAX_TEXTURE_SIZE {
            8192
        } else {
            0
        }
    }
    unsafe fn flush(&self) {
        gx2::state::flush()
    }
    unsafe fn finish(&self) {
        gx2::state::flush();
        gx2::event::draw_done();
    }
}

impl HasContext for Context {
    fn st(&self) -> std::cell::RefMut<'_, State> {
        self.0.borrow_mut()
    }
}
