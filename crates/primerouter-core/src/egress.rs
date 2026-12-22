use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressObservation {
    pub ip: String,
    pub country_code: String,
    pub region: String,
    pub timezone: String,
    pub verified_at_unix_millis: u64,
}

impl EgressObservation {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.ip.trim() != self.ip || self.ip.parse::<std::net::IpAddr>().is_err() {
            return Err("observed exit IP is invalid");
        }
        if self.country_code.len() != 2
            || !self
                .country_code
                .bytes()
                .all(|value| value.is_ascii_uppercase())
        {
            return Err("observed exit country is invalid");
        }
        if self.region.trim().is_empty() || self.region.trim() != self.region {
            return Err("observed exit region is invalid");
        }
        if !valid_iana_timezone(&self.timezone) {
            return Err("observed exit timezone is invalid");
        }
        if self.verified_at_unix_millis == 0 {
            return Err("egress verification time is required");
        }
        Ok(())
    }
}

fn valid_iana_timezone(value: &str) -> bool {
    value.trim() == value
        && (value == "UTC" || value.contains('/'))
        && value.parse::<chrono_tz::Tz>().is_ok()
}
