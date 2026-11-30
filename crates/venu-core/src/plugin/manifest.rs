//! The `plugin.json` a plugin ships beside its entry script.
//!
//! Everything here is pure data: no filesystem access, no process spawning.
//! Discovery reads the JSON and calls [`PluginManifest::validate`]; anything
//! that survives that is safe for the platform layer to run.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::i18n::Language;

/// The only manifest schema this build understands.
pub const API_VERSION: u32 = 1;

/// Longest accepted plugin id, in characters.
pub const MAX_ID_LEN: usize = 48;

/// A plugin's identifier, and its directory name under the plugins folder.
///
/// Restricted to `[a-z0-9_-]{1,48}` so an id can never escape its directory:
/// no separators, no dots, no uppercase, nothing that would collide with a
/// path on a case-insensitive filesystem.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginId(String);

impl PluginId {
    /// Validate `raw` and wrap it. The error is meant for a log line, not for
    /// the user's eyes.
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.is_empty() {
            return Err("plugin id is empty".to_string());
        }
        if raw.chars().count() > MAX_ID_LEN {
            return Err(format!(
                "plugin id `{raw}` is longer than {MAX_ID_LEN} characters"
            ));
        }
        if let Some(bad) = raw.chars().find(|c| !is_id_char(*c)) {
            return Err(format!(
                "plugin id `{raw}` contains `{bad}`; only a-z, 0-9, `-` and `_` are allowed"
            ));
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'
}

impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for PluginId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for PluginId {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw)
    }
}

impl Serialize for PluginId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PluginId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// How a plugin is driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginMode {
    /// Venu runs the entry script every `interval_secs` and reads its reply.
    #[default]
    Poll,
    /// The script starts once and pushes updates on its own.
    Push,
    /// A long-lived process Venu supervises.
    Daemon,
}

impl PluginMode {
    pub const ALL: [PluginMode; 3] = [PluginMode::Poll, PluginMode::Push, PluginMode::Daemon];

    pub const fn label(self) -> &'static str {
        match self {
            PluginMode::Poll => "Poll",
            PluginMode::Push => "Push",
            PluginMode::Daemon => "Daemon",
        }
    }
}

/// What a plugin is allowed to contribute to the notch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginCapability {
    /// A face of its own in the carousel.
    Slide,
    /// A satellite pod beside the resting pill.
    Pod,
    /// Buttons and list rows that send actions back to the plugin.
    Actions,
    /// Toast notifications.
    Toast,
}

impl PluginCapability {
    pub const ALL: [PluginCapability; 4] = [
        PluginCapability::Slide,
        PluginCapability::Pod,
        PluginCapability::Actions,
        PluginCapability::Toast,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            PluginCapability::Slide => "Slide",
            PluginCapability::Pod => "Pod",
            PluginCapability::Actions => "Actions",
            PluginCapability::Toast => "Toast",
        }
    }
}

/// A string that may be written once (English) or per language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocalizedText {
    /// One string, shown whatever the interface language is.
    Plain(String),
    /// English, with Turkish when the plugin has it.
    Map {
        en: String,
        #[serde(default)]
        tr: Option<String>,
    },
}

impl LocalizedText {
    pub fn plain(text: impl Into<String>) -> Self {
        Self::Plain(text.into())
    }

    /// The text for `lang`, falling back to English when the Turkish entry is
    /// missing or blank.
    pub fn resolve(&self, lang: Language) -> &str {
        match self {
            Self::Plain(text) => text,
            Self::Map { en, tr } => match lang {
                Language::En => en,
                Language::Tr => tr
                    .as_deref()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .unwrap_or(en),
            },
        }
    }
}

impl From<&str> for LocalizedText {
    fn from(text: &str) -> Self {
        Self::Plain(text.to_string())
    }
}

impl From<String> for LocalizedText {
    fn from(text: String) -> Self {
        Self::Plain(text)
    }
}

/// The editor a settings field gets in Venu's own settings window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SettingKind {
    Text,
    Bool,
    Number {
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
    },
    Select {
        options: Vec<String>,
    },
}

/// One row of a plugin's settings, declared by the plugin so Venu can render
/// it without knowing what it means.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingField {
    pub key: String,
    pub label: LocalizedText,
    pub kind: SettingKind,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
}

/// A plugin as declared on disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub api_version: u32,
    pub id: PluginId,
    pub name: LocalizedText,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: Option<LocalizedText>,
    #[serde(default)]
    pub icon: Option<String>,
    /// Script or binary, relative to the plugin's own directory.
    pub entry: String,
    #[serde(default)]
    pub mode: PluginMode,
    #[serde(default = "default_interval_secs")]
    pub interval_secs: u64,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub capabilities: Vec<PluginCapability>,
    #[serde(default)]
    pub preferred_width: Option<u32>,
    #[serde(default)]
    pub preferred_height: Option<u32>,
    #[serde(default)]
    pub settings_schema: Vec<SettingField>,
}

fn default_interval_secs() -> u64 {
    60
}

fn default_timeout_ms() -> u64 {
    3000
}

impl PluginManifest {
    pub const MIN_TIMEOUT_MS: u64 = 500;
    pub const MAX_TIMEOUT_MS: u64 = 10_000;
    pub const MIN_INTERVAL_SECS: u64 = 1;
    pub const MAX_INTERVAL_SECS: u64 = 86_400;

    /// Check the manifest and repair the numbers Venu owns.
    ///
    /// Returns `Err` for anything that would make the plugin unsafe or
    /// unusable — an unknown API version, an empty entry point, or an entry
    /// that climbs out of the plugin's directory — and clamps the timing
    /// fields into ranges Venu can actually honour.
    pub fn validate(&mut self) -> Result<(), String> {
        if self.api_version != API_VERSION {
            return Err(format!(
                "unsupported api_version {} (this Venu speaks {API_VERSION})",
                self.api_version
            ));
        }

        let entry = self.entry.trim();
        if entry.is_empty() {
            return Err("entry is empty".to_string());
        }
        if entry.starts_with('/') || entry.starts_with('\\') {
            return Err(format!("entry `{entry}` must be relative to the plugin"));
        }
        if entry
            .split(['/', '\\'])
            .any(|part| part == ".." || part.is_empty())
        {
            return Err(format!(
                "entry `{entry}` must not leave the plugin directory"
            ));
        }
        self.entry = entry.to_string();

        self.timeout_ms = self
            .timeout_ms
            .clamp(Self::MIN_TIMEOUT_MS, Self::MAX_TIMEOUT_MS);
        self.interval_secs = self
            .interval_secs
            .clamp(Self::MIN_INTERVAL_SECS, Self::MAX_INTERVAL_SECS);
        Ok(())
    }

    pub fn supports(&self, capability: PluginCapability) -> bool {
        self.capabilities.contains(&capability)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> PluginManifest {
        PluginManifest {
            api_version: API_VERSION,
            id: PluginId::parse("weather").unwrap(),
            name: LocalizedText::plain("Weather"),
            version: "1.0.0".to_string(),
            description: None,
            icon: Some("sparkle".to_string()),
            entry: "run.sh".to_string(),
            mode: PluginMode::Poll,
            interval_secs: 60,
            timeout_ms: 3000,
            capabilities: vec![PluginCapability::Slide, PluginCapability::Actions],
            preferred_width: None,
            preferred_height: None,
            settings_schema: Vec::new(),
        }
    }

    #[test]
    fn plugin_ids_accept_only_lowercase_path_safe_names() {
        for ok in [
            "a",
            "weather",
            "my-plugin",
            "my_plugin",
            "plugin2",
            "a_b-c9",
        ] {
            let id = PluginId::parse(ok).unwrap_or_else(|err| panic!("{ok}: {err}"));
            assert_eq!(id.as_str(), ok);
            assert_eq!(id.to_string(), ok);
            assert_eq!(id.as_ref(), ok);
        }

        let longest = "a".repeat(MAX_ID_LEN);
        assert!(PluginId::parse(&longest).is_ok());

        for bad in [
            "",
            " ",
            "Weather",
            "weather plugin",
            "weather/plugin",
            "weather\\plugin",
            "../weather",
            "..",
            "weather.json",
            "weather!",
            "wéather",
        ] {
            assert!(PluginId::parse(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(PluginId::parse(&"a".repeat(MAX_ID_LEN + 1)).is_err());
    }

    #[test]
    fn plugin_id_deserialization_enforces_the_same_rules_as_parse() {
        let id: PluginId = serde_json::from_str("\"weather\"").unwrap();
        assert_eq!(id.as_str(), "weather");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"weather\"");

        for bad in ["\"Weather\"", "\"\"", "\"../escape\"", "\"a/b\""] {
            assert!(
                serde_json::from_str::<PluginId>(bad).is_err(),
                "{bad} should not deserialize"
            );
        }
        assert!(serde_json::from_str::<PluginId>("7").is_err());
    }

    #[test]
    fn localized_text_prefers_turkish_when_present_and_falls_back() {
        let plain = LocalizedText::plain("Weather");
        assert_eq!(plain.resolve(Language::En), "Weather");
        assert_eq!(plain.resolve(Language::Tr), "Weather");

        let mapped = LocalizedText::Map {
            en: "Weather".to_string(),
            tr: Some("Hava durumu".to_string()),
        };
        assert_eq!(mapped.resolve(Language::En), "Weather");
        assert_eq!(mapped.resolve(Language::Tr), "Hava durumu");

        let blank = LocalizedText::Map {
            en: "Weather".to_string(),
            tr: Some("   ".to_string()),
        };
        assert_eq!(blank.resolve(Language::Tr), "Weather");

        let missing = LocalizedText::Map {
            en: "Weather".to_string(),
            tr: None,
        };
        assert_eq!(missing.resolve(Language::Tr), "Weather");

        // Both shapes are accepted from the same field.
        let parsed: LocalizedText = serde_json::from_str("\"Weather\"").unwrap();
        assert_eq!(parsed, LocalizedText::Plain("Weather".to_string()));
        let parsed: LocalizedText =
            serde_json::from_str(r#"{"en":"Weather","tr":"Hava durumu"}"#).unwrap();
        assert_eq!(parsed.resolve(Language::Tr), "Hava durumu");
    }

    #[test]
    fn manifest_validate_rejects_escapes_and_clamps_timings() {
        let mut good = manifest();
        good.timeout_ms = 1;
        good.interval_secs = 0;
        good.validate().unwrap();
        assert_eq!(good.timeout_ms, PluginManifest::MIN_TIMEOUT_MS);
        assert_eq!(good.interval_secs, PluginManifest::MIN_INTERVAL_SECS);

        good.timeout_ms = 99_999;
        good.interval_secs = u64::MAX;
        good.validate().unwrap();
        assert_eq!(good.timeout_ms, PluginManifest::MAX_TIMEOUT_MS);
        assert_eq!(good.interval_secs, PluginManifest::MAX_INTERVAL_SECS);

        let mut wrong_api = manifest();
        wrong_api.api_version = 2;
        assert!(wrong_api.validate().is_err());

        let mut wrong_api = manifest();
        wrong_api.api_version = 0;
        assert!(wrong_api.validate().is_err());

        for bad_entry in [
            "",
            "   ",
            "/usr/bin/evil",
            "\\evil.exe",
            "../evil.sh",
            "a/../b",
        ] {
            let mut bad = manifest();
            bad.entry = bad_entry.to_string();
            assert!(bad.validate().is_err(), "entry {bad_entry:?} should fail");
        }

        let mut trimmed = manifest();
        trimmed.entry = "  scripts/run.sh  ".to_string();
        trimmed.validate().unwrap();
        assert_eq!(trimmed.entry, "scripts/run.sh");
    }

    #[test]
    fn manifest_serde_uses_defaults_for_optional_fields() {
        let raw = r#"{
            "api_version": 1,
            "id": "weather",
            "name": "Weather",
            "entry": "run.sh"
        }"#;
        let parsed: PluginManifest = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.mode, PluginMode::Poll);
        assert_eq!(parsed.interval_secs, 60);
        assert_eq!(parsed.timeout_ms, 3000);
        assert!(parsed.capabilities.is_empty());
        assert!(parsed.settings_schema.is_empty());
        assert!(parsed.version.is_empty());
        assert_eq!(parsed.icon, None);
        assert!(!parsed.supports(PluginCapability::Slide));
    }

    #[test]
    fn manifest_round_trips_through_json() {
        let mut original = manifest();
        original.settings_schema = vec![
            SettingField {
                key: "city".to_string(),
                label: LocalizedText::Map {
                    en: "City".to_string(),
                    tr: Some("Şehir".to_string()),
                },
                kind: SettingKind::Text,
                default: Some(serde_json::json!("Istanbul")),
            },
            SettingField {
                key: "units".to_string(),
                label: LocalizedText::plain("Units"),
                kind: SettingKind::Select {
                    options: vec!["metric".to_string(), "imperial".to_string()],
                },
                default: None,
            },
            SettingField {
                key: "days".to_string(),
                label: LocalizedText::plain("Days"),
                kind: SettingKind::Number {
                    min: Some(1.0),
                    max: Some(7.0),
                },
                default: Some(serde_json::json!(3)),
            },
            SettingField {
                key: "alerts".to_string(),
                label: LocalizedText::plain("Alerts"),
                kind: SettingKind::Bool,
                default: Some(serde_json::json!(true)),
            },
        ];

        let encoded = serde_json::to_string(&original).unwrap();
        let decoded: PluginManifest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, original);
        assert!(decoded.supports(PluginCapability::Slide));
        assert!(!decoded.supports(PluginCapability::Toast));
    }

    #[test]
    fn setting_kinds_serialize_with_a_kind_tag() {
        let text = serde_json::to_value(SettingKind::Text).unwrap();
        assert_eq!(text, serde_json::json!({ "kind": "text" }));
        assert_eq!(
            serde_json::to_value(SettingKind::Bool).unwrap(),
            serde_json::json!({ "kind": "bool" })
        );
        assert_eq!(
            serde_json::to_value(SettingKind::Number {
                min: Some(0.5),
                max: None
            })
            .unwrap(),
            serde_json::json!({ "kind": "number", "min": 0.5, "max": null })
        );
        assert_eq!(
            serde_json::to_value(SettingKind::Select {
                options: vec!["a".to_string()]
            })
            .unwrap(),
            serde_json::json!({ "kind": "select", "options": ["a"] })
        );

        // And back, including a number with no bounds at all.
        let unbounded: SettingKind = serde_json::from_str(r#"{"kind":"number"}"#).unwrap();
        assert_eq!(
            unbounded,
            SettingKind::Number {
                min: None,
                max: None
            }
        );
        let selected: SettingKind =
            serde_json::from_str(r#"{"kind":"select","options":["metric","imperial"]}"#).unwrap();
        assert_eq!(
            selected,
            SettingKind::Select {
                options: vec!["metric".to_string(), "imperial".to_string()]
            }
        );
        assert!(serde_json::from_str::<SettingKind>(r#"{"kind":"slider"}"#).is_err());
    }

    #[test]
    fn modes_and_capabilities_use_lowercase_names() {
        for mode in PluginMode::ALL {
            let encoded = serde_json::to_string(&mode).unwrap();
            assert_eq!(encoded, format!("\"{}\"", mode.label().to_lowercase()));
            let decoded: PluginMode = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, mode);
        }
        assert_eq!(PluginMode::default(), PluginMode::Poll);

        for capability in PluginCapability::ALL {
            let encoded = serde_json::to_string(&capability).unwrap();
            assert_eq!(
                encoded,
                format!("\"{}\"", capability.label().to_lowercase())
            );
            let decoded: PluginCapability = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, capability);
        }
        assert!(serde_json::from_str::<PluginMode>("\"Poll\"").is_err());
    }
}
