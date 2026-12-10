use crate::Result;
use image::RgbImage;
use windows::{
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub struct Ocr {
    engine: OcrEngine,
    _apartment: Apartment,
}

pub struct Line {
    pub text: String,
    pub y: f32,
    pub right: f32,
}

impl Ocr {
    pub fn english() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
        let apartment = Apartment;
        let engine =
            OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from("en-US"))?)?;
        log::debug!("Windows English OCR engine ready.");
        Ok(Self {
            engine,
            _apartment: apartment,
        })
    }

    pub fn read(&self, image: &RgbImage) -> Result<Vec<Line>> {
        let pixels: Vec<_> = image
            .pixels()
            .flat_map(|p| [p[2], p[1], p[0], 255])
            .collect();
        let writer = DataWriter::new()?;
        writer.WriteBytes(&pixels)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Bgra8,
            image.width() as i32,
            image.height() as i32,
        )?;
        let result = self.engine.RecognizeAsync(&bitmap)?.join()?;
        let mut lines = Vec::new();
        for line in result.Lines()? {
            let (mut top, mut bottom, mut right) = (f32::INFINITY, 0f32, 0f32);
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                top = top.min(r.Y);
                bottom = bottom.max(r.Y + r.Height);
                right = right.max(r.X + r.Width);
            }
            if top.is_finite() {
                lines.push(Line {
                    text: line.Text()?.to_string_lossy(),
                    y: (top + bottom) / 2.,
                    right,
                });
            }
        }
        Ok(lines)
    }
}
