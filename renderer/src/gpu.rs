//! Offscreen OpenGL: EGL surfaceless display + pbuffer, OpenGL 3.3 core. Also GPU timestamps
//! and frame readback.

use glow::HasContext;
use khronos_egl as egl;
use std::ffi::c_void;

const PLATFORM_SURFACELESS_MESA: egl::Enum = 0x31DD;

type GetQueryObjectUi64v = unsafe extern "system" fn(id: u32, pname: u32, params: *mut u64);

pub struct Gpu {
    egl: egl::Instance<egl::Static>,
    display: egl::Display,
    surface: egl::Surface,
    context: egl::Context,
    pub gl: glow::Context,
    get_query_u64: GetQueryObjectUi64v,
    queries: [glow::Query; 2],
    width: i32,
    height: i32,
}

impl Gpu {
    pub fn new(width: i32, height: i32) -> Result<Self, String> {
        let egl = egl::Instance::new(egl::Static);
        let display = unsafe { egl.get_platform_display(PLATFORM_SURFACELESS_MESA, egl::DEFAULT_DISPLAY, &[egl::ATTRIB_NONE]) }
            .map_err(|e| format!("EGL surfaceless display: {e}"))?;
        egl.initialize(display).map_err(|e| format!("eglInitialize: {e}"))?;
        let config = egl
            .choose_first_config(
                display,
                &[
                    egl::SURFACE_TYPE, egl::PBUFFER_BIT,
                    egl::RENDERABLE_TYPE, egl::OPENGL_BIT,
                    egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8, egl::ALPHA_SIZE, 8,
                    egl::DEPTH_SIZE, 24,
                    egl::NONE,
                ],
            )
            .map_err(|e| format!("eglChooseConfig: {e}"))?
            .ok_or("no suitable EGL config")?;
        let surface = egl
            .create_pbuffer_surface(display, config, &[egl::WIDTH, width, egl::HEIGHT, height, egl::NONE])
            .map_err(|e| format!("pbuffer {width}x{height}: {e}"))?;
        egl.bind_api(egl::OPENGL_API).map_err(|e| format!("eglBindAPI: {e}"))?;
        let context = egl
            .create_context(
                display,
                config,
                None,
                &[
                    egl::CONTEXT_MAJOR_VERSION, 3,
                    egl::CONTEXT_MINOR_VERSION, 3,
                    egl::CONTEXT_OPENGL_PROFILE_MASK, egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
                    egl::NONE,
                ],
            )
            .map_err(|e| format!("OpenGL 3.3 core context: {e}"))?;
        egl.make_current(display, Some(surface), Some(surface), Some(context))
            .map_err(|e| format!("eglMakeCurrent: {e}"))?;

        let load = |name: &str| egl.get_proc_address(name).map_or(std::ptr::null(), |f| f as *const c_void);
        let gl = unsafe { glow::Context::from_loader_function(load) };
        let ptr = load("glGetQueryObjectui64v");
        if ptr.is_null() {
            return Err("glGetQueryObjectui64v not available".into());
        }
        let get_query_u64 = unsafe { std::mem::transmute::<*const c_void, GetQueryObjectUi64v>(ptr) };
        let queries = unsafe { [gl.create_query()?, gl.create_query()?] };
        Ok(Self { egl, display, surface, context, gl, get_query_u64, queries, width, height })
    }

    pub fn renderer_name(&self) -> String {
        unsafe { format!("{} | {}", self.gl.get_parameter_string(glow::RENDERER), self.gl.get_parameter_string(glow::VERSION)) }
    }

    /// Records a GPU timestamp before (`which` = 0) or after (1) the work being measured.
    pub fn timestamp(&self, which: usize) {
        unsafe { self.gl.query_counter(self.queries[which], glow::TIMESTAMP) };
    }

    /// GPU time between the two timestamps in milliseconds; waits for the GPU. `None` if the
    /// driver returned an implausible value (seen occasionally on this GPU).
    pub fn elapsed_ms(&self) -> Option<f64> {
        let mut t = [0u64; 2];
        for (i, q) in self.queries.iter().enumerate() {
            unsafe { (self.get_query_u64)(q.0.get(), glow::QUERY_RESULT, &mut t[i]) };
        }
        (t[1] >= t[0] && t[1] - t[0] < 10_000_000_000).then(|| (t[1] - t[0]) as f64 / 1e6)
    }

    pub fn finish(&self) {
        unsafe { self.gl.finish() };
    }

    /// Reads the frame as RGBA, bottom row first (OpenGL order).
    pub fn read_rgba(&self, buf: &mut [u8]) {
        unsafe {
            // libprojectM leaves one of its internal buffers bound for reading after a frame;
            // read the default framebuffer, which holds the final (composited) image.
            self.gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
            self.gl.read_pixels(0, 0, self.width, self.height, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(buf)));
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            for q in self.queries {
                self.gl.delete_query(q);
            }
        }
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_context(self.display, self.context);
        let _ = self.egl.destroy_surface(self.display, self.surface);
        let _ = self.egl.terminate(self.display);
    }
}
