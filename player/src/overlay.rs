//! The touch controls, shown at the top of the screen after a tap (the easy-to-reach part on this
//! device): the preset's name at the left, and a heart and a close button at the right, over a
//! shade that keeps them readable on bright frames.
//!
//! Sizes follow the Figma board "Fullscreen player", whose pixels are 1.5 times the launcher's
//! (so a `ui_scale` of 1.5 draws them one to one). The controls are drawn with Cairo and Pango
//! into a picture whenever they change, and that picture is laid over projectM's frame.

use glow::HasContext;

/// The board's pixels per launcher pixel.
const BOARD_SCALE: f32 = 1.5;
/// Space around the controls, from the screen's edges.
const MARGIN: f32 = 50.0;
/// Between the name and the heart, and between the heart and the close button.
const GAP: f32 = 40.0;
const CLOSE_SIZE: f32 = 76.0;
const HEART_SIZE: (f32, f32) = (71.0, 62.0);
/// The room left for the shadow around each button in its picture.
const BUTTON_PADDING: f32 = 20.0;
const NAME_SIZE: f32 = 44.0;
const NAME_TRACKING: f32 = -0.8;
/// The shade's height; it fades from 55% black at the top to clear.
const SHADE_HEIGHT: f32 = 300.0;
const SHADE_OPACITY: f64 = 0.55;

const CLOSE_SVG: &[u8] = include_bytes!("../icons/close.svg");
const HEART_SVG: &[u8] = include_bytes!("../icons/heart.svg");
const HEART_FILLED_SVG: &[u8] = include_bytes!("../icons/heart-filled.svg");

const VERTEX: &str = r#"#version 330 core
layout(location = 0) in vec2 pos;
layout(location = 1) in vec2 uv;
out vec2 v_uv;
void main() { v_uv = uv; gl_Position = vec4(pos, 0.0, 1.0); }
"#;
const FRAGMENT: &str = r#"#version 330 core
uniform sampler2D picture;
uniform float opacity;
in vec2 v_uv;
out vec4 frag;
void main() { frag = texture(picture, v_uv).bgra * opacity; }
"#;

/// Where things are, in drawable pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    /// Drawable pixels per board pixel.
    scale: f32,
    /// Close button and heart: x, y, width, height.
    close: (f32, f32, f32, f32),
    heart: (f32, f32, f32, f32),
}

impl Layout {
    pub fn new(drawable: (u32, u32), ui_scale: f32) -> Self {
        let (width, height) = (drawable.0 as f32, drawable.1 as f32);
        let s = ui_scale / BOARD_SCALE;
        let middle = (MARGIN + CLOSE_SIZE / 2.0) * s;
        let close_x = width - (MARGIN + CLOSE_SIZE) * s;
        let close = (close_x, MARGIN * s, CLOSE_SIZE * s, CLOSE_SIZE * s);
        let (hw, hh) = (HEART_SIZE.0 * s, HEART_SIZE.1 * s);
        let heart = (close_x - GAP * s - hw, middle - hh / 2.0, hw, hh);
        Self { width, height, scale: s, close, heart }
    }

    pub fn hits_close(&self, x: f32, y: f32) -> bool {
        self.hits(self.close, x, y)
    }

    pub fn hits_heart(&self, x: f32, y: f32) -> bool {
        self.hits(self.heart, x, y)
    }

    /// With some slack around the button, short of reaching its neighbour.
    fn hits(&self, (bx, by, bw, bh): (f32, f32, f32, f32), x: f32, y: f32) -> bool {
        let slack = GAP / 2.0 * self.scale;
        x >= bx - slack && x <= bx + bw + slack && y >= by - slack && y <= by + bh + slack
    }

    /// The picture's height: the shade, which the controls sit within.
    fn band(&self) -> i32 {
        ((SHADE_HEIGHT * self.scale).ceil() as i32).clamp(1, self.height.max(1.0) as i32)
    }
}

/// What the controls show.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    layout: Layout,
    title: String,
    favorite: bool,
}

pub struct Overlay {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    texture: glow::Texture,
    opacity: glow::UniformLocation,
    title: String,
    favorite: bool,
    /// What the texture holds, once drawn.
    drawn: Option<Shown>,
}

impl Overlay {
    pub fn new(gl: &glow::Context, title: String, favorite: bool) -> Result<Self, String> {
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
            let opacity = gl.get_uniform_location(program, "opacity").ok_or("no opacity uniform")?;
            let vao = gl.create_vertex_array()?;
            let vbo = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 16, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 16, 8);
            gl.bind_vertex_array(None);
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.bind_texture(glow::TEXTURE_2D, None);
            Ok(Self { program, vao, vbo, texture, opacity, title, favorite, drawn: None })
        }
    }

    pub fn set_title(&mut self, title: String) {
        self.title = title;
    }

    pub fn favorite(&self) -> bool {
        self.favorite
    }

    pub fn set_favorite(&mut self, favorite: bool) {
        self.favorite = favorite;
    }

    /// Draws the controls into the default framebuffer, `opacity` 0..1 for fading.
    pub fn draw(&mut self, gl: &glow::Context, l: &Layout, opacity: f32) -> Result<(), String> {
        let shown = Shown { layout: *l, title: self.title.clone(), favorite: self.favorite };
        if self.drawn.as_ref() != Some(&shown) {
            let (pixels, width, height) = paint(&shown)?;
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    width,
                    height,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&pixels)),
                );
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            self.drawn = Some(shown);
        }

        // The band across the top, in normalized device coordinates, with the picture's top row
        // at the top of the screen.
        let bottom = 1.0 - l.band() as f32 / l.height * 2.0;
        #[rustfmt::skip]
        let quad: [f32; 24] = [
            -1.0, 1.0, 0.0, 0.0,   1.0, 1.0, 1.0, 0.0,   1.0, bottom, 1.0, 1.0,
            -1.0, 1.0, 0.0, 0.0,   1.0, bottom, 1.0, 1.0,   -1.0, bottom, 0.0, 1.0,
        ];
        let bytes: Vec<u8> = quad.iter().flat_map(|v| v.to_ne_bytes()).collect();
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.viewport(0, 0, l.width as i32, l.height as i32);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::BLEND);
            // The picture's colors are premultiplied by its alpha.
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.use_program(Some(self.program));
            gl.uniform_1_f32(Some(&self.opacity), opacity);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STREAM_DRAW);
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
            gl.disable(glow::BLEND);
        }
        Ok(())
    }
}

/// Paints the band across the top: the shade, the name and the buttons. Returns Cairo's pixels
/// (premultiplied, in the byte order B, G, R, A on this little-endian device), and their size.
fn paint(shown: &Shown) -> Result<(Vec<u8>, i32, i32), String> {
    let l = &shown.layout;
    let s = l.scale as f64;
    let (width, height) = (l.width.max(1.0) as i32, l.band());
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).map_err(|e| e.to_string())?;
    {
        let cr = cairo::Context::new(&surface).map_err(|e| e.to_string())?;

        let shade = cairo::LinearGradient::new(0.0, 0.0, 0.0, height as f64);
        shade.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, SHADE_OPACITY);
        shade.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0);
        cr.set_source(&shade).map_err(|e| e.to_string())?;
        cr.paint().map_err(|e| e.to_string())?;

        let heart = if shown.favorite { HEART_FILLED_SVG } else { HEART_SVG };
        button(&cr, heart, l.heart, s)?;
        button(&cr, CLOSE_SVG, l.close, s)?;

        // The name fills what's left of the row, and ends in "…" if it doesn't fit.
        let left = MARGIN as f64 * s;
        let room = l.heart.0 as f64 - GAP as f64 * s - left;
        if room > 0.0 && !shown.title.is_empty() {
            let text = pangocairo::functions::create_layout(&cr);
            let mut font = pango::FontDescription::from_string("Inter Variable Bold");
            font.set_absolute_size(NAME_SIZE as f64 * s * pango::SCALE as f64);
            text.set_font_description(Some(&font));
            let attributes = pango::AttrList::new();
            attributes.insert(pango::AttrInt::new_letter_spacing((NAME_TRACKING as f64 * s * pango::SCALE as f64) as i32));
            text.set_attributes(Some(&attributes));
            text.set_text(&shown.title);
            text.set_width((room * pango::SCALE as f64) as i32);
            text.set_ellipsize(pango::EllipsizeMode::End);
            text.set_single_paragraph_mode(true);
            let (_, logical) = text.pixel_extents();
            let middle = (MARGIN + CLOSE_SIZE / 2.0) as f64 * s;
            let top = middle - logical.height() as f64 / 2.0;
            name_shadow(&cr, &text, left, top + 2.0 * s, 8.0 * s)?;
            cr.set_source_rgb(0.949, 0.965, 0.984);
            cr.move_to(left, top);
            pangocairo::functions::show_layout(&cr, &text);
        }
    }
    surface.flush();
    let pixels = surface.data().map_err(|e| e.to_string())?.to_vec();
    Ok((pixels, width, height))
}

/// Draws one of the buttons' pictures so that the button itself fills `(x, y, w, h)`.
fn button(cr: &cairo::Context, svg: &[u8], (x, y, w, h): (f32, f32, f32, f32), s: f64) -> Result<(), String> {
    let pad = BUTTON_PADDING as f64 * s;
    let (pw, ph) = ((w as f64 + 2.0 * pad).round() as i32, (h as f64 + 2.0 * pad).round() as i32);
    let picture = svg_surface(svg, pw, ph)?;
    cr.set_source_surface(&picture, (x as f64 - pad).round(), (y as f64 - pad).round()).map_err(|e| e.to_string())?;
    cr.paint().map_err(|e| e.to_string())
}

/// An SVG drawn at `width` × `height`, through GdkPixbuf's SVG loader.
fn svg_surface(svg: &[u8], width: i32, height: i32) -> Result<cairo::ImageSurface, String> {
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(svg));
    let pixbuf = gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, width, height, false, None::<&gio::Cancellable>)
        .map_err(|e| format!("can't draw a button: {e}"))?;
    let pixbuf = if pixbuf.has_alpha() { pixbuf } else { pixbuf.add_alpha(false, 0, 0, 0).map_err(|e| e.to_string())? };
    let (w, h) = (pixbuf.width(), pixbuf.height());
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).map_err(|e| e.to_string())?;
    let stride = surface.stride() as usize;
    let from_stride = pixbuf.rowstride() as usize;
    let from = pixbuf.read_pixel_bytes();
    {
        let mut to = surface.data().map_err(|e| e.to_string())?;
        for row in 0..h as usize {
            for col in 0..w as usize {
                let p = &from[row * from_stride + col * 4..][..4];
                let a = p[3] as u32;
                let premultiply = |c: u8| ((c as u32 * a + 127) / 255) as u8;
                let q = &mut to[row * stride + col * 4..][..4];
                // Cairo's ARGB32, as bytes on a little-endian device.
                q.copy_from_slice(&[premultiply(p[2]), premultiply(p[1]), premultiply(p[0]), p[3]]);
            }
        }
    }
    Ok(surface)
}

/// The name's soft shadow: 75% black, blurred by `radius`, drawn at (x, y).
fn name_shadow(cr: &cairo::Context, text: &pango::Layout, x: f64, y: f64, radius: f64) -> Result<(), String> {
    let (_, ink) = text.pixel_extents();
    let pad = radius.ceil() as i32 * 2;
    let (w, h) = (ink.width() + pad * 2, ink.height() + pad * 2);
    if w <= 0 || h <= 0 {
        return Ok(());
    }
    let mut mask = cairo::ImageSurface::create(cairo::Format::A8, w, h).map_err(|e| e.to_string())?;
    {
        let m = cairo::Context::new(&mask).map_err(|e| e.to_string())?;
        m.move_to((pad - ink.x()) as f64, (pad - ink.y()) as f64);
        pangocairo::functions::show_layout(&m, text);
    }
    mask.flush();
    let stride = mask.stride() as usize;
    {
        let mut data = mask.data().map_err(|e| e.to_string())?;
        // Three box blurs come close to a Gaussian; Figma's radius is about twice the deviation.
        let r = ((radius / 2.0) * 1.7).round().max(1.0) as usize;
        for _ in 0..3 {
            box_blur(&mut data, w as usize, h as usize, stride, r);
        }
    }
    mask.mark_dirty();
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.75);
    cr.mask_surface(&mask, x + (ink.x() - pad) as f64, y + (ink.y() - pad) as f64).map_err(|e| e.to_string())
}

/// Blurs an 8-bit mask in place, across and then down, averaging `r` pixels each way (the edge
/// pixels standing in for those beyond it).
fn box_blur(data: &mut [u8], w: usize, h: usize, stride: usize, r: usize) {
    let mut line = vec![0u8; w.max(h)];
    let window = (2 * r + 1) as u32;
    let mut pass = |len: usize, at: &dyn Fn(usize) -> usize, data: &mut [u8]| {
        for (i, v) in line.iter_mut().enumerate().take(len) {
            *v = data[at(i)];
        }
        let px = |i: isize| line[i.clamp(0, len as isize - 1) as usize] as u32;
        let r = r as isize;
        let mut sum: u32 = (-r..=r).map(px).sum();
        for i in 0..len as isize {
            data[at(i as usize)] = (sum / window) as u8;
            sum = sum + px(i + r + 1) - px(i - r);
        }
    };
    for row in 0..h {
        pass(w, &|i| row * stride + i, data);
    }
    for col in 0..w {
        pass(h, &|i| i * stride + col, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_board_at_the_tablets_scale() {
        let l = Layout::new((2160, 1440), 1.5);
        assert_eq!(l.close, (2160.0 - 50.0 - 76.0, 50.0, 76.0, 76.0));
        // 40 px left of the close button, centered on the same line.
        assert_eq!(l.heart, (2034.0 - 40.0 - 71.0, 57.0, 71.0, 62.0));
        assert!(l.hits_close(2100.0, 90.0));
        assert!(l.hits_heart(1950.0, 90.0));
        assert!(!l.hits_heart(2100.0, 90.0));
        assert!(!l.hits_close(1000.0, 90.0));
    }

    #[test]
    fn blurring_keeps_a_flat_mask_flat() {
        let mut data = vec![200u8; 8 * 8];
        box_blur(&mut data, 8, 8, 8, 2);
        assert!(data.iter().all(|&v| (195..=200).contains(&v)), "{data:?}");
    }
}
