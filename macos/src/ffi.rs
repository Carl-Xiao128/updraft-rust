//! The system calls this layer uses (Core Graphics and the Accessibility API), declared by hand,
//! and one owned handle type for what they return.

#![allow(non_snake_case, non_upper_case_globals)]

use std::ffi::c_void;

use core_foundation::array::{CFArray, CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex, CFArrayRef};
use core_foundation::base::{CFGetTypeID, CFRelease, CFRetain, CFTypeRef, TCFType};
use core_foundation::boolean::{CFBooleanGetTypeID, CFBooleanRef};
use core_foundation::data::CFDataRef;
use core_foundation::dictionary::{CFDictionaryGetValue, CFDictionaryRef};
use core_foundation::number::{kCFNumberFloat64Type, kCFNumberSInt64Type, CFNumberGetTypeID, CFNumberGetValue, CFNumberRef};
use core_foundation::string::{CFString, CFStringGetTypeID, CFStringRef};

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

pub type CGEventRef = *mut c_void;
pub type CGImageRef = *mut c_void;
pub type AXUIElementRef = CFTypeRef;

// event kinds, buttons, fields, flags
pub const LEFT_DOWN: u32 = 1;
pub const LEFT_UP: u32 = 2;
pub const RIGHT_DOWN: u32 = 3;
pub const RIGHT_UP: u32 = 4;
pub const MOUSE_MOVED: u32 = 5;
pub const LEFT_DRAGGED: u32 = 6;
pub const OTHER_DOWN: u32 = 25;
pub const OTHER_UP: u32 = 26;
pub const HID_TAP: u32 = 0;
pub const FIELD_CLICK_STATE: u32 = 1;
pub const FIELD_USER_DATA: u32 = 42;
pub const FLAG_SHIFT: u64 = 0x2_0000;
pub const FLAG_CONTROL: u64 = 0x4_0000;
pub const FLAG_OPTION: u64 = 0x8_0000;
pub const FLAG_COMMAND: u64 = 0x10_0000;
pub const HID_SYSTEM_STATE: i32 = 1;
pub const SCROLL_UNIT_LINE: u32 = 1;
// window lists and pictures
pub const ON_SCREEN_ONLY: u32 = 1;
pub const EXCLUDE_DESKTOP: u32 = 16;
pub const NOMINAL_RESOLUTION: u32 = 16;
// accessibility values
pub const AX_POINT: u32 = 1;
pub const AX_SIZE: u32 = 2;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    pub fn CGEventCreate(source: *const c_void) -> CGEventRef;
    pub fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    pub fn CGEventCreateMouseEvent(source: *const c_void, kind: u32, at: CGPoint, button: u32) -> CGEventRef;
    pub fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> CGEventRef;
    pub fn CGEventCreateScrollWheelEvent2(source: *const c_void, units: u32, wheels: u32, wheel1: i32, wheel2: i32, wheel3: i32) -> CGEventRef;
    pub fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    pub fn CGEventSetFlags(event: CGEventRef, flags: u64);
    pub fn CGEventPost(tap: u32, event: CGEventRef);
    pub fn CGEventKeyboardSetUnicodeString(event: CGEventRef, length: std::ffi::c_ulong, text: *const u16);
    pub fn CGEventSourceFlagsState(state: i32) -> u64;

    pub fn CGMainDisplayID() -> u32;
    pub fn CGDisplayBounds(display: u32) -> CGRect;
    pub fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
    pub fn CGWindowListCreateImageFromArray(bounds: CGRect, windows: CFArrayRef, image_option: u32) -> CGImageRef;
    pub fn CGDisplayCreateImage(display: u32) -> CGImageRef;
    pub fn CGImageGetWidth(image: CGImageRef) -> usize;
    pub fn CGImageGetHeight(image: CGImageRef) -> usize;
    pub fn CGImageGetBytesPerRow(image: CGImageRef) -> usize;
    pub fn CGImageGetBitsPerPixel(image: CGImageRef) -> usize;
    pub fn CGImageGetDataProvider(image: CGImageRef) -> *mut c_void;
    pub fn CGDataProviderCopyData(provider: *mut c_void) -> CFDataRef;
    pub fn CGImageRelease(image: CGImageRef);
    pub fn CGPreflightScreenCaptureAccess() -> bool;
    pub fn CGRequestScreenCaptureAccess() -> bool;

    pub fn AXIsProcessTrusted() -> u8;
    pub fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    pub fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    pub fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    pub fn AXUIElementCopyAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: *mut CFTypeRef) -> i32;
    pub fn AXUIElementCopyMultipleAttributeValues(element: AXUIElementRef, attributes: CFArrayRef, options: u32, values: *mut CFArrayRef) -> i32;
    pub fn AXUIElementCopyElementAtPosition(application: AXUIElementRef, x: f32, y: f32, element: *mut AXUIElementRef) -> i32;
    pub fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> i32;
    pub fn AXUIElementIsAttributeSettable(element: AXUIElementRef, attribute: CFStringRef, settable: *mut u8) -> i32;
    pub fn AXUIElementSetAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: CFTypeRef) -> i32;
    pub fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, seconds: f32) -> i32;
    pub fn AXValueGetTypeID() -> usize;
    pub fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> u8;
}

extern "C" {
    fn CFBooleanGetValue(boolean: CFBooleanRef) -> u8;
    pub fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

/// Something the system handed over that this program now owns: released when dropped.
pub struct Cf(CFTypeRef);

// The accessibility and Core Foundation objects used here may be used from any thread, one at a time.
unsafe impl Send for Cf {}

impl Drop for Cf {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

impl Clone for Cf {
    fn clone(&self) -> Self {
        Cf(unsafe { CFRetain(self.0) })
    }
}

impl Cf {
    /// Takes over something a "Create" or "Copy" call returned. None for a null answer.
    pub fn owned(ptr: CFTypeRef) -> Option<Cf> {
        (!ptr.is_null()).then_some(Cf(ptr))
    }

    /// Keeps something that is only on loan (a "Get" call, an item of an array).
    pub fn kept(ptr: CFTypeRef) -> Option<Cf> {
        (!ptr.is_null()).then(|| Cf(unsafe { CFRetain(ptr) }))
    }

    pub fn ptr(&self) -> CFTypeRef {
        self.0
    }

    fn is(&self, type_id: usize) -> bool {
        unsafe { CFGetTypeID(self.0) == type_id }
    }

    pub fn string(&self) -> Option<String> {
        self.is(unsafe { CFStringGetTypeID() }).then(|| unsafe { CFString::wrap_under_get_rule(self.0 as CFStringRef) }.to_string())
    }

    pub fn flag(&self) -> Option<bool> {
        if self.is(unsafe { CFBooleanGetTypeID() }) {
            return Some(unsafe { CFBooleanGetValue(self.0 as CFBooleanRef) } != 0);
        }
        self.integer().map(|n| n != 0)
    }

    pub fn integer(&self) -> Option<i64> {
        let mut n = 0i64;
        (self.is(unsafe { CFNumberGetTypeID() }) && unsafe { CFNumberGetValue(self.0 as CFNumberRef, kCFNumberSInt64Type, (&mut n as *mut i64).cast()) })
            .then_some(n)
    }

    pub fn number(&self) -> Option<f64> {
        let mut n = 0f64;
        (self.is(unsafe { CFNumberGetTypeID() }) && unsafe { CFNumberGetValue(self.0 as CFNumberRef, kCFNumberFloat64Type, (&mut n as *mut f64).cast()) })
            .then_some(n)
    }

    /// The items of an array, each kept; empty when this is not an array.
    pub fn items(&self, most: usize) -> Vec<Cf> {
        if !self.is(unsafe { CFArrayGetTypeID() }) {
            return Vec::new();
        }
        let array = self.0 as CFArrayRef;
        let count = unsafe { CFArrayGetCount(array) }.max(0) as usize;
        (0..count.min(most)).filter_map(|i| Cf::kept(unsafe { CFArrayGetValueAtIndex(array, i as isize) })).collect()
    }

    /// The value under a text key of a dictionary, kept.
    pub fn entry(&self, key: &str) -> Option<Cf> {
        let key = CFString::new(key);
        Cf::kept(unsafe { CFDictionaryGetValue(self.0 as CFDictionaryRef, key.as_CFTypeRef()) })
    }

    pub fn point(&self) -> Option<(f64, f64)> {
        let mut p = CGPoint::default();
        (self.is(unsafe { AXValueGetTypeID() }) && unsafe { AXValueGetValue(self.0, AX_POINT, (&mut p as *mut CGPoint).cast()) } != 0).then_some((p.x, p.y))
    }

    pub fn size(&self) -> Option<(f64, f64)> {
        let mut s = CGSize::default();
        (self.is(unsafe { AXValueGetTypeID() }) && unsafe { AXValueGetValue(self.0, AX_SIZE, (&mut s as *mut CGSize).cast()) } != 0).then_some((s.width, s.height))
    }
}

/// An attribute of an accessibility element, or None when it has none.
pub fn attribute(element: &Cf, name: &str) -> Option<Cf> {
    let name = CFString::new(name);
    let mut value: CFTypeRef = std::ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(element.ptr(), name.as_concrete_TypeRef(), &mut value) };
    if err == 0 {
        Cf::owned(value)
    } else {
        None
    }
}

/// Several attributes in one call to the other program; one answer per name, in order.
pub fn attributes(element: &Cf, names: &[&str]) -> Vec<Option<Cf>> {
    let wanted: Vec<CFString> = names.iter().map(|n| CFString::new(n)).collect();
    let wanted = CFArray::from_CFTypes(&wanted);
    let mut values: CFArrayRef = std::ptr::null();
    let err = unsafe { AXUIElementCopyMultipleAttributeValues(element.ptr(), wanted.as_concrete_TypeRef(), 0, &mut values) };
    match Cf::owned(values as CFTypeRef) {
        Some(values) if err == 0 => {
            let mut found: Vec<Option<Cf>> = values.items(names.len()).into_iter().map(Some).collect();
            found.resize_with(names.len(), || None);
            found
        }
        _ => names.iter().map(|_| None).collect(),
    }
}

pub fn set_attribute(element: &Cf, name: &str, value: CFTypeRef) -> bool {
    let name = CFString::new(name);
    unsafe { AXUIElementSetAttributeValue(element.ptr(), name.as_concrete_TypeRef(), value) == 0 }
}
