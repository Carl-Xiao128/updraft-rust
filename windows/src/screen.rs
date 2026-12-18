//! Pictures of the main screen (GDI) and facts about the window in front.

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, RgbImage};
use updraft_core::desktop::Foreground;
use updraft_core::frame::{resized_size, tier, Frame};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, COLORONCOLOR, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetSystemMetrics, GetWindowTextW, GetWindowThreadProcessId, SM_CXSCREEN, SM_CYSCREEN};

pub fn screen_size() -> (i64, i64) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN) as i64, GetSystemMetrics(SM_CYSCREEN) as i64) }
}

/// The main screen drawn into `width` x `height` cells: 4 bytes each (blue, green, red, unused), top row first.
fn grab(width: i32, height: i32) -> Option<Vec<u8>> {
    let (sw, sh) = screen_size();
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let before = SelectObject(memory, bitmap.into());
        let drawn = if (width as i64, height as i64) == (sw, sh) {
            BitBlt(memory, 0, 0, width, height, Some(screen), 0, 0, SRCCOPY).is_ok()
        } else {
            SetStretchBltMode(memory, COLORONCOLOR); // sample, do not blend
            StretchBlt(memory, 0, 0, width, height, Some(screen), 0, 0, sw as i32, sh as i32, SRCCOPY).as_bool()
        };
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let rows = GetDIBits(memory, bitmap, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        SelectObject(memory, before);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        (drawn && rows == height).then_some(pixels)
    }
}

/// What the model is shown: the main screen, sized for the model's tier, as JPEG.
pub fn capture(tier_name: &str) -> Result<Frame, String> {
    let (sw, sh) = screen_size();
    let pixels = grab(sw as i32, sh as i32).ok_or("the screen could not be captured")?;
    let mut rgb = Vec::with_capacity(pixels.len() / 4 * 3);
    for px in pixels.chunks_exact(4) {
        rgb.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let mut picture = RgbImage::from_raw(sw as u32, sh as u32, rgb).ok_or("the screen could not be captured")?;
    let (max_edge, max_tokens) = tier(tier_name);
    let (w, h) = resized_size(sw, sh, max_edge, max_tokens);
    if (w, h) != (sw, sh) {
        picture = image::imageops::resize(&picture, w as u32, h as u32, FilterType::Triangle);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode(picture.as_raw(), w as u32, h as u32, ExtendedColorType::Rgb8)
        .map_err(|e| format!("the picture could not be encoded: {e}"))?;
    Ok(Frame { left: 0, top: 0, width: sw, height: sh, image_width: w, image_height: h, jpeg })
}

/// The main screen shrunk to w x h cells of 4 bytes, for telling whether the picture has changed.
pub fn sample(w: usize, h: usize) -> Option<Vec<u8>> {
    grab(w as i32, h as i32)
}

pub fn front_window() -> HWND {
    unsafe { GetForegroundWindow() }
}

/// The program's file name in lower case ("notepad.exe"), as the safety gate knows it.
fn process_name(pid: u32) -> String {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let found = QueryFullProcessImageNameW(process, PROCESS_NAME_FORMAT(0), PWSTR(buffer.as_mut_ptr()), &mut size).is_ok();
        let _ = CloseHandle(process);
        if !found {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        path.rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase()
    }
}

pub fn foreground() -> Foreground {
    unsafe {
        let window = GetForegroundWindow();
        let mut title = [0u16; 512];
        let length = GetWindowTextW(window, &mut title).max(0) as usize;
        let mut class = [0u16; 256];
        let class_length = GetClassNameW(window, &mut class).max(0) as usize;
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        Foreground {
            process: process_name(pid),
            title: String::from_utf16_lossy(&title[..length]),
            class: String::from_utf16_lossy(&class[..class_length]),
            window: (!window.is_invalid()).then_some(window.0 as i64),
        }
    }
}
