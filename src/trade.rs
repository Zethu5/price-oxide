use crate::{Result, market::Prices};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::HashMap, time::Duration};

const HOST: &str = "https://www.pathofexile.com";

#[derive(Deserialize)]
struct Search {
    id: String,
    total: usize,
    result: Vec<String>,
}

#[derive(Deserialize)]
struct Results<T> {
    result: Vec<T>,
}

#[derive(Deserialize)]
struct Record {
    listing: Option<Listing>,
}
#[derive(Deserialize)]
struct Listing {
    price: Option<Asking>,
}
#[derive(Deserialize)]
struct Asking {
    amount: f64,
    currency: String,
}

#[derive(Deserialize)]
struct Section {
    entries: Vec<Currency>,
}
#[derive(Deserialize)]
struct Currency {
    id: String,
    text: String,
}

pub struct Quote {
    pub divine: Option<f64>,
    pub total: usize,
    pub unpriced: usize,
}

pub fn price(query: &Value, prices: &Prices) -> Result<Quote> {
    log::info!("Starting a trade price lookup.");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent(concat!("poe2-price-oxide/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let league = utf8_percent_encode(&prices.league, NON_ALPHANUMERIC);
    let search: Search = read(
        agent
            .post(format!("{HOST}/api/trade2/search/poe2/{league}"))
            .header("Accept", "application/json")
            .send_json(query)?,
    )?;
    if search.result.is_empty() {
        log::info!("Trade lookup found no listings to sample.");
        return Ok(Quote {
            divine: None,
            total: search.total,
            unpriced: 0,
        });
    }
    let ids: Vec<_> = search.result.iter().take(10).map(String::as_str).collect();
    if ids
        .iter()
        .any(|id| id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err("The trade site returned an invalid listing ID".into());
    }
    let listings: Results<Option<Record>> = read(
        agent
            .get(format!("{HOST}/api/trade2/fetch/{}", ids.join(",")))
            .header("Accept", "application/json")
            .query("query", &search.id)
            .query("realm", "poe2")
            .call()?,
    )?;
    let rows: Vec<_> = listings
        .result
        .into_iter()
        .flatten()
        .filter_map(|row| row.listing?.price)
        .collect();
    let currencies = if rows
        .iter()
        .any(|p| standard_currency(&p.currency).is_none())
    {
        let answer: Results<Section> = read(
            agent
                .get(format!("{HOST}/api/trade2/data/static"))
                .header("Accept", "application/json")
                .call()?,
        )?;
        answer
            .result
            .into_iter()
            .flat_map(|section| section.entries)
            .map(|entry| (entry.id, entry.text))
            .collect::<HashMap<_, _>>()
    } else {
        HashMap::new()
    };
    let converted: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            if !row.amount.is_finite() || row.amount <= 0. {
                return None;
            }
            let name = standard_currency(&row.currency)
                .or_else(|| currencies.get(&row.currency).map(String::as_str))?;
            let value = prices.divine_per_item(name)? * row.amount;
            value.is_finite().then_some(value)
        })
        .collect();
    let unpriced = rows.len() - converted.len();
    log::info!(
        "Trade lookup complete: {} matches, {unpriced} sample prices unavailable.",
        search.total
    );
    Ok(Quote {
        divine: representative(converted),
        total: search.total,
        unpriced,
    })
}

fn read<T: DeserializeOwned>(mut response: ureq::http::Response<ureq::Body>) -> Result<T> {
    if !response.status().is_success() {
        log::warn!(
            "Trade request returned HTTP {}.",
            response.status().as_u16()
        );
    }
    if response.status().as_u16() == 429 {
        let after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok());
        return Err(match after {
            Some(after) => format!("Trade rate limit. Retry-After: {after}"),
            None => "Trade rate limit. Wait at least one minute before trying again.".into(),
        }
        .into());
    }
    if !response.status().is_success() {
        return Err(format!(
            "The trade site returned HTTP {}",
            response.status().as_u16()
        )
        .into());
    }
    Ok(response
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_json()?)
}

fn standard_currency(id: &str) -> Option<&'static str> {
    match id {
        "divine" => Some("Divine Orb"),
        "exalted" => Some("Exalted Orb"),
        "chaos" => Some("Chaos Orb"),
        _ => None,
    }
}

fn representative(mut prices: Vec<f64>) -> Option<f64> {
    prices.sort_unstable_by(f64::total_cmp);
    prices.get(usize::from(prices.len() >= 4)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_second_cheapest_only_with_four_prices() {
        assert_eq!(representative(vec![7., 1., 4., 6.]), Some(4.));
        assert_eq!(representative(vec![7., 1., 4.]), Some(1.));
        assert_eq!(representative(Vec::new()), None);
    }
}
