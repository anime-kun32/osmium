//! The browser build's GL: the part of glow's API `gpu` uses, on the page's WebGL 1 context (WebGL 1 is OpenGL ES 2.0, the API stable
//! renders through on ANGLE). Objects are numbered handles into the game thread's tables (`web/thread.js`, `gl` imports); 0 is "none".
#![allow(clippy::missing_safety_doc, clippy::too_many_arguments)]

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

// object kinds of `create` / `delete`, in the page's table order
const PROGRAM: u32 = 0;
const SHADER: u32 = 1;
const TEXTURE: u32 = 2;
const BUFFER: u32 = 3;
const FRAMEBUFFER_: u32 = 4;
const RENDERBUFFER_: u32 = 5;

mod sys {
    #[link(wasm_import_module = "gl")]
    extern "C" {
        pub fn create(kind: u32, arg: u32) -> u32;
        pub fn delete(kind: u32, id: u32);
        pub fn bind_framebuffer(target: u32, id: u32);
        pub fn bind_texture(target: u32, id: u32);
        pub fn bind_buffer(target: u32, id: u32);
        pub fn bind_renderbuffer(target: u32, id: u32);
        pub fn use_program(id: u32);
        pub fn enable(cap: u32);
        pub fn disable(cap: u32);
        pub fn get_uniform_location(program: u32, name: *const u8, len: usize) -> u32;
        pub fn draw_arrays(mode: u32, first: i32, count: i32);
        pub fn viewport(x: i32, y: i32, w: i32, h: i32);
        pub fn scissor(x: i32, y: i32, w: i32, h: i32);
        pub fn uniform_1_i32(loc: u32, x: i32);
        pub fn uniform_1_f32(loc: u32, x: f32);
        pub fn uniform_2_f32(loc: u32, x: f32, y: f32);
        pub fn uniform_3_f32(loc: u32, x: f32, y: f32, z: f32);
        pub fn uniform_4_f32(loc: u32, x: f32, y: f32, z: f32, w: f32);
        pub fn uniform_matrix_4_f32(loc: u32, transpose: u32, v: *const f32, len: usize);
        pub fn tex_parameter_i32(target: u32, parameter: u32, value: i32);
        pub fn tex_image_2d(
            target: u32,
            level: i32,
            internal: i32,
            w: i32,
            h: i32,
            border: i32,
            format: u32,
            ty: u32,
            data: *const u8,
            len: usize,
        );
        pub fn tex_sub_image_2d(
            target: u32,
            level: i32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            format: u32,
            ty: u32,
            data: *const u8,
            len: usize,
        );
        pub fn copy_tex_sub_image_2d(
            target: u32,
            level: i32,
            xoff: i32,
            yoff: i32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
        );
        pub fn framebuffer_texture_2d(
            target: u32,
            attachment: u32,
            textarget: u32,
            texture: u32,
            level: i32,
        );
        pub fn framebuffer_renderbuffer(target: u32, attachment: u32, rbtarget: u32, rb: u32);
        pub fn renderbuffer_storage(target: u32, internal: u32, w: i32, h: i32);
        pub fn clear_color(r: f32, g: f32, b: f32, a: f32);
        pub fn clear_depth(d: f32);
        pub fn clear(mask: u32);
        pub fn depth_func(f: u32);
        pub fn active_texture(unit: u32);
        pub fn pixel_store_i32(parameter: u32, value: i32);
        pub fn get_error() -> u32;
        pub fn blend_func_separate(src_rgb: u32, dst_rgb: u32, src_a: u32, dst_a: u32);
        pub fn buffer_data(target: u32, data: *const u8, len: usize, usage: u32);
        pub fn enable_vertex_attrib_array(index: u32);
        pub fn vertex_attrib_pointer(
            index: u32,
            size: i32,
            ty: u32,
            normalized: u32,
            stride: i32,
            offset: i32,
        );
        pub fn shader_source(shader: u32, src: *const u8, len: usize);
        pub fn compile_shader(shader: u32);
        pub fn shader_status(shader: u32) -> u32;
        pub fn program_status(program: u32) -> u32;
        /// the info log into `buf`, its full byte length returned
        pub fn info_log(kind: u32, id: u32, buf: *mut u8, cap: usize) -> usize;
        pub fn attach_shader(program: u32, shader: u32);
        pub fn bind_attrib_location(program: u32, index: u32, name: *const u8, len: usize);
        pub fn link_program(program: u32);
        pub fn read_pixels(
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            format: u32,
            ty: u32,
            data: *mut u8,
            len: usize,
        );
        pub fn get_parameter_i32(parameter: u32) -> i32;
        pub fn flush();
        pub fn finish();
    }
}

/// The page's WebGL context (one per game thread; made by `window::Window::new`).
pub struct Context(());

impl Context {
    /// Only once the page's context exists.
    pub(crate) unsafe fn new() -> Self {
        Self(())
    }
}

fn made<T>(id: u32, f: impl FnOnce(u32) -> T, what: &str) -> Result<T, String> {
    if id == 0 {
        Err(format!("can't create a {what}"))
    } else {
        Ok(f(id))
    }
}
fn log(kind: u32, id: u32) -> String {
    let mut b = vec![0u8; 4096];
    let n = unsafe { sys::info_log(kind, id, b.as_mut_ptr(), b.len()) };
    if n > b.len() {
        b.resize(n, 0);
        unsafe { sys::info_log(kind, id, b.as_mut_ptr(), b.len()) };
    }
    b.truncate(n);
    String::from_utf8_lossy(&b).into_owned()
}
fn unpack(p: PixelUnpackData) -> (*const u8, usize) {
    match p {
        PixelUnpackData::Slice(Some(s)) => (s.as_ptr(), s.len()),
        _ => (std::ptr::null(), 0),
    }
}
fn loc(l: Option<&UniformLocation>) -> u32 {
    l.map_or(0, |l| l.0)
}

/// glow's trait, so `gpu`'s `use glow::HasContext` keeps working.
pub trait HasContext {
    unsafe fn create_program(&self) -> Result<Program, String> {
        made(sys::create(PROGRAM, 0), Program, "program")
    }
    unsafe fn create_shader(&self, kind: u32) -> Result<Shader, String> {
        made(sys::create(SHADER, kind), Shader, "shader")
    }
    unsafe fn create_texture(&self) -> Result<Texture, String> {
        made(sys::create(TEXTURE, 0), Texture, "texture")
    }
    unsafe fn create_buffer(&self) -> Result<Buffer, String> {
        made(sys::create(BUFFER, 0), Buffer, "buffer")
    }
    unsafe fn create_framebuffer(&self) -> Result<Framebuffer, String> {
        made(sys::create(FRAMEBUFFER_, 0), Framebuffer, "framebuffer")
    }
    unsafe fn create_renderbuffer(&self) -> Result<Renderbuffer, String> {
        made(sys::create(RENDERBUFFER_, 0), Renderbuffer, "renderbuffer")
    }
    unsafe fn delete_program(&self, p: Program) {
        sys::delete(PROGRAM, p.0)
    }
    unsafe fn delete_texture(&self, t: Texture) {
        sys::delete(TEXTURE, t.0)
    }
    unsafe fn delete_framebuffer(&self, f: Framebuffer) {
        sys::delete(FRAMEBUFFER_, f.0)
    }
    unsafe fn delete_renderbuffer(&self, r: Renderbuffer) {
        sys::delete(RENDERBUFFER_, r.0)
    }
    // no half-float targets here (only HDR / the brightness dim, neither on this target, ask): reported incomplete, so 8-bit is used
    unsafe fn check_framebuffer_status(&self, _target: u32) -> u32 {
        0
    }
    unsafe fn bind_framebuffer(&self, target: u32, f: Option<Framebuffer>) {
        sys::bind_framebuffer(target, f.map_or(0, |f| f.0))
    }
    unsafe fn bind_texture(&self, target: u32, t: Option<Texture>) {
        sys::bind_texture(target, t.map_or(0, |t| t.0))
    }
    unsafe fn bind_buffer(&self, target: u32, b: Option<Buffer>) {
        sys::bind_buffer(target, b.map_or(0, |b| b.0))
    }
    unsafe fn bind_renderbuffer(&self, target: u32, r: Option<Renderbuffer>) {
        sys::bind_renderbuffer(target, r.map_or(0, |r| r.0))
    }
    unsafe fn use_program(&self, p: Option<Program>) {
        sys::use_program(p.map_or(0, |p| p.0))
    }
    unsafe fn enable(&self, cap: u32) {
        sys::enable(cap)
    }
    unsafe fn disable(&self, cap: u32) {
        sys::disable(cap)
    }
    unsafe fn get_uniform_location(&self, p: Program, name: &str) -> Option<UniformLocation> {
        Some(sys::get_uniform_location(p.0, name.as_ptr(), name.len()))
            .filter(|&l| l != 0)
            .map(UniformLocation)
    }
    unsafe fn draw_arrays(&self, mode: u32, first: i32, count: i32) {
        sys::draw_arrays(mode, first, count)
    }
    unsafe fn viewport(&self, x: i32, y: i32, w: i32, h: i32) {
        sys::viewport(x, y, w, h)
    }
    unsafe fn scissor(&self, x: i32, y: i32, w: i32, h: i32) {
        sys::scissor(x, y, w, h)
    }
    unsafe fn uniform_1_i32(&self, l: Option<&UniformLocation>, x: i32) {
        sys::uniform_1_i32(loc(l), x)
    }
    unsafe fn uniform_1_f32(&self, l: Option<&UniformLocation>, x: f32) {
        sys::uniform_1_f32(loc(l), x)
    }
    unsafe fn uniform_2_f32(&self, l: Option<&UniformLocation>, x: f32, y: f32) {
        sys::uniform_2_f32(loc(l), x, y)
    }
    unsafe fn uniform_3_f32(&self, l: Option<&UniformLocation>, x: f32, y: f32, z: f32) {
        sys::uniform_3_f32(loc(l), x, y, z)
    }
    unsafe fn uniform_4_f32(&self, l: Option<&UniformLocation>, x: f32, y: f32, z: f32, w: f32) {
        sys::uniform_4_f32(loc(l), x, y, z, w)
    }
    unsafe fn uniform_matrix_4_f32_slice(
        &self,
        l: Option<&UniformLocation>,
        transpose: bool,
        v: &[f32],
    ) {
        sys::uniform_matrix_4_f32(loc(l), transpose as u32, v.as_ptr(), v.len())
    }
    unsafe fn tex_parameter_i32(&self, target: u32, parameter: u32, value: i32) {
        sys::tex_parameter_i32(target, parameter, value)
    }
    unsafe fn tex_image_2d(
        &self,
        target: u32,
        level: i32,
        internal: i32,
        w: i32,
        h: i32,
        border: i32,
        format: u32,
        ty: u32,
        px: PixelUnpackData,
    ) {
        let (p, n) = unpack(px);
        sys::tex_image_2d(target, level, internal, w, h, border, format, ty, p, n)
    }
    unsafe fn tex_sub_image_2d(
        &self,
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        px: PixelUnpackData,
    ) {
        let (p, n) = unpack(px);
        sys::tex_sub_image_2d(target, level, x, y, w, h, format, ty, p, n)
    }
    unsafe fn copy_tex_sub_image_2d(
        &self,
        target: u32,
        level: i32,
        xoff: i32,
        yoff: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) {
        sys::copy_tex_sub_image_2d(target, level, xoff, yoff, x, y, w, h)
    }
    unsafe fn framebuffer_texture_2d(
        &self,
        target: u32,
        attachment: u32,
        textarget: u32,
        t: Option<Texture>,
        level: i32,
    ) {
        sys::framebuffer_texture_2d(target, attachment, textarget, t.map_or(0, |t| t.0), level)
    }
    unsafe fn framebuffer_renderbuffer(
        &self,
        target: u32,
        attachment: u32,
        rbtarget: u32,
        r: Option<Renderbuffer>,
    ) {
        sys::framebuffer_renderbuffer(target, attachment, rbtarget, r.map_or(0, |r| r.0))
    }
    unsafe fn renderbuffer_storage(&self, target: u32, internal: u32, w: i32, h: i32) {
        sys::renderbuffer_storage(target, internal, w, h)
    }
    unsafe fn clear_color(&self, r: f32, g: f32, b: f32, a: f32) {
        sys::clear_color(r, g, b, a)
    }
    unsafe fn clear_depth_f32(&self, d: f32) {
        sys::clear_depth(d)
    }
    unsafe fn clear(&self, mask: u32) {
        sys::clear(mask)
    }
    unsafe fn depth_func(&self, f: u32) {
        sys::depth_func(f)
    }
    unsafe fn active_texture(&self, unit: u32) {
        sys::active_texture(unit)
    }
    unsafe fn pixel_store_i32(&self, parameter: u32, value: i32) {
        sys::pixel_store_i32(parameter, value)
    }
    unsafe fn get_error(&self) -> u32 {
        sys::get_error()
    }
    unsafe fn blend_func(&self, src: u32, dst: u32) {
        sys::blend_func_separate(src, dst, src, dst)
    }
    unsafe fn blend_func_separate(&self, src_rgb: u32, dst_rgb: u32, src_a: u32, dst_a: u32) {
        sys::blend_func_separate(src_rgb, dst_rgb, src_a, dst_a)
    }
    unsafe fn buffer_data_u8_slice(&self, target: u32, data: &[u8], usage: u32) {
        sys::buffer_data(target, data.as_ptr(), data.len(), usage)
    }
    unsafe fn enable_vertex_attrib_array(&self, index: u32) {
        sys::enable_vertex_attrib_array(index)
    }
    unsafe fn vertex_attrib_pointer_f32(
        &self,
        index: u32,
        size: i32,
        ty: u32,
        normalized: bool,
        stride: i32,
        offset: i32,
    ) {
        sys::vertex_attrib_pointer(index, size, ty, normalized as u32, stride, offset)
    }
    unsafe fn shader_source(&self, s: Shader, src: &str) {
        sys::shader_source(s.0, src.as_ptr(), src.len())
    }
    unsafe fn compile_shader(&self, s: Shader) {
        sys::compile_shader(s.0)
    }
    unsafe fn get_shader_compile_status(&self, s: Shader) -> bool {
        sys::shader_status(s.0) != 0
    }
    unsafe fn get_shader_info_log(&self, s: Shader) -> String {
        log(SHADER, s.0)
    }
    unsafe fn attach_shader(&self, p: Program, s: Shader) {
        sys::attach_shader(p.0, s.0)
    }
    unsafe fn bind_attrib_location(&self, p: Program, index: u32, name: &str) {
        sys::bind_attrib_location(p.0, index, name.as_ptr(), name.len())
    }
    unsafe fn link_program(&self, p: Program) {
        sys::link_program(p.0)
    }
    unsafe fn get_program_link_status(&self, p: Program) -> bool {
        sys::program_status(p.0) != 0
    }
    unsafe fn get_program_info_log(&self, p: Program) -> String {
        log(PROGRAM, p.0)
    }
    unsafe fn read_pixels(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        px: PixelPackData,
    ) {
        if let PixelPackData::Slice(Some(s)) = px {
            sys::read_pixels(x, y, w, h, format, ty, s.as_mut_ptr(), s.len())
        }
    }
    unsafe fn get_parameter_i32(&self, parameter: u32) -> i32 {
        sys::get_parameter_i32(parameter)
    }
    unsafe fn flush(&self) {
        sys::flush()
    }
    unsafe fn finish(&self) {
        sys::finish()
    }
}

impl HasContext for Context {}
