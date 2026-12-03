//! DDC/CI input-source data model. Kept intentionally small: this tool only
//! switches a single display between two inputs, nothing else.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum InputProtocol {
    #[default]
    Standard,
    InputAlt,
}

impl InputProtocol {
    pub fn command(self) -> &'static str {
        match self {
            Self::Standard => "input",
            Self::InputAlt => "input-alt",
        }
    }

    pub fn supported(self, platform: &str) -> bool {
        self == Self::Standard || platform == "darwin"
    }
}

/// An input code is only meaningful in the protocol that supplied it.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputStatus {
    pub protocol: InputProtocol,
    pub value: u16,
    pub equivalent_value: Option<u16>,
}

impl InputStatus {
    pub fn new(protocol: InputProtocol, value: u16) -> Self {
        // Only map unambiguous DP/HDMI presets. The alt USB-C / DP3 code
        // is vendor-dependent, and custom values must not be guessed.
        const PAIRS: [(u16, u16); 4] = [(15, 208), (16, 209), (17, 144), (18, 145)];
        let equivalent_value = PAIRS.iter().find_map(|&(standard, alt)| match protocol {
            InputProtocol::Standard if value == standard => Some(alt),
            InputProtocol::InputAlt if value == alt => Some(standard),
            _ => None,
        });
        Self {
            protocol,
            value,
            equivalent_value,
        }
    }

    pub fn value_for(self, protocol: InputProtocol) -> Option<u16> {
        if self.protocol == protocol {
            Some(self.value)
        } else {
            self.equivalent_value
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ProtocolChoice {
    #[default]
    Auto,
    Standard,
    InputAlt,
}

impl ProtocolChoice {
    pub fn resolve(self, detected: InputProtocol) -> InputProtocol {
        match self {
            Self::Auto => detected,
            Self::Standard => InputProtocol::Standard,
            Self::InputAlt => InputProtocol::InputAlt,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub identity: String,
    pub name: String,
    pub platform: String,
    pub protocol: InputProtocol,
    pub local_input: u16,
    pub peer_input: u16,
    #[serde(default)]
    pub local_input_label: Option<String>,
    #[serde(default)]
    pub peer_input_label: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub protocol: InputProtocol,
    pub current_input: Option<u16>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detection {
    pub display_id: String,
    pub identity: Option<String>,
    pub readings: Vec<Reading>,
    pub recommended: Option<InputProtocol>,
    pub saved_profile: Option<Profile>,
}

impl Detection {
    pub fn new(
        display_id: String,
        identity: Option<String>,
        readings: Vec<Reading>,
        saved_profile: Option<Profile>,
    ) -> Self {
        let recommended = saved_profile
            .as_ref()
            .map(|p| p.protocol)
            .or_else(|| {
                readings
                    .iter()
                    .find(|r| r.protocol == InputProtocol::Standard && r.current_input.is_some())
                    .map(|r| r.protocol)
            })
            .or_else(|| {
                readings
                    .iter()
                    .find(|r| r.current_input.is_some())
                    .map(|r| r.protocol)
            });
        Self {
            display_id,
            identity,
            readings,
            recommended,
            saved_profile,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_standard_fallback_as_standard_and_maps_known_presets() {
        let dp = InputStatus::new(InputProtocol::Standard, 15);
        assert_eq!(dp.value_for(InputProtocol::InputAlt), Some(208));
        assert_eq!(
            InputStatus::new(InputProtocol::InputAlt, 145).value_for(InputProtocol::Standard),
            Some(18)
        );
        assert_eq!(
            serde_json::to_value(dp).unwrap(),
            serde_json::json!({
                "protocol": "standard", "value": 15, "equivalentValue": 208
            })
        );
    }

    #[test]
    fn never_guesses_cross_protocol_matches_for_ambiguous_or_custom_codes() {
        for value in [0, 27, 128, 208] {
            let input = InputStatus::new(InputProtocol::Standard, value);
            assert_eq!(input.value_for(InputProtocol::InputAlt), None);
            assert_eq!(input.value_for(InputProtocol::Standard), Some(value));
        }
    }
}
