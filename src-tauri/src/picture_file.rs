//! A PNG or JPEG file as pixels, for *Choose an image...* on a snapshot area
//! (roadmap `1.77`).
//!
//! Decoded by the Windows Imaging Component, which also encodes every PNG
//! UP-TAKE writes ([`crate::output::encode_png`]): no codec of our own to
//! keep safe. Pixel for pixel, as the founder chose on 2026-12-17: never
//! resized, and neither turned by a photo's orientation tag nor converted by
//! an embedded colour profile, since it is compared with screen pixels.

use uptake_core::bitmap::RgbaBitmap;

/// The most pixels an image may have: more than an 8K monitor shows, so an
/// image past it fits in no area.
const MOST_PIXELS: u64 = 40_000_000;

/// Why a file is not used.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// It has more than [`MOST_PIXELS`].
    TooLarge,
    /// It could not be opened, or is not a PNG or JPEG whatever its name
    /// says. The reason, for the console only.
    Unreadable(String),
}

/// Reads the image file at `path`, and whether it is a JPEG, by what is in it
/// and not by its name.
#[cfg(windows)]
pub(crate) fn read(path: &std::path::Path) -> Result<(RgbaBitmap, bool), Refused> {
    let path = path.to_owned();
    // Its own thread, so COM is started and ended here and nowhere else.
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
        // SAFETY: this thread is new, so nothing else has chosen its COM
        // mode, and everything COM gave is dropped inside `decode` before the
        // matching `CoUninitialize`.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|error| Refused::Unreadable(error.to_string()))?;
            let picture = decode(&path);
            CoUninitialize();
            picture
        }
    })
    .join()
    .unwrap_or_else(|_| Err(Refused::Unreadable("the reader stopped".into())))
}

#[cfg(not(windows))]
pub(crate) fn read(_path: &std::path::Path) -> Result<(RgbaBitmap, bool), Refused> {
    Err(Refused::Unreadable("only read on Windows".into()))
}

/// # Safety
///
/// COM must be started on this thread.
#[cfg(windows)]
unsafe fn decode(path: &std::path::Path) -> Result<(RgbaBitmap, bool), Refused> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
        GUID_WICPixelFormat32bppRGBA, IWICImagingFactory, WICBitmapDitherTypeNone,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::core::HSTRING;

    let unreadable = |error: windows::core::Error| Refused::Unreadable(error.to_string());
    // SAFETY: COM is started (this function's contract). Every pointer passed
    // is to a live local, and `CopyPixels` is given the buffer with its length.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(unreadable)?;
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(unreadable)?;
        // By its contents: Windows picks the codec by them, not by the name,
        // and only these two are offered.
        let container = decoder.GetContainerFormat().map_err(unreadable)?;
        if container != GUID_ContainerFormatPng && container != GUID_ContainerFormatJpeg {
            return Err(Refused::Unreadable("neither PNG nor JPEG".into()));
        }
        let frame = decoder.GetFrame(0).map_err(unreadable)?;
        let (mut width, mut height) = (0_u32, 0_u32);
        frame.GetSize(&mut width, &mut height).map_err(unreadable)?;
        // Before a byte is set aside for it.
        if u64::from(width) * u64::from(height) > MOST_PIXELS {
            return Err(Refused::TooLarge);
        }
        let converter = factory.CreateFormatConverter().map_err(unreadable)?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(unreadable)?;
        let mut pixels = vec![0_u8; width as usize * height as usize * 4];
        converter
            .CopyPixels(std::ptr::null(), width * 4, &mut pixels)
            .map_err(unreadable)?;
        RgbaBitmap::from_pixels(uptake_core::geometry::Size::new(width, height), pixels)
            .map(|picture| (picture, container == GUID_ContainerFormatJpeg))
            .ok_or_else(|| Refused::Unreadable("no pixels".into()))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{Refused, read};
    use uptake_core::bitmap::RgbaBitmap;
    use uptake_core::geometry::Size;

    /// A file in the temp folder, gone when dropped.
    struct TempFile(std::path::PathBuf);
    impl TempFile {
        fn new(name: &str, bytes: &[u8]) -> Self {
            let name = format!("uptake-picture-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, bytes).unwrap_or_else(|error| unreachable!("{error}"));
            Self(path)
        }
    }
    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn picture() -> RgbaBitmap {
        let pixels = (0..9_u8 * 5)
            .flat_map(|at| {
                let alpha = if at % 3 == 0 { 0 } else { 255 };
                [at * 5, 200 - at, 40 + at, alpha]
            })
            .collect();
        RgbaBitmap::from_pixels(Size::new(9, 5), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"))
    }

    #[test]
    fn a_png_is_read_pixel_for_pixel_with_its_transparency() {
        let png = crate::output::encode_png(&picture()).unwrap_or_else(|e| unreachable!("{e}"));
        let file = TempFile::new("a.jpg", &png);
        let (read, jpeg) = read(&file.0).unwrap_or_else(|error| unreachable!("{error:?}"));
        assert!(!jpeg, "whatever its name says");
        assert_eq!(read.size(), Size::new(9, 5));
        for (got, was) in read.pixels().chunks(4).zip(picture().pixels().chunks(4)) {
            assert_eq!(got[3], was[3], "its transparency");
            if was[3] == 255 {
                assert_eq!(got, was);
            }
        }
    }

    #[test]
    fn a_jpeg_is_read_whatever_its_name_says() {
        let grey = RgbaBitmap::from_pixels(Size::new(16, 8), [120, 120, 120, 255].repeat(128))
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        let jpeg = crate::output::encode_jpeg(&grey).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(jpeg[..2], [0xFF, 0xD8], "a JPEG");
        let file = TempFile::new("b.png", &jpeg);
        let (read, is_jpeg) = read(&file.0).unwrap_or_else(|error| unreachable!("{error:?}"));
        assert!(is_jpeg);
        assert_eq!(read.size(), Size::new(16, 8));
        for pixel in read.pixels().chunks(4) {
            assert!(pixel[..3].iter().all(|c| c.abs_diff(120) <= 2), "{pixel:?}");
            assert_eq!(pixel[3], 255);
        }
    }

    #[test]
    fn anything_else_is_refused() {
        // A bitmap Windows itself could decode, by a PNG's name.
        let mut bmp = b"BM".to_vec();
        for field in [58_u32, 0, 54, 40, 1, 1] {
            bmp.extend_from_slice(&field.to_le_bytes());
        }
        bmp.extend_from_slice(&[1, 0, 24, 0]);
        bmp.extend_from_slice(&[0; 24]);
        bmp.extend_from_slice(&[10, 20, 30, 0]);
        let file = TempFile::new("c.png", &bmp);
        assert_eq!(
            read(&file.0),
            Err(Refused::Unreadable("neither PNG nor JPEG".into()))
        );
        let text = TempFile::new("d.png", b"not an image");
        assert!(matches!(read(&text.0), Err(Refused::Unreadable(_))));
        assert!(matches!(
            read(std::path::Path::new("Z:/no/such/file.png")),
            Err(Refused::Unreadable(_))
        ));
    }

    #[test]
    fn an_image_past_the_limit_is_refused_by_its_size() {
        // Blank and one past the limit; a PNG of it is small.
        let (width, height) = (8_000, 5_001);
        let pixels = vec![255; width as usize * height as usize * 4];
        let large = RgbaBitmap::from_pixels(Size::new(width, height), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        let png = crate::output::encode_png(&large).unwrap_or_else(|e| unreachable!("{e}"));
        let file = TempFile::new("e.png", &png);
        assert_eq!(read(&file.0), Err(Refused::TooLarge));
    }
}
