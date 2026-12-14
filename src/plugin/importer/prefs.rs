use std::ffi::{c_void, CStr};
use std::ptr;
use crate::*;
use crate::ffmpeg_ffi::*;
use crate::importer::types::{get_instance, serialize_importer_prefs};

/// Fill an imGetPrefsRec with the current default importer prefs.
/// Follows the SDK two-call protocol: buffer NULL -> report needed size.
unsafe fn fill_prefs_rec(rec: *mut imGetPrefsRec) {
    if rec.is_null() {
        return;
    }
    let prefs = crate::utils::importer::default_importer_prefs();
    let bytes = serialize_importer_prefs(&prefs);
    if (*rec).prefs.is_null() {
        (*rec).prefsLength = bytes.len() as i32;
        return;
    }
    let cap = (*rec).prefsLength.max(0) as usize;
    let n = cap.min(bytes.len());
    ptr::copy_nonoverlapping(bytes.as_ptr(), (*rec).prefs as *mut u8, n);
    (*rec).prefsLength = bytes.len() as i32;
}

pub unsafe fn handle_get_prefs8(
    _std_parms: *mut imStdParms,
    _param1: *mut c_void,
    param2: *mut c_void,
) -> prMALError {
    fill_prefs_rec(param2 as *mut imGetPrefsRec);
    malNoError as prMALError
}

pub unsafe fn handle_get_instance_prefs(
    _std_parms: *mut imStdParms,
    _param1: *mut c_void,
    param2: *mut c_void,
) -> prMALError {
    let rec = param2 as *mut imGetInstancePrefsRec;
    if rec.is_null() {
        return malUnknownError as prMALError;
    }
    fill_prefs_rec(ptr::addr_of_mut!((*rec).prefsRec));
    malNoError as prMALError
}

/// Chapters-to-markers: the Premiere importer SDK (PrSDKImport.h) exposes
/// no marker/chapter selector, so container chapters cannot be pushed to
/// the host from an importer. Log them for diagnostics and report
/// unsupported so the host falls back gracefully.
pub unsafe fn handle_get_meta_data(
    _std_parms: *mut imStdParms,
    param1: *mut c_void,
    _param2: *mut c_void,
) -> prMALError {
    if let Some(shared) = get_instance(param1) {
        let ffmpeg = shared.ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
        if !ffmpeg.format_ctx.is_null() {
            let n = (*ffmpeg.format_ctx).nb_chapters;
            if n > 0 && !(*ffmpeg.format_ctx).chapters.is_null() {
                let count = (n as usize).min(8);
                for i in 0..count {
                    let chapter = *(*ffmpeg.format_ctx).chapters.add(i);
                    if chapter.is_null() {
                        continue;
                    }
                    let title = if (*chapter).metadata.is_null() {
                        String::new()
                    } else {
                        let key = std::ffi::CString::new("title").unwrap_or_default();
                        let entry = av_dict_get((*chapter).metadata, key.as_ptr(), ptr::null(), 0);
                        if entry.is_null() || (*entry).value.is_null() {
                            String::new()
                        } else {
                            CStr::from_ptr((*entry).value).to_string_lossy().into_owned()
                        }
                    };
                    let tb = (*chapter).time_base;
                    let start_sec = if tb.den > 0 {
                        (*chapter).start as f64 * tb.num as f64 / tb.den as f64
                    } else {
                        0.0
                    };
                    crate::log_debug!(
                        "importer chapters: [{}/{}] '{}' @ {:.3}s (markers unsupported by importer SDK)",
                        i + 1,
                        n,
                        title,
                        start_sec
                    );
                }
            }
        }
    }
    PrImporterReturnValue_imUnsupported as prMALError
}
