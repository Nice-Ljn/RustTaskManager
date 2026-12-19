use super::*;
use std::io::Cursor;

#[test]
fn icon_png_encoding_preserves_rgba_pixels() {
    let pixels = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0];
    let encoded = encode_png(2, 1, &pixels).unwrap();
    let mut decoder = png::Decoder::new(Cursor::new(encoded));
    decoder.set_transformations(png::Transformations::IDENTITY);
    let mut reader = decoder.read_info().unwrap();
    let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut decoded).unwrap();

    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(&decoded[..info.buffer_size()], &pixels[..]);
}

#[test]
fn hicon_png_conversion_preserves_color_alpha_and_row_order() {
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
    };

    assert!(unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0);
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _com = Com;

    // HICON uses BGRA. Distinct corners expose channel swaps and inverted rows.
    let bgra = [
        0x11, 0x22, 0xcc, 0xff, 0x40, 0x60, 0x80, 0x80, 0x00, 0x00, 0x00, 0x00, 0xd0, 0x50, 0x20,
        0xff,
    ];
    let expected = [
        0xcc, 0x22, 0x11, 0xff, 0x80, 0x60, 0x40, 0x80, 0x00, 0x00, 0x00, 0x00, 0x20, 0x50, 0xd0,
        0xff,
    ];
    let icon = from_pixels(2, &bgra).unwrap();
    let encoded = png(&icon).unwrap();
    let decoder = png::Decoder::new(Cursor::new(encoded));
    let mut reader = decoder.read_info().unwrap();
    let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut decoded).unwrap();

    assert_eq!((info.width, info.height), (2, 2));
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    assert_eq!(info.buffer_size(), expected.len());
    for (index, (actual, expected)) in decoded[..info.buffer_size()]
        .chunks_exact(4)
        .zip(expected.chunks_exact(4))
        .enumerate()
    {
        assert_eq!(actual[3], expected[3], "alpha at pixel {index}");
        if expected[3] == 0 {
            continue;
        }
        // Permit only the rounding from conversion through 8-bit premultiplied color.
        let tolerance = u8::from(expected[3] != 255);
        for channel in 0..3 {
            assert!(
                actual[channel].abs_diff(expected[channel]) <= tolerance,
                "color at pixel {index}, channel {channel}: {actual:?} != {expected:?}"
            );
        }
    }
}
