//! Lossless PNG clipboard image bridge across macOS and Windows.
//!
//! Reads bitmap/image content copied from browsers, chat input boxes, or
//! screenshot tools into validated PNG bytes, and writes received PNG bytes
//! onto the native OS clipboard in both modern (PNG) and legacy (TIFF / DIBV5)
//! representations for broad application compatibility.
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::io::Cursor;

pub(super) const MAX_PNG_BYTES: usize = 48 * 1024 * 1024;
const MAX_DIMENSION: u32 = 16_384;
const MAX_DECODED_BYTES: usize = 160 * 1024 * 1024;

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(super) struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub pixel_hash: [u8; 32],
}

pub(super) fn decode_png(png_bytes: &[u8]) -> Result<DecodedImage> {
    ensure!(
        !png_bytes.is_empty() && png_bytes.len() <= MAX_PNG_BYTES,
        "invalid PNG byte length"
    );
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().context("invalid PNG header")?;
    let (width, height) = reader.info().size();
    ensure!(
        width > 0 && height > 0 && width <= MAX_DIMENSION && height <= MAX_DIMENSION,
        "unsupported PNG dimensions"
    );
    let out_size = reader
        .output_buffer_size()
        .filter(|&size| size <= MAX_DECODED_BYTES)
        .context("PNG decoded buffer exceeds limit")?;
    let mut raw = vec![0u8; out_size];
    let info = reader.next_frame(&mut raw).context("invalid PNG frame")?;
    raw.truncate(info.buffer_size());

    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .context("PNG pixel count overflow")?;
    let rgba_len = pixel_count.checked_mul(4).context("PNG RGBA overflow")?;
    ensure!(rgba_len <= MAX_DECODED_BYTES, "PNG RGBA exceeds limit");

    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            ensure!(raw.len() == rgba_len, "unexpected RGBA buffer size");
            raw
        }
        png::ColorType::Rgb => {
            ensure!(raw.len() == pixel_count * 3, "unexpected RGB buffer size");
            let mut out = Vec::with_capacity(rgba_len);
            for rgb in raw.chunks_exact(3) {
                out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            ensure!(raw.len() == pixel_count * 2, "unexpected GA buffer size");
            let mut out = Vec::with_capacity(rgba_len);
            for ga in raw.chunks_exact(2) {
                out.extend_from_slice(&[ga[0], ga[0], ga[0], ga[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            ensure!(raw.len() == pixel_count, "unexpected Gray buffer size");
            let mut out = Vec::with_capacity(rgba_len);
            for &g in &raw {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => anyhow::bail!("indexed PNG was not expanded"),
    };

    let mut hasher = Sha256::new();
    hasher.update(b"screenswitch-image-rgba-v1:");
    hasher.update(width.to_le_bytes());
    hasher.update(height.to_le_bytes());
    hasher.update(&rgba);
    let pixel_hash = hasher.finalize().into();

    Ok(DecodedImage {
        width,
        height,
        rgba,
        pixel_hash,
    })
}

#[cfg(any(windows, test))]
pub(super) fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        width > 0 && height > 0 && width <= MAX_DIMENSION && height <= MAX_DIMENSION,
        "invalid image dimensions"
    );
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .context("RGBA buffer overflow")?;
    ensure!(rgba.len() == expected, "invalid RGBA buffer size");

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgba)?;
    }
    ensure!(out.len() <= MAX_PNG_BYTES, "encoded PNG exceeds limit");
    Ok(out)
}

/// Trim trailing NUL padding if an application over-allocated clipboard memory
/// around a valid PNG stream.
fn trim_png_stream(bytes: &[u8]) -> &[u8] {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    const IEND_MARKER: &[u8; 8] = b"\x00\x00\x00\x00IEND";
    if !bytes.starts_with(PNG_SIG) {
        return bytes;
    }
    if let Some(pos) = bytes
        .windows(IEND_MARKER.len())
        .rposition(|window| window == IEND_MARKER)
    {
        let end = pos + IEND_MARKER.len() + 4; // +4 bytes CRC
        if end <= bytes.len() {
            return &bytes[..end];
        }
    }
    bytes
}

pub(super) fn read_png_with_hash() -> Result<Option<(Vec<u8>, [u8; 32])>> {
    let Some(raw) = os::read_png()? else {
        return Ok(None);
    };
    let trimmed = trim_png_stream(&raw).to_vec();
    let decoded = decode_png(&trimmed)?;
    Ok(Some((trimmed, decoded.pixel_hash)))
}

pub(super) fn write_png_and_hash(png_bytes: &[u8]) -> Result<[u8; 32]> {
    let trimmed = trim_png_stream(png_bytes);
    let decoded = decode_png(trimmed)?;
    os::write_png(trimmed, &decoded)?;
    Ok(decoded.pixel_hash)
}

#[cfg(windows)]
pub(super) fn read_html_image_path() -> Option<std::path::PathBuf> {
    os::read_html_image_path()
}

#[cfg(not(windows))]
pub(super) fn read_html_image_path() -> Option<std::path::PathBuf> {
    None
}

#[cfg(target_os = "macos")]
mod os {
    use super::{decode_png, trim_png_stream, DecodedImage, MAX_PNG_BYTES};
    use anyhow::{ensure, Context, Result};
    use objc2::rc::autoreleasepool;
    use objc2::AnyThread;
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSPasteboard, NSPasteboardTypePNG,
        NSPasteboardTypeRTFD, NSPasteboardTypeTIFF,
    };
    use objc2_foundation::{NSData, NSDictionary};

    fn extract_embedded_image_from_rtfd(blob: &[u8]) -> Option<Vec<u8>> {
        const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
        if let Some(start) = blob.windows(PNG_SIG.len()).position(|w| w == PNG_SIG) {
            let candidate = trim_png_stream(&blob[start..]);
            if candidate.len() > PNG_SIG.len() && decode_png(candidate).is_ok() {
                return Some(candidate.to_vec());
            }
        }
        // Check for embedded JPEG (FF D8 FF ... FF D9) inside RTFD attachments.
        if let Some(start) = blob.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) {
            let tail = &blob[start..];
            if let Some(end_rel) = tail.windows(2).rposition(|w| w == [0xFF, 0xD9]) {
                let jpg = &tail[..end_rel + 2];
                let ns_jpg = NSData::with_bytes(jpg);
                if let Some(rep) = NSBitmapImageRep::imageRepWithData(&ns_jpg) {
                    let props = NSDictionary::new();
                    let png_data = unsafe {
                        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props)
                    }?;
                    let bytes = unsafe { png_data.as_bytes_unchecked() };
                    if !bytes.is_empty() && bytes.len() <= MAX_PNG_BYTES {
                        return Some(bytes.to_vec());
                    }
                }
            }
        }
        None
    }

    pub(super) fn read_png() -> Result<Option<Vec<u8>>> {
        autoreleasepool(|_| {
            let pb = NSPasteboard::generalPasteboard();

            if let Some(png_data) = pb.dataForType(unsafe { NSPasteboardTypePNG }) {
                let bytes = unsafe { png_data.as_bytes_unchecked() };
                if !bytes.is_empty() && bytes.len() <= MAX_PNG_BYTES {
                    let trimmed = trim_png_stream(bytes);
                    if decode_png(trimmed).is_ok() {
                        return Ok(Some(trimmed.to_vec()));
                    }
                }
            }

            if NSImage::canInitWithPasteboard(&pb) {
                if let Some(image) = NSImage::initWithPasteboard(NSImage::alloc(), &pb) {
                    if let Some(tiff) = image.TIFFRepresentation() {
                        if let Some(rep) = NSBitmapImageRep::imageRepWithData(&tiff) {
                            let props = NSDictionary::new();
                            if let Some(png_data) = unsafe {
                                rep.representationUsingType_properties(
                                    NSBitmapImageFileType::PNG,
                                    &props,
                                )
                            } {
                                let bytes = unsafe { png_data.as_bytes_unchecked() };
                                if !bytes.is_empty() && bytes.len() <= MAX_PNG_BYTES {
                                    return Ok(Some(bytes.to_vec()));
                                }
                            }
                        }
                    }
                }
            }

            // Inline images copied from macOS NSTextView chat boxes (e.g. WeChat / Messages)
            // may be placed on NSPasteboard as flat RTFD attachments.
            if let Some(rtfd) = pb.dataForType(unsafe { NSPasteboardTypeRTFD }) {
                let bytes = unsafe { rtfd.as_bytes_unchecked() };
                if bytes.len() <= MAX_PNG_BYTES {
                    if let Some(png) = extract_embedded_image_from_rtfd(bytes) {
                        return Ok(Some(png));
                    }
                }
            }

            Ok(None)
        })
    }

    pub(super) fn write_png(png_bytes: &[u8], _decoded: &DecodedImage) -> Result<()> {
        autoreleasepool(|_| {
            let pb = NSPasteboard::generalPasteboard();
            pb.clearContents();
            let ns_png = NSData::with_bytes(png_bytes);
            let wrote_png = pb.setData_forType(Some(&ns_png), unsafe { NSPasteboardTypePNG });
            ensure!(wrote_png, "failed to write PNG to NSPasteboard");
            if let Some(image) = NSImage::initWithData(NSImage::alloc(), &ns_png) {
                if let Some(tiff) = image.TIFFRepresentation() {
                    let _ = pb.setData_forType(Some(&tiff), unsafe { NSPasteboardTypeTIFF });
                }
            }
            Context::context(Some(()), "unreachable")
        })
    }
}

#[cfg(windows)]
mod os {
    use super::{
        decode_png, encode_rgba_png, trim_png_stream, DecodedImage, MAX_DECODED_BYTES,
        MAX_DIMENSION, MAX_PNG_BYTES,
    };
    use anyhow::{ensure, Context, Result};
    use std::{mem::size_of, path::PathBuf, ptr::copy_nonoverlapping, thread, time::Duration};
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        Graphics::Gdi::{BITMAPINFOHEADER, BITMAPV5HEADER, BI_BITFIELDS, BI_RGB},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
                OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
            Ole::{CF_DIB, CF_DIBV5},
        },
    };

    struct ClipboardGuard;
    impl ClipboardGuard {
        fn open() -> Result<Self> {
            for attempt in 0..6 {
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Ok(Self);
                }
                if attempt < 5 {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            anyhow::bail!("could not open Windows clipboard")
        }
    }
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    fn register_format(name: &str) -> Option<u32> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let id = unsafe { RegisterClipboardFormatW(wide.as_ptr()) };
        (id != 0).then_some(id)
    }

    fn read_clipboard_bytes(format: u32, max_len: usize) -> Option<Vec<u8>> {
        if unsafe { IsClipboardFormatAvailable(format) } == 0 {
            return None;
        }
        let handle = unsafe { GetClipboardData(format) };
        if handle.is_null() {
            return None;
        }
        let size = unsafe { GlobalSize(handle) };
        if size == 0 || size > max_len {
            return None;
        }
        let ptr = unsafe { GlobalLock(handle) } as *const u8;
        if ptr.is_null() {
            return None;
        }
        let data = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
        unsafe {
            let _ = GlobalUnlock(handle);
        }
        Some(data)
    }

    fn shift_for_mask(mask: u32) -> Option<(u32, u32)> {
        if mask == 0 {
            return None;
        }
        let shift = mask.trailing_zeros();
        let bits = (mask >> shift).count_ones();
        (bits > 0 && bits <= 16).then_some((shift, (1u32 << bits) - 1))
    }

    fn extract_channel(pixel: u32, mask: u32) -> u8 {
        let Some((shift, max_val)) = shift_for_mask(mask) else {
            return 0;
        };
        let raw = (pixel & mask) >> shift;
        ((raw * 255 + max_val / 2) / max_val) as u8
    }

    fn dib_to_png(dib: &[u8]) -> Result<Vec<u8>> {
        ensure!(dib.len() >= size_of::<BITMAPINFOHEADER>(), "DIB too short");
        let header: BITMAPINFOHEADER =
            unsafe { std::ptr::read_unaligned(dib.as_ptr() as *const BITMAPINFOHEADER) };
        let header_size = header.biSize as usize;
        ensure!(
            header_size >= size_of::<BITMAPINFOHEADER>() && header_size <= dib.len(),
            "invalid DIB header size"
        );
        let width = u32::try_from(header.biWidth).context("invalid DIB width")?;
        let top_down = header.biHeight < 0;
        let height = header.biHeight.unsigned_abs();
        ensure!(
            width > 0 && height > 0 && width <= MAX_DIMENSION && height <= MAX_DIMENSION,
            "unsupported DIB dimensions"
        );
        let bpp = header.biBitCount as usize;
        ensure!(bpp == 24 || bpp == 32, "unsupported DIB bit depth");
        let compression = header.biCompression;
        ensure!(
            compression == BI_RGB || compression == BI_BITFIELDS,
            "unsupported DIB compression"
        );

        let mut pixel_offset = header_size;
        let (r_mask, g_mask, b_mask, a_mask) = if compression == BI_BITFIELDS {
            if header_size >= size_of::<BITMAPV5HEADER>() {
                let v5: BITMAPV5HEADER =
                    unsafe { std::ptr::read_unaligned(dib.as_ptr() as *const BITMAPV5HEADER) };
                (
                    v5.bV5RedMask,
                    v5.bV5GreenMask,
                    v5.bV5BlueMask,
                    v5.bV5AlphaMask,
                )
            } else {
                ensure!(dib.len() >= header_size + 12, "DIB bitfields missing");
                let r = u32::from_le_bytes(dib[header_size..header_size + 4].try_into()?);
                let g = u32::from_le_bytes(dib[header_size + 4..header_size + 8].try_into()?);
                let b = u32::from_le_bytes(dib[header_size + 8..header_size + 12].try_into()?);
                pixel_offset += 12;
                (r, g, b, 0)
            }
        } else {
            (0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000)
        };

        let stride = ((width as usize * bpp + 31) / 32) * 4;
        let needed = stride
            .checked_mul(height as usize)
            .and_then(|n| n.checked_add(pixel_offset))
            .context("DIB buffer overflow")?;
        ensure!(dib.len() >= needed, "DIB pixel buffer truncated");

        let rgba_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .filter(|&n| n <= MAX_DECODED_BYTES)
            .context("DIB RGBA exceeds limit")?;
        let mut rgba = vec![0u8; rgba_len];
        let mut any_nonzero_alpha = false;

        for y in 0..height as usize {
            let src_y = if top_down { y } else { height as usize - 1 - y };
            let row = &dib[pixel_offset + src_y * stride..pixel_offset + (src_y + 1) * stride];
            let dst_row = &mut rgba[y * width as usize * 4..(y + 1) * width as usize * 4];
            if bpp == 24 {
                for (x, px) in dst_row.chunks_exact_mut(4).enumerate() {
                    let b = row[x * 3];
                    let g = row[x * 3 + 1];
                    let r = row[x * 3 + 2];
                    px.copy_from_slice(&[r, g, b, 255]);
                }
                any_nonzero_alpha = true;
            } else if compression == BI_BITFIELDS {
                for (x, px) in dst_row.chunks_exact_mut(4).enumerate() {
                    let val = u32::from_le_bytes(row[x * 4..x * 4 + 4].try_into()?);
                    let r = extract_channel(val, r_mask);
                    let g = extract_channel(val, g_mask);
                    let b = extract_channel(val, b_mask);
                    let a = if a_mask != 0 {
                        let alpha = extract_channel(val, a_mask);
                        if alpha != 0 {
                            any_nonzero_alpha = true;
                        }
                        alpha
                    } else {
                        any_nonzero_alpha = true;
                        255
                    };
                    px.copy_from_slice(&[r, g, b, a]);
                }
            } else {
                for (x, px) in dst_row.chunks_exact_mut(4).enumerate() {
                    let b = row[x * 4];
                    let g = row[x * 4 + 1];
                    let r = row[x * 4 + 2];
                    let a = row[x * 4 + 3];
                    if a != 0 {
                        any_nonzero_alpha = true;
                    }
                    px.copy_from_slice(&[r, g, b, a]);
                }
            }
        }

        // Legacy GDI apps often write 32-bpp BI_RGB bitmaps with all alpha bytes
        // left at 0x00 for opaque images. Restore full opacity in that case.
        if !any_nonzero_alpha {
            for px in rgba.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        encode_rgba_png(width, height, &rgba)
    }

    pub(super) fn read_png() -> Result<Option<Vec<u8>>> {
        let _guard = ClipboardGuard::open()?;
        for name in ["PNG", "image/png"] {
            if let Some(fmt) = register_format(name) {
                if let Some(bytes) = read_clipboard_bytes(fmt, MAX_PNG_BYTES) {
                    let trimmed = trim_png_stream(&bytes);
                    if decode_png(trimmed).is_ok() {
                        return Ok(Some(trimmed.to_vec()));
                    }
                }
            }
        }
        for fmt in [CF_DIBV5 as u32, CF_DIB as u32] {
            if let Some(dib) = read_clipboard_bytes(fmt, MAX_DECODED_BYTES + 4096) {
                if let Ok(png) = dib_to_png(&dib) {
                    return Ok(Some(png));
                }
            }
        }
        Ok(None)
    }

    pub(super) fn read_html_image_path() -> Option<PathBuf> {
        let _guard = ClipboardGuard::open().ok()?;
        let fmt = register_format("HTML Format")?;
        let raw = read_clipboard_bytes(fmt, 256 * 1024)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let html = std::str::from_utf8(&raw[..end]).ok()?;
        // Extract single local file:/// image URI written by Win32 RichEdit chat inputs.
        let lower = html.to_ascii_lowercase();
        let img_pos = lower.find("<img")?;
        let after_img = &html[img_pos..];
        let after_lower = &lower[img_pos..];
        let src_pos = after_lower.find("file:///")?;
        let rest = &after_img[src_pos + "file:///".len()..];
        let quote_end = rest.find(['"', '\'', '>', ' '])?;
        let encoded_path = &rest[..quote_end];
        let decoded = percent_decode(encoded_path)?;
        let path = PathBuf::from(decoded.replace('/', "\\"));
        (path.is_absolute() && path.is_file() && super::super::files::is_image_filename(&path))
            .then_some(path)
    }

    fn percent_decode(input: &str) -> Option<String> {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                let hi = (bytes[i + 1] as char).to_digit(16)?;
                let lo = (bytes[i + 2] as char).to_digit(16)?;
                out.push(((hi << 4) | lo) as u8);
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8(out).ok()
    }

    fn alloc_global(bytes: &[u8]) -> Result<*mut core::ffi::c_void> {
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
        ensure!(!handle.is_null(), "GlobalAlloc failed");
        let ptr = unsafe { GlobalLock(handle) } as *mut u8;
        if ptr.is_null() {
            unsafe {
                let _ = GlobalFree(handle);
            }
            anyhow::bail!("GlobalLock failed");
        }
        unsafe {
            copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(handle);
        }
        Ok(handle)
    }

    fn build_dibv5(decoded: &DecodedImage) -> Vec<u8> {
        let header_size = size_of::<BITMAPV5HEADER>();
        let mut out = vec![0u8; header_size + decoded.rgba.len()];
        let mut header: BITMAPV5HEADER = unsafe { std::mem::zeroed() };
        header.bV5Size = header_size as u32;
        header.bV5Width = decoded.width as i32;
        header.bV5Height = decoded.height as i32; // bottom-up DIB for maximum Win32 compatibility
        header.bV5Planes = 1;
        header.bV5BitCount = 32;
        header.bV5Compression = BI_RGB;
        header.bV5SizeImage = decoded.rgba.len() as u32;
        header.bV5RedMask = 0x00FF_0000;
        header.bV5GreenMask = 0x0000_FF00;
        header.bV5BlueMask = 0x0000_00FF;
        header.bV5AlphaMask = 0xFF00_0000;
        header.bV5CSType = 0x7352_4742; // LCS_sRGB

        unsafe {
            copy_nonoverlapping(
                (&header as *const BITMAPV5HEADER).cast::<u8>(),
                out.as_mut_ptr(),
                header_size,
            );
        }
        let width = decoded.width as usize;
        let height = decoded.height as usize;
        let pixels = &mut out[header_size..];
        for y in 0..height {
            let src_row = &decoded.rgba[(height - 1 - y) * width * 4..(height - y) * width * 4];
            let dst_row = &mut pixels[y * width * 4..(y + 1) * width * 4];
            for (src, dst) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
                dst[0] = src[2]; // B
                dst[1] = src[1]; // G
                dst[2] = src[0]; // R
                dst[3] = src[3]; // A
            }
        }
        out
    }

    pub(super) fn write_png(png_bytes: &[u8], decoded: &DecodedImage) -> Result<()> {
        let dibv5 = build_dibv5(decoded);
        let _guard = ClipboardGuard::open()?;
        ensure!(unsafe { EmptyClipboard() } != 0, "EmptyClipboard failed");

        if let Some(png_fmt) = register_format("PNG") {
            let h_png = alloc_global(png_bytes)?;
            if unsafe { SetClipboardData(png_fmt, h_png) }.is_null() {
                unsafe {
                    let _ = GlobalFree(h_png);
                }
                anyhow::bail!("SetClipboardData(PNG) failed");
            }
        }

        let h_dib = alloc_global(&dibv5)?;
        if unsafe { SetClipboardData(CF_DIBV5 as u32, h_dib) }.is_null() {
            unsafe {
                let _ = GlobalFree(h_dib);
            }
            anyhow::bail!("SetClipboardData(CF_DIBV5) failed");
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod os {
    use super::DecodedImage;
    use anyhow::Result;

    pub(super) fn read_png() -> Result<Option<Vec<u8>>> {
        Ok(None)
    }

    pub(super) fn write_png(_png_bytes: &[u8], _decoded: &DecodedImage) -> Result<()> {
        anyhow::bail!("image clipboard unsupported on this platform")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_rgba_png_and_trims_trailing_padding() {
        let pixels = vec![
            255, 0, 128, 255, 10, 20, 30, 128, //
            0, 255, 64, 0, 200, 100, 50, 255,
        ];
        let mut png = encode_rgba_png(2, 2, &pixels).unwrap();
        let original_hash = decode_png(&png).unwrap().pixel_hash;
        png.extend_from_slice(&[0, 0, 0, 0, 0]);
        let trimmed = trim_png_stream(&png);
        let decoded = decode_png(trimmed).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 2));
        assert_eq!(decoded.rgba, pixels);
        assert_eq!(decoded.pixel_hash, original_hash);
    }
}
