use super::{Arc, Icon};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows::Win32::{
    Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA,
        IWICBitmapSource, IWICImagingFactory, WICBitmapInterpolationModeFant,
        WICBitmapUsePremultipliedAlpha, WICConvertBitmapSource,
    },
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    },
    UI::WindowsAndMessaging::HICON,
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO},
};

// Filter premultiplied color and alpha together so transparent black pixels
// cannot darken the visible edge. DrawIconEx later composites at exactly 1:1.
pub(super) fn scaled(source: &Icon, size: i32) -> Option<Arc<Icon>> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let bitmap = factory.CreateBitmapFromHICON(HICON(source.handle())).ok()?;
        fit_bitmap(&factory, &bitmap, size)
    }
}

/// Encodes the resolved Shell icon as PNG for GPUI's image element.
pub(super) fn png(source: &Icon) -> Option<Vec<u8>> {
    use windows::Win32::{
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource,
            IWICImagingFactory, WICConvertBitmapSource,
        },
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::WindowsAndMessaging::HICON,
    };

    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let bitmap = factory.CreateBitmapFromHICON(HICON(source.handle())).ok()?;
        let bitmap: &IWICBitmapSource = (&bitmap).into();
        let bitmap = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, bitmap).ok()?;
        let (mut width, mut height) = (0, 0);
        bitmap.GetSize(&mut width, &mut height).ok()?;
        if width == 0 || height == 0 || width > 256 || height > 256 {
            return None;
        }
        let mut pixels = vec![0; (width * height * 4) as usize];
        bitmap.CopyPixels(null(), width * 4, &mut pixels).ok()?;
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        encode_png(width, height, &pixels)
    }
}

pub(super) fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(rgba.len() / 2);
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/icon-png.rs"]
mod tests;

pub(super) fn shell_image(name: &str, size: i32) -> Option<Arc<Icon>> {
    use windows::{
        Win32::{Foundation::SIZE, Graphics::Gdi::HPALETTE},
        core::PCWSTR,
    };
    let name = crate::win::wide(name);
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
        let image = item
            .GetImage(
                SIZE { cx: size, cy: size },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let bitmap = factory.CreateBitmapFromHBITMAP(
            image,
            HPALETTE::default(),
            WICBitmapUsePremultipliedAlpha,
        );
        DeleteObject(image.0);
        let bitmap = bitmap.ok()?;
        fit_bitmap(&factory, &bitmap, size)
    }
}

pub(super) fn fit_bitmap(
    factory: &IWICImagingFactory,
    bitmap: &IWICBitmapSource,
    size: i32,
) -> Option<Arc<Icon>> {
    fit_bitmap_shape(factory, bitmap, size, false)
}

pub(super) fn image_file(path: &std::path::Path, size: i32, circle: bool) -> Option<Arc<Icon>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{Foundation::GENERIC_READ, Graphics::Imaging::WICDecodeMetadataCacheOnLoad},
        core::PCWSTR,
    };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(path.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        fit_bitmap_shape(&factory, &frame, size, circle)
    }
}

fn fit_bitmap_shape(
    factory: &IWICImagingFactory,
    bitmap: &IWICBitmapSource,
    size: i32,
    circle: bool,
) -> Option<Arc<Icon>> {
    if !(1..=1024).contains(&size) {
        return None;
    }
    unsafe {
        let (mut width, mut height) = (0, 0);
        bitmap.GetSize(&mut width, &mut height).ok()?;
        let longest = u64::from(width.max(height));
        if width == 0 || height == 0 {
            return None;
        }
        // Preserve the artwork's own padding, just as the Shell image list does.
        let available = size as u64;
        let extent = |n| ((u64::from(n) * available + longest / 2) / longest).max(1) as u32;
        let (width, height) = (extent(width), extent(height));
        let premultiplied = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, bitmap).ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(
                &premultiplied,
                width,
                height,
                WICBitmapInterpolationModeFant,
            )
            .ok()?;
        // CreateIconIndirect takes straight color and applies alpha when drawing.
        let straight = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &scaler).ok()?;
        let mut source = vec![0; (width * height * 4) as usize];
        straight.CopyPixels(null(), width * 4, &mut source).ok()?;
        if !source.chunks_exact(4).any(|p| p[3] != 0) {
            return None;
        }
        let mut pixels = vec![0; (size * size * 4) as usize];
        let left = (size as usize - width as usize) / 2;
        let top = (size as usize - height as usize) / 2;
        for (y, row) in source.chunks_exact(width as usize * 4).enumerate() {
            let start = ((top + y) * size as usize + left) * 4;
            pixels[start..start + row.len()].copy_from_slice(row);
        }
        if circle {
            let radius = f64::from(size) / 2.0;
            for (i, pixel) in pixels.chunks_exact_mut(4).enumerate() {
                let x = (i % size as usize) as f64 + 0.5 - radius;
                let y = (i / size as usize) as f64 + 0.5 - radius;
                let coverage = (radius - x.hypot(y)).clamp(0.0, 1.0);
                pixel[3] = (f64::from(pixel[3]) * coverage).round() as u8;
            }
        }
        from_pixels(size, &pixels)
    }
}

pub(super) fn from_pixels(size: i32, pixels: &[u8]) -> Option<Arc<Icon>> {
    if !(1..=1024).contains(&size) || pixels.len() != (size * size * 4) as usize {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = null_mut();
    unsafe {
        let color = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if color.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
        let stride = (size as usize).div_ceil(16) * 2;
        let mut mask_bits = vec![0u8; stride * size as usize];
        for (i, bgra) in pixels.chunks_exact(4).enumerate() {
            if bgra[3] == 0 {
                let x = i % size as usize;
                mask_bits[i / size as usize * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
        let mask = CreateBitmap(size, size, 1, 1, mask_bits.as_ptr().cast());
        let result = if mask.is_null() {
            None
        } else {
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                hbmColor: color,
                hbmMask: mask,
                ..Default::default()
            });
            DeleteObject(mask);
            Icon::owned(icon)
        };
        DeleteObject(color);
        result
    }
}
