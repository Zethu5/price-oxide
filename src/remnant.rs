use crate::{Result, anchor::Anchor, ocr::Ocr, ritual::Rect};
use image::{RgbImage, imageops};
use std::path::Path;

pub struct Reader {
    anchor: Anchor,
    ocr: Ocr,
}

#[derive(Debug)]
pub struct Reward {
    pub rect: Rect,
    pub name: String,
    pub count: u16,
}

#[derive(Clone, Copy)]
pub struct Panel {
    list: Rect,
    label_x: u32,
    lift: u32,
}

impl Panel {
    pub fn label_bounds(self) -> Rect {
        Rect {
            x: self.label_x,
            y: self.list.y - self.lift - 17,
            w: 110,
            h: self.list.h + 34,
        }
    }
}

impl Reader {
    pub fn load(ui: &Path) -> Result<Self> {
        Ok(Self {
            anchor: Anchor::load(&ui.join("runeshape-page.png"))?,
            ocr: Ocr::english()?,
        })
    }

    pub fn locate(&self, frame: &RgbImage) -> Option<Panel> {
        let mut best = (0.65, None);
        for (x, y, list_y, height, label_x, lift) in [
            (560u32, 280u32, 345, 745, 618, 52),
            (563, 128, 190, 705, 784, 0),
        ] {
            if let Some((ax, ay, score)) =
                self.anchor
                    .find(frame, x - 70..=frame.width(), y - 16..=y + 16, best.0)
            {
                let x = ax + 70 - x;
                let y_offset = ay as i32 - y as i32;
                let list = Rect {
                    x,
                    y: (list_y + y_offset) as u32,
                    w: 670,
                    h: height,
                };
                let label_x = label_x + x - 70;
                if list.x + list.w <= frame.width()
                    && list.y + list.h <= frame.height()
                    && label_x + 110 <= frame.width()
                {
                    best = (
                        score,
                        Some(Panel {
                            list,
                            label_x,
                            lift,
                        }),
                    );
                }
            }
        }
        best.1
    }

    pub fn scan(&self, frame: &RgbImage, panel: Panel) -> Result<Vec<Reward>> {
        let r = panel.list;
        let crop = imageops::crop_imm(frame, r.x, r.y, r.w, r.h).to_image();
        let crop = imageops::resize(&crop, r.w * 2, r.h * 2, imageops::FilterType::Triangle);
        let mut rewards = Vec::new();
        for line in self.ocr.read(&crop)? {
            if line.right / 2. < r.w.saturating_sub(80) as f32 {
                continue;
            }
            let (count, name) = parse(&line.text);
            if name.chars().filter(|c| c.is_alphabetic()).take(3).count() < 3 {
                continue;
            }
            let y = (r.y + (line.y / 2.).round() as u32).saturating_sub(panel.lift + 17);
            rewards.push(Reward {
                rect: Rect {
                    x: panel.label_x,
                    y,
                    w: 110,
                    h: 34,
                },
                name: name.into(),
                count,
            });
        }
        Ok(rewards)
    }
}

fn parse(text: &str) -> (u16, &str) {
    let text = text.trim();
    if let Some((prefix, name)) = text.split_once(['x', 'X', '×']) {
        let prefix = prefix.trim();
        if (1..=3).contains(&prefix.len()) && name.starts_with(char::is_whitespace) {
            let count = prefix.chars().try_fold(0u16, |count, c| {
                let digit = match c {
                    'O' | 'o' | 'Q' | 'D' => 0,
                    'l' | 'I' | 'i' | '|' | '!' => 1,
                    'Z' | 'z' => 2,
                    'S' | 's' => 5,
                    'B' => 8,
                    c => c.to_digit(10)? as u16,
                };
                Some(count * 10 + digit)
            });
            if let Some(count @ 1..) = count {
                return (count, name.trim());
            }
        }
    }
    (1, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_quantity_without_splitting_item_names() {
        assert_eq!(parse("IOX Exalted Orb"), (10, "Exalted Orb"));
        assert_eq!(parse("3 × Chaos Orb"), (3, "Chaos Orb"));
        assert_eq!(parse("Exalted Orb"), (1, "Exalted Orb"));
        assert_eq!(parse("0x Regal Orb"), (1, "0x Regal Orb"));
    }

    #[test]
    fn reads_remnant_guide_with_windows_ocr() {
        let Ok(reader) = Reader::load(Path::new("assets/ui")) else {
            eprintln!("Windows English OCR not available");
            return;
        };
        let guide = image::load_from_memory(include_bytes!("../tests/fixtures/remnant.png"))
            .unwrap()
            .into_rgb8();
        let anchor = image::open("assets/ui/runeshape-page.png")
            .unwrap()
            .into_rgb8();
        let mut frame = RgbImage::new(1920, 1440);
        assert!(reader.locate(&frame).is_none());
        imageops::replace(&mut frame, &guide, 32, 264);
        imageops::replace(&mut frame, &anchor, 560, 280);
        let panel = reader.locate(&frame).expect("Remnant panel");
        let rewards = reader.scan(&frame, panel).unwrap();
        assert!(
            rewards
                .iter()
                .any(|row| row.name == "Celestial Alloy" && row.count == 1),
            "{rewards:?}"
        );
        assert!(
            rewards
                .iter()
                .any(|row| row.name == "Mystic Alloy" && row.count == 1),
            "{rewards:?}"
        );
    }
}
