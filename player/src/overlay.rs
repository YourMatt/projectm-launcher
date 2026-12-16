//! The touch overlay: a translucent bar at the top of the screen with a close button at the
//! right (the top of the screen is the easy-to-reach part on this device). Drawn with plain
//! OpenGL on top of projectM's frame; no text yet.

use glow::HasContext;

const VERTEX: &str = r#"#version 330 core
layout(location = 0) in vec2 pos;
void main() { gl_Position = vec4(pos, 0.0, 1.0); }
"#;
const FRAGMENT: &str = r#"#version 330 core
uniform vec4 color;
out vec4 frag;
void main() { frag = color; }
"#;

pub struct Overlay {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    color: glow::UniformLocation,
}

/// Layout in drawable pixels, from the window's scale factor.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub bar: f32,
    /// Close button: x, y, size (square, top-right).
    pub close: (f32, f32, f32),
}

impl Layout {
    pub fn new(drawable: (u32, u32), scale: f32) -> Self {
        let (w, h) = (drawable.0 as f32, drawable.1 as f32);
        let bar = 64.0 * scale;
        let size = 56.0 * scale;
        let margin = (bar - size) / 2.0;
        Self { width: w, height: h, bar, close: (w - size - margin * 2.0, margin, size) }
    }

    /// True if a tap at (x, y) in drawable pixels hits the close button (with some slack).
    pub fn hits_close(&self, x: f32, y: f32) -> bool {
        let (cx, cy, s) = self.close;
        let slack = s * 0.25;
        x >= cx - slack && x <= cx + s + slack && y >= cy - slack && y <= cy + s + slack
    }
}

impl Overlay {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let program = gl.create_program()?;
            for (kind, src) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(gl.get_shader_info_log(s));
                }
                gl.attach_shader(program, s);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            let color = gl.get_uniform_location(program, "color").ok_or("no color uniform")?;
            let vao = gl.create_vertex_array()?;
            let vbo = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            gl.bind_vertex_array(None);
            Ok(Self { program, vao, vbo, color })
        }
    }

    /// Draws the bar into the default framebuffer. `opacity` 0..1 for fading.
    pub fn draw(&self, gl: &glow::Context, l: &Layout, opacity: f32) {
        // Pixel rectangle -> two triangles in normalized device coordinates (y down).
        let rect = |x: f32, y: f32, w: f32, h: f32| -> [f32; 12] {
            let (x0, x1) = (x / l.width * 2.0 - 1.0, (x + w) / l.width * 2.0 - 1.0);
            let (y0, y1) = (1.0 - y / l.height * 2.0, 1.0 - (y + h) / l.height * 2.0);
            [x0, y0, x1, y0, x1, y1, x0, y0, x1, y1, x0, y1]
        };
        // A thick line from a to b as a quad.
        let line = |a: (f32, f32), b: (f32, f32), t: f32| -> [f32; 12] {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).sqrt();
            let (nx, ny) = (-dy / len * t / 2.0, dx / len * t / 2.0);
            let p = |x: f32, y: f32| [x / l.width * 2.0 - 1.0, 1.0 - y / l.height * 2.0];
            let (q0, q1, q2, q3) = (p(a.0 + nx, a.1 + ny), p(b.0 + nx, b.1 + ny), p(b.0 - nx, b.1 - ny), p(a.0 - nx, a.1 - ny));
            [q0[0], q0[1], q1[0], q1[1], q2[0], q2[1], q0[0], q0[1], q2[0], q2[1], q3[0], q3[1]]
        };
        let (cx, cy, s) = l.close;
        let inset = s * 0.3;
        let shapes: [(&[f32], [f32; 4]); 4] = [
            (&rect(0.0, 0.0, l.width, l.bar), [0.0, 0.0, 0.0, 0.55]),
            (&rect(cx, cy, s, s), [1.0, 1.0, 1.0, 0.18]),
            (&line((cx + inset, cy + inset), (cx + s - inset, cy + s - inset), s * 0.08), [1.0, 1.0, 1.0, 0.95]),
            (&line((cx + s - inset, cy + inset), (cx + inset, cy + s - inset), s * 0.08), [1.0, 1.0, 1.0, 0.95]),
        ];
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.viewport(0, 0, l.width as i32, l.height as i32);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            for (verts, c) in shapes {
                let bytes: Vec<u8> = verts.iter().flat_map(|v| v.to_ne_bytes()).collect();
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STREAM_DRAW);
                gl.uniform_4_f32(Some(&self.color), c[0], c[1], c[2], c[3] * opacity);
                gl.draw_arrays(glow::TRIANGLES, 0, (verts.len() / 2) as i32);
            }
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.disable(glow::BLEND);
        }
    }
}
