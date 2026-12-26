use crate::{Result, profiles::Profile};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[derive(Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub league: Option<String>,
    pub auto_scan: bool,
    // Keep the saved key for the cutoff currency.
    pub price_unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_floor: Option<f64>,
    pub floor_divine: f64,
    pub ritual: bool,
    pub stash: bool,
    pub expedition: bool,
    pub rumours: bool,
    pub rumour_ratings: BTreeMap<String, String>,
    pub trade_online: bool,
    pub waystones: Vec<Profile>,
    pub tablets: Vec<Profile>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            league: None,
            auto_scan: false,
            price_unit: "ex".into(),
            price_floor: None,
            floor_divine: 0.,
            ritual: true,
            stash: true,
            expedition: true,
            rumours: true,
            rumour_ratings: BTreeMap::new(),
            trade_online: false,
            waystones: Vec::new(),
            tablets: Vec::new(),
        }
    }
}

impl Settings {
    pub fn read() -> Result<Self> {
        let Some(root) = directory() else {
            return Ok(Self::default());
        };
        let file = root.join("settings.json");
        match fs::read_to_string(&file) {
            Ok(text) => {
                let settings = Self::parse(&text).map_err(|error| {
                    if let Some(json) = error.downcast_ref::<serde_json::Error>() {
                        log::error!(
                            "Invalid settings JSON: {:?} at line {}, column {}.",
                            json.classify(),
                            json.line(),
                            json.column()
                        );
                    } else {
                        log::error!("Settings failed validation.");
                    }
                    format!("{}: {error}", file.display())
                })?;
                log::debug!("Settings loaded from disk.");
                Ok(settings)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                log::debug!("Using default settings. No settings file exists.");
                Ok(Self::default())
            }
            Err(e) => {
                log::error!("Cannot read settings: {:?}.", e.kind());
                Err(format!("Cannot read {}: {e}", file.display()).into())
            }
        }
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut settings: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
        if !settings.floor_divine.is_finite() || settings.floor_divine < 0. {
            return Err("floorDivine must be a non-negative number".into());
        }
        settings.price_unit = settings.price_unit.trim().into();
        if settings.price_unit.is_empty()
            || settings.price_unit.len() > 128
            || settings.price_unit.chars().any(char::is_control)
        {
            return Err("priceUnit must be a currency name".into());
        }
        if settings
            .price_floor
            .is_some_and(|floor| !floor.is_finite() || floor < 0.)
        {
            return Err("priceFloor must be a non-negative number".into());
        }
        for (name, tier) in &settings.rumour_ratings {
            if !name.chars().any(char::is_alphanumeric) || !is_tier(tier) {
                return Err(format!("Invalid rumour rating for {name:?}: {tier:?}").into());
            }
        }
        settings.league = settings
            .league
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Ok(settings)
    }
}

#[cfg(windows)]
pub fn snapshot(file: &std::path::Path) -> Result<Option<String>> {
    match fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
pub fn save(file: &std::path::Path, settings: &Settings, expected: Option<&str>) -> Result<String> {
    if snapshot(file)?.as_deref() != expected {
        log::warn!("Settings save blocked by an external file change.");
        return Err("Settings changed on disk. Reopen the window before saving.".into());
    }
    let mut text = serde_json::to_string_pretty(settings)?;
    text.push('\n');
    Settings::parse(&text)?;
    replace_file(file, text.as_bytes())?;
    log::info!("Settings saved.");
    Ok(text)
}

#[cfg(windows)]
pub(crate) fn replace_file(file: &std::path::Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(file.parent().ok_or("No settings directory")?)?;
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    use std::io::Write;
    let written = output.write_all(bytes).and_then(|()| output.sync_all());
    drop(output);
    if let Err(error) = written.and_then(|()| fs::rename(&temporary, file)) {
        let _ = fs::remove_file(temporary);
        return Err(error.into());
    }
    Ok(())
}

pub fn is_tier(tier: &str) -> bool {
    matches!(tier, "S+" | "S" | "A+" | "A" | "B+" | "B" | "C" | "D" | "F")
}

pub fn directory() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("price-oxide"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_defaults_and_rejects_invalid_settings() {
        let s =
            Settings::parse(r#"{"autoScan":true,"stash":false,"league":" Standard "}"#).unwrap();
        assert!(s.auto_scan && s.ritual && !s.stash);
        assert_eq!(s.league.as_deref(), Some("Standard"));
        assert!(Settings::parse(r#"{"floorDivine":-1}"#).is_err());
        assert!(Settings::parse(r#"{"priceUnit":""}"#).is_err());
        assert!(Settings::parse(r#"{"priceFloor":-1}"#).is_err());
        let s = Settings::parse(r#"{"priceUnit":"Orb of Alchemy","priceFloor":10}"#).unwrap();
        let s = Settings::parse(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s.price_unit, "Orb of Alchemy");
        assert_eq!(s.price_floor, Some(10.));
        assert!(Settings::parse(r#"{"rumourRatings":{"Endless Cliffs":"A+"}}"#).is_ok());
        assert!(Settings::parse(r#"{"rumourRatings":{"Endless Cliffs":"Z"}}"#).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn saves_profiles_without_replacing_changed_settings() {
        let file = std::env::temp_dir()
            .join(format!("oxide-settings-test-{}", std::process::id()))
            .join("settings.json");
        let mut prefs = Settings::default();
        prefs.waystones.push(Profile {
            name: Some("Tier 15".into()),
            tier_min: Some(15),
            ..Default::default()
        });
        let first = save(&file, &prefs, None).unwrap();
        assert_eq!(
            Settings::parse(&first).unwrap().waystones[0].tier_min,
            Some(15)
        );
        assert!(save(&file, &Settings::default(), None).is_err());
        assert_eq!(snapshot(&file).unwrap().as_deref(), Some(first.as_str()));
        assert!(save(&file, &Settings::default(), Some(&first)).is_ok());
        fs::remove_file(file).unwrap();
    }
}
