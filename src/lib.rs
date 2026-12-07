#![allow(dead_code)]
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::too_many_arguments)]
#![allow(clippy::manual_c_str_literals)]
#![allow(clippy::needless_range_loop)]
// NukeAV lib name is mandated by Adobe Premiere Pro plugin format (.prm/.dll must match)
#![allow(non_snake_case)]

pub mod ffi;
pub use crate::ffi::adobe::*;
pub use crate::ffi::ffmpeg as ffmpeg_ffi;

use std::ffi::c_void;
use std::os::raw::c_int;
use std::sync::{OnceLock, Mutex, MutexGuard};

static LOG_FILE: OnceLock<Mutex<Option<std::fs::File>>> = OnceLock::new();

fn get_log_file() -> MutexGuard<'static, Option<std::fs::File>> {
    LOG_FILE.get_or_init(|| {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("NukeAV_debug.log"))
            .ok();
        Mutex::new(file)
    }).lock().unwrap_or_else(|e| e.into_inner())
}

#[macro_export]
macro_rules! log_debug {
    // The extra block is required: without it the MutexGuard would live until
    // the end of the enclosing function, and a second log_debug! call in the
    // same function would deadlock on the non-reentrant std::sync::Mutex.
    ($($arg:tt)*) => {{
        let mut guard = $crate::get_log_file();
        if let Some(file) = guard.as_mut() {
            let _ = std::io::Write::write_all(file, format!($($arg)*).as_bytes());
            let _ = std::io::Write::write_all(file, b"\n");
        }
    }};
}

pub mod plugin;
pub mod utils;

pub use crate::plugin::importer;
pub use crate::plugin::exporter;
pub use crate::utils::{str_to_utf16, leak_utf16};

/// Main entry point for IMPORTER (AV1/VP9 reading)
///
/// # Safety
/// The host (Premiere Pro) must ensure that the pointers passed are valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn xImportEntry(
    selector: c_int,
    std_parms: *mut imStdParms,
    param1: *mut c_void,
    param2: *mut c_void,
) -> prMALError {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        log_debug!(
            "xImportEntry called: selector = {}, std_parms = {:?}, param1 = {:?}, param2 = {:?}",
            selector,
            std_parms,
            param1,
            param2
        );

        if std_parms.is_null() {
            log_debug!("xImportEntry early return: std_parms is null for selector = {}", selector);
            return malUnknownError as prMALError;
        }

        let res = importer::handle_import_selector(selector, std_parms, param1, param2);
        log_debug!("xImportEntry returned: {} for selector = {}", res, selector);
        res
    }));

    match result {
        Ok(res) => res,
        Err(_) => {
            log_debug!("xImportEntry PANICKED for selector = {}", selector);
            malUnknownError as prMALError
        }
    }
}

/// Entry point for exporter module (AV1/VP8/VP9 encoding)
///
/// # Safety
/// The host (Premiere Pro) must ensure that the pointers passed are valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn xSDKExport(
    selector: c_int,
    std_parms: *mut exportStdParms,
    param1: *mut c_void,
    param2: *mut c_void,
) -> prMALError {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        log_debug!(
            "xSDKExport called: selector = {}, std_parms = {:?}, param1 = {:?}, param2 = {:?}",
            selector,
            std_parms,
            param1,
            param2
        );

        if std_parms.is_null() {
            log_debug!("xSDKExport early return: std_parms is null for selector = {}", selector);
            return malUnknownError as prMALError;
        }

        let res = exporter::handle_export_selector(selector, std_parms, param1, param2);
        log_debug!("xSDKExport returned: {} for selector = {}", res, selector);
        res
    }));

    match result {
        Ok(res) => res,
        Err(_) => {
            log_debug!("xSDKExport PANICKED for selector = {}", selector);
            malUnknownError as prMALError
        }
    }
}
