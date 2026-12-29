use crate::Result;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

pub fn bytes(name: &str) -> Result<&'static [u8]> {
    BUNDLED
        .binary_search_by_key(&name, |&(name, _)| name)
        .map(|index| BUNDLED[index].1)
        .map_err(|_| format!("Missing bundled asset: {name}").into())
}

pub fn image(name: &str) -> Result<image::DynamicImage> {
    image::load_from_memory_with_format(bytes(name)?, image::ImageFormat::Png)
        .map_err(|error| format!("Cannot decode bundled asset {name}: {error}").into())
}

#[test]
fn loads_embedded_assets_and_names_missing_assets() {
    assert!(BUNDLED.windows(2).all(|pair| pair[0].0 < pair[1].0));
    for &(name, data) in BUNDLED {
        assert!(std::ptr::eq(bytes(name).unwrap(), data), "{name}");
    }
    assert_eq!(image("app-icon.png").unwrap().width(), 256);
    let error = bytes("missing.json").unwrap_err();
    assert!(error.to_string().contains("missing.json"));
}
