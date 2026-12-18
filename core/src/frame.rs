//! The picture the model is shown, and the mapping between its pixels and screen pixels.
//! A port of the maths in `updraft/screen.py`; capturing the screen is the system layer's job.

use crate::round_half_even;

/// (longest edge, most visual tokens) by vision tier. A model resizes anything larger on its side,
/// which would silently shift every coordinate, so the picture is sized to fit before it is sent.
pub fn tier(name: &str) -> (i64, i64) {
    match name {
        "high" => (2576, 4784),
        _ => (1568, 1568),
    }
}

/// The largest size with the same proportions that fits both limits (28-pixel patches).
pub fn resized_size(width: i64, height: i64, max_edge: i64, max_tokens: i64) -> (i64, i64) {
    let patches = |v: i64| (v + 27) / 28;
    let fits = |w: i64, h: i64| patches(w) * 28 <= max_edge && patches(h) * 28 <= max_edge && patches(w) * patches(h) <= max_tokens;
    if fits(width, height) {
        return (width, height);
    }
    if height > width {
        let (h, w) = resized_size(height, width, max_edge, max_tokens);
        return (w, h);
    }
    let aspect = width as f64 / height as f64;
    let other = |w: i64| round_half_even(w as f64 / aspect).max(1);
    let (mut lo, mut hi) = (1, width);
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if fits(mid, other(mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo, other(lo))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// Screen position of the captured monitor, and its size in screen pixels.
    pub left: i64,
    pub top: i64,
    pub width: i64,
    pub height: i64,
    /// Size of the picture the model sees.
    pub image_width: i64,
    pub image_height: i64,
    /// The picture as JPEG; empty when there is none (a pretend desktop).
    pub jpeg: Vec<u8>,
}

impl Frame {
    /// A frame with no picture, for tests and the pretend desktop: nothing is captured.
    pub fn fake(width: i64, height: i64, tier_name: &str) -> Frame {
        let (max_edge, max_tokens) = tier(tier_name);
        let (w, h) = resized_size(width, height, max_edge, max_tokens);
        Frame { left: 0, top: 0, width, height, image_width: w, image_height: h, jpeg: Vec::new() }
    }

    pub fn size(&self) -> (i64, i64) {
        (self.image_width, self.image_height)
    }

    pub fn to_screen(&self, x: f64, y: f64) -> (i64, i64) {
        let (w, h) = (self.image_width as f64, self.image_height as f64);
        let x = x.max(0.0).min(w - 1.0);
        let y = y.max(0.0).min(h - 1.0);
        (
            self.left + round_half_even((x + 0.5) * self.width as f64 / w - 0.5),
            self.top + round_half_even((y + 0.5) * self.height as f64 / h - 0.5),
        )
    }

    pub fn to_image(&self, sx: i64, sy: i64) -> (i64, i64) {
        (
            round_half_even(((sx - self.left) * self.image_width) as f64 / self.width as f64),
            round_half_even(((sy - self.top) * self.image_height) as f64 / self.height as f64),
        )
    }

    pub fn contains_screen(&self, sx: i64, sy: i64) -> bool {
        self.left <= sx && sx < self.left + self.width && self.top <= sy && sy < self.top + self.height
    }

    /// The picture for a model, or None when this frame has none.
    pub fn jpeg_b64(&self) -> Option<String> {
        (!self.jpeg.is_empty()).then(|| base64(&self.jpeg))
    }
}

pub fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}
