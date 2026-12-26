use crate::Result;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

#[cfg(windows)]
use std::{fs, path::Path, time::SystemTime};

#[cfg(windows)]
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(300);

const BASE: &str = "https://poe.ninja/poe2/api/economy";
const EXCHANGE: &[&str] = &[
    "Ritual",
    "Currency",
    "Fragments",
    "Essences",
    "SoulCores",
    "Idols",
    "Runes",
    "Delirium",
    "Verisium",
    "Expedition",
    "Abyss",
    "Breach",
    "UncutGems",
    "LineageSupportGems",
];
const FORGEMARKS: &str = "Forgemarks";
const UNIQUES: &[&str] = &[
    "UniqueArmours",
    "UniqueWeapons",
    "UniqueAccessories",
    "UniqueJewels",
    "UniqueFlasks",
    "UniqueCharms",
    "UniqueSanctumRelics",
    "UniqueTablets",
    "PrecursorTablets",
];

#[derive(Deserialize)]
struct League {
    name: String,
}

#[derive(Deserialize)]
struct Overview {
    core: Option<Core>,
    lines: Vec<Line>,
    #[serde(default)]
    items: Vec<Entry>,
}

#[derive(Deserialize)]
struct Core {
    primary: String,
    rates: HashMap<String, f64>,
}

impl Core {
    fn rate(&self, name: &str) -> Result<f64> {
        let rate = if name == self.primary {
            1.
        } else {
            *self.rates.get(name).unwrap_or(&0.)
        };
        if !rate.is_finite() || rate <= 0. {
            return Err(format!("Missing poe.ninja rate: {name}").into());
        }
        Ok(rate)
    }
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    // Exchange IDs are strings. Stash IDs can be numbers.
    id: Option<serde_json::Value>,
    name: Option<String>,
    primary_value: Option<f64>,
    base_type: Option<String>,
    listing_count: Option<u64>,
    #[serde(default)]
    corrupted: bool,
}

#[derive(Clone, Default)]
#[cfg_attr(windows, derive(serde::Serialize, Deserialize))]
pub struct Prices {
    pub league: String,
    #[cfg_attr(windows, serde(skip))]
    pub by_name: HashMap<String, f64>,
    ex_per_div: f64,
    chaos_per_div: Option<f64>,
    currency: BTreeMap<String, f64>,
}

#[cfg(all(test, windows))]
#[test]
fn reuses_complete_prices_only_for_the_same_target_before_expiry() {
    let path = std::env::temp_dir().join(format!("oxide-market-cache-{}.json", std::process::id()));
    let saved = SystemTime::now();
    let book = Prices {
        league: "Standard".into(),
        by_name: HashMap::from([("Some item".into(), 0.5)]),
        ex_per_div: 100.,
        ..Prices::default()
    };
    book.save_cache(&path, None, saved).unwrap();
    let soon = saved + Duration::from_secs(60);
    let (cached, remaining) = Prices::read_cache(&path, None, soon).unwrap().unwrap();
    assert_eq!(cached.by_name, book.by_name);
    assert_eq!(cached.league, book.league);
    assert_eq!(cached.divine_per_unit("ex"), Some(0.01));
    assert_eq!(remaining, Duration::from_secs(240));
    assert!(
        Prices::read_cache(&path, Some("Standard"), soon)
            .unwrap()
            .is_none()
    );
    assert!(
        Prices::read_cache(&path, None, saved + REFRESH_INTERVAL)
            .unwrap()
            .is_none()
    );
    assert!(
        Prices::read_cache(&path, None, saved - Duration::from_secs(1))
            .unwrap()
            .is_none()
    );

    book.save_cache(&path, Some("Standard"), soon).unwrap();
    let (_, remaining) = Prices::read_cache(&path, Some("Standard"), soon)
        .unwrap()
        .unwrap();
    assert_eq!(remaining, REFRESH_INTERVAL);
    fs::write(&path, "invalid JSON").unwrap();
    assert!(Prices::read_cache(&path, None, soon).is_err());
    fs::remove_file(&path).unwrap();
    assert!(Prices::read_cache(&path, None, soon).unwrap().is_none());
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .user_agent(concat!("price-oxide/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn leagues(agent: &ureq::Agent) -> Result<Vec<String>> {
    log::debug!("Requesting the poe.ninja league list.");
    let leagues: Vec<_> = agent
        .get(format!("{BASE}/leagues"))
        .call()?
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_json::<Vec<League>>()?
        .into_iter()
        .map(|league| league.name)
        .filter(|name| !name.trim().is_empty())
        .collect();
    log::info!("Loaded {} market leagues.", leagues.len());
    Ok(leagues)
}

#[cfg(windows)]
pub fn league_choices() -> Result<Vec<String>> {
    leagues(&agent())
}

pub fn unit_name(unit: &str) -> &str {
    match unit {
        "ex" => "Exalted Orb",
        "chaos" => "Chaos Orb",
        "div" => "Divine Orb",
        name => name,
    }
}

impl Prices {
    fn for_league(agent: &ureq::Agent, league: Option<&str>) -> Result<Self> {
        let league = match league {
            Some(name) => name.to_owned(),
            None => leagues(agent)?
                .into_iter()
                .find(|l| !l.starts_with("HC ") && l != "Standard" && l != "Hardcore")
                .unwrap_or_else(|| "Standard".into()),
        };
        Ok(Self {
            league,
            ..Self::default()
        })
    }

    fn category(
        &mut self,
        agent: &ureq::Agent,
        path: &str,
        category: &str,
        unique: bool,
    ) -> Result<()> {
        log::debug!("Requesting market category {category}.");
        let json = agent
            .get(format!("{BASE}/{path}"))
            .query("league", &self.league)
            .query("type", category)
            .call()?
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_json()?;
        self.add(json, unique, category == "Currency")
    }

    #[cfg(windows)]
    pub fn load_currency(league: Option<&str>) -> Result<Self> {
        log::info!("Loading market currency rates.");
        let agent = agent();
        let mut prices = Self::for_league(&agent, league)?;
        prices.category(&agent, "exchange/current/overview", "Currency", false)?;
        log::info!("Market currency rate request complete.");
        Ok(prices)
    }

    pub fn load(league: Option<&str>) -> Result<Self> {
        log::info!("Refreshing the market price table.");
        let agent = agent();
        let mut prices = Self::for_league(&agent, league)?;
        for (types, path, unique) in [
            (EXCHANGE, "exchange/current/overview", false),
            (UNIQUES, "stash/current/item/overview", true),
        ] {
            for category in types {
                std::thread::sleep(Duration::from_secs(1));
                prices
                    .category(&agent, path, category, unique)
                    .map_err(|error| {
                        log::warn!("Market category {category} failed to load.");
                        format!(
                            "Could not load {} prices for {}: {error}",
                            category, prices.league
                        )
                    })?;
            }
        }
        std::thread::sleep(Duration::from_secs(1));
        if let Err(error) = prices.category(&agent, "exchange/current/overview", FORGEMARKS, false)
        {
            log::warn!(
                "Cannot load Forgemark prices for {}: {error}",
                prices.league
            );
        }
        if prices.by_name.is_empty() {
            return Err(format!("No prices for {}", prices.league).into());
        }
        log::info!("Loaded {} market prices.", prices.by_name.len());
        Ok(prices)
    }

    #[cfg(windows)]
    pub fn read_cache(
        path: &Path,
        league: Option<&str>,
        now: SystemTime,
    ) -> Result<Option<(Self, Duration)>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let (saved, target, mut book, items): (SystemTime, Option<String>, Self, HashMap<_, _>) =
            serde_json::from_slice(&bytes)?;
        if target.as_deref() != league || items.is_empty() {
            return Ok(None);
        }
        let Some(remaining) = now
            .duration_since(saved)
            .ok()
            .and_then(|age| REFRESH_INTERVAL.checked_sub(age))
            .filter(|remaining| !remaining.is_zero())
        else {
            return Ok(None);
        };
        book.by_name = items;
        Ok(Some((book, remaining)))
    }

    #[cfg(windows)]
    pub fn save_cache(&self, path: &Path, league: Option<&str>, now: SystemTime) -> Result<()> {
        // The window snapshot omits item prices. Store them separately in the cache.
        let bytes = serde_json::to_vec(&(now, league, self, &self.by_name))?;
        crate::settings::replace_file(path, &bytes)
    }

    fn add(&mut self, data: Overview, unique: bool, currency: bool) -> Result<()> {
        if data.lines.is_empty() {
            return Ok(());
        }
        let core = data.core.ok_or("Missing poe.ninja currency rates")?;
        let div = core.rate("divine")?;
        if currency {
            self.ex_per_div = core.rate("exalted").map_or(0., |rate| rate / div);
            self.chaos_per_div = core.rate("chaos").ok().map(|rate| rate / div);
        }
        let names: HashMap<_, _> = data.items.into_iter().map(|i| (i.id, i.name)).collect();
        let mut best = HashMap::<String, (u64, f64)>::new();
        for line in data.lines {
            let name = if unique {
                if line.corrupted
                    || !line.base_type.is_some_and(|base| {
                        !base.starts_with("Runemastered ") && !base.starts_with("Runeforged ")
                    })
                {
                    continue;
                }
                line.name.as_ref()
            } else {
                line.id
                    .as_ref()
                    .and_then(serde_json::Value::as_str)
                    .and_then(|id| names.get(id))
            };
            if let (Some(name), Some(value)) = (name, line.primary_value) {
                let value = value * div;
                if !value.is_finite() || value <= 0. {
                    continue;
                }
                let n = line.listing_count.unwrap_or(0);
                let entry = best.entry(name.clone()).or_insert((n, value));
                if n > entry.0 {
                    *entry = (n, value);
                }
            }
        }
        for (name, (_, value)) in best {
            if currency {
                self.currency.insert(name.clone(), value);
            }
            self.by_name.entry(name).or_insert(value);
        }
        Ok(())
    }

    #[cfg(windows)]
    pub fn match_text(&self, text: &str) -> Option<f64> {
        if let Some(value) = self.by_name.get(text) {
            return Some(*value);
        }
        fn key(value: &str) -> String {
            value
                .chars()
                .filter(|ch| ch.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect()
        }
        let text = key(text);
        let mut found = self.by_name.iter().filter(|(name, _)| key(name) == text);
        let (_, price) = found.next()?;
        found.next().is_none().then_some(*price)
    }

    pub fn divine_per_item(&self, name: &str) -> Option<f64> {
        match name {
            "Divine Orb" => Some(1.),
            "Exalted Orb" if self.ex_per_div > 0. => Some(1. / self.ex_per_div),
            "Chaos Orb" => self
                .chaos_per_div
                .map(|rate| 1. / rate)
                .or_else(|| self.by_name.get(name).copied()),
            _ => self.by_name.get(name).copied(),
        }
    }

    pub fn divine_per_unit(&self, unit: &str) -> Option<f64> {
        let name = unit_name(unit);
        let rate = match name {
            "Divine Orb" => Some(1.),
            "Exalted Orb" if self.ex_per_div > 0. => Some(1. / self.ex_per_div),
            "Chaos Orb" if self.chaos_per_div.is_some() => self.chaos_per_div.map(|rate| 1. / rate),
            _ => self.currency.get(name).copied(),
        }?;
        (rate.is_finite() && rate > 0.).then_some(rate)
    }

    #[cfg(windows)]
    pub fn units(&self) -> impl Iterator<Item = &str> {
        ["ex", "chaos"]
            .into_iter()
            .filter(|unit| self.divine_per_unit(unit).is_some())
    }

    #[cfg(any(windows, test))]
    pub fn floor_divine(&self, settings: &crate::settings::Settings) -> f64 {
        let Some(floor) = settings.price_floor else {
            return settings.floor_divine;
        };
        self.divine_per_unit(&settings.price_unit)
            .map(|rate| floor * rate)
            .filter(|value| value.is_finite())
            .unwrap_or(settings.floor_divine)
    }

    pub fn label(&self, divine: f64) -> String {
        let rates = ["ex", "chaos"].into_iter().filter_map(|unit| {
            let rate = self.divine_per_unit(unit)?;
            (rate < 1.).then_some((rate, unit))
        });
        let (rate, unit) = if divine < 1. {
            rates
                .clone()
                .filter(|(rate, _)| *rate <= divine)
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .or_else(|| rates.min_by(|a, b| a.0.total_cmp(&b.0)))
                .unwrap_or((1., "div"))
        } else {
            (1., "div")
        };
        let value = divine / rate;
        let decimals = if value.abs() >= 10. { 1 } else { 2 };
        let text = format!("{value:.decimals$}");
        format!(
            "{} {unit}",
            text.trim_end_matches('0').trim_end_matches('.')
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(windows)]
    #[test]
    fn price_choices_only_use_main_currencies_with_rates() {
        let mut prices = Prices {
            ex_per_div: 40.,
            chaos_per_div: Some(5.),
            currency: BTreeMap::from([("Test Orb".into(), 0.25)]),
            ..Prices::default()
        };
        assert_eq!(prices.units().collect::<Vec<_>>(), ["ex", "chaos"]);
        assert_eq!(prices.divine_per_unit("Test Orb"), Some(0.25));
        prices.chaos_per_div = None;
        assert_eq!(prices.units().collect::<Vec<_>>(), ["ex"]);
    }

    #[test]
    fn promotes_price_labels_at_live_exchange_thresholds() {
        let mut prices = Prices {
            ex_per_div: 100.,
            chaos_per_div: Some(10.),
            ..Prices::default()
        };
        for (divine, expected) in [
            (0.005, "0.5 ex"),
            (0.09, "9 ex"),
            (0.1, "1 chaos"),
            (0.14, "1.4 chaos"),
            (0.99, "9.9 chaos"),
            (1., "1 div"),
            (1.4, "1.4 div"),
            (42., "42 div"),
            (420., "420 div"),
        ] {
            assert_eq!(prices.label(divine), expected);
        }
        prices.chaos_per_div = None;
        assert_eq!(prices.label(0.14), "14 ex");
        assert_eq!(prices.label(1.4), "1.4 div");
        prices.chaos_per_div = Some(200.);
        assert_eq!(prices.label(0.005), "1 chaos");
        assert_eq!(prices.label(0.01), "1 ex");
    }

    #[test]
    fn rounds_price_labels_based_on_the_integer_digits() {
        let prices = Prices::default();
        for (value, expected) in [
            (0.004, "0 div"),
            (0.009, "0.01 div"),
            (3., "3 div"),
            (3.2, "3.2 div"),
            (3.456, "3.46 div"),
            (9.999, "10 div"),
            (10.04, "10 div"),
            (12.36, "12.4 div"),
        ] {
            assert_eq!(prices.label(value), expected);
        }
    }

    #[test]
    fn only_currency_overview_sets_display_rates() {
        let mut settings_prices = Prices::default();
        settings_prices
            .add(
                serde_json::from_value(json!({
                    "core": {"primary":"divine", "rates":{"chaos":5}},
                    "items": [{"id":"chaos", "name":"Chaos Orb"}],
                    "lines": [{"id":"chaos", "primaryValue":0.2}]
                }))
                .unwrap(),
                false,
                true,
            )
            .unwrap();
        let mut overlay_prices = settings_prices.clone();
        overlay_prices
            .add(
                serde_json::from_value(json!({
                    "core": {"primary":"divine", "rates":{"exalted":100, "chaos":10}},
                    "lines": [{"name":"Shield", "baseType":"Shield", "primaryValue":1}]
                }))
                .unwrap(),
                true,
                false,
            )
            .unwrap();

        let mut settings = crate::settings::Settings {
            price_floor: Some(5.),
            floor_divine: 0.3,
            ..Default::default()
        };
        for prices in [&settings_prices, &overlay_prices] {
            settings.price_unit = "ex".into();
            assert_eq!(prices.label(0.4), "2 chaos");
            assert_eq!(prices.floor_divine(&settings), 0.3);
            settings.price_unit = "chaos".into();
            assert_eq!(prices.label(0.4), "2 chaos");
            assert_eq!(prices.floor_divine(&settings), 1.);
        }
        assert_eq!(overlay_prices.by_name["Shield"], 1.);
    }

    #[test]
    fn converts_primary_currency_and_uses_plain_unique_with_most_listings() {
        let core = json!({"primary":"chaos", "rates":{"divine":0.1, "exalted":5}});
        let mut prices = Prices::default();
        prices
            .add(
                serde_json::from_value(json!({"core":core,"items":[{"id":"orb","name":"Orb"}],
            "lines":[{"id":"orb","primaryValue":2}]}))
                .unwrap(),
                false,
                true,
            )
            .unwrap();
        prices.add(serde_json::from_value(json!({"core":core,"lines":[
            {"id":232,"name":"Shield","baseType":"Shield","primaryValue":20,"listingCount":3},
            {"id":233,"name":"Shield","baseType":"Shield","primaryValue":10,"listingCount":10},
            {"name":"Shield","baseType":"Shield","primaryValue":99,"listingCount":100,"corrupted":true},
            {"name":"Shield","baseType":"Runeforged Shield","primaryValue":88,"listingCount":90}
        ]})).unwrap(), true, false).unwrap();
        #[cfg(windows)]
        assert_eq!(prices.match_text("o r B"), Some(0.2));
        assert_eq!(prices.label(prices.by_name["Orb"]), "2 chaos");
        assert_eq!(prices.label(prices.by_name["Shield"]), "1 div");

        let settings = crate::settings::Settings {
            price_unit: "Orb".into(),
            price_floor: Some(5.),
            floor_divine: 0.3,
            ..Default::default()
        };
        assert_eq!(prices.floor_divine(&settings), 1.);
        prices.currency.insert("Orb".into(), 0.4);
        assert_eq!(prices.floor_divine(&settings), 2.);
        let other_league = Prices::default();
        assert_eq!(other_league.label(0.3), "0.3 div");
        assert_eq!(other_league.floor_divine(&settings), 0.3);
        let legacy = crate::settings::Settings {
            price_floor: None,
            ..settings
        };
        assert_eq!(prices.floor_divine(&legacy), 0.3);
    }
}
