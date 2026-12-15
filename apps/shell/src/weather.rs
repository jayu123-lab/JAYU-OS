//! Weather lookup: IP-based location when no location is configured, then
//! Open-Meteo's current conditions and five-day forecast.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Clear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Thunder,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub code: u32,
    pub high: f32,
    pub low: f32,
}

/// One step of the hourly strip.
#[derive(Clone, Debug, PartialEq)]
pub struct Hour {
    /// Hour of the day, 0-23.
    pub hour: u32,
    pub code: u32,
    pub temperature: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub location: String,
    pub temperature: f32,
    pub code: u32,
    pub is_day: bool,
    pub feels_like: f32,
    /// Relative humidity, percent.
    pub humidity: u32,
    /// Wind speed in km/h.
    pub wind_kmh: f32,
    /// Today's highest chance of rain or snow, percent.
    pub rain_chance: u32,
    /// "HH:MM", local time at the place.
    pub sunrise: String,
    pub sunset: String,
    /// The next hours, two apart.
    pub hourly: Vec<Hour>,
    pub forecast: Vec<Day>,
}

#[derive(Clone, Debug)]
struct Location {
    name: String,
    latitude: f64,
    longitude: f64,
}

pub fn kind(code: u32) -> Kind {
    match code {
        0 => Kind::Clear,
        1 | 2 => Kind::PartlyCloudy,
        3 => Kind::Cloudy,
        45 | 48 => Kind::Fog,
        51 | 53 | 55 | 56 | 57 | 61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => Kind::Rain,
        71 | 73 | 75 | 77 | 85 | 86 => Kind::Snow,
        95 | 96 | 99 => Kind::Thunder,
        _ => Kind::Cloudy,
    }
}

/// The key of the words that name this kind of weather (see `strings`).
pub fn label_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Clear => "weather_clear",
        Kind::PartlyCloudy => "weather_partly_cloudy",
        Kind::Cloudy => "weather_cloudy",
        Kind::Fog => "weather_fog",
        Kind::Rain => "weather_rain",
        Kind::Snow => "weather_snow",
        Kind::Thunder => "weather_thunder",
    }
}

/// JAYU fork: IP-based geolocation (ipapi.co / ipinfo.io) sends the public IP
/// to third parties, so it is off. The city must be set in Settings.
const AUTO_LOCATION: bool = false;

pub fn fetch(configured: &str) -> Result<Report, String> {
    let location = if configured.trim().is_empty() {
        auto_location()?
    } else {
        configured_location(configured)?
    };
    forecast(location)
}

fn auto_location() -> Result<Location, String> {
    if !AUTO_LOCATION {
        return Err("set a weather location in Settings (automatic location is disabled)".into());
    }
    let primary_error = match get_json("ipapi.co", "/json/").and_then(ipapi_location) {
        Ok(location) => return Ok(location),
        Err(error) => format!("ipapi.co: {error}"),
    };
    let fallback = get_json("ipinfo.io", "/json/")
        .and_then(ipinfo_location)
        .map_err(|error| format!("ipinfo.io: {error}"));
    fallback.map_err(|error| format!("automatic location unavailable ({primary_error}; {error})"))
}

fn ipapi_location(json: Value) -> Result<Location, String> {
    let object = json
        .as_object()
        .ok_or("weather location is not an object")?;
    let name = json
        .get("city")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or("weather location has no city")?;
    let country = json
        .get("country_name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty());
    let location = country.map_or_else(|| name.to_string(), |country| format!("{name}, {country}"));
    Ok(Location {
        name: location,
        latitude: coordinate(object, "latitude")?,
        longitude: coordinate(object, "longitude")?,
    })
}

fn ipinfo_location(json: Value) -> Result<Location, String> {
    json.as_object()
        .ok_or("weather location is not an object")?;
    let name = json
        .get("city")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or("weather location has no city")?;
    let country = json
        .get("country")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty());
    let loc = json
        .get("loc")
        .and_then(Value::as_str)
        .ok_or("weather location has no coordinates")?;
    let (latitude, longitude) = loc
        .split_once(',')
        .ok_or("weather location coordinates are invalid")?;
    let latitude = latitude
        .trim()
        .parse::<f64>()
        .map_err(|_| "weather location latitude is invalid")?;
    let longitude = longitude
        .trim()
        .parse::<f64>()
        .map_err(|_| "weather location longitude is invalid")?;
    let location = country.map_or_else(|| name.to_string(), |country| format!("{name}, {country}"));
    Ok(Location {
        name: location,
        latitude,
        longitude,
    })
}

fn configured_location(name: &str) -> Result<Location, String> {
    let query = percent_encode(name.trim());
    let json = get_json(
        "geocoding-api.open-meteo.com",
        &format!("/v1/search?name={query}&count=1&language=en&format=json"),
    )?;
    let result = json
        .get("results")
        .and_then(Value::as_array)
        .and_then(|results| results.first())
        .ok_or("weather location was not found")?;
    let object = result
        .as_object()
        .ok_or("weather location result is not an object")?;
    let place = result
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or("weather location has no name")?;
    let country = result
        .get("country")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty());
    let location = country.map_or_else(
        || place.to_string(),
        |country| format!("{place}, {country}"),
    );
    Ok(Location {
        name: location,
        latitude: coordinate(object, "latitude")?,
        longitude: coordinate(object, "longitude")?,
    })
}

fn forecast(location: Location) -> Result<Report, String> {
    let path = format!(
        "/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,is_day,wind_speed_10m&hourly=temperature_2m,weather_code&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset&timezone=auto&forecast_days=7",
        location.latitude, location.longitude
    );
    let json = get_json("api.open-meteo.com", &path)?;
    let current = json
        .get("current")
        .and_then(Value::as_object)
        .ok_or("weather forecast has no current conditions")?;
    let daily = json
        .get("daily")
        .and_then(Value::as_object)
        .ok_or("weather forecast has no daily conditions")?;
    let times = array(daily, "time")?;
    let codes = array(daily, "weather_code")?;
    let highs = array(daily, "temperature_2m_max")?;
    let lows = array(daily, "temperature_2m_min")?;
    let count = times
        .len()
        .min(codes.len())
        .min(highs.len())
        .min(lows.len());
    let forecast = (0..count)
        .map(|i| {
            let date = times[i].as_str().ok_or("weather day has no date")?;
            let (year, month, day) = date_parts(date)?;
            Ok(Day {
                year,
                month,
                day,
                code: u32_value(&codes[i])?,
                high: f32_value(&highs[i])?,
                low: f32_value(&lows[i])?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    // The extras are nice to have: a response without them still shows the
    // rest of the page.
    let temperature = number(current, "temperature_2m")?;
    let feels_like = number(current, "apparent_temperature").unwrap_or(temperature);
    let humidity = number(current, "relative_humidity_2m").map_or(0, |v| v.round().max(0.0) as u32);
    let wind_kmh = number(current, "wind_speed_10m").unwrap_or(0.0);
    let rain_chance = daily
        .get("precipitation_probability_max")
        .and_then(Value::as_array)
        .and_then(|values| values.first())
        .and_then(Value::as_f64)
        .map_or(0, |v| v.round().max(0.0) as u32);
    let clock_of = |key: &str| {
        daily
            .get(key)
            .and_then(Value::as_array)
            .and_then(|values| values.first())
            .and_then(Value::as_str)
            .and_then(time_part)
            .unwrap_or_default()
    };
    let now = current.get("time").and_then(Value::as_str).unwrap_or("");
    Ok(Report {
        location: location.name,
        temperature,
        code: u32_value(
            current
                .get("weather_code")
                .ok_or("weather current conditions have no code")?,
        )?,
        is_day: current
            .get("is_day")
            .and_then(Value::as_u64)
            .is_some_and(|is_day| is_day != 0),
        feels_like,
        humidity,
        wind_kmh,
        rain_chance,
        sunrise: clock_of("sunrise"),
        sunset: clock_of("sunset"),
        hourly: hourly(&json, now),
        forecast,
    })
}

/// "2026-12-13T07:12" -> "07:12".
fn time_part(stamp: &str) -> Option<String> {
    stamp
        .split('T')
        .nth(1)
        .map(|time| time.chars().take(5).collect())
}

/// The hours after `now` ("2026-12-13T14:15"), two apart, eight of them.
fn hourly(json: &Value, now: &str) -> Vec<Hour> {
    let Some(hourly) = json.get("hourly").and_then(Value::as_object) else {
        return Vec::new();
    };
    let (Ok(times), Ok(codes), Ok(temps)) = (
        array(hourly, "time"),
        array(hourly, "weather_code"),
        array(hourly, "temperature_2m"),
    ) else {
        return Vec::new();
    };
    // Stamps compare as text; the hour in progress counts as the first.
    let current_hour: String = now.chars().take(13).collect();
    let first = times
        .iter()
        .position(|time| {
            time.as_str()
                .is_some_and(|time| time.chars().take(13).collect::<String>() >= current_hour)
        })
        .unwrap_or(0);
    (first..times.len().min(codes.len()).min(temps.len()))
        .step_by(2)
        .take(8)
        .filter_map(|i| {
            let stamp = times[i].as_str()?;
            let hour = time_part(stamp)?.get(..2)?.parse().ok()?;
            Some(Hour {
                hour,
                code: u32_value(&codes[i]).ok()?,
                temperature: f32_value(&temps[i]).ok()?,
            })
        })
        .collect()
}

fn get_json(host: &str, path: &str) -> Result<Value, String> {
    let bytes = crate::lyrics::get(host, path)
        .map_err(|_| format!("could not reach {host}"))?
        .ok_or_else(|| format!("{host} returned no weather data"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("invalid weather response: {error}"))
}

fn number(object: &serde_json::Map<String, Value>, key: &str) -> Result<f32, String> {
    object
        .get(key)
        .and_then(Value::as_f64)
        .map(|value| value as f32)
        .ok_or_else(|| format!("weather response has no {key}"))
}

fn coordinate(object: &serde_json::Map<String, Value>, key: &str) -> Result<f64, String> {
    object
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("weather response has no {key}"))
}

fn f32_value(value: &Value) -> Result<f32, String> {
    value
        .as_f64()
        .map(|value| value as f32)
        .ok_or_else(|| "weather response has an invalid temperature".into())
}

fn u32_value(value: &Value) -> Result<u32, String> {
    value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| "weather response has an invalid code".into())
}

fn array<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a Vec<Value>, String> {
    object
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("weather response has no {key}"))
}

fn date_parts(date: &str) -> Result<(i32, u32, u32), String> {
    let mut parts = date.split('-');
    let year = parts.next().and_then(|s| s.parse().ok());
    let month = parts.next().and_then(|s| s.parse().ok());
    let day = parts.next().and_then(|s| s.parse().ok());
    match (year, month, day) {
        (Some(year), Some(month), Some(day)) => Ok((year, month, day)),
        _ => Err("weather response has an invalid date".into()),
    }
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(b"0123456789ABCDEF"[usize::from(byte >> 4)]));
            encoded.push(char::from(b"0123456789ABCDEF"[usize::from(byte & 0xf)]));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_codes_map_to_their_kind() {
        assert_eq!(kind(0), Kind::Clear);
        assert_eq!(kind(2), Kind::PartlyCloudy);
        assert_eq!(kind(61), Kind::Rain);
        assert_eq!(kind(71), Kind::Snow);
        assert_eq!(kind(95), Kind::Thunder);
    }

    #[test]
    fn clock_times_are_cut_from_stamps() {
        assert_eq!(time_part("2026-12-13T07:12").as_deref(), Some("07:12"));
        assert_eq!(time_part("nonsense"), None);
    }

    #[test]
    fn every_kind_has_words() {
        for kind in [
            Kind::Clear,
            Kind::PartlyCloudy,
            Kind::Cloudy,
            Kind::Fog,
            Kind::Rain,
            Kind::Snow,
            Kind::Thunder,
        ] {
            assert!(label_key(kind).starts_with("weather_"));
        }
    }

    #[test]
    fn dates_and_location_queries_parse() {
        assert_eq!(date_parts("2026-12-13").ok(), Some((2026, 12, 13)));
        assert_eq!(percent_encode("New York"), "New%20York");
    }

    #[test]
    fn fallback_location_parses_ipinfo_coordinates() {
        let location = match ipinfo_location(serde_json::json!({
            "city": "Tashkent",
            "country": "UZ",
            "loc": "41.3111,69.2797"
        })) {
            Ok(location) => location,
            Err(error) => panic!("ipinfo location should parse: {error}"),
        };
        assert_eq!(location.name, "Tashkent, UZ");
        assert_eq!(location.latitude, 41.3111);
        assert_eq!(location.longitude, 69.2797);
    }

    #[test]
    #[ignore = "needs network"]
    fn live_location_and_forecast() {
        let result = fetch("");
        assert!(result.is_ok());
        if let Ok(report) = result {
            assert!(!report.location.is_empty());
            assert!(!report.forecast.is_empty());
        }
    }
}
