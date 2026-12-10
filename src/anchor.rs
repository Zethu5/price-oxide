use crate::Result;
use image::{GrayImage, RgbImage, imageops};
use std::{ops::RangeInclusive, path::Path};

pub struct Anchor {
    size: (u32, u32),
    samples: Vec<(u32, u32, f32)>,
}

impl Anchor {
    pub fn load(path: &Path) -> Result<Self> {
        Self::scaled(path, 1)
    }

    pub fn scaled(path: &Path, divisor: u32) -> Result<Self> {
        let img = image::open(path)?.into_luma8();
        let img = if divisor == 1 {
            img
        } else {
            imageops::resize(
                &img,
                img.width().div_ceil(divisor),
                img.height().div_ceil(divisor),
                imageops::FilterType::Triangle,
            )
        };
        Self::from_gray(&img)
            .ok_or_else(|| format!("Invalid anchor image: {}", path.display()).into())
    }

    #[cfg(windows)]
    pub fn width(&self) -> u32 {
        self.size.0
    }

    pub fn from_gray(img: &GrayImage) -> Option<Self> {
        let mut samples = Vec::new();
        for y in (1..img.height()).step_by(4) {
            for x in (1..img.width()).step_by(4) {
                samples.push((x, y, f32::from(img[(x, y)][0])));
            }
        }
        let mean = samples.iter().map(|p| p.2).sum::<f32>() / samples.len() as f32;
        let norm = samples
            .iter()
            .map(|p| (p.2 - mean).powi(2))
            .sum::<f32>()
            .sqrt();
        if !norm.is_finite() || norm < 1. {
            return None;
        }
        for p in &mut samples {
            p.2 = (p.2 - mean) / norm;
        }
        Some(Self {
            size: img.dimensions(),
            samples,
        })
    }

    pub fn find(
        &self,
        frame: &RgbImage,
        x: RangeInclusive<u32>,
        y: RangeInclusive<u32>,
        minimum: f32,
    ) -> Option<(u32, u32, f32)> {
        let mut best = minimum;
        let mut found = None;
        self.visit(frame, x, y, |x, y, score| {
            if score > best {
                best = score;
                found = Some((x, y, score));
            }
        });
        found
    }

    pub fn visit(
        &self,
        frame: &RgbImage,
        x: RangeInclusive<u32>,
        y: RangeInclusive<u32>,
        mut accept: impl FnMut(u32, u32, f32),
    ) {
        let (aw, ah) = self.size;
        let (left, top) = (*x.start(), *y.start());
        let (Some(max_x), Some(max_y)) = (
            frame.width().checked_sub(aw),
            frame.height().checked_sub(ah),
        ) else {
            return;
        };
        let right = (*x.end()).min(max_x);
        let bottom = (*y.end()).min(max_y);
        if right < left || bottom < top {
            return;
        }
        let band = imageops::grayscale(
            &imageops::crop_imm(frame, left, top, right - left + aw, bottom - top + ah).to_image(),
        );
        let width = band.width() as usize;
        let pixels = band.as_raw();
        let n = self.samples.len() as f32;
        for y in top..=bottom {
            for x in left..=right {
                let offset = (y - top) as usize * width + (x - left) as usize;
                let (mut sum, mut squares, mut dot) = (0., 0., 0.);
                for &(ix, iy, weight) in &self.samples {
                    let v = pixels[offset + iy as usize * width + ix as usize] as f32;
                    sum += v;
                    squares += v * v;
                    dot += v * weight;
                }
                let score = dot / (squares - sum * sum / n).max(1.).sqrt();
                accept(x, y, score);
            }
        }
    }
}
