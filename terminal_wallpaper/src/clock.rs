// ===== src/clock.rs =====
//
// The time on the user's own clock. Rust's standard library only knows
// UTC, so each system is asked for its local time in its own way.

/// Seconds since midnight, local time, with the fraction of the second.
pub fn seconds_today() -> f64 {
    let (h, m, s, ms) = local();
    h as f64 * 3600.0 + m as f64 * 60.0 + (s as f64).min(59.0) + ms as f64 / 1000.0
}

#[cfg(target_arch = "wasm32")]
fn local() -> (u32, u32, u32, u32) {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        type Date;
        #[wasm_bindgen(constructor)]
        fn new() -> Date;
        #[wasm_bindgen(method, js_name = getHours)]
        fn hours(this: &Date) -> u32;
        #[wasm_bindgen(method, js_name = getMinutes)]
        fn minutes(this: &Date) -> u32;
        #[wasm_bindgen(method, js_name = getSeconds)]
        fn seconds(this: &Date) -> u32;
        #[wasm_bindgen(method, js_name = getMilliseconds)]
        fn millis(this: &Date) -> u32;
    }
    let d = Date::new();
    (d.hours(), d.minutes(), d.seconds(), d.millis())
}

#[cfg(windows)]
fn local() -> (u32, u32, u32, u32) {
    // Windows' SYSTEMTIME: year, month, weekday, day, hour, minute,
    // second, milliseconds.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(time: *mut [u16; 8]);
    }
    let mut t = [0u16; 8];
    // Safe: the call only fills in those eight numbers.
    unsafe { GetLocalTime(&mut t) };
    (t[4] as u32, t[5] as u32, t[6] as u32, t[7] as u32)
}

#[cfg(all(not(windows), not(target_arch = "wasm32")))]
fn local() -> (u32, u32, u32, u32) {
    // C's `struct tm` starts with second, minute, hour. It is longer than
    // that, so it gets plenty of room.
    unsafe extern "C" {
        fn localtime_r(time: *const i64, out: *mut [i64; 16]) -> *mut [i64; 16];
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as i64;
    let mut out = [0i64; 16];
    // Safe: `out` is bigger and more strictly aligned than `struct tm`.
    let tm = unsafe {
        localtime_r(&secs, &mut out);
        *(out.as_ptr() as *const [i32; 3])
    };
    (tm[2].max(0) as u32, tm[1].max(0) as u32, tm[0].max(0) as u32, now.subsec_millis())
}
