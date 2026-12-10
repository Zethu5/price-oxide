use crate::{Result, anchor::Anchor, ocr::Ocr, ritual::Rect, settings::is_tier};
use image::{Rgb, RgbImage, imageops};
use scraper::{Html, Selector};
use std::{collections::BTreeMap, path::Path, time::Duration};

#[derive(Clone)]
pub(crate) struct Rating {
    pub name: String,
    pub island: String,
    pub mods: String,
    key: Vec<char>,
    pub tier: String,
}

#[derive(Clone)]
pub struct Ratings(pub(crate) Vec<Rating>);

impl Ratings {
    pub fn with_personal(community: Option<&Self>, own: &BTreeMap<String, String>) -> Option<Self> {
        if community.is_none() && own.is_empty() {
            return None;
        }
        let mut ratings = community.cloned().unwrap_or_else(|| Self(Vec::new()));
        ratings.apply(own.clone());
        Some(ratings)
    }

    fn apply(&mut self, own: BTreeMap<String, String>) {
        for (name, tier) in own {
            let key = key(&name);
            if let Some(entry) = self.0.iter_mut().find(|entry| entry.key == key) {
                entry.tier = tier;
            } else {
                self.0.push(Rating {
                    name,
                    island: String::new(),
                    mods: String::new(),
                    key,
                    tier,
                });
            }
        }
    }

    pub fn community() -> Result<Self> {
        log::info!("Loading community Island Rumour ratings.");
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(12)))
            .user_agent(concat!("poe2-price-oxide/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let page = agent
            .get("https://poe.gnejs.app/poe2/expedition/rumours")
            .call()?
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_string()?;
        let ratings = Self::parse(&page);
        if ratings.0.is_empty() {
            return Err("The community source returned no Island Rumour ratings".into());
        }
        log::info!(
            "Loaded {} community Island Rumour ratings.",
            ratings.0.len()
        );
        println!(
            "Loaded {} Island Rumour ratings from Gnejs PoE Tools.",
            ratings.0.len()
        );
        Ok(ratings)
    }

    fn parse(page: &str) -> Self {
        let doc = Html::parse_document(page);
        let rows = Selector::parse("table tr").unwrap();
        let cell = Selector::parse("td").unwrap();
        let mut ratings = Vec::new();
        for row in doc.select(&rows) {
            let mut cells = row.select(&cell);
            let (Some(name), Some(map), Some(mods), Some(tier)) =
                (cells.next(), cells.next(), cells.next(), cells.next())
            else {
                continue;
            };
            let name = name.text().collect::<String>();
            let map = map.text().collect::<String>();
            let raw = tier.text().collect::<String>();
            let tier: String = raw
                .trim()
                .chars()
                .take_while(|c| matches!(c, 'S' | 'A' | 'B' | 'C' | 'D' | 'F' | '+' | '-'))
                .collect();
            if !is_tier(&tier) {
                continue;
            }
            let name = match (key(&name).iter().collect::<String>().as_str(), map.trim()) {
                ("somethingfishy", "Bleached Shoals") => "Bleak and Awful",
                ("bleakandawful", "Barren Atoll") => "Something Fishy",
                _ => name.trim(),
            };
            let key = key(name);
            if !key.is_empty() {
                ratings.push(Rating {
                    name: name.to_owned(),
                    island: map.trim().to_owned(),
                    mods: mods.text().collect::<String>().trim().to_owned(),
                    key,
                    tier,
                });
            }
        }
        Self(ratings)
    }

    fn recognize(&self, text: &str) -> Option<(&Rating, f32)> {
        let text = key(text);
        if text.len() < 4 || text.len() > 100 {
            return None;
        }
        let (mut best, mut next, mut winner) = (0., 0., None);
        for entry in &self.0 {
            let score = similarity(&text, &entry.key);
            if score > best {
                (best, next, winner) = (score, best, Some(entry));
            } else if score > next {
                next = score;
            }
        }
        if best < 0.62 || best - next < 0.14 {
            return None;
        }
        Some((winner?, best))
    }
}

fn key(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn similarity(a: &[char], b: &[char]) -> f32 {
    let mut counts = vec![0u16; b.len() + 1];
    for &c in a {
        let mut previous = 0;
        for (i, &d) in b.iter().enumerate() {
            let cell = counts[i + 1];
            counts[i + 1] = if c == d {
                previous + 1
            } else {
                cell.max(counts[i])
            };
            previous = cell;
        }
    }
    2. * f32::from(counts[b.len()]) / (a.len() + b.len()) as f32
}

pub struct Reader {
    coarse: Anchor,
    left: Anchor,
    right: Anchor,
    ocr: Ocr,
}

pub struct Panel {
    rows: Rect,
    label_x: u32,
}

impl Panel {
    pub fn bounds(&self) -> Rect {
        Rect {
            x: self.label_x,
            y: self.rows.y.saturating_sub(18),
            w: 170,
            h: self.rows.h + 36,
        }
    }
}

pub struct Line {
    pub text: String,
    pub bottom: u32,
}

impl Reader {
    pub fn load(ui: &Path) -> Result<Self> {
        let left = ui.join("rumour-frame-left.png");
        Ok(Self {
            coarse: Anchor::scaled(&left, 2)?,
            left: Anchor::load(&left)?,
            right: Anchor::load(&ui.join("rumour-frame-right.png"))?,
            ocr: Ocr::english()?,
        })
    }

    pub fn locate(&self, frame: &RgbImage) -> Option<Panel> {
        let right = frame.width().checked_sub(480)?;
        let bottom = frame.height().checked_sub(320)?;
        let half = imageops::resize(
            frame,
            frame.width().div_ceil(2),
            frame.height().div_ceil(2),
            imageops::FilterType::Triangle,
        );
        let mut candidates = Vec::new();
        self.coarse
            .visit(&half, 0..=right / 2, 0..=bottom / 2, |x, y, score| {
                if score > 0.52 {
                    candidates.push((x * 2, y * 2, score));
                }
            });
        candidates.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
        let mut used: Vec<(u32, u32)> = Vec::new();
        let mut best = (0.75, None);
        for (x, y, _) in candidates {
            if used
                .iter()
                .any(|&(a, b)| x.abs_diff(a) < 16 && y.abs_diff(b) < 16)
            {
                continue;
            }
            if used.len() == 8 {
                break;
            }
            used.push((x, y));
            let Some((x, y, left)) = self.left.find(
                frame,
                x.saturating_sub(8)..=x + 8,
                y.saturating_sub(8)..=y + 8,
                best.0,
            ) else {
                continue;
            };
            let Some((_, _, right)) = self.right.find(
                frame,
                x + 441..=x + 447,
                y.saturating_sub(3)..=y + 3,
                best.0,
            ) else {
                continue;
            };
            let rows = Rect {
                x: x + 12,
                y: y + 164,
                w: 460,
                h: 150,
            };
            let Some(label_x) = x
                .checked_sub(188)
                .or_else(|| (x + 665 < frame.width()).then_some(x + 495))
            else {
                continue;
            };
            best = (left.min(right), Some(Panel { rows, label_x }));
        }
        best.1
    }

    pub fn scan(&self, frame: &RgbImage, panel: &Panel, ratings: &Ratings) -> Result<Vec<Line>> {
        let mut found: Vec<(f32, &Rating, f32)> = Vec::new();
        let r = panel.rows;
        let crop = imageops::crop_imm(frame, r.x, r.y, r.w, r.h).to_image();
        for (scale, binary) in [(2, false), (2, true), (3, true)] {
            let mut view = imageops::resize(
                &crop,
                r.w * scale,
                r.h * scale,
                imageops::FilterType::Triangle,
            );
            if binary {
                let gray = imageops::grayscale(&view);
                for (p, gray) in view.pixels_mut().zip(gray.pixels()) {
                    *p = Rgb([if gray[0] < 128 { 0 } else { 255 }; 3]);
                }
            }
            for line in self.ocr.read(&view)? {
                if let Some((entry, score)) = ratings.recognize(&line.text) {
                    let y = line.y / scale as f32;
                    if let Some(prior) = found
                        .iter_mut()
                        .find(|(prior, _, _)| (y - prior).abs() < 20.)
                    {
                        if score > prior.2 {
                            *prior = (y, entry, score);
                        }
                    } else {
                        found.push((y, entry, score));
                    }
                }
            }
            if found.len() >= 3 {
                break;
            }
        }
        Ok(found
            .into_iter()
            .map(|(y, entry, _)| Line {
                text: format!("{}: {}", entry.name, entry.tier),
                bottom: r.y + y.round() as u32 + 9,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: &str = "<table><tr><td>Endless Cliffs</td><td>Craggy Peninsula</td><td>Rarity</td><td>A</td></tr><tr><td>Something Fishy</td><td>Bleached Shoals</td><td>Strongbox</td><td><button>D (note)</button></td></tr><tr><td>Wild Roaming Free</td><td>Lush Island</td><td>Experience</td><td>B</td></tr></table>";

    #[test]
    fn parses_and_corrects_community_rows() {
        let ratings = Ratings::parse(ROWS);
        assert_eq!(ratings.recognize("Bleak and Awl...").unwrap().0.tier, "D");
        assert_eq!(ratings.recognize("Wild roamin' free").unwrap().0.tier, "B");
        assert!(ratings.recognize("randomwords").is_none());
        let personal = BTreeMap::from([
            ("endless cliffs".into(), "S+".into()),
            ("Fallen Stars".into(), "A".into()),
        ]);
        let merged = Ratings::with_personal(Some(&ratings), &personal).unwrap();
        assert_eq!(merged.recognize("Endless Cliffs").unwrap().0.tier, "S+");
        assert_eq!(merged.recognize("Fallen Stars").unwrap().0.tier, "A");
        let cleared = Ratings::with_personal(Some(&ratings), &BTreeMap::new()).unwrap();
        assert_eq!(cleared.recognize("Endless Cliffs").unwrap().0.tier, "A");
        assert!(cleared.recognize("Fallen Stars").is_none());
        let offline = Ratings::with_personal(None, &personal).unwrap();
        assert_eq!(offline.recognize("Fallen Stars").unwrap().0.tier, "A");
    }

    #[test]
    fn detects_guide_panel_and_reads_handwriting() {
        if Ocr::english().is_err() {
            return;
        }
        let reader = Reader::load(Path::new("assets/ui")).unwrap();
        let guide = image::load_from_memory(include_bytes!("../tests/fixtures/rumours.png"))
            .unwrap()
            .into_rgb8();
        let guide = imageops::resize(&guide, 1067, 520, imageops::FilterType::Triangle);
        let mut frame = RgbImage::new(1920, 1440);
        assert!(reader.locate(&frame).is_none());
        imageops::replace(&mut frame, &guide, 400, 350);
        let panel = reader.locate(&frame).expect("Paired Island Rumour frame");
        let found = reader.scan(&frame, &panel, &Ratings::parse(ROWS)).unwrap();
        let text: Vec<_> = found.iter().map(|line| line.text.as_str()).collect();
        assert!(text.contains(&"Endless Cliffs: A"), "{text:?}");
        assert!(text.contains(&"Wild Roaming Free: B"), "{text:?}");
    }
}
