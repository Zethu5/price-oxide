use crate::{
    Result,
    ritual::{self, Rect},
};
use image::{GrayImage, RgbImage, imageops};
use serde::Deserialize;
use std::{fs, path::Path};

#[derive(Clone, Copy, Deserialize)]
struct Area {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl Area {
    fn place(self, (dx, dy): (i32, i32), frame: &RgbImage) -> Option<Rect> {
        let x = u32::try_from(self.x.checked_add(dx)?).ok()?;
        let y = u32::try_from(self.y.checked_add(dy)?).ok()?;
        (self.width > 0
            && self.height > 0
            && x.checked_add(self.width)? <= frame.width()
            && y.checked_add(self.height)? <= frame.height())
        .then_some(Rect {
            x,
            y,
            w: self.width,
            h: self.height,
        })
    }
}

#[derive(Deserialize)]
struct Slot {
    x: f64,
    y: f64,
    w: u32,
    h: u32,
    name: Option<String>,
    #[serde(default)]
    alternatives: Vec<String>,
}

impl Slot {
    fn area(&self) -> Area {
        Area {
            x: self.x.round_ties_even() as i32 - self.w as i32 / 2,
            y: self.y.round_ties_even() as i32 - self.h as i32 / 2,
            width: self.w,
            height: self.h,
        }
    }
}

#[derive(Deserialize)]
struct Offset {
    x: i32,
    y: i32,
}

#[derive(Deserialize)]
struct Subtab {
    active: Area,
    other: Option<Area>,
    #[serde(default)]
    others: Vec<Area>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TabSpec {
    #[cfg(test)]
    kind: String,
    template: String,
    slots: Vec<Slot>,
    #[serde(default)]
    masks: Vec<Area>,
    active_subtab: Option<Subtab>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    template_area: Area,
    controller_offset: Offset,
    tabs: Vec<TabSpec>,
}

type Tiles = Vec<Vec<(usize, f32)>>;

struct Tab {
    spec: TabSpec,
    background: Tiles,
    full: Tiles,
}

pub struct Reader {
    area: Area,
    controller: Offset,
    tabs: Vec<Tab>,
    blank: [Tiles; 2],
}

pub struct Open<'a> {
    tab: &'a Tab,
    offset: (i32, i32),
}

pub struct Reading<'a> {
    pub bounds: Rect,
    pub items: Vec<(Rect, &'a str)>,
}

impl Reader {
    pub fn load(ui: &Path) -> Result<Self> {
        let layout: Layout = serde_json::from_slice(&fs::read(ui.join("stash-tabs.json"))?)?;
        let area = layout.template_area;
        if area.width < 40 || area.height < 40 {
            return Err("Invalid stash template area".into());
        }
        let read = |file: &str| -> Result<GrayImage> {
            let img = image::open(ui.join(file))?.into_luma8();
            if img.dimensions() != (area.width, area.height) {
                return Err(format!("Wrong stash template size: {file}").into());
            }
            Ok(img)
        };
        let blank = ["stash-blank.png", "stash-blank-keyboard.png"]
            .map(|file| read(file).map(|img| tiles(&highpass(&img), area, |_, _| true)));
        let [controller, keyboard] = blank;
        let mut tabs = Vec::new();
        for spec in layout.tabs {
            let img = highpass(&read(&spec.template)?);
            let masks: Vec<_> = spec
                .slots
                .iter()
                .map(|s| {
                    let a = s.area();
                    Area {
                        x: a.x - 12,
                        y: a.y - 12,
                        width: a.width + 24,
                        height: a.height + 24,
                    }
                })
                .chain(spec.masks.iter().copied())
                .collect();
            let background = tiles(&img, area, |x, y| {
                let (x, y) = (area.x + 4 * x as i32, area.y + 4 * y as i32);
                !masks.iter().any(|m| {
                    x >= m.x && y >= m.y && x < m.x + m.width as i32 && y < m.y + m.height as i32
                })
            });
            let full = tiles(&img, area, |_, _| true);
            tabs.push(Tab {
                spec,
                background,
                full,
            });
        }
        Ok(Self {
            area,
            controller: layout.controller_offset,
            tabs,
            blank: [controller?, keyboard?],
        })
    }

    pub fn locate(&self, frame: &RgbImage) -> Option<Open<'_>> {
        let shift = (frame.width() as i32 - 2560) / 2;
        let controller = (
            self.controller.x + if frame.width() < 2560 { 5 } else { shift },
            self.controller.y,
        );
        let mut best = (0., None);
        for offset in [(0, 0), controller, (0, 47)] {
            let Some(area) = self.area.place(offset, frame) else {
                continue;
            };
            let img = imageops::grayscale(
                &imageops::crop_imm(frame, area.x, area.y, area.w, area.h).to_image(),
            );
            let img = highpass(&img);
            if self
                .blank
                .iter()
                .any(|tiles| score(&img, tiles, 1.) >= 0.80)
            {
                continue;
            }
            for tab in &self.tabs {
                let mut rank = score(&img, &tab.background, 0.4);
                if rank < 0.75 {
                    continue;
                }
                if let Some(sub) = &tab.spec.active_subtab {
                    let active = glow(frame, sub.active.place(offset, frame));
                    let other = sub
                        .other
                        .iter()
                        .chain(&sub.others)
                        .map(|area| glow(frame, area.place(offset, frame)))
                        .fold(0., f32::max);
                    if active - other < 25. {
                        if active.max(other) >= 70. {
                            continue;
                        }
                        rank = score(&img, &tab.full, 0.4);
                        if rank < 0.60 {
                            continue;
                        }
                    }
                }
                if rank > best.0 {
                    best = (rank, Some(Open { tab, offset }));
                }
            }
        }
        best.1
    }
}

impl Open<'_> {
    #[cfg(test)]
    pub fn kind(&self) -> &str {
        &self.tab.spec.kind
    }

    pub fn scan<'a>(&'a self, frame: &RgbImage, art: &'a ritual::Reader) -> Option<Reading<'a>> {
        let mut found = Vec::new();
        for slot in &self.tab.spec.slots {
            let Some(rect) = slot.area().place(self.offset, frame) else {
                continue;
            };
            if let Some(ground) = filled(frame, rect) {
                found.push((slot, rect, ground));
            }
        }
        let mut grounds: Vec<_> = found.iter().map(|row| row.2).collect();
        grounds.sort_unstable();
        let usual = *grounds.get(grounds.len() / 2)?;
        let mut bounds = found[0].1;
        let mut items = Vec::new();
        for (slot, rect, ground) in found {
            if f32::from(ground) < f32::from(usual) * 0.85 || covered(frame, rect, usual) {
                continue;
            }
            let name = if slot.alternatives.is_empty() {
                slot.name.as_deref()
            } else {
                None
            }
            .or_else(|| art.stash_item(frame, rect, &slot.alternatives));
            if let Some(name) = name {
                items.push((rect, name));
                let right = (bounds.x + bounds.w).max(rect.x + rect.w);
                let bottom = (bounds.y + bounds.h).max(rect.y + rect.h);
                bounds.x = bounds.x.min(rect.x);
                bounds.y = bounds.y.min(rect.y);
                bounds.w = right - bounds.x;
                bounds.h = bottom - bounds.y;
            }
        }
        (!items.is_empty()).then_some(Reading { bounds, items })
    }
}

fn highpass(img: &GrayImage) -> Vec<f32> {
    let small = imageops::resize(
        img,
        img.width() / 4,
        img.height() / 4,
        imageops::FilterType::Triangle,
    );
    let blur = imageops::blur(&small, 2.0);
    small
        .as_raw()
        .iter()
        .zip(blur.as_raw())
        .map(|(&a, &b)| f32::from(a) - f32::from(b))
        .collect()
}

fn tiles(img: &[f32], area: Area, use_pixel: impl Fn(u32, u32) -> bool) -> Tiles {
    let (w, h) = (area.width / 4, area.height / 4);
    let mut tiles = Vec::new();
    for row in 0..5 {
        for col in 0..5 {
            let mut tile = Vec::new();
            for y in row * h / 5..(row + 1) * h / 5 {
                for x in col * w / 5..(col + 1) * w / 5 {
                    if use_pixel(x, y) {
                        let i = (y * w + x) as usize;
                        tile.push((i, img[i]));
                    }
                }
            }
            if tile.len() < 30 {
                continue;
            }
            let mean = tile.iter().map(|p| p.1).sum::<f32>() / tile.len() as f32;
            let norm = tile
                .iter()
                .map(|p| (p.1 - mean).powi(2))
                .sum::<f32>()
                .sqrt()
                .max(1.);
            for (_, value) in &mut tile {
                *value = (*value - mean) / norm;
            }
            tiles.push(tile);
        }
    }
    tiles
}

fn score(img: &[f32], tiles: &Tiles, share: f32) -> f32 {
    if tiles.is_empty() {
        return 0.;
    }
    let mut scores = Vec::new();
    for tile in tiles {
        let (mut sum, mut sq, mut dot) = (0., 0., 0.);
        for &(i, template) in tile {
            let v = img[i];
            sum += v;
            sq += v * v;
            dot += v * template;
        }
        scores.push(dot / (sq - sum * sum / tile.len() as f32).max(1.).sqrt());
    }
    scores.sort_unstable_by(|a, b| b.total_cmp(a));
    let n = (scores.len() as f32 * share).ceil() as usize;
    scores[..n].iter().sum::<f32>() / n as f32
}

fn glow(frame: &RgbImage, rect: Option<Rect>) -> f32 {
    let Some(r) = rect else { return 0. };
    let mut sum = 0i64;
    for y in r.y..r.y + r.h {
        for x in r.x..r.x + r.w {
            let [red, _, blue] = frame[(x, y)].0;
            sum += i64::from(red) - i64::from(blue);
        }
    }
    sum as f32 / (r.w * r.h) as f32
}

fn filled(frame: &RgbImage, r: Rect) -> Option<u8> {
    if r.w <= 22 || r.h <= 22 {
        return None;
    }
    let (w, h) = (r.w - 10, r.h - 10);
    let (mut ring, mut bright) = (0, 0);
    let mut ground = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let p = frame[(r.x + x + 5, r.y + y + 5)].0;
            let value = *p.iter().max().unwrap();
            bright += (value >= 130) as u32;
            if x < 6 || y < 6 || x >= w - 6 || y >= h - 6 {
                ring += 1;
                if ritual::item_ground(p) {
                    ground.push(value);
                }
            }
        }
    }
    if bright * 20 <= w * h || ground.len() * 20 < ring {
        return None;
    }
    ground.sort_unstable();
    ground.get(ground.len() / 2).copied()
}

fn covered(frame: &RgbImage, r: Rect, usual: u8) -> bool {
    // shortcut: Compare the dark portion of the label strip. Add the text mask for large UI text.
    let mut brightness = Vec::new();
    for y in r.y + r.h - 11..r.y + r.h - 5 {
        for x in r.x + 5..r.x + r.w - 5 {
            if x >= r.x + r.w / 4 && x < r.x + r.w * 3 / 4 {
                continue;
            }
            brightness.push(*frame[(x, y)].0.iter().max().unwrap());
        }
    }
    brightness.sort_unstable();
    f32::from(brightness[brightness.len() / 2]) < 0.4 * f32::from(usual)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_filled_slots_in_orbs_guide() {
        let reader = Reader::load(Path::new("assets/ui")).unwrap();
        let art = ritual::Reader::load(Path::new("assets")).unwrap();
        let guide = image::load_from_memory(include_bytes!("../tests/fixtures/stash.png"))
            .unwrap()
            .into_rgb8();
        let guide = imageops::resize(&guide, 1140, 1158, imageops::FilterType::Triangle);
        let mut frame = RgbImage::new(2304, 1440);
        assert!(reader.locate(&frame).is_none());
        imageops::replace(&mut frame, &guide, 56, 118);
        let open = reader.locate(&frame).expect("Orbs tab");
        assert_eq!(open.kind(), "Orbs");
        let items = open.scan(&frame, &art).unwrap().items;
        for name in [
            "Orb of Transmutation",
            "Perfect Exalted Orb",
            "Chance Shard",
        ] {
            assert!(items.iter().any(|item| item.1 == name), "Missing {name}");
        }
        assert!(!items.iter().any(|i| i.1 == "Artificer's Shard"));
        let r = items
            .iter()
            .find(|i| i.1 == "Orb of Transmutation")
            .unwrap()
            .0;
        for y in r.y + r.h - 11..r.y + r.h - 5 {
            for x in r.x + 5..r.x + r.w - 5 {
                frame[(x, y)] = image::Rgb([0; 3]);
            }
        }
        let items = open.scan(&frame, &art).unwrap().items;
        assert!(!items.iter().any(|i| i.1 == "Orb of Transmutation"));
    }
}
