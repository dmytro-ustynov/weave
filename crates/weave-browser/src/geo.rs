//! Where a proxy exits, so a profile's time zone and language can match it
//! (`"timezone": "auto-from-proxy"`, `"locale": "auto-from-proxy"`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;

use crate::{DriverError, Result};

/// Marker value in profiles.
pub const AUTO: &str = "auto-from-proxy";

/// Default lookup service: free, no key, plain HTTP. Override with
/// `WEAVE_GEOIP_URL` (same JSON fields) to use your own.
const DEFAULT_URL: &str =
    "http://ip-api.com/json/?fields=status,message,countryCode,timezone,lat,lon,query";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Geo {
    #[serde(rename = "query", default)]
    pub ip: String,
    #[serde(rename = "countryCode")]
    pub country: String,
    pub timezone: String,
    #[serde(default)]
    pub lat: f64,
    #[serde(default)]
    pub lon: f64,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(flatten)]
    geo: Option<Geo>,
}

static CACHE: Mutex<Option<HashMap<String, Geo>>> = Mutex::new(None);

/// Look up the exit location of `proxy` (or of this machine without one).
/// Results are cached per proxy for the life of the process.
pub async fn lookup(proxy: Option<&str>) -> Result<Geo> {
    let key = proxy.unwrap_or("").to_owned();
    if let Some(g) = CACHE.lock().unwrap().as_ref().and_then(|c| c.get(&key)) {
        return Ok(g.clone());
    }
    let err = |e: &dyn std::fmt::Display| {
        DriverError::Launch(format!(
            "could not find the proxy's location for auto-from-proxy: {e}"
        ))
    };
    let mut b = reqwest::Client::builder().timeout(Duration::from_secs(10));
    if let Some(p) = proxy {
        b = b.proxy(reqwest::Proxy::all(p).map_err(|e| err(&e))?);
    }
    let url = std::env::var("WEAVE_GEOIP_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let text = b
        .build()
        .map_err(|e| err(&e))?
        .get(&url)
        .send()
        .await
        .map_err(|e| err(&e))?
        .text()
        .await
        .map_err(|e| err(&e))?;
    let geo = parse(&text).map_err(|e| err(&e))?;
    CACHE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(key, geo.clone());
    Ok(geo)
}

fn parse(text: &str) -> std::result::Result<Geo, String> {
    let a: Answer = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if a.status.as_deref().is_some_and(|s| s != "success") {
        return Err(a.message.unwrap_or_else(|| "lookup failed".into()));
    }
    a.geo.ok_or_else(|| "answer has no location".into())
}

/// The usual browser language for a country (ISO 3166 code).
pub fn locale_for(country: &str) -> &'static str {
    match country {
        "UA" => "uk-UA",
        "US" => "en-US",
        "GB" | "IE" => "en-GB",
        "CA" => "en-CA",
        "AU" => "en-AU",
        "NZ" => "en-NZ",
        "IN" => "en-IN",
        "DE" | "AT" => "de-DE",
        "CH" => "de-CH",
        "FR" | "BE" | "LU" => "fr-FR",
        "ES" => "es-ES",
        "MX" => "es-MX",
        "AR" => "es-AR",
        "CO" => "es-CO",
        "CL" => "es-CL",
        "IT" => "it-IT",
        "PT" => "pt-PT",
        "BR" => "pt-BR",
        "NL" => "nl-NL",
        "PL" => "pl-PL",
        "CZ" => "cs-CZ",
        "SK" => "sk-SK",
        "RO" => "ro-RO",
        "HU" => "hu-HU",
        "BG" => "bg-BG",
        "GR" => "el-GR",
        "SE" => "sv-SE",
        "NO" => "nb-NO",
        "DK" => "da-DK",
        "FI" => "fi-FI",
        "EE" => "et-EE",
        "LV" => "lv-LV",
        "LT" => "lt-LT",
        "TR" => "tr-TR",
        "IL" => "he-IL",
        "KZ" => "kk-KZ",
        "GE" => "ka-GE",
        "MD" => "ro-MD",
        "JP" => "ja-JP",
        "KR" => "ko-KR",
        "CN" => "zh-CN",
        "TW" => "zh-TW",
        "HK" => "zh-HK",
        "VN" => "vi-VN",
        "TH" => "th-TH",
        "ID" => "id-ID",
        "MY" => "ms-MY",
        "PH" => "en-PH",
        "SG" => "en-SG",
        "AE" | "SA" | "EG" => "ar-SA",
        "ZA" => "en-ZA",
        _ => "en-US",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_answers() {
        let g = parse(r#"{"status":"success","countryCode":"DE","timezone":"Europe/Berlin","lat":52.5,"lon":13.4,"query":"1.2.3.4"}"#).unwrap();
        assert_eq!(g.timezone, "Europe/Berlin");
        assert_eq!(locale_for(&g.country), "de-DE");
        assert!(
            parse(r#"{"status":"fail","message":"private range"}"#)
                .unwrap_err()
                .contains("private")
        );
    }
}
