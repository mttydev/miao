//! Native-currency model pricing from the product's configuration.
//!
//! `providers.<id>.models.<m>.cost` declares per-million-token rates in the
//! provider's own currency, and `providers.<id>.models.<m>.currency` names that
//! currency. There is no conversion here on purpose: CNY and USD spend are
//! reported side by side, never summed into one number whose unit is a guess.
//!
//! An entry that declares a cost without a currency is not a price. The caller
//! reports that spend as unknown rather than counting it as zero.

use serde_json::Value;
use std::collections::BTreeMap;

/// Rates per million tokens, in the currency the entry names.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    pub currency: String,
    pub rates: Rates,
}

/// Tokens one usage report billed, split the way a provider prices them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    /// Read the normalized usage counters. `input` is the provider's total input
    /// count, which already includes the cached parts, so a payload without an
    /// explicit non-cached counter is split by subtracting them.
    pub fn from_usage(usage: &Value) -> Self {
        let read = |key: &str| usage[key].as_u64().unwrap_or(0);
        let input = read("inputTokens");
        let cache_read = read("cacheReadInputTokens");
        let cache_write = read("cacheWriteInputTokens");
        let non_cached = usage["nonCachedInputTokens"]
            .as_u64()
            .unwrap_or_else(|| input.saturating_sub(cache_read.saturating_add(cache_write)));
        Self {
            input: non_cached,
            output: read("outputTokens"),
            cache_read,
            cache_write,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Charge {
    pub currency: String,
    pub amount: f64,
    /// The rates the amount was computed from, so a stored estimate stays
    /// attributable when the price table changes later. A gateway-reported
    /// figure carries no rates: the money moved at the provider's own price.
    pub rates: Rates,
}

/// Prices keyed by the route that served the turn (`provider/model`), which is
/// exactly what a Session's model binding records.
#[derive(Clone, Debug, Default)]
pub struct Table {
    prices: BTreeMap<String, Price>,
}

impl Table {
    pub fn from_config(config: &Value) -> Self {
        let mut prices = BTreeMap::new();
        let providers = config.get("providers").and_then(Value::as_object);
        for (provider, entry) in providers.into_iter().flatten() {
            let models = entry.get("models").and_then(Value::as_object);
            for (model, model_entry) in models.into_iter().flatten() {
                let Some(currency) = model_entry.get("currency").and_then(Value::as_str) else {
                    continue;
                };
                let Some(cost) = model_entry.get("cost") else {
                    continue;
                };
                // A single rate set is the common case; an array is a tiered
                // schedule this version cannot attribute per turn, so it stays
                // unpriced instead of being collapsed into one rate.
                let Some(rate) = cost.as_object() else {
                    continue;
                };
                let number = |key: &str| rate.get(key).and_then(Value::as_f64).unwrap_or(0.0);
                prices.insert(
                    format!("{provider}/{model}"),
                    Price {
                        currency: currency.to_owned(),
                        rates: Rates {
                            input: number("input"),
                            output: number("output"),
                            cache_read: number("cache_read"),
                            cache_write: number("cache_write"),
                        },
                    },
                );
            }
        }
        Self { prices }
    }

    pub fn price(&self, route: &str) -> Option<&Price> {
        self.prices.get(route)
    }

    /// What the reported tokens cost at this route's declared rates, rounded to
    /// six decimals so a stored figure is stable. `None` means unpriced: the
    /// caller must not substitute zero.
    pub fn charge(&self, route: &str, tokens: Tokens) -> Option<Charge> {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.charge_at(route, tokens, now_secs)
    }

    /// Compute the charge at a specific Unix timestamp (seconds), falling back
    /// to built-in official `miao-cn` (miao.biz) CNY peak/off-peak rates when
    /// `miao.json` has not declared an explicit override.
    pub fn charge_at(&self, route: &str, tokens: Tokens, unix_secs: i64) -> Option<Charge> {
        let owned_builtin;
        let price = match self.price(route) {
            Some(configured) => configured,
            None => {
                owned_builtin = builtin_miao_cn_price(route, unix_secs)?;
                &owned_builtin
            }
        };
        let rates = price.rates;
        let amount = (tokens.input as f64 * rates.input
            + tokens.output as f64 * rates.output
            + tokens.cache_read as f64 * rates.cache_read
            + tokens.cache_write as f64 * rates.cache_write)
            / 1_000_000.0;
        Some(Charge {
            currency: price.currency.clone(),
            amount: (amount * 1_000_000.0).round() / 1_000_000.0,
            rates,
        })
    }
}

/// Volcengine Ark / miao.biz peak schedule: Beijing time (UTC+8) Mon-Fri
/// 09:00-12:00 and 14:00-18:00 (no public-holiday exemption).
fn is_volcengine_peak_bj(unix_secs: i64) -> bool {
    let bj_secs = unix_secs.saturating_add(8 * 3600);
    let days_since_epoch = bj_secs.div_euclid(86_400);
    // 1970-01-01 was Thursday (4 in Mon=1..Sun=7).
    let weekday = (days_since_epoch + 3).rem_euclid(7) + 1;
    let hour = bj_secs.rem_euclid(86_400) / 3600;
    (1..=5).contains(&weekday) && ((9..12).contains(&hour) || (14..18).contains(&hour))
}

fn builtin_miao_cn_price(route: &str, unix_secs: i64) -> Option<Price> {
    let (provider, model) = route.split_once('/')?;
    if !provider.eq_ignore_ascii_case("miao-cn") && !provider.eq_ignore_ascii_case("miao-biz") {
        return None;
    }
    let m = model.trim().to_ascii_lowercase();
    if matches!(
        m.as_str(),
        "deepseek-v4-1-flash-261214"
            | "deepseek-v4.1-flash"
            | "deepseek-v4-1-flash"
            | "deepseek-v4-1-flash-261017"
    ) {
        let rates = if is_volcengine_peak_bj(unix_secs) {
            Rates {
                input: 1.0,
                output: 4.0,
                cache_read: 0.04,
                cache_write: 0.0,
            }
        } else {
            Rates {
                input: 0.5,
                output: 2.0,
                cache_read: 0.02,
                cache_write: 0.0,
            }
        };
        return Some(Price {
            currency: "CNY".to_owned(),
            rates,
        });
    }
    if m == "deepseek-v4-pro" {
        return Some(Price {
            currency: "CNY".to_owned(),
            rates: Rates {
                input: 4.5,
                output: 13.5,
                cache_read: 0.30,
                cache_write: 0.0,
            },
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{Table, Tokens};
    use serde_json::json;

    fn config() -> serde_json::Value {
        json!({
            "providers": {
                "deepseek": {
                    "models": {
                        "deepseek-chat": {
                            "currency": "CNY",
                            "cost": {"input": 2.0, "output": 8.0, "cache_read": 0.5}
                        },
                        "unpriced": {"cost": {"input": 1.0}},
                        "tiered": {
                            "currency": "USD",
                            "cost": [{"input": 1.0}, {"input": 2.0}]
                        }
                    }
                },
                "openai": {
                    "models": {
                        "gpt-5": {
                            "currency": "USD",
                            "cost": {"input": 1.25, "output": 10.0, "cache_read": 0.125}
                        },
                        "cache-writer": {
                            "currency": "USD",
                            "cost": {"input": 1.0, "output": 10.0, "cache_read": 0.1, "cache_write": 1.25}
                        }
                    }
                }
            }
        })
    }

    #[test]
    fn a_cost_without_a_currency_is_not_a_price() {
        let table = Table::from_config(&config());
        assert!(table.price("deepseek/unpriced").is_none());
        assert!(table.price("deepseek/tiered").is_none());
        assert!(table.price("deepseek/missing").is_none());
        assert_eq!(table.prices.len(), 3);
    }

    #[test]
    fn spend_is_priced_in_the_provider_currency_and_never_converted() {
        let table = Table::from_config(&config());
        let cny = table
            .charge(
                "deepseek/deepseek-chat",
                Tokens {
                    input: 1_000_000,
                    output: 0,
                    cache_read: 1_000_000,
                    cache_write: 0,
                },
            )
            .unwrap();
        assert_eq!(cny.currency, "CNY");
        assert_eq!(cny.amount, 2.5);
        // The charge carries the rates it used, so a stored estimate stays
        // attributable when the table changes later.
        assert_eq!(cny.rates.input, 2.0);
        assert_eq!(cny.rates.cache_read, 0.5);
        let usd = table
            .charge(
                "openai/gpt-5",
                Tokens {
                    input: 0,
                    output: 1_000_000,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(usd.currency, "USD");
        assert_eq!(usd.amount, 10.0);
    }

    #[test]
    fn cached_input_is_not_billed_at_the_uncached_rate() {
        // The provider's input counter includes what it served from cache; a
        // payload without an explicit non-cached counter must not bill the
        // cached share twice.
        let tokens = Tokens::from_usage(&json!({
            "inputTokens": 1_000_000,
            "cacheReadInputTokens": 900_000,
            "outputTokens": 0
        }));
        assert_eq!(tokens.input, 100_000);
        assert_eq!(tokens.cache_read, 900_000);
        let table = Table::from_config(&config());
        let charge = table.charge("deepseek/deepseek-chat", tokens).unwrap();
        // 0.1M × 2.0 + 0.9M × 0.5 = 0.2 + 0.45
        assert_eq!(charge.amount, 0.65);
    }

    /// A prefix write and an extended-thinking turn are priced by the axes the
    /// provider bills: cache creation at its own (usually higher) rate, while
    /// reasoning stays inside output because it is a subset of it. Billing
    /// reasoning again would charge the same tokens twice.
    #[test]
    fn cache_writes_are_priced_at_their_own_rate_and_reasoning_rides_output() {
        let tokens = Tokens::from_usage(&json!({
            "inputTokens": 1_000_000,
            "nonCachedInputTokens": 400_000,
            "cacheReadInputTokens": 500_000,
            "cacheWriteInputTokens": 100_000,
            "outputTokens": 200_000,
            "reasoningTokens": 150_000,
        }));
        assert_eq!(tokens.input, 400_000);
        assert_eq!(tokens.cache_write, 100_000);
        let charge = Table::from_config(&config())
            .charge("openai/cache-writer", tokens)
            .unwrap();
        // 0.4M × 1.0 + 0.2M × 10.0 + 0.5M × 0.1 + 0.1M × 1.25 = 2.575.
        assert_eq!(charge.amount, 2.575);
        assert_eq!(charge.rates.cache_write, 1.25);
    }

    #[test]
    fn builtin_miao_cn_prices_follow_volcengine_peak_and_offpeak_cny() {
        let table = Table::default();
        // 2026-12-23 17:27:46 UTC+8 (Wednesday peak) -> 1798018066
        let peak_ts = 1_798_018_066;
        let peak_charge = table
            .charge_at(
                "miao-cn/deepseek-v4-1-flash-261214",
                Tokens {
                    input: 2_006,
                    output: 33,
                    cache_read: 0,
                    cache_write: 0,
                },
                peak_ts,
            )
            .expect("miao-cn peak should be priced");
        assert_eq!(peak_charge.currency, "CNY");
        assert_eq!(peak_charge.amount, 0.002138);

        // 2026-12-23 12:30:00 UTC+8 (Wednesday lunch off-peak)
        let lunch_ts = peak_ts - (4 * 3600 + 57 * 60 + 46);
        let lunch_charge = table
            .charge_at(
                "miao-cn/deepseek-v4-1-flash-261214",
                Tokens {
                    input: 1_000_000,
                    output: 1_000_000,
                    cache_read: 1_000_000,
                    cache_write: 0,
                },
                lunch_ts,
            )
            .expect("miao-cn lunch off-peak should be priced");
        assert_eq!(lunch_charge.currency, "CNY");
        assert_eq!(lunch_charge.amount, 2.52);

        // 2026-12-26 10:00:00 UTC+8 (Saturday morning off-peak)
        let sat_ts = peak_ts + 3 * 86_400 - (7 * 3600 + 27 * 60 + 46);
        let sat_charge = table
            .charge_at(
                "miao-cn/deepseek-v4.1-flash",
                Tokens {
                    input: 1_000_000,
                    output: 0,
                    cache_read: 0,
                    cache_write: 0,
                },
                sat_ts,
            )
            .expect("miao-cn weekend should be off-peak");
        assert_eq!(sat_charge.currency, "CNY");
        assert_eq!(sat_charge.amount, 0.5);
    }
}
