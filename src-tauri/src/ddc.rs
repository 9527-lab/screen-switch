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
            .or_else(|| readings.iter().find(|r| r.current_input.is_some()).map(|r| r.protocol));
        Self {
            display_id,
            identity,
            readings,
            recommended,
            saved_profile,
        }
    }
}
