use crate::{Result, ocr::Ocr};
use image::{Rgb, RgbImage, imageops};

#[derive(Debug)]
pub struct Hint {
    pub x: u32,
    pub above: u32,
    pub text: &'static str,
}

// https://www.poe2wiki.net/wiki/Trial_of_the_Sekhemas#Reward_room
fn loot(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "helmet" => "Helmets",
        "body armour" => "Body armour",
        "gloves" => "Gloves",
        "boots" => "Boots",
        "shield" => "Shields",
        "amulet" => "Amulets",
        "ring" => "Rings",
        "belt" => "Belts",
        "small relic" => "Small relics",
        "medium relic" => "Medium relics",
        "arcanists" => "Currency",
        "hoarders" => "Gold",
        "cartographers" => "Waystones",
        "mysterious" => "Gear · Gold · Relics · Keys",
        "warriors" => "Maces · Quarterstaves · Spears",
        "mages" => "Wands · Sceptres · Staves · Foci",
        "rangers" => "Bows · Crossbows · Quivers",
        "royal" => "Ruby · Emerald · Sapphire Jewels",
        "time lost" | "timelost" => "Time-Lost Jewels",
        "spectrum" => "Grand Spectrum Jewel",
        _ => return None,
    })
}

fn cache(words: &[String], end: usize) -> Option<(usize, &'static str)> {
    if words[end] != "cache" {
        return None;
    }
    let tier = (end.saturating_sub(3)..end)
        .rev()
        .find(|&i| matches!(words[i].as_str(), "bronze" | "silver" | "gold"))?;
    let text = loot(&words[tier + 1..end].join(" "))?;
    if text == "Grand Spectrum Jewel" && words[tier] != "gold" {
        return None;
    }
    let start = if tier > 0 && matches!(words[tier - 1].as_str(), "prime" | "superior") {
        tier - 1
    } else {
        tier
    };
    Some((start, text))
}

pub fn scan(ocr: &Ocr, frame: &RgbImage) -> Result<Vec<Hint>> {
    let scale = f64::from(frame.height()) / 1080.;
    let mut view = imageops::resize(
        frame,
        (f64::from(frame.width()) / scale).round() as u32,
        1080,
        imageops::FilterType::Triangle,
    );
    // The red channel preserves bronze and gold lettering as well as silver.
    for pixel in view.pixels_mut() {
        *pixel = Rgb([if pixel[0] > 88 { 0 } else { 255 }; 3]);
    }
    let px = |n| (f64::from(n) * scale).round() as u32;
    let mut hints = Vec::new();
    for line in ocr.words(&view)? {
        let words: Vec<_> = line.iter().map(|w| token(&w.text)).collect();
        for end in 0..words.len() {
            let Some((start, text)) = cache(&words, end) else {
                continue;
            };
            let title = &line[start..=end];
            let top = title.iter().map(|word| word.top).reduce(f32::min).unwrap();
            let height = title[end - start].bottom - title[end - start].top;
            if title
                .windows(2)
                .any(|pair| pair[1].left - pair[0].right > height * 2.)
            {
                continue;
            }
            hints.push(Hint {
                x: px((title[0].left + line[end].right) / 2.),
                above: px(top - height * 1.5),
                text,
            });
        }
    }
    Ok(hints)
}

fn token(word: &str) -> String {
    word.chars()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_supported_titles_without_guessing_missing_types() {
        for (title, expected) in [
            (
                "Prime Gold Royal Cache",
                Some((0, "Ruby · Emerald · Sapphire Jewels")),
            ),
            ("Superior Silver Arcanist’s Cache!", Some((0, "Currency"))),
            ("Gold Time-Lost Cache", Some((0, "Time-Lost Jewels"))),
            ("Gold Spectrum Cache", Some((0, "Grand Spectrum Jewel"))),
            ("Silver Spectrum Cache", None),
            (
                "Prime Bronze Mage's Cache",
                Some((0, "Wands · Sceptres · Staves · Foci")),
            ),
            ("Prime Silver Body Armour Cache", Some((0, "Body armour"))),
            ("Body Armour Cache", None),
            ("Gold Unnamed Cache", None),
        ] {
            let words: Vec<_> = title.split_whitespace().map(token).collect();
            assert_eq!(cache(&words, words.len() - 1), expected, "{title}");
        }
    }

    #[test]
    fn reads_reference_frames_when_supplied() {
        let Ok(paths) = std::env::var("SEKHEMAS_FRAMES") else {
            eprintln!("Set SEKHEMAS_FRAMES to the three reference images to check game OCR.");
            return;
        };
        let ocr = Ocr::english().unwrap();
        let expected = [
            &[
                "Helmets",
                "Helmets",
                "Rings",
                "Small relics",
                "Ruby · Emerald · Sapphire Jewels",
            ][..],
            &[
                "Currency",
                "Maces · Quarterstaves · Spears",
                "Maces · Quarterstaves · Spears",
                "Wands · Sceptres · Staves · Foci",
                "Boots",
                "Helmets",
                "Ruby · Emerald · Sapphire Jewels",
            ],
            &[
                "Body armour",
                "Body armour",
                "Body armour",
                "Gloves",
                "Currency",
                "Currency",
                "Bows · Crossbows · Quivers",
                "Ruby · Emerald · Sapphire Jewels",
                "Ruby · Emerald · Sapphire Jewels",
            ],
        ];
        let paths: Vec<_> = paths.split(';').collect();
        assert_eq!(paths.len(), expected.len());
        for (path, expected) in paths.into_iter().zip(expected) {
            let frame = image::load_from_memory(&std::fs::read(path).unwrap())
                .unwrap()
                .into_rgb8();
            let frame = imageops::resize(
                &frame,
                (f64::from(frame.width()) * 1440. / f64::from(frame.height())).round() as u32,
                1440,
                imageops::FilterType::Triangle,
            );
            let hints = scan(&ocr, &frame).unwrap();
            let mut actual: Vec<_> = hints.iter().map(|h| h.text).collect();
            actual.sort_unstable();
            let mut expected = expected.to_vec();
            expected.sort_unstable();
            assert_eq!(actual, expected, "{path}: {hints:?}");
            assert!(
                hints
                    .iter()
                    .all(|hint| hint.x < frame.width() && hint.above < frame.height())
            );
        }
    }
}
