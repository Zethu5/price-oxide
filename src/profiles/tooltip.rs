use super::{Catalog, Corrupted, Group, GroupKind, Profile, Rule};
use crate::{Result, anchor::Anchor, ocr::Ocr, ritual::Rect};
use image::{Rgb, RgbImage, imageops};
use serde_json::Value;
use std::{fs, path::Path};

struct Caps {
    left: Anchor,
    right: Anchor,
    coarse: Anchor,
}

pub struct Reader {
    caps: Vec<Caps>,
    waystones: Catalog,
    tablets: Catalog,
    ocr: Ocr,
}

impl Reader {
    pub fn load(assets: &Path) -> Result<Self> {
        Self::with_ocr(assets, Ocr::english()?)
    }

    fn with_ocr(assets: &Path, ocr: Ocr) -> Result<Self> {
        let mut caps = Vec::new();
        for style in ["rare", "magic", "white"] {
            let cap = |side, divisor: f32| -> Result<Anchor> {
                let art =
                    image::open(assets.join(format!("ui/tooltip-header-{style}-{side}.png")))?
                        .into_luma8();
                let factor = 0.9 / divisor;
                let art = imageops::resize(
                    &art,
                    (art.width() as f32 * factor).round() as u32,
                    (art.height() as f32 * factor).round() as u32,
                    imageops::FilterType::Triangle,
                );
                Anchor::from_gray(&art)
                    .ok_or_else(|| format!("Invalid tooltip anchor: {style} {side}").into())
            };
            caps.push(Caps {
                left: cap("left", 1.)?,
                right: cap("right", 1.)?,
                coarse: cap("left", 2.)?,
            });
        }
        Ok(Self {
            caps,
            waystones: serde_json::from_slice(&fs::read(assets.join("waystones/mods.json"))?)?,
            tablets: serde_json::from_slice(&fs::read(assets.join("tablets/mods.json"))?)?,
            ocr,
        })
    }

    fn headers(&self, frame: &RgbImage, (cursor_x, cursor_y): (u32, u32)) -> Vec<(Rect, f32)> {
        let (left, right) = (
            cursor_x.saturating_sub(1350),
            frame.width().min(cursor_x + 850),
        );
        let (top, bottom) = (
            cursor_y.saturating_sub(780),
            frame.height().min(cursor_y + 530),
        );
        if right <= left || bottom <= top {
            return Vec::new();
        }
        let crop = imageops::crop_imm(frame, left, top, right - left, bottom - top).to_image();
        let half = imageops::resize(
            &crop,
            crop.width().div_ceil(2),
            crop.height().div_ceil(2),
            imageops::FilterType::Triangle,
        );
        let mut headers = Vec::new();
        for caps in &self.caps {
            let mut candidates = Vec::new();
            caps.coarse
                .visit(&half, 0..=half.width(), 0..=half.height(), |x, y, score| {
                    if score > 0.56 {
                        candidates.push((left + x * 2, top + y * 2, score));
                    }
                });
            candidates.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
            let mut used: Vec<(u32, u32)> = Vec::new();
            for (x, y, _) in candidates {
                if used
                    .iter()
                    .any(|&(a, b)| x.abs_diff(a) < 22 && y.abs_diff(b) < 22)
                {
                    continue;
                }
                if used.len() == 5 {
                    break;
                }
                used.push((x, y));
                let Some((x, y, l)) = caps.left.find(
                    frame,
                    x.saturating_sub(8)..=x + 8,
                    y.saturating_sub(8)..=y + 8,
                    0.73,
                ) else {
                    continue;
                };
                let Some((end, _, r)) =
                    caps.right
                        .find(frame, x + 300..=x + 1180, y.saturating_sub(4)..=y + 4, 0.69)
                else {
                    continue;
                };
                let w = end + caps.right.width() - x;
                let h = 720.min(frame.height() - y);
                if h >= 100 {
                    headers.push((Rect { x, y, w, h }, l.min(r)));
                }
            }
        }
        headers.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        headers
    }

    pub fn query(
        &self,
        frame: &RgbImage,
        cursor: (u32, u32),
        include_online: bool,
    ) -> Result<Option<(Rect, Value)>> {
        for (body, _) in self.headers(frame, cursor).into_iter().take(4) {
            let title = Rect { h: 76, ..body };
            let title = self.lines(frame, title, false)?.join(" ").to_lowercase();
            let kind = self
                .tablets
                .kinds
                .iter()
                .find(|kind| title.contains(&kind.name.to_lowercase()));
            let tier = title.find("waystone").and_then(|i| {
                let after = &title[i + "waystone".len()..];
                after
                    .find("tier")
                    .and_then(|i| first_number(&after[i + 4..]))
                    .filter(|n| (1..=20).contains(n))
            });
            if tier.is_none() && kind.is_none() {
                continue;
            }
            let text = self.lines(frame, body, true)?;
            let fallback = self.lines(frame, body, false)?;
            if let Some(profile) = self.parse(
                tier,
                kind.map(|kind| kind.name.as_str()),
                [&text, &fallback],
            ) {
                let catalog = if profile.kind.is_some() {
                    &self.tablets
                } else {
                    &self.waystones
                };
                return Ok(Some((
                    body,
                    profile.query_with_catalog(catalog, include_online)?,
                )));
            }
        }
        Ok(None)
    }

    fn lines(&self, frame: &RgbImage, rect: Rect, binary: bool) -> Result<Vec<String>> {
        let crop = imageops::crop_imm(frame, rect.x, rect.y, rect.w, rect.h).to_image();
        let mut view = imageops::resize(
            &crop,
            rect.w * 2,
            rect.h * 2,
            imageops::FilterType::Triangle,
        );
        if binary {
            for px in view.pixels_mut() {
                *px = Rgb([if px.0.into_iter().max().unwrap() >= 168 {
                    0
                } else {
                    255
                }; 3]);
            }
        }
        Ok(self
            .ocr
            .read(&view)?
            .into_iter()
            .map(|line| line.text)
            .collect())
    }

    fn parse(
        &self,
        tier: Option<u32>,
        kind: Option<&str>,
        readings: [&Vec<String>; 2],
    ) -> Option<Profile> {
        let catalog = if tier.is_some() {
            &self.waystones
        } else {
            &self.tablets
        };
        let mut profile = Profile {
            tier_min: tier,
            tier_max: tier,
            kind: kind.filter(|_| tier.is_none()).map(str::to_owned),
            corrupted: if tier.is_some() {
                Corrupted::No
            } else {
                Corrupted::Any
            },
            ..Default::default()
        };
        let mut rules: Vec<Rule> = Vec::new();
        let mut understood = false;
        for reading in readings {
            for raw in reading {
                let line = raw.to_lowercase();
                let letters = key(&line);
                if letters == "unidentified" {
                    return None;
                }
                if letters == "corrupted" && tier.is_some() {
                    profile.corrupted = Corrupted::Yes;
                    continue;
                }
                if letters.starts_with("canbeusedina")
                    || letters.starts_with("waystonescanonlybeusedonce")
                {
                    understood = true;
                    break;
                }
                let value = first_number(&line);
                if let Some(value) = value {
                    let slot = match letters.as_str() {
                        "revivesavailable" if tier.is_some() && value <= 9 => {
                            Some(&mut profile.revives_min)
                        }
                        "itemrarity" if tier.is_some() && value <= 300 => {
                            Some(&mut profile.item_rarity)
                        }
                        "packsize" if tier.is_some() && value <= 300 => {
                            Some(&mut profile.pack_size)
                        }
                        "monsterrarity" if tier.is_some() && value <= 300 => {
                            Some(&mut profile.monster_rarity)
                        }
                        "monstereffectiveness" if tier.is_some() && value <= 300 => {
                            Some(&mut profile.effectiveness)
                        }
                        "waystonedropchance" if tier.is_some() && value <= 300 => {
                            Some(&mut profile.drop_chance)
                        }
                        "usesremaining" if tier.is_none() && value <= 99 => {
                            Some(&mut profile.uses_min)
                        }
                        _ => None,
                    };
                    if let Some(slot) = slot {
                        slot.get_or_insert(value);
                        understood = true;
                        continue;
                    }
                }
                let letters = letters
                    .trim_start_matches("prefix")
                    .trim_start_matches("suffix");
                if letters.len() < 8 {
                    continue;
                }
                let mut hits = catalog
                    .mods
                    .iter()
                    .filter(|family| family.tablet.is_none() || family.tablet.as_deref() == kind)
                    .flat_map(|family| &family.lines)
                    .filter(|stat| stat.trade.is_some() && key(&stat.text) == letters);
                let Some(stat) = hits.next() else {
                    continue;
                };
                if hits.any(|other| other.trade != stat.trade) {
                    continue;
                }
                let min = value
                    .filter(|&v| v > 0 && stat.max.is_none_or(|max| v <= max.saturating_mul(2)));
                if stat.text.contains('#') && min.is_none() {
                    continue;
                }
                if !rules.iter().any(|rule| rule.text == stat.text) {
                    rules.push(Rule {
                        text: stat.text.clone(),
                        min,
                    });
                    understood = true;
                }
            }
        }
        if !understood || (tier.is_none() && profile.uses_min.is_none()) {
            return None;
        }
        profile.groups.push(Group {
            kind: GroupKind::And,
            rules,
        });
        Some(profile)
    }
}

fn first_number(text: &str) -> Option<u32> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let end = text[start..]
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len() - start);
    text[start..start + end].parse().ok()
}

fn key(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_waystone_and_tablet_guide_tooltips() {
        let Ok(ocr) = Ocr::english() else {
            return;
        };
        let reader = Reader::with_ocr(Path::new("assets"), ocr).unwrap();
        for (bytes, expected) in [
            (
                include_bytes!("../../tests/fixtures/waystone.png").as_slice(),
                "map.waystone",
            ),
            (
                include_bytes!("../../tests/fixtures/tablet.png").as_slice(),
                "map.tablet",
            ),
        ] {
            let guide = image::load_from_memory(bytes).unwrap().into_rgb8();
            let guide = imageops::resize(
                &guide,
                1038,
                (guide.height() as f32 * 1.153).round() as u32,
                imageops::FilterType::Triangle,
            );
            let mut frame = RgbImage::new(1920, 1440);
            imageops::replace(&mut frame, &guide, 220, 210);
            let (_, query) = reader
                .query(&frame, (800, 800), false)
                .unwrap()
                .expect(expected);
            assert_eq!(
                query["query"]["filters"]["type_filters"]["filters"]["category"]["option"],
                expected
            );
            assert!(query["query"]["stats"].is_array(), "{query}");
            if expected == "map.waystone" {
                assert_eq!(
                    query["query"]["filters"]["map_filters"]["filters"]["map_tier"]["min"],
                    15
                );
            } else {
                assert_eq!(query["query"]["type"], "Overseer Tablet");
                assert_eq!(query["query"]["stats"][0]["filters"][0]["value"]["min"], 10);
            }
        }
    }
}
