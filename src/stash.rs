use crate::assets;
use crate::{
    Result,
    ritual::{self, Rect},
};
use image::{GrayImage, RgbImage, imageops};
use serde::Deserialize;

#[cfg(windows)]
use crate::{anchor::Anchor, ocr::Ocr};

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
    #[serde(default)]
    alternate_templates: Vec<String>,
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

struct Template {
    background: Tiles,
    full: Tiles,
}

struct Tab {
    spec: TabSpec,
    templates: Vec<Template>,
}

pub struct Reader {
    area: Area,
    controller: Offset,
    tabs: Vec<Tab>,
    blank: [Tiles; 2],
    tablet_grid: (Anchor, Anchor),
    #[cfg(windows)]
    gems: (Anchor, Option<Ocr>),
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
    pub fn load() -> Result<Self> {
        let layout: Layout = serde_json::from_slice(assets::bytes("ui/stash-tabs.json")?)?;
        let area = layout.template_area;
        if area.width < 40 || area.height < 40 {
            return Err("Invalid stash template area".into());
        }
        let read = |file: &str| -> Result<GrayImage> {
            let img = assets::image(&format!("ui/{file}"))?.into_luma8();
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
            let templates = std::iter::once(&spec.template)
                .chain(&spec.alternate_templates)
                .map(|file| {
                    let img = highpass(&read(file)?);
                    let background = tiles(&img, area, |x, y| {
                        let (x, y) = (area.x + 4 * x as i32, area.y + 4 * y as i32);
                        !masks.iter().any(|m| {
                            x >= m.x
                                && y >= m.y
                                && x < m.x + m.width as i32
                                && y < m.y + m.height as i32
                        })
                    });
                    let full = tiles(&img, area, |_, _| true);
                    Ok(Template { background, full })
                })
                .collect::<Result<_>>()?;
            tabs.push(Tab { spec, templates });
        }
        Ok(Self {
            area,
            controller: layout.controller_offset,
            tabs,
            blank: [controller?, keyboard?],
            tablet_grid: (
                Anchor::load("ui/stash-tablet-grid-top-left.png")?,
                Anchor::load("ui/stash-tablet-grid-bottom-right.png")?,
            ),
            #[cfg(windows)]
            gems: (
                Anchor::load("ui/stash-gems-uncut.png")?,
                Ocr::english().ok(),
            ),
        })
    }

    fn offsets(&self, width: u32) -> [(i32, i32); 3] {
        let shift = (width as i32 - 2560) / 2;
        let controller = (
            self.controller.x + if width < 2560 { 5 } else { shift },
            self.controller.y,
        );
        [(0, 0), controller, (0, 47)]
    }

    pub fn locate(&self, frame: &RgbImage) -> Option<Open<'_>> {
        let mut best = (0., None);
        for offset in self.offsets(frame.width()) {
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
                let Some((mut rank, template)) = tab
                    .templates
                    .iter()
                    .map(|template| (score(&img, &template.background, 0.4), template))
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                else {
                    continue;
                };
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
                        rank = score(&img, &template.full, 0.4);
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

    pub fn scan_tablets<'a>(
        &self,
        frame: &RgbImage,
        art: &'a ritual::Reader,
    ) -> Option<Reading<'a>> {
        // shortcut: Match the keyboard grid. Add other layouts when screenshots are available.
        let (top, bottom) = &self.tablet_grid;
        let mut best = (0.88, None);
        top.visit(frame, 0..=120, 260..=420, |x, y, score| {
            if score > best.0
                && bottom
                    .find(frame, x + 787..=x + 791, y + 523..=y + 527, 0.88)
                    .is_some()
            {
                best = (score, Some((x + 14, y + 17)));
            }
        });
        let (x, y) = best.1?;
        let edge = |n: u32| (647 * n + 5) / 10;
        let bounds = Rect {
            x,
            y,
            w: edge(12),
            h: edge(8),
        };
        let mut items = Vec::new();
        for row in 0..8 {
            for col in 0..12 {
                let rect = Rect {
                    x: x + edge(col),
                    y: y + edge(row),
                    w: edge(col + 1) - edge(col),
                    h: edge(row + 1) - edge(row),
                };
                if let Some(name) = art.tablet(frame, rect) {
                    items.push((rect, name));
                }
            }
        }
        (!items.is_empty()).then_some(Reading { bounds, items })
    }

    #[cfg(windows)]
    pub fn scan_gems<'a>(&self, frame: &RgbImage, art: &'a ritual::Reader) -> Option<Reading<'a>> {
        let (anchor, ocr) = &self.gems;
        let ocr = ocr.as_ref()?;
        let (x, y, _) = self
            .offsets(frame.width())
            .into_iter()
            .filter_map(|(dx, dy)| {
                let x = (657 + dx).max(4) as u32;
                let y = (193 + dy).max(4) as u32;
                anchor.find(frame, x - 4..=x + 4, y - 4..=y + 4, 0.9)
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))?;
        let offset = (x as i32 - 657, y as i32 - 193);
        let bounds = Area {
            x: 40,
            y: 256,
            width: 768,
            height: 744,
        }
        .place(offset, frame)?;
        let strip = imageops::crop_imm(frame, bounds.x + 8, bounds.y, 112, bounds.h).to_image();
        let strip = imageops::resize(&strip, 224, 2 * bounds.h, imageops::FilterType::Triangle);
        let mut items = Vec::new();
        for line in ocr.read(&strip).ok()? {
            let mut words = line.text.split_whitespace();
            if !words
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case("level"))
            {
                continue;
            }
            let Some(level) = words.next().and_then(|word| word.parse::<u8>().ok()) else {
                continue;
            };
            if !(1..=20).contains(&level) {
                continue;
            }
            let alternatives = ["Skill", "Spirit", "Support"]
                .map(|kind| format!("Uncut {kind} Gem (Level {level})"));
            // shortcut: Scan the first row below each visible level heading. Add grid detection for wrapped rows.
            let y = bounds.y + (line.y / 2.).round() as u32 + 19;
            if y + 64 > bounds.y + bounds.h {
                continue;
            }
            for column in 0..12 {
                let rect = Rect {
                    x: bounds.x + column * 64,
                    y,
                    w: 64,
                    h: 64,
                };
                if let Some(ground) = filled(frame, rect)
                    && !covered(frame, rect, ground)
                    && let Some(name) = art.stash_item(frame, rect, &alternatives)
                {
                    items.push((rect, name));
                }
            }
        }
        (!items.is_empty()).then_some(Reading { bounds, items })
    }
}

impl<'a> Open<'a> {
    #[cfg(test)]
    pub fn kind(&self) -> &str {
        &self.tab.spec.kind
    }

    pub fn scan(&self, frame: &RgbImage, art: &'a ritual::Reader) -> Option<Reading<'a>> {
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
    // Dark icons need fewer bright pixels when most of the rim has item color.
    let dark_icon = bright * 40 > w * h && ground.len() * 2 >= ring;
    if !dark_icon && (bright * 20 <= w * h || ground.len() * 20 < ring) {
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
    fn reads_delirium_art_in_the_essence_tab() {
        let reader = Reader::load().unwrap();
        let art = ritual::Reader::load().unwrap();
        let tab = reader
            .tabs
            .iter()
            .find(|tab| tab.spec.kind == "Essence")
            .unwrap();
        let open = Open {
            tab,
            offset: (0, 0),
        };
        let screenshot = image::load_from_memory(include_bytes!(
            "../tests/fixtures/stash-essence-delirium.png"
        ))
        .unwrap()
        .into_rgb8();
        let crop = imageops::crop_imm(&screenshot, 12, 12, 64, 64).to_image();
        let mut frame = RgbImage::new(2560, 1440);
        imageops::replace(&mut frame, &crop, 379, 762);
        let reading = open.scan(&frame, &art).unwrap();
        assert_eq!(reading.items[0].1, "Essence of Delirium");
    }

    #[test]
    fn reads_dark_icons_in_orbs_and_abyss_tabs() {
        let reader = Reader::load().unwrap();
        let art = ritual::Reader::load().unwrap();
        for (kind, screenshot, x, y, names) in [
            (
                "Orbs",
                &include_bytes!("../tests/fixtures/stash-dark-orbs.png")[..],
                578,
                399,
                ["Arcanist's Etcher", "Armourer's Scrap"],
            ),
            (
                "Abyss",
                &include_bytes!("../tests/fixtures/stash-dark-abyss.png")[..],
                251,
                541,
                ["Gnawed Collarbone", "Gnawed Rib"],
            ),
        ] {
            let tab = reader
                .tabs
                .iter()
                .find(|tab| tab.spec.kind == kind)
                .unwrap();
            let open = Open {
                tab,
                offset: (0, 0),
            };
            let crop = image::load_from_memory(screenshot).unwrap().into_rgb8();
            let mut frame = RgbImage::new(2560, 1440);
            imageops::replace(&mut frame, &crop, x, y);
            let reading = open.scan(&frame, &art).expect(kind);
            assert_eq!(
                reading.items.iter().map(|item| item.1).collect::<Vec<_>>(),
                names
            );
        }
    }

    #[test]
    fn reads_tablets_in_the_paged_stash_grid() {
        let reader = Reader::load().unwrap();
        let art = ritual::Reader::load().unwrap();
        let crop =
            image::load_from_memory(include_bytes!("../tests/fixtures/stash-tablet-grid.png"))
                .unwrap()
                .into_rgb8();
        let mut frame = RgbImage::new(2560, 1440);
        imageops::replace(&mut frame, &crop, 19, 24);
        let reading = reader.scan_tablets(&frame, &art).expect("Tablet grid");
        assert_eq!(
            reading
                .items
                .iter()
                .map(|(r, name)| (r.x, r.y, *name))
                .collect::<Vec<_>>(),
            [
                (76, 339, "Wraeclast Besieged"),
                (76, 404, "Freedom of Faith")
            ]
        );
        imageops::replace(&mut frame, &RgbImage::new(40, 40), 845, 842);
        assert!(reader.scan_tablets(&frame, &art).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn reads_uncut_gems_by_level_and_skips_cut_gems() {
        let reader = Reader::load().unwrap();
        let art = ritual::Reader::load().unwrap();
        let mut frame = RgbImage::new(2560, 1440);
        assert!(reader.scan_gems(&frame, &art).is_none());
        let crop = image::load_from_memory(include_bytes!("../tests/fixtures/stash-gems.png"))
            .unwrap()
            .into_rgb8();
        imageops::replace(&mut frame, &crop, 0, 165);
        let reading = reader.scan_gems(&frame, &art).expect("Gem Stash tab");
        let mut items = reading.items;
        items.sort_unstable_by_key(|(rect, _)| (rect.y, rect.x));
        assert_eq!(
            items.iter().map(|item| item.1).collect::<Vec<_>>(),
            [
                "Uncut Spirit Gem (Level 13)",
                "Uncut Spirit Gem (Level 13)",
                "Uncut Skill Gem (Level 12)",
                "Uncut Skill Gem (Level 12)",
                "Uncut Skill Gem (Level 12)",
                "Uncut Spirit Gem (Level 12)",
                "Uncut Skill Gem (Level 10)",
                "Uncut Spirit Gem (Level 10)",
                "Uncut Skill Gem (Level 9)",
                "Uncut Skill Gem (Level 9)",
                "Uncut Skill Gem (Level 6)",
                "Uncut Skill Gem (Level 5)",
                "Uncut Skill Gem (Level 5)",
            ]
        );
    }

    #[test]
    fn reads_the_carved_currency_tab() {
        let reader = Reader::load().unwrap();
        let art = ritual::Reader::load().unwrap();
        let crop = assets::image("ui/stash-orbs-carved.png")
            .unwrap()
            .into_rgb8();
        let mut frame = RgbImage::new(2560, 1440);
        imageops::replace(&mut frame, &crop, 40, 240);
        // Remove the contents of one slot without changing the tab artwork.
        imageops::replace(&mut frame, &RgbImage::new(70, 70), 49, 295);
        let open = reader.locate(&frame).expect("Carved Currency tab");
        assert_eq!(open.kind(), "Orbs");
        let items = open.scan(&frame, &art).unwrap().items;
        for name in ["Armourer's Scrap", "Artificer's Shard", "Exalted Orb"] {
            assert!(items.iter().any(|item| item.1 == name), "Missing {name}");
        }
        for name in ["Orb of Augmentation", "Greater Exalted Orb"] {
            assert!(!items.iter().any(|item| item.1 == name), "Found {name}");
        }
    }

    #[test]
    fn reads_filled_slots_in_orbs_guide() {
        let reader = Reader::load().unwrap();
        let art = ritual::Reader::load().unwrap();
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
