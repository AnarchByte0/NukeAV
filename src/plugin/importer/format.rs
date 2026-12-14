use std::ffi::c_void;
use crate::*;
use crate::utils::copy_c_str;

pub unsafe fn handle_get_ind_format(param1: *mut c_void, param2: *mut c_void) -> prMALError {
    let index = param1 as usize;
    let format_rec = param2 as *mut imIndFormatRec;

    if format_rec.is_null() {
        return malUnknownError as prMALError;
    }

    let format_rec = &mut *format_rec;

    if index == 0 {
        format_rec.filetype = i32::from_be_bytes(*b"MKV ");
        copy_c_str("Matroska Video (Nuke)", &mut format_rec.FormatName);
        copy_c_str("mkv", &mut format_rec.FormatShortName);
        // Multiple extensions are null-separated (PrSDKImport.h).
        let extensions = b"mkv\0mka\0";
        for (dst, src) in format_rec.PlatformExtension.iter_mut().zip(extensions.iter()) {
            *dst = *src as _;
        }
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 1 {
        format_rec.filetype = i32::from_be_bytes(*b"WEBM");
        copy_c_str("WebM Video (Nuke)", &mut format_rec.FormatName);
        copy_c_str("webm", &mut format_rec.FormatShortName);
        copy_c_str("webm", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 2 {
        format_rec.filetype = i32::from_be_bytes(*b"MP4 ");
        copy_c_str("MPEG-4 Video (Nuke)", &mut format_rec.FormatName);
        copy_c_str("mp4", &mut format_rec.FormatShortName);
        copy_c_str("mp4", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 3 {
        format_rec.filetype = i32::from_be_bytes(*b"MOV ");
        copy_c_str("QuickTime Movie (Nuke)", &mut format_rec.FormatName);
        copy_c_str("mov", &mut format_rec.FormatShortName);
        copy_c_str("mov", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 4 {
        // Audio-only Opus/Ogg (may carry cover art as an attached picture)
        format_rec.filetype = i32::from_be_bytes(*b"OggS");
        copy_c_str("Opus Audio (Nuke)", &mut format_rec.FormatName);
        copy_c_str("opus", &mut format_rec.FormatShortName);
        // Multiple extensions are null-separated (PrSDKImport.h).
        let extensions = b"opus\0ogg\0oga\0";
        for (dst, src) in format_rec.PlatformExtension.iter_mut().zip(extensions.iter()) {
            *dst = *src as _;
        }
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 5 {
        format_rec.filetype = i32::from_be_bytes(*b"TS  ");
        copy_c_str("MPEG Transport Stream (Nuke)", &mut format_rec.FormatName);
        copy_c_str("ts", &mut format_rec.FormatShortName);
        let extensions = b"ts\0m2ts\0mts\0";
        for (dst, src) in format_rec.PlatformExtension.iter_mut().zip(extensions.iter()) {
            *dst = *src as _;
        }
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 6 {
        format_rec.filetype = i32::from_be_bytes(*b"FLV ");
        copy_c_str("Flash Video (Nuke)", &mut format_rec.FormatName);
        copy_c_str("flv", &mut format_rec.FormatShortName);
        copy_c_str("flv", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 7 {
        format_rec.filetype = i32::from_be_bytes(*b"AVI ");
        copy_c_str("Video for Windows (Nuke)", &mut format_rec.FormatName);
        copy_c_str("avi", &mut format_rec.FormatShortName);
        copy_c_str("avi", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 8 {
        format_rec.filetype = i32::from_be_bytes(*b"OGV ");
        copy_c_str("Ogg Media (Nuke)", &mut format_rec.FormatName);
        copy_c_str("ogv", &mut format_rec.FormatShortName);
        copy_c_str("ogv", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 9 {
        format_rec.filetype = i32::from_be_bytes(*b"WMV ");
        copy_c_str("Windows Media Video (Nuke)", &mut format_rec.FormatName);
        copy_c_str("wmv", &mut format_rec.FormatShortName);
        let extensions = b"wmv\0asf\0";
        for (dst, src) in format_rec.PlatformExtension.iter_mut().zip(extensions.iter()) {
            *dst = *src as _;
        }
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 10 {
        format_rec.filetype = i32::from_be_bytes(*b"fLaC");
        copy_c_str("Free Lossless Audio (Nuke)", &mut format_rec.FormatName);
        copy_c_str("flac", &mut format_rec.FormatShortName);
        copy_c_str("flac", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 11 {
        format_rec.filetype = i32::from_be_bytes(*b"AC3 ");
        copy_c_str("Dolby Audio (Nuke)", &mut format_rec.FormatName);
        copy_c_str("ac3", &mut format_rec.FormatShortName);
        let extensions = b"ac3\0eac3\0";
        for (dst, src) in format_rec.PlatformExtension.iter_mut().zip(extensions.iter()) {
            *dst = *src as _;
        }
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 12 {
        format_rec.filetype = i32::from_be_bytes(*b"DTS ");
        copy_c_str("DTS Audio (Nuke)", &mut format_rec.FormatName);
        copy_c_str("dts", &mut format_rec.FormatShortName);
        let extensions = b"dts\0dtshd\0";
        for (dst, src) in format_rec.PlatformExtension.iter_mut().zip(extensions.iter()) {
            *dst = *src as _;
        }
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 13 {
        format_rec.filetype = i32::from_be_bytes(*b"WEBP");
        copy_c_str("WebP Image (Nuke)", &mut format_rec.FormatName);
        copy_c_str("webp", &mut format_rec.FormatShortName);
        copy_c_str("webp", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 14 {
        format_rec.filetype = i32::from_be_bytes(*b"APNG");
        copy_c_str("Animated PNG (Nuke)", &mut format_rec.FormatName);
        copy_c_str("apng", &mut format_rec.FormatShortName);
        copy_c_str("apng", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 15 {
        format_rec.filetype = i32::from_be_bytes(*b"BINK");
        copy_c_str("Bink Video (Nuke)", &mut format_rec.FormatName);
        copy_c_str("bik", &mut format_rec.FormatShortName);
        copy_c_str("bik", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 16 {
        format_rec.filetype = i32::from_be_bytes(*b"VOB ");
        copy_c_str("DVD Video Object (Nuke)", &mut format_rec.FormatName);
        copy_c_str("vob", &mut format_rec.FormatShortName);
        copy_c_str("vob", &mut format_rec.PlatformExtension);
        format_rec.flags = 0;
        malNoError as prMALError
    } else if index == 17 {
        format_rec.filetype = i32::from_be_bytes(*b"RMVB");
        copy_c_str("RealMedia Video (Nuke)", &mut format_rec.FormatName);
        copy_c_str("rmvb", &mut format_rec.FormatShortName);
        let extensions = b"rmvb\0rm\0";
        for (dst, src) in format_rec.PlatformExtension.iter_mut().zip(extensions.iter()) {
            *dst = *src as _;
        }
        format_rec.flags = 0;
        malNoError as prMALError
    } else {
        imBadFormatIndex as prMALError
    }
}

pub unsafe fn handle_get_ind_pixel_format(param1: *mut c_void, param2: *mut c_void) -> prMALError {
    let index = param1 as usize;
    let rec = param2 as *mut imIndPixelFormatRec;
    if rec.is_null() {
        return malUnknownError as prMALError;
    }
    
    let rec = &mut *rec;
    
    match index {
        0 => {
            rec.outPixelFormat = PrPixelFormat_PrPixelFormat_BGRA_4444_8u;
            malNoError as prMALError
        }
        1 => {
            rec.outPixelFormat = PrPixelFormat_PrPixelFormat_BGRA_4444_16u;
            malNoError as prMALError
        }
        2 => {
            rec.outPixelFormat = PrPixelFormat_PrPixelFormat_BGRA_4444_32f;
            malNoError as prMALError
        }
        _ => imBadFormatIndex as prMALError,
    }
}
