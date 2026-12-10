use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

#[cfg(windows)]
mod tooltip;
#[cfg(windows)]
pub use tooltip::Reader as TooltipReader;

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub(crate) enum Corrupted {
    #[default]
    #[serde(alias = "any")]
    Any,
    #[serde(alias = "yes")]
    Yes,
    #[serde(alias = "no")]
    No,
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum GroupKind {
    #[serde(alias = "And")]
    And,
    #[serde(alias = "Or")]
    Or,
    #[serde(alias = "Not")]
    Not,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Group {
    pub kind: GroupKind,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub text: String,
    pub min: Option<u32>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub uses_min: Option<u32>,
    pub tier_min: Option<u32>,
    pub tier_max: Option<u32>,
    pub revives_min: Option<u32>,
    pub revives_max: Option<u32>,
    pub item_rarity: Option<u32>,
    pub pack_size: Option<u32>,
    pub monster_rarity: Option<u32>,
    pub effectiveness: Option<u32>,
    pub drop_chance: Option<u32>,
    pub corrupted: Corrupted,
    pub groups: Vec<Group>,
}

#[derive(Deserialize)]
pub(crate) struct Catalog {
    #[serde(default)]
    pub kinds: Vec<Kind>,
    pub mods: Vec<Family>,
}
#[derive(Deserialize)]
pub(crate) struct Kind {
    pub name: String,
}
#[derive(Deserialize)]
pub(crate) struct Family {
    pub tablet: Option<String>,
    pub lines: Vec<Mod>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Mod {
    pub text: String,
    #[cfg(windows)]
    max: Option<u32>,
    stat: String,
    pub trade: Option<String>,
    #[serde(default)]
    trade_negated: bool,
}

fn stat_filter(stat: &Mod, min: Option<u32>) -> Result<Value> {
    let id = stat
        .trade
        .as_deref()
        .ok_or_else(|| format!("No trade stat ID for {}", stat.text))?;
    let mut value = json!({"id": id});
    if let Some(min) = min.filter(|_| stat.text.contains('#')) {
        value["value"] = if stat.trade_negated {
            json!({"max": -i64::from(min)})
        } else {
            json!({"min": min})
        };
    }
    Ok(value)
}

fn range(min: Option<u32>, max: Option<u32>) -> Result<Value> {
    if min.zip(max).is_some_and(|(min, max)| min > max) {
        return Err("Profile minimum exceeds maximum".into());
    }
    let mut range = Map::new();
    if let Some(min) = min {
        range.insert("min".into(), json!(min));
    }
    if let Some(max) = max {
        range.insert("max".into(), json!(max));
    }
    Ok(range.into())
}

fn singulars(text: &str) -> Vec<String> {
    let key: String = text
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let key = key.replace("anadditional", "additional");
    let mut result = vec![key.clone()];
    result.extend(
        ["s", "es"]
            .into_iter()
            .filter_map(|end| key.strip_suffix(end).map(str::to_owned)),
    );
    result
}

fn twin<'a>(
    own: &Mod,
    own_tablet: Option<&str>,
    kind: &str,
    catalog: &'a Catalog,
) -> Option<&'a Mod> {
    let keys = singulars(&own.text);
    catalog
        .mods
        .iter()
        .filter(|family| match own_tablet {
            Some(_) => family.tablet.is_none(),
            None => family.tablet.as_deref() == Some(kind),
        })
        .flat_map(|family| &family.lines)
        .find(|other| {
            other.stat != own.stat
                && other.trade.is_some()
                && own.text.contains('#') != other.text.contains('#')
                && singulars(&other.text).iter().any(|key| keys.contains(key))
        })
}

impl Profile {
    pub fn read(file: &Path) -> Result<Self> {
        Ok(serde_json::from_str(
            fs::read_to_string(file)?.trim_start_matches('\u{feff}'),
        )?)
    }

    pub fn query(&self, assets: &Path, online_stashes: bool) -> Result<Value> {
        let catalog: Catalog =
            serde_json::from_slice(&fs::read(assets.join(if self.kind.is_some() {
                "tablets/mods.json"
            } else {
                "waystones/mods.json"
            }))?)?;
        let query = self.query_with_catalog(&catalog, online_stashes)?;
        log::debug!("Built query from a saved trade profile.");
        Ok(query)
    }

    pub(crate) fn query_with_catalog(
        &self,
        catalog: &Catalog,
        online_stashes: bool,
    ) -> Result<Value> {
        let tablet = self.kind.as_deref();
        if tablet.is_none() && self.uses_min.is_some() {
            return Err("Set a tablet kind before using usesMin".into());
        }
        let mut filters = json!({"type_filters":{"filters":{"category":{"option":if tablet.is_some() { "map.tablet" } else { "map.waystone" }}}}});
        let mut query =
            json!({"status":{"option":if online_stashes { "available" } else { "securable" }}});
        let summary = [
            ("map_tier", self.tier_min, self.tier_max),
            ("map_revives", self.revives_min, self.revives_max),
            ("map_iir", self.item_rarity, None),
            ("map_packsize", self.pack_size, None),
            ("map_rare_monsters", self.monster_rarity, None),
            ("map_magic_monsters", self.effectiveness, None),
            ("map_bonus", self.drop_chance, None),
        ];
        if let Some(kind) = tablet {
            if !catalog.kinds.iter().any(|k| k.name == kind) {
                return Err(format!("Unknown tablet kind: {kind}").into());
            }
            if summary
                .iter()
                .any(|(_, min, max)| min.is_some() || max.is_some())
                || !matches!(self.corrupted, Corrupted::Any)
            {
                return Err("Waystone filters cannot be used with a tablet kind".into());
            }
            query["type"] = json!(kind);
            filters["type_filters"]["filters"]["rarity"] = json!({"option":"nonunique"});
        } else {
            for (key, min, max) in summary {
                if min.is_some() || max.is_some() {
                    filters["map_filters"]["filters"][key] = range(min, max)?;
                }
            }
            if !matches!(self.corrupted, Corrupted::Any) {
                filters["misc_filters"]["filters"]["corrupted"] = json!({"option":if matches!(self.corrupted, Corrupted::Yes) { "true" } else { "false" }});
            }
        }
        let mut stats = Vec::new();
        let mut all_and = Vec::new();
        if let Some(uses) = self.uses_min.filter(|&uses| uses > 0) {
            all_and
                .push(json!({"id":"pseudo.pseudo_number_of_uses_remaining","value":{"min":uses}}));
        }
        for group in &self.groups {
            let mut rows = Vec::new();
            for rule in &group.rules {
                let (family, stat) = catalog
                    .mods
                    .iter()
                    .filter(|family| family.tablet.is_none() || family.tablet.as_deref() == tablet)
                    .flat_map(|family| family.lines.iter().map(move |line| (family, line)))
                    .find(|(_, line)| line.text == rule.text)
                    .ok_or_else(|| format!("Unknown mod for this item type: {}", rule.text))?;
                let min = if group.kind == GroupKind::Not {
                    None
                } else {
                    rule.min
                };
                let own = stat_filter(stat, min)?;
                let other = tablet
                    .and_then(|kind| twin(stat, family.tablet.as_deref(), kind, catalog))
                    .filter(|other| !group.rules.iter().any(|rule| rule.text == other.text));
                if let Some(other) = other {
                    let other = stat_filter(other, min)?;
                    if group.kind == GroupKind::And {
                        stats
                            .push(json!({"type":"count","value":{"min":1},"filters":[own, other]}));
                        continue;
                    }
                    rows.push(other);
                }
                rows.push(own);
            }
            if rows.is_empty() {
                continue;
            }
            match group.kind {
                GroupKind::And => all_and.extend(rows),
                GroupKind::Or => {
                    stats.push(json!({"type":"count","value":{"min":1},"filters":rows}))
                }
                GroupKind::Not => stats.push(json!({"type":"not","filters":rows})),
            }
        }
        if !all_and.is_empty() {
            stats.insert(0, json!({"type":"and","filters":all_and}));
        }
        if !stats.is_empty() {
            query["stats"] = stats.into();
        }
        query["filters"] = filters;
        Ok(json!({"query":query,"sort":{"price":"asc"}}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waystone_query_keeps_ranges_and_negated_stats() {
        let p: Profile = serde_json::from_value(json!({"tierMin":14,"tierMax":16,"corrupted":"No","groups":[
            {"kind":"or","rules":[{"text":"Players have #% less Cooldown Recovery Rate","min":15}]},
            {"kind":"not","rules":[{"text":"#% increased Monster Damage","min":10}]}
        ]})).unwrap();
        let q = p.query(Path::new("assets"), false).unwrap();
        assert_eq!(
            q["query"]["filters"]["map_filters"]["filters"]["map_tier"],
            json!({"min":14,"max":16})
        );
        assert_eq!(
            q["query"]["stats"][0]["filters"][0]["value"],
            json!({"max":-15})
        );
        assert!(q["query"]["stats"][1]["filters"][0].get("value").is_none());
    }

    #[test]
    fn tablet_query_uses_base_type_and_rejects_a_waystone_range() {
        let mut p: Profile =
            serde_json::from_value(json!({"kind":"Breach Tablet","usesMin":7})).unwrap();
        let q = p.query(Path::new("assets"), true).unwrap();
        assert_eq!(q["query"]["type"], "Breach Tablet");
        assert_eq!(q["query"]["stats"][0]["filters"][0]["value"]["min"], 7);
        assert_eq!(q["query"]["status"]["option"], "available");
        p.tier_min = Some(10);
        assert!(p.query(Path::new("assets"), true).is_err());
    }
}
