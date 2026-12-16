// SPDX-License-Identifier: AGPL-3.0-or-later

//! Draws the page as often as the screen refreshes in `WebKitGTK`, which
//! stays near 60 times a second on a faster screen for two reasons. One is a
//! feature of `WebKit`, turned off for each window. The other is a driver that
//! cannot wait for the screen (NVIDIA's), where `WebKit` 2.54 falls back to a
//! fixed timer: the call is answered here instead, at the screen's own rate.
//! `WebKit`'s main branch no longer has that timer, the second part can go
//! once every supported version is past it.

#![cfg(target_os = "linux")]

use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use webkit2gtk::WebView;
use webkit2gtk::glib::object::ObjectType;

/// WebKit's name for updating the page near 60 times a second on a faster screen.
const NEAR_60: &CStr = c"PreferPageRenderingUpdatesNear60FPS";

unsafe extern "C" {
    fn webkit_web_view_get_settings(view: *mut c_void) -> *mut c_void;
    fn webkit_settings_get_all_features() -> *mut c_void;
    fn webkit_settings_set_feature_enabled(settings: *mut c_void, feature: *mut c_void, on: c_int);
    fn webkit_feature_list_get_length(list: *mut c_void) -> usize;
    fn webkit_feature_list_get(list: *mut c_void, index: usize) -> *mut c_void;
    fn webkit_feature_list_unref(list: *mut c_void);
    fn webkit_feature_get_identifier(feature: *mut c_void) -> *const c_char;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// Updates the page as often as the screen refreshes, not at the divisor of
/// its rate nearest to 60. GTK's objects stay on its thread, and so does this.
pub fn follow_screen(view: &WebView) {
    // SAFETY: the view is alive for this borrow. The list is ours until
    // released, and its features live as long as it does.
    unsafe {
        let settings = webkit_web_view_get_settings(view.as_ptr().cast());
        let features = webkit_settings_get_all_features();
        for i in 0..webkit_feature_list_get_length(features) {
            let feature = webkit_feature_list_get(features, i);
            if CStr::from_ptr(webkit_feature_get_identifier(feature)) == NEAR_60 {
                webkit_settings_set_feature_enabled(settings, feature, 0);
            }
        }
        webkit_feature_list_unref(features);
    }
}

/// libdrm's `drmVBlank`, as a request.
#[repr(C)]
pub struct VBlank {
    kind: c_uint,
    sequence: c_uint,
    signal: c_ulong,
    reserved: c_long,
}

/// The start of libdrm's `drmModeRes`.
#[repr(C)]
struct Resources {
    count_fbs: c_int,
    fbs: *const u32,
    count_crtcs: c_int,
    crtcs: *const u32,
}

/// The start of libdrm's `drmModeCrtc`, down to its mode's timings.
#[repr(C)]
struct Crtc {
    id: u32,
    buffer_id: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    mode_valid: c_int,
    /// In kHz.
    clock: u32,
    /// hdisplay, hsync start and end, htotal, hskew, vdisplay, vsync start and end, vtotal.
    timings: [u16; 9],
}

const RTLD_NEXT: *mut c_void = -1isize as *mut c_void;
/// `EOPNOTSUPP`: the driver has no such call.
const NOT_SUPPORTED: i32 = 95;
/// Which screen a request is about: the second one has a flag, later ones a number.
const SECOND: c_uint = 0x2000_0000;
const NUMBER_SHIFT: c_uint = 1;
const NUMBER_MASK: c_uint = 0x3e;

/// How long each screen shows a picture, in nanoseconds, 0 until known.
static PERIODS: [AtomicU64; 32] = [const { AtomicU64::new(0) }; 32];

/// The function libdrm itself has under this name.
///
/// # Safety
///
/// `F` is that function's type.
unsafe fn libdrm<F: Copy>(name: &CStr) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    // SAFETY: the name ends with a NUL; a symbol found is a function of type `F`.
    unsafe {
        let found = dlsym(RTLD_NEXT, name.as_ptr());
        (!found.is_null()).then(|| std::mem::transmute_copy(&found))
    }
}

fn screen_number(kind: c_uint) -> usize {
    if kind & SECOND != 0 {
        return 1;
    }
    ((kind & NUMBER_MASK) >> NUMBER_SHIFT) as usize
}

/// How long one picture lasts in a mode of `clock` kHz, in nanoseconds.
fn period(clock: u32, htotal: u16, vtotal: u16) -> Option<u64> {
    (u64::from(htotal) * u64::from(vtotal) * 1_000_000).checked_div(u64::from(clock))
}

/// The time to sleep from `now` to the next of the moments `period` apart.
fn until_next(now: u64, period: u64) -> u64 {
    period - now % period
}

/// How long the screen shows a picture, as the driver has it set.
fn screen_period(fd: c_int, screen: usize) -> Option<u64> {
    // SAFETY: these are libdrm's own signatures, and what it returns is read before it is freed.
    unsafe {
        let resources: unsafe extern "C" fn(c_int) -> *mut Resources =
            libdrm(c"drmModeGetResources")?;
        let free_resources: unsafe extern "C" fn(*mut Resources) = libdrm(c"drmModeFreeResources")?;
        let crtc: unsafe extern "C" fn(c_int, u32) -> *mut Crtc = libdrm(c"drmModeGetCrtc")?;
        let free_crtc: unsafe extern "C" fn(*mut Crtc) = libdrm(c"drmModeFreeCrtc")?;

        let all = resources(fd).as_mut()?;
        let id = (screen < usize::try_from(all.count_crtcs).unwrap_or(0))
            .then(|| *all.crtcs.add(screen));
        free_resources(all);
        let found = crtc(fd, id?).as_mut()?;
        let period = (found.mode_valid != 0)
            .then(|| period(found.clock, found.timings[3], found.timings[8]))
            .flatten();
        free_crtc(found);
        period.filter(|p| *p > 0)
    }
}

/// Takes the place of libdrm's function for WebKit, which runs in this process and finds the
/// program's own functions first. A driver that can wait is left to it.
///
/// # Safety
///
/// As libdrm's: `request` is a valid request.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn drmWaitVBlank(fd: c_int, request: *mut VBlank) -> c_int {
    type Wait = unsafe extern "C" fn(c_int, *mut VBlank) -> c_int;
    static START: OnceLock<Instant> = OnceLock::new();

    // SAFETY: the caller's request is passed on as it came.
    let (screen, pictures, refused) = unsafe {
        let (kind, pictures) = ((*request).kind, (*request).sequence);
        let Some(wait) = libdrm::<Wait>(c"drmWaitVBlank") else {
            return -1;
        };
        (screen_number(kind), pictures, wait(fd, request))
    };
    let unsupported = std::io::Error::last_os_error().raw_os_error() == Some(NOT_SUPPORTED);
    let Some(known) = PERIODS.get(screen) else {
        return refused;
    };
    if refused == 0 || !unsupported {
        return refused;
    }
    // WebKit first asks for the current picture, to see whether waiting works.
    if pictures == 0 {
        let Some(period) = screen_period(fd, screen) else {
            return refused;
        };
        known.store(period, Ordering::Relaxed);
        return 0;
    }
    let period = known.load(Ordering::Relaxed);
    if period == 0 {
        return refused;
    }
    // Counted from one start, so a late wake-up doesn't push the next ones back.
    let now = START.get_or_init(Instant::now).elapsed().as_nanos() as u64;
    std::thread::sleep(Duration::from_nanos(until_next(now, period)));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_lasts_as_long_as_its_rate_says() {
        // 1920x1080 at 60 Hz: 148.5 MHz, 2200 by 1125
        assert_eq!(period(148_500, 2200, 1125), Some(16_666_666));
        assert_eq!(period(0, 2200, 1125), None);
    }

    #[test]
    fn it_waits_to_the_next_picture() {
        assert_eq!(until_next(25, 10), 5);
        assert_eq!(until_next(30, 10), 10);
    }

    #[test]
    fn requests_name_their_screen() {
        assert_eq!(screen_number(0), 0);
        assert_eq!(screen_number(SECOND), 1);
        assert_eq!(screen_number(3 << NUMBER_SHIFT), 3);
    }
}
