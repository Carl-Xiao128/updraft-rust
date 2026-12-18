//! Pictures of the screen and facts about the window in front. Every coordinate is a point of the
//! global display space (origin: top left of the main display), on Retina screens too.

use std::ffi::c_void;

use core_foundation::array::CFArrayCreate;
use core_foundation::base::CFTypeRef;
use core_foundation::data::{CFDataGetBytePtr, CFDataGetLength, CFDataRef};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, RgbImage};
use updraft_core::frame::{resized_size, tier, Frame};

use crate::ffi::*;

/// Pixels of part of the screen: 4 bytes each (blue, green, red, unused), `row` bytes a line.
pub struct Shot {
    pub width: usize,
    pub height: usize,
    pub row: usize,
    pub bgra: Vec<u8>,
}

pub fn screen_size() -> (i64, i64) {
    let size = unsafe { CGDisplayBounds(CGMainDisplayID()) }.size;
    (size.width as i64, size.height as i64)
}

fn windows(option: u32) -> Vec<Cf> {
    Cf::owned(unsafe { CGWindowListCopyWindowInfo(option, 0) } as CFTypeRef).map(|list| list.items(usize::MAX)).unwrap_or_default()
}

fn shot_of(image: CGImageRef) -> Option<Shot> {
    if image.is_null() {
        return None;
    }
    let shot = unsafe {
        let (width, height, row, bits) = (CGImageGetWidth(image), CGImageGetHeight(image), CGImageGetBytesPerRow(image), CGImageGetBitsPerPixel(image));
        let data = Cf::owned(CGDataProviderCopyData(CGImageGetDataProvider(image)) as CFTypeRef);
        CGImageRelease(image);
        let data = data?;
        let bytes = std::slice::from_raw_parts(CFDataGetBytePtr(data.ptr() as CFDataRef), CFDataGetLength(data.ptr() as CFDataRef).max(0) as usize);
        (bits == 32 && bytes.len() >= row * height && row >= width * 4).then(|| Shot { width, height, row, bgra: bytes.to_vec() })
    };
    shot.filter(|s| s.width > 0 && s.height > 0)
}

/// A picture of part of the screen at one pixel a point, without the windows of the processes in
/// `leave_out`. Falls back to the whole main display at full resolution where the system refuses.
pub fn grab(left: i64, top: i64, width: i64, height: i64, leave_out: &[i32]) -> Option<Shot> {
    let ids: Vec<*const c_void> = windows(ON_SCREEN_ONLY)
        .iter()
        .filter(|w| !w.entry("kCGWindowOwnerPID").and_then(|p| p.integer()).is_some_and(|pid| leave_out.contains(&(pid as i32))))
        .filter_map(|w| w.entry("kCGWindowNumber")?.integer())
        .map(|id| id as usize as *const c_void)
        .collect();
    let rect = CGRect { origin: CGPoint { x: left as f64, y: top as f64 }, size: CGSize { width: width as f64, height: height as f64 } };
    let image = unsafe {
        // the array holds bare window numbers, not objects: no callbacks
        let list = Cf::owned(CFArrayCreate(std::ptr::null(), ids.as_ptr(), ids.len() as isize, std::ptr::null()) as CFTypeRef)?;
        CGWindowListCreateImageFromArray(rect, list.ptr() as _, NOMINAL_RESOLUTION)
    };
    shot_of(image).or_else(|| shot_of(unsafe { CGDisplayCreateImage(CGMainDisplayID()) }))
}

fn rgb(shot: &Shot) -> RgbImage {
    let mut out = Vec::with_capacity(shot.width * shot.height * 3);
    for line in shot.bgra.chunks(shot.row).take(shot.height) {
        for px in line[..shot.width * 4].chunks_exact(4) {
            out.extend_from_slice(&[px[2], px[1], px[0]]);
        }
    }
    RgbImage::from_raw(shot.width as u32, shot.height as u32, out).expect("sized above")
}

/// What the model is shown: the main display, sized for the model's tier, as JPEG.
pub fn capture(tier_name: &str, leave_out: &[i32]) -> Result<Frame, String> {
    let (sw, sh) = screen_size();
    let shot = grab(0, 0, sw, sh, leave_out).ok_or("the screen could not be captured")?;
    let (max_edge, max_tokens) = tier(tier_name);
    let (w, h) = resized_size(shot.width as i64, shot.height as i64, max_edge, max_tokens);
    let mut picture = rgb(&shot);
    if (w as usize, h as usize) != (shot.width, shot.height) {
        picture = image::imageops::resize(&picture, w as u32, h as u32, FilterType::Triangle);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode(picture.as_raw(), w as u32, h as u32, ExtendedColorType::Rgb8)
        .map_err(|e| format!("the picture could not be encoded: {e}"))?;
    Ok(Frame { left: 0, top: 0, width: sw, height: sh, image_width: w, image_height: h, jpeg })
}

/// The main screen shrunk to w x h cells of 4 bytes, for telling whether the picture has changed.
pub fn sample(w: usize, h: usize, leave_out: &[i32]) -> Option<Vec<u8>> {
    let (sw, sh) = screen_size();
    let shot = grab(0, 0, sw, sh, leave_out)?;
    let pick = |i: usize, n: usize, size: usize| if n > 1 { i * (size - 1) / (n - 1) } else { 0 };
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let line = pick(y, h, shot.height) * shot.row;
        for x in 0..w {
            let at = line + pick(x, w, shot.width) * 4;
            out.extend_from_slice(&shot.bgra[at..at + 4]);
        }
    }
    Some(out)
}

/// (process id, window number, owner's name) of the frontmost ordinary window.
pub fn front_window() -> Option<(i32, i64, String)> {
    windows(ON_SCREEN_ONLY | EXCLUDE_DESKTOP).into_iter().find_map(|w| {
        let layer = w.entry("kCGWindowLayer").and_then(|l| l.integer()).unwrap_or(1);
        let alpha = w.entry("kCGWindowAlpha").and_then(|a| a.number()).unwrap_or(1.0);
        (layer == 0 && alpha > 0.0).then(|| {
            (
                w.entry("kCGWindowOwnerPID").and_then(|p| p.integer()).unwrap_or(0) as i32,
                w.entry("kCGWindowNumber").and_then(|n| n.integer()).unwrap_or(0),
                w.entry("kCGWindowOwnerName").and_then(|n| n.string()).unwrap_or_default(),
            )
        })
    })
}
