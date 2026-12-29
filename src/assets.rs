use crate::Result;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

pub fn bytes(name: &str) -> Result<&'static [u8]> {
    bundled(name).ok_or_else(|| format!("Missing bundled asset: {name}").into())
}

pub fn image(name: &str) -> Result<image::DynamicImage> {
    image::load_from_memory_with_format(bytes(name)?, image::ImageFormat::Png)
        .map_err(|error| format!("Cannot decode bundled asset {name}: {error}").into())
}

#[test]
fn loads_embedded_assets_and_names_missing_assets() {
    assert_eq!(image("app-icon.png").unwrap().width(), 256);
    let error = bytes("missing.json").unwrap_err();
    assert!(error.to_string().contains("missing.json"));
}
