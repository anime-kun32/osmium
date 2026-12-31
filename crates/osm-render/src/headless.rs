//! A GL context without a window, for offline renders (the video export): an EGL device (a GPU, or Mesa's software one) made current
//! with no surface, and the game's own renderer (`gpu::Gpu`) drawing each frame into a texture that is read back.
use crate::{draw::Canvas, gpu::Gpu};
use glutin::{
    api::egl::{context::PossiblyCurrentContext, device::Device, display::Display},
    config::{ConfigSurfaceTypes, ConfigTemplateBuilder},
    context::{ContextApi, ContextAttributesBuilder, Version},
    prelude::*,
};
use osm_assets::Resources;

pub struct Headless {
    gpu: Gpu,
    _ctx: PossiblyCurrentContext,
    _display: Display,
}

impl Headless {
    /// The first hardware EGL device (one with a DRM render node), else any; GLES 2.0 like the game. Err: no EGL device here.
    pub fn new(res: &[&Resources]) -> Result<Self, String> {
        let mut devices: Vec<Device> = Device::query_devices()
            .map_err(|e| format!("no EGL devices: {e}"))?
            .collect();
        devices.sort_by_key(|d| d.drm_render_device_node_path().is_none());
        let display = devices
            .iter()
            .find_map(|d| unsafe { Display::with_device(d, None) }.ok())
            .ok_or("no EGL device display")?;
        let template = ConfigTemplateBuilder::new()
            .with_surface_type(ConfigSurfaceTypes::empty())
            .build();
        let config = unsafe { display.find_configs(template) }
            .map_err(|e| format!("no EGL config: {e}"))?
            .next()
            .ok_or("no EGL config")?;
        let attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(Some(Version::new(2, 0))))
            .build(None);
        let ctx = unsafe { display.create_context(&config, &attrs) }
            .map_err(|e| format!("no GLES context: {e}"))?
            .make_current_surfaceless()
            .map_err(|e| format!("can't use the GLES context: {e}"))?;
        let gl =
            unsafe { glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s)) };
        Ok(Self {
            gpu: Gpu::new(gl, res, false)?,
            _ctx: ctx,
            _display: display,
        })
    }

    /// The frame as RGBA bytes, bottom row first.
    pub fn frame(&mut self, cv: &Canvas) -> Vec<u8> {
        self.gpu.read_frame(cv)
    }

    /// The frame as YUV 4:2:0 planes (BT.709 limited range), converted on the GPU; None: not possible for its size here (`Gpu::read_yuv420`).
    pub fn frame_yuv420(&mut self, cv: &Canvas) -> Option<Vec<u8>> {
        self.gpu.read_yuv420(cv)
    }

    /// Frames summed with their weights (motion blur), as YUV 4:2:0 planes; None: not possible here (`Gpu::blend_yuv420`).
    pub fn blend_yuv420(&mut self, frames: &[(&Canvas, f32)]) -> Option<Vec<u8>> {
        self.gpu.blend_yuv420(frames)
    }
}
