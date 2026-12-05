//! Parsing of the REST device info at `http://<ip>:8001/api/v2/`.
//!
//! * 2018+ firmware includes `device.PowerState` (`"on"` or `"standby"`) and
//!   keeps answering while the screen is off, so on/standby can be told apart.
//!   Home Assistant uses it only when present (`bridge.py`, `async_is_on`).
//! * 2016–2017 (K/M series) answer only while the TV is on and have no
//!   `PowerState`: "answers" means on, "no answer" means off. Caveat
//!   (uncertain, reported by users): right after power-off the network stack
//!   can keep answering for a few seconds.
//! * `isSupport` is a JSON object *encoded as a string*.
//! * `device.model` looks like `17_KANTM_UHD`; the leading digits are the year.

use serde_json::Value;

use crate::PowerState;
use crate::error::Result;

/// Fields of interest from `/api/v2/`. All optional: models differ.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Friendly name, e.g. `[TV] Samsung 6 Series (55)`.
    pub name: Option<String>,
    /// Retail model, e.g. `UE55MU6100`.
    pub model_name: Option<String>,
    /// Platform code, e.g. `17_KANTM_UHD`.
    pub model: Option<String>,
    /// Raw `device.PowerState` (`"on"` / `"standby"`), 2018+ only.
    pub power_state_raw: Option<String>,
    /// `device.TokenAuthSupport`: the TV issues tokens on port 8002.
    pub token_auth_support: Option<bool>,
    /// `device.FrameTVSupport`.
    pub frame_tv: Option<bool>,
    /// `device.networkType`, e.g. `wired` or `wireless`.
    pub network_type: Option<String>,
    /// `device.wifiMac` (the MAC of the active interface on most models).
    pub wifi_mac: Option<String>,
    /// `isSupport.remote_available`.
    pub remote_available: Option<bool>,
}

impl DeviceInfo {
    /// Parses the JSON body of `/api/v2/`.
    pub fn from_json(body: &str) -> Result<Self> {
        let root: Value = serde_json::from_str(body)?;
        let device = root.get("device").cloned().unwrap_or(Value::Null);
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
        let flag = |v: &Value, key: &str| v.get(key).and_then(as_bool);

        // isSupport is a string holding JSON; tolerate a real object too.
        let support = match root.get("isSupport") {
            Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
            Some(v) => v.clone(),
            None => Value::Null,
        };

        Ok(DeviceInfo {
            name: text(&device, "name").or_else(|| text(&root, "name")),
            model_name: text(&device, "modelName"),
            model: text(&device, "model"),
            power_state_raw: text(&device, "PowerState"),
            token_auth_support: flag(&device, "TokenAuthSupport"),
            frame_tv: flag(&device, "FrameTVSupport"),
            network_type: text(&device, "networkType"),
            wifi_mac: text(&device, "wifiMac"),
            remote_available: flag(&support, "remote_available"),
        })
    }

    /// Power state as reported by the TV itself (2018+ only).
    ///
    /// `"on"` is On; any other value is treated as Standby (the TV answered,
    /// so it is on the network, but we cannot prove the screen is on).
    pub fn reported_power_state(&self) -> Option<PowerState> {
        self.power_state_raw.as_deref().map(|s| {
            if s.eq_ignore_ascii_case("on") {
                PowerState::On
            } else {
                PowerState::Standby
            }
        })
    }

    /// Best power state from this answer: the reported one, else On
    /// (2016–2017 sets answer only while on).
    pub fn power_state(&self) -> PowerState {
        self.reported_power_state().unwrap_or(PowerState::On)
    }

    /// Model year from `device.model` (`17_KANTM_UHD` → 2017).
    pub fn model_year(&self) -> Option<u16> {
        let model = self.model.as_deref()?;
        let digits = model.get(..2)?;
        if model.as_bytes().get(2) != Some(&b'_') {
            return None;
        }
        digits.parse::<u16>().ok().map(|yy| 2000 + yy)
    }
}

/// Samsung encodes booleans as `"true"` / `"false"` strings.
fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::String(s) if s.eq_ignore_ascii_case("true") => Some(true),
        Value::String(s) if s.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Both samples are reconstructed from public bug reports / docs, not
    // captured from the user's TV; replace with a real capture when available.

    /// Trimmed answer of a 2019 Q-series set in standby.
    const SAMPLE_2018_PLUS: &str = r#"{
        "device": {
            "FrameTVSupport": "false",
            "GamePadSupport": "true",
            "ImeSyncedSupport": "true",
            "Language": "en_US",
            "OS": "Tizen",
            "PowerState": "standby",
            "TokenAuthSupport": "true",
            "VoiceSupport": "true",
            "WallScreenRatio": "0",
            "WallService": "false",
            "countryCode": "US",
            "description": "Samsung DTV RCR",
            "developerIP": "0.0.0.0",
            "developerMode": "0",
            "duid": "uuid:00000000-0000-0000-0000-000000000000",
            "firmwareVersion": "Unknown",
            "id": "uuid:00000000-0000-0000-0000-000000000000",
            "ip": "192.168.1.50",
            "model": "19_MUSEL_UHD",
            "modelName": "QN55Q60RAFXZA",
            "name": "[TV] Samsung Q60 Series (55)",
            "networkType": "wired",
            "resolution": "3840x2160",
            "smartHubAgreement": "true",
            "type": "Samsung SmartTV",
            "udn": "uuid:00000000-0000-0000-0000-000000000000",
            "wifiMac": "AA:BB:CC:01:02:03"
        },
        "id": "uuid:00000000-0000-0000-0000-000000000000",
        "isSupport": "{\"DMP_DRM_PLAYREADY\":\"false\",\"DMP_DRM_WIDEVINE\":\"false\",\"DMP_available\":\"true\",\"EDEN_available\":\"true\",\"FrameTVSupport\":\"false\",\"ImeSyncedSupport\":\"true\",\"TokenAuthSupport\":\"true\",\"remote_available\":\"true\",\"remote_fourDirections\":\"true\",\"remote_touchPad\":\"true\",\"remote_voiceControl\":\"true\"}\n",
        "name": "[TV] Samsung Q60 Series (55)",
        "remote": "1.0",
        "type": "Samsung SmartTV",
        "uri": "http://192.168.1.50:8001/api/v2/",
        "version": "2.0.25"
    }"#;

    /// Trimmed answer of a 2017 M-series set (no PowerState, no token auth).
    const SAMPLE_2017: &str = r#"{
        "device": {
            "FrameTVSupport": "false",
            "GamePadSupport": "true",
            "ImeSyncedSupport": "true",
            "OS": "Tizen",
            "TokenAuthSupport": "false",
            "VoiceSupport": "true",
            "countryCode": "DE",
            "description": "Samsung DTV RCR",
            "developerIP": "0.0.0.0",
            "developerMode": "0",
            "duid": "uuid:00000000-0000-0000-0000-000000000000",
            "firmwareVersion": "Unknown",
            "id": "uuid:00000000-0000-0000-0000-000000000000",
            "ip": "192.168.1.51",
            "model": "17_KANTM_UHD",
            "modelName": "UE55MU6179",
            "name": "[TV] Samsung 6 Series (55)",
            "networkType": "wireless",
            "resolution": "3840x2160",
            "smartHubAgreement": "true",
            "type": "Samsung SmartTV",
            "udn": "uuid:00000000-0000-0000-0000-000000000000",
            "wifiMac": "aa:bb:cc:01:02:04"
        },
        "id": "uuid:00000000-0000-0000-0000-000000000000",
        "isSupport": "{\"DMP_DRM_PLAYREADY\":\"false\",\"DMP_DRM_WIDEVINE\":\"false\",\"DMP_available\":\"true\",\"EDEN_available\":\"true\",\"FrameTVSupport\":\"false\",\"ImeSyncedSupport\":\"true\",\"TokenAuthSupport\":\"false\",\"remote_available\":\"true\",\"remote_fourDirections\":\"true\",\"remote_touchPad\":\"true\",\"remote_voiceControl\":\"true\"}\n",
        "name": "[TV] Samsung 6 Series (55)",
        "remote": "1.0",
        "type": "Samsung SmartTV",
        "uri": "http://192.168.1.51:8001/api/v2/",
        "version": "2.0.25"
    }"#;

    #[test]
    fn parses_2018_plus_with_power_state() {
        let info = DeviceInfo::from_json(SAMPLE_2018_PLUS).unwrap();
        assert_eq!(info.power_state_raw.as_deref(), Some("standby"));
        assert_eq!(info.reported_power_state(), Some(PowerState::Standby));
        assert_eq!(info.power_state(), PowerState::Standby);
        assert_eq!(info.model_name.as_deref(), Some("QN55Q60RAFXZA"));
        assert_eq!(info.name.as_deref(), Some("[TV] Samsung Q60 Series (55)"));
        assert_eq!(info.token_auth_support, Some(true));
        assert_eq!(info.frame_tv, Some(false));
        assert_eq!(info.remote_available, Some(true));
        assert_eq!(info.network_type.as_deref(), Some("wired"));
        assert_eq!(info.model_year(), Some(2019));

        let on = SAMPLE_2018_PLUS.replace("\"standby\"", "\"on\"");
        let info = DeviceInfo::from_json(&on).unwrap();
        assert_eq!(info.power_state(), PowerState::On);
    }

    #[test]
    fn parses_2017_without_power_state() {
        let info = DeviceInfo::from_json(SAMPLE_2017).unwrap();
        assert_eq!(info.power_state_raw, None);
        assert_eq!(info.reported_power_state(), None);
        // Answering at all means on for 2016–2017 sets.
        assert_eq!(info.power_state(), PowerState::On);
        assert_eq!(info.model_name.as_deref(), Some("UE55MU6179"));
        assert_eq!(info.token_auth_support, Some(false));
        assert_eq!(info.remote_available, Some(true));
        assert_eq!(info.model_year(), Some(2017));
    }

    #[test]
    fn tolerates_minimal_and_rejects_non_json() {
        let info = DeviceInfo::from_json("{}").unwrap();
        assert_eq!(info, DeviceInfo::default());
        assert_eq!(info.model_year(), None);
        assert!(DeviceInfo::from_json("<html>").is_err());
    }
}
