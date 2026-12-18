use crate::{Result, anchor::Anchor, ocr::Ocr, ritual::Rect};
use image::{RgbImage, imageops};

mod unique_items;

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
    badge_x: u32,
    badge_width: u32,
    row_height: u32,
    lift: u32,
}

impl Panel {
    pub fn badge_bounds(self, frame_height: u32) -> Rect {
        let x = self.badge_x.saturating_sub(656);
        // The last readable row can have its badge center near the OCR crop edge.
        let bottom = (self.list.y + self.list.h + self.row_height / 2 + 1).min(frame_height);
        Rect {
            x,
            y: self.list.y,
            w: self.badge_x + self.badge_width - x,
            h: bottom - self.list.y,
        }
    }
}

impl Reader {
    pub fn load() -> Result<Self> {
        Ok(Self {
            anchor: Anchor::load("ui/runeshape-page.png")?,
            ocr: Ocr::english()?,
        })
    }

    pub fn locate(&self, frame: &RgbImage) -> Option<Panel> {
        let mut best = (0.65, None);
        for (x, y, list_y, height, row_height, lift) in [
            (560u32, 280u32, 345, 745, 96, 24),
            (563, 128, 190, 705, 54, 0),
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
                let badge_x = ax + 162;
                let badge_width = frame.width().saturating_sub(badge_x).min(150);
                if list.x + list.w <= frame.width()
                    && list.y + list.h <= frame.height()
                    && badge_width >= 56
                {
                    best = (
                        score,
                        Some(Panel {
                            list,
                            badge_x,
                            badge_width,
                            row_height,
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
        let badge_left = panel.badge_bounds(frame.height()).x;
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
            let center = r.y + ((line.y / 2.).round() as u32).saturating_sub(panel.lift);
            rewards.push(Reward {
                rect: Rect {
                    x: badge_left,
                    y: center - panel.row_height / 2,
                    w: panel.badge_x - badge_left,
                    h: panel.row_height,
                },
                name: name.into(),
                count,
            });
        }
        Ok(rewards)
    }
}

// Kind, reward, quantity, area level, and runes from PoE2DB Runeshape Combinations.
const RECIPES: &str = include_str!("remnant/recipes.tsv");

pub fn reward_market_name(text: &str) -> Option<&'static str> {
    let (prefix, name) = text.split_once(':').map_or((None, text), |(prefix, name)| {
        (Some(prefix.trim()), name.trim())
    });
    let level_20_skill = prefix.is_some_and(|prefix| prefix.eq_ignore_ascii_case("Skill Level 20"));
    RECIPES.lines().find_map(|recipe| {
        let mut fields = recipe.split('\t');
        let kind = fields.next()?;
        let reward = fields.next()?;
        if level_20_skill {
            return (kind == "Skill"
                && reward
                    .strip_suffix(" (Level 20)")
                    .is_some_and(|base| base.eq_ignore_ascii_case(name)))
            .then_some(reward);
        }
        (prefix.is_none_or(|prefix| prefix.eq_ignore_ascii_case(kind))
            && reward.eq_ignore_ascii_case(name))
        .then_some(reward)
    })
}

pub fn unique_candidates(text: &str) -> Option<impl Iterator<Item = &'static str>> {
    let find = |text: &str| {
        unique_items::BY_TYPE
            .iter()
            .find_map(|&(row, items)| text.eq_ignore_ascii_case(row).then_some(items))
    };
    // shortcut: Use world-drop candidates until named Runeshape pools are available.
    let groups: [&[_]; 2] = if ["Rare Unique Item", "Very Rare Unique Item"]
        .iter()
        .any(|row| text.eq_ignore_ascii_case(row))
    {
        [&[], &[]]
    } else if text.eq_ignore_ascii_case("Unique Jewellery") {
        [find("Unique Ring")?, find("Unique Amulet")?]
    } else {
        [find(text)?, &[]]
    };
    Some(groups.into_iter().flatten().copied())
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
    fn recognizes_the_rewards_of_all_catalogued_runeshape_recipes() {
        let mut recipes = std::collections::HashSet::new();
        for recipe in RECIPES.lines() {
            assert!(recipes.insert(recipe), "Duplicate recipe: {recipe}");
            let fields: Vec<_> = recipe.split('\t').collect();
            let [kind, reward, quantity, area_level, runes] = fields.as_slice() else {
                panic!("Invalid recipe: {recipe}");
            };
            assert!(area_level.starts_with("Lv"));
            assert!((2..=10).contains(&runes.split_whitespace().count()));
            let row = match *kind {
                "Skill" | "Support" => format!("{kind}: {reward}"),
                _ => format!("{quantity}x {reward}"),
            };
            let (count, name) = parse(&row);
            assert_eq!(count, quantity.parse::<u16>().unwrap(), "{row}");
            if *kind == "Uniques" {
                assert!(unique_candidates(name).is_some(), "{row}");
            } else {
                assert_eq!(reward_market_name(name), Some(*reward), "{row}");
            }
        }
        assert_eq!(recipes.len(), 324);
        assert_eq!(
            reward_market_name("Grim Pillars (Level 20)"),
            Some("Grim Pillars (Level 20)")
        );
        assert_eq!(reward_market_name("Support: Grim Pillars"), None);
        assert_eq!(reward_market_name("Skill Level 19: Grim Pillars"), None);
        assert_eq!(
            reward_market_name("Skill Level 20: Thaumaturgic Flux"),
            None
        );
    }

    #[test]
    fn unique_recipe_catalog_covers_each_typed_reward() {
        let mut names = std::collections::HashSet::new();
        assert_eq!(unique_items::BY_TYPE.len(), 21);
        for &(row, items) in unique_items::BY_TYPE {
            assert!(!items.is_empty(), "{row}");
            for name in unique_candidates(row).unwrap() {
                assert!(names.insert(name), "Duplicate unique: {name}");
            }
        }
        let jewellery: Vec<_> = unique_candidates("Unique Jewellery").unwrap().collect();
        assert!(jewellery.contains(&"Dream Fragments"));
        assert!(jewellery.contains(&"Astramentis"));
        assert!(!jewellery.contains(&"Headhunter"));
        assert!(!names.contains("Runeseeker's Call"));
    }

    #[test]
    fn badge_bounds_include_the_lower_half_of_the_last_badge() {
        let panel = Panel {
            list: Rect {
                x: 70,
                y: 190,
                w: 670,
                h: 705,
            },
            badge_x: 725,
            badge_width: 150,
            row_height: 54,
            lift: 0,
        };
        assert_eq!(panel.badge_bounds(1440).h, 733);
        assert_eq!(panel.badge_bounds(910).h, 720);
    }

    #[test]
    fn reads_runeshape_reward_rows() {
        let Ok(reader) = Reader::load() else {
            eprintln!("Windows English OCR not available");
            return;
        };
        let mut frame = RgbImage::new(900, 1000);
        for (bytes, y) in [
            (
                include_bytes!("../tests/fixtures/runeshape-uncut-spirit-gem.png").as_slice(),
                240,
            ),
            (
                include_bytes!("../tests/fixtures/runeshape-rare-unique-item.png").as_slice(),
                340,
            ),
        ] {
            let row = image::load_from_memory(bytes).unwrap().into_rgb8();
            imageops::replace(&mut frame, &row, 70, y);
        }
        let panel = Panel {
            list: Rect {
                x: 98,
                y: 190,
                w: 670,
                h: 705,
            },
            badge_x: 754,
            badge_width: 146,
            row_height: 54,
            lift: 0,
        };
        let rewards = reader.scan(&frame, panel).unwrap();
        for name in ["Uncut Spirit Gem", "Rare Unique Item"] {
            assert!(
                rewards.iter().any(|row| row.name == name && row.count == 1),
                "Missing {name}: {rewards:?}"
            );
        }
    }

    #[test]
    fn recognizes_level_20_skill_rows_from_the_guide() {
        let Ok(reader) = Reader::load() else {
            eprintln!("Windows English OCR not available");
            return;
        };
        let rows =
            image::load_from_memory(include_bytes!("../tests/fixtures/runeshape-level-20.png"))
                .unwrap()
                .into_rgb8();
        let mut frame = RgbImage::new(900, 1000);
        imageops::replace(&mut frame, &rows, 70, 240);
        let panel = Panel {
            list: Rect {
                x: 98,
                y: 190,
                w: 670,
                h: 705,
            },
            badge_x: 754,
            badge_width: 146,
            row_height: 54,
            lift: 0,
        };
        let rewards = reader.scan(&frame, panel).unwrap();
        let names: Vec<_> = rewards
            .iter()
            .filter_map(|row| reward_market_name(&row.name))
            .collect();
        assert_eq!(
            names,
            [
                "Conductive Runes (Level 20)",
                "Repulsion (Level 20)",
                "Frostflame Nova (Level 20)",
                "Fragments Of The Past (Level 20)",
                "Eternal March (Level 20)",
                "Detonate Living (Level 20)",
            ],
            "OCR rows: {rewards:?}"
        );
    }

    #[test]
    fn reads_remnant_guide_with_windows_ocr() {
        let Ok(reader) = Reader::load() else {
            eprintln!("Windows English OCR not available");
            return;
        };
        let guide = image::load_from_memory(include_bytes!("../tests/fixtures/remnant.png"))
            .unwrap()
            .into_rgb8();
        let anchor = crate::assets::image("ui/runeshape-page.png")
            .unwrap()
            .into_rgb8();
        let mut frame = RgbImage::new(1920, 1440);
        assert!(reader.locate(&frame).is_none());
        imageops::replace(&mut frame, &guide, 32, 264);
        imageops::replace(&mut frame, &anchor, 560, 280);
        let panel = reader.locate(&frame).expect("Remnant panel");
        let bounds = panel.badge_bounds(frame.height());
        assert_eq!(bounds.x, 66);
        assert_eq!(bounds.w, 806);
        let rewards = reader.scan(&frame, panel).unwrap();
        assert!(rewards.iter().all(|row| row.rect.x + row.rect.w == 722));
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
