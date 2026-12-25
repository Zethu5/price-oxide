use crate::{Result, market::Prices, ocr::Ocr};
use image::{Rgb, RgbImage};

pub struct Encounter<'a> {
    pub left: u32,
    pub right: u32,
    pub rows: Vec<(u32, &'a str)>,
}

pub fn is_name(name: &str) -> bool {
    let name = name
        .strip_prefix("Lesser ")
        .or_else(|| name.strip_prefix("Greater "))
        .or_else(|| name.strip_prefix("Perfect "))
        .unwrap_or(name);
    name.starts_with("Essence of ")
}

fn key(text: &str) -> String {
    text.bytes()
        .filter(u8::is_ascii_alphabetic)
        .map(|c| char::from(c.to_ascii_lowercase()))
        .collect()
}

pub fn price_text(book: Option<&Prices>, name: &str, unit: &str) -> String {
    book.and_then(|book| {
        book.divine_per_item(name)
            .map(|value| book.label(value, unit))
    })
    .unwrap_or_else(|| "No price".into())
}

pub fn scan<'a>(
    ocr: &Ocr,
    frame: &RgbImage,
    names: impl Iterator<Item = &'a str>,
) -> Result<Option<Encounter<'a>>> {
    fn blue([r, g, b]: [u8; 3]) -> bool {
        r.abs_diff(g) <= 15 && b.saturating_sub(r.max(g)) >= 45
    }
    // The essence text is blue. The encounter footer is gray.
    if !frame
        .rows()
        .any(|row| row.filter(|p| blue(p.0)).nth(23).is_some())
    {
        return Ok(None);
    }
    let view = RgbImage::from_fn(frame.width(), frame.height(), |x, y| {
        let p = frame.get_pixel(x, y).0;
        let [r, g, b] = p;
        let gray = (95..=160).contains(&r) && r.abs_diff(g) <= 5 && r.abs_diff(b) <= 5;
        Rgb([if blue(p) || gray { 0 } else { 255 }; 3])
    });
    let lines = ocr.read(&view)?;
    let Some(footer) = lines.iter().find(|line| {
        let text = key(&line.text);
        text.contains("imprisonedby") && text.contains("essences")
    }) else {
        return Ok(None);
    };
    let names: Vec<_> = names.map(|name| (key(name), name)).collect();
    let mut rows: Vec<_> = lines
        .iter()
        .filter(|line| line.y < footer.y && line.left >= footer.left && line.right <= footer.right)
        .filter_map(|line| {
            let text = key(&line.text);
            let (_, name) = names.iter().find(|(name, _)| *name == text)?;
            Some((line.y.round() as u32, *name))
        })
        .collect();
    rows.sort_unstable_by_key(|&(y, _)| y);
    Ok((!rows.is_empty()).then_some(Encounter {
        left: footer.left as u32,
        right: footer.right.ceil() as u32,
        rows,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ritual::Reader;

    #[test]
    fn prices_every_catalog_essence_by_exact_name() {
        let reader = Reader::load().unwrap();
        let names: Vec<_> = reader.essence_names().collect();
        assert!(names.len() >= 82);
        let mut book = Prices::default();
        for (i, name) in names.iter().enumerate() {
            book.by_name.insert((*name).into(), i as f64 + 1.);
            assert_eq!(
                price_text(Some(&book), name, "div"),
                format!("{} div", i + 1)
            );
        }
        assert_eq!(price_text(None, names[0], "div"), "No price");
        assert_eq!(price_text(Some(&book), "Unknown", "div"), "No price");
    }

    #[test]
    fn reads_the_encounter_reference_when_supplied() {
        let Some(path) = std::env::var_os("ESSENCE_FRAME") else {
            return;
        };
        let ocr = Ocr::english().unwrap();
        let reader = Reader::load().unwrap();
        let frame = image::open(path).unwrap().into_rgb8();
        let check = |frame: &RgbImage, scale: f32| {
            let encounter = scan(&ocr, frame, reader.essence_names()).unwrap().unwrap();
            assert_eq!(encounter.rows.len(), 2);
            for ((y, name), (expected_y, expected_name)) in encounter.rows.into_iter().zip([
                (280., "Perfect Essence of Sorcery"),
                (320., "Greater Essence of Abrasion"),
            ]) {
                assert_eq!(name, expected_name);
                assert!((y as f32 / scale - expected_y).abs() < 5.);
            }
        };
        check(&frame, 1.);
        let bigger =
            image::imageops::resize(&frame, 2000, 1440, image::imageops::FilterType::Triangle);
        check(&bigger, 1440. / frame.height() as f32);
        let without_footer = image::imageops::crop_imm(&frame, 0, 0, frame.width(), 350).to_image();
        assert!(
            scan(&ocr, &without_footer, reader.essence_names())
                .unwrap()
                .is_none()
        );
    }
}
