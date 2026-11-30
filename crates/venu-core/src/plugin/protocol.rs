//! The JSON a plugin exchanges with Venu: one request in, one response out.
//!
//! A response is deliberately declarative. A plugin never draws anything and
//! never touches the compositor; it describes a pill, a pod, a panel of
//! [`WidgetNode`]s and an optional toast, and Venu renders that in its own
//! theme. Two consequences worth keeping: a plugin cannot forge Venu's
//! chrome, and the same reply looks native in every theme and language.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use super::manifest::API_VERSION;

/// What Venu is asking the plugin for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum PluginEvent {
    /// Produce a fresh [`PluginResponse`].
    Render,
    /// The user pressed a button or a list row with this `action_id`.
    Action {
        action_id: String,
        #[serde(default)]
        payload: Option<serde_json::Value>,
    },
}

/// One request, written to the plugin's stdin as a single JSON object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginRequest {
    pub api_version: u32,
    /// `event` (and, for an action, `action_id` / `payload`) sit at the top
    /// level beside the rest of the request.
    #[serde(flatten)]
    pub event: PluginEvent,
    /// The user's saved answers, grouped by plugin, so the plugin only sees
    /// its own keys.
    #[serde(default)]
    pub settings: BTreeMap<String, serde_json::Value>,
    /// Interface language as a code (`"en"`, `"tr"`), for plugins that would
    /// rather pick their own wording than ship both.
    #[serde(default = "default_lang")]
    pub lang: String,
    /// The active notch theme (`"dark"`, `"light"`, …), so a plugin can tune
    /// an accent it wants to contribute.
    #[serde(default)]
    pub theme: String,
}

fn default_lang() -> String {
    "en".to_string()
}

impl PluginRequest {
    /// A request that asks for a fresh render.
    pub fn render(lang: impl Into<String>, theme: impl Into<String>) -> Self {
        Self {
            api_version: API_VERSION,
            event: PluginEvent::Render,
            settings: BTreeMap::new(),
            lang: lang.into(),
            theme: theme.into(),
        }
    }

    /// A request carrying the user's press on `action_id`.
    pub fn action(
        action_id: impl Into<String>,
        payload: Option<serde_json::Value>,
        lang: impl Into<String>,
        theme: impl Into<String>,
    ) -> Self {
        Self {
            api_version: API_VERSION,
            event: PluginEvent::Action {
                action_id: action_id.into(),
                payload,
            },
            settings: BTreeMap::new(),
            lang: lang.into(),
            theme: theme.into(),
        }
    }

    pub fn with_settings(mut self, settings: BTreeMap<String, serde_json::Value>) -> Self {
        self.settings = settings;
        self
    }
}

/// A piece of a plugin's panel.
///
/// Nodes nest through [`WidgetNode::Row`] and [`WidgetNode::Column`]; a leaf
/// paints itself and never positions its siblings, which keeps the layout in
/// Venu's hands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WidgetNode {
    Heading {
        text: String,
    },
    Text {
        text: String,
        #[serde(default)]
        muted: bool,
    },
    /// A number with a caption, the panel's main unit of information.
    Metric {
        label: String,
        value: String,
        #[serde(default)]
        unit: Option<String>,
    },
    /// A labelled bar; `fraction` is clamped to `0..=1` when drawn.
    Progress {
        label: String,
        fraction: f32,
    },
    Row {
        children: Vec<WidgetNode>,
        #[serde(default)]
        gap: Option<f32>,
    },
    Column {
        children: Vec<WidgetNode>,
        #[serde(default)]
        gap: Option<f32>,
    },
    /// Sends [`PluginEvent::Action`] with this `id` when pressed.
    Button {
        id: String,
        label: String,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        style: ButtonStyle,
    },
    ListItem {
        title: String,
        #[serde(default)]
        subtitle: Option<String>,
        #[serde(default)]
        trailing: Option<String>,
        #[serde(default)]
        action_id: Option<String>,
    },
    Badge {
        text: String,
        #[serde(default)]
        tone: BadgeTone,
    },
    Divider,
}

impl WidgetNode {
    /// The children of a `Row` or a `Column`; empty for every leaf.
    pub fn children(&self) -> &[WidgetNode] {
        match self {
            Self::Row { children, .. } | Self::Column { children, .. } => children,
            _ => &[],
        }
    }

    /// Every action id this subtree can send, in document order.
    pub fn action_ids(&self) -> Vec<&str> {
        let mut ids = Vec::new();
        self.collect_action_ids(&mut ids);
        ids
    }

    fn collect_action_ids<'a>(&'a self, ids: &mut Vec<&'a str>) {
        match self {
            Self::Button { id, .. } => ids.push(id),
            Self::ListItem {
                action_id: Some(id),
                ..
            } => ids.push(id),
            Self::Row { children, .. } | Self::Column { children, .. } => {
                for child in children {
                    child.collect_action_ids(ids);
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonStyle {
    #[default]
    Default,
    Accent,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BadgeTone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

/// What the resting pill shows while this plugin is the active slide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginPill {
    #[serde(default)]
    pub icon: Option<String>,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub badge: Option<String>,
    /// Optional accent as linear RGBA in `0..=1`; the theme's accent wins if
    /// this is absent.
    #[serde(default)]
    pub accent: Option<[f32; 4]>,
}

/// A satellite pod beside the notch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginPod {
    #[serde(default)]
    pub icon: Option<String>,
    pub label: String,
    #[serde(default)]
    pub progress: Option<f32>,
    #[serde(default)]
    pub active: bool,
}

/// A toast the plugin wants shown once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginToast {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub icon: Option<String>,
    /// How long to keep it up; Venu clamps it into its own toast range.
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

/// How the plugin is doing, independent of what it is showing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginStatus {
    Ok,
    Loading,
    /// `{"error": "message"}`.
    Error(String),
}

impl PluginStatus {
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error(message.into())
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }
}

/// Everything a plugin says in one breath. Every part but `api_version` is
/// optional, so a plugin that only contributes a pod never has to describe a
/// panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginResponse {
    #[serde(default = "default_api_version")]
    pub api_version: u32,
    #[serde(default)]
    pub status: Option<PluginStatus>,
    #[serde(default)]
    pub pill: Option<PluginPill>,
    #[serde(default)]
    pub pod: Option<PluginPod>,
    #[serde(default)]
    pub panel: Vec<WidgetNode>,
    #[serde(default)]
    pub toast: Option<PluginToast>,
}

fn default_api_version() -> u32 {
    API_VERSION
}

impl Default for PluginResponse {
    fn default() -> Self {
        Self {
            api_version: API_VERSION,
            status: None,
            pill: None,
            pod: None,
            panel: Vec::new(),
            toast: None,
        }
    }
}

impl PluginResponse {
    /// Whether the reply declares a failure.
    pub fn is_error(&self) -> bool {
        self.status.as_ref().is_some_and(PluginStatus::is_error)
    }

    /// The error message, when the plugin reported one.
    pub fn error_message(&self) -> Option<&str> {
        match self.status.as_ref() {
            Some(PluginStatus::Error(message)) => Some(message),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_and_action_events_share_one_shape() {
        let render = serde_json::to_value(PluginEvent::Render).unwrap();
        assert_eq!(render, serde_json::json!({ "event": "render" }));

        let action = PluginEvent::Action {
            action_id: "refresh".to_string(),
            payload: Some(serde_json::json!({ "page": 2 })),
        };
        assert_eq!(
            serde_json::to_value(&action).unwrap(),
            serde_json::json!({
                "event": "action",
                "action_id": "refresh",
                "payload": { "page": 2 }
            })
        );
        let decoded: PluginEvent = serde_json::from_value(
            serde_json::json!({ "event": "action", "action_id": "refresh" }),
        )
        .unwrap();
        assert_eq!(
            decoded,
            PluginEvent::Action {
                action_id: "refresh".to_string(),
                payload: None
            }
        );
        assert_eq!(
            serde_json::from_value::<PluginEvent>(serde_json::json!({ "event": "render" }))
                .unwrap(),
            PluginEvent::Render
        );
        assert!(
            serde_json::from_value::<PluginEvent>(serde_json::json!({ "event": "explode" }))
                .is_err()
        );
    }

    #[test]
    fn a_request_flattens_its_event_and_round_trips() {
        let mut settings = BTreeMap::new();
        settings.insert("units".to_string(), serde_json::json!("metric"));

        let request = PluginRequest::render("tr", "dark").with_settings(settings);
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["event"], serde_json::json!("render"));
        assert_eq!(value["api_version"], serde_json::json!(API_VERSION));
        assert_eq!(value["lang"], serde_json::json!("tr"));
        assert_eq!(value["theme"], serde_json::json!("dark"));
        assert_eq!(value["settings"]["units"], serde_json::json!("metric"));

        let decoded: PluginRequest = serde_json::from_value(value).unwrap();
        assert_eq!(decoded, request);

        let action = PluginRequest::action("open", None, "en", "light");
        let value = serde_json::to_value(&action).unwrap();
        assert_eq!(value["event"], serde_json::json!("action"));
        assert_eq!(value["action_id"], serde_json::json!("open"));
        let decoded: PluginRequest = serde_json::from_value(value).unwrap();
        assert_eq!(decoded, action);
    }

    #[test]
    fn a_minimal_request_defaults_settings_language_and_theme() {
        let decoded: PluginRequest =
            serde_json::from_str(r#"{"api_version":1,"event":"render"}"#).unwrap();
        assert_eq!(decoded.api_version, API_VERSION);
        assert!(decoded.settings.is_empty());
        assert_eq!(decoded.lang, "en");
        assert!(decoded.theme.is_empty());
    }

    #[test]
    fn every_widget_node_round_trips_through_json() {
        let nodes = vec![
            WidgetNode::Heading {
                text: "Today".to_string(),
            },
            WidgetNode::Text {
                text: "Clear skies".to_string(),
                muted: true,
            },
            WidgetNode::Metric {
                label: "Feels like".to_string(),
                value: "21".to_string(),
                unit: Some("°C".to_string()),
            },
            WidgetNode::Progress {
                label: "Budget".to_string(),
                fraction: 0.42,
            },
            WidgetNode::Row {
                children: vec![
                    WidgetNode::Badge {
                        text: "New".to_string(),
                        tone: BadgeTone::Success,
                    },
                    WidgetNode::Divider,
                ],
                gap: Some(8.0),
            },
            WidgetNode::Column {
                children: vec![WidgetNode::Heading {
                    text: "Forecast".to_string(),
                }],
                gap: None,
            },
            WidgetNode::Button {
                id: "refresh".to_string(),
                label: "Refresh".to_string(),
                icon: Some("refresh".to_string()),
                style: ButtonStyle::Accent,
            },
            WidgetNode::ListItem {
                title: "Istanbul".to_string(),
                subtitle: Some("Partly cloudy".to_string()),
                trailing: Some("21°".to_string()),
                action_id: Some("open-istanbul".to_string()),
            },
        ];

        for node in &nodes {
            let encoded = serde_json::to_string(node).unwrap();
            let decoded: WidgetNode = serde_json::from_str(&encoded).unwrap();
            assert_eq!(&decoded, node, "{encoded}");
        }

        // Type tags are snake_case.
        assert_eq!(
            serde_json::to_value(&nodes[0]).unwrap(),
            serde_json::json!({ "type": "heading", "text": "Today" })
        );
        assert_eq!(
            serde_json::to_value(WidgetNode::Divider).unwrap(),
            serde_json::json!({ "type": "divider" })
        );
        assert_eq!(
            serde_json::to_value(WidgetNode::Text {
                text: "x".to_string(),
                muted: false
            })
            .unwrap(),
            serde_json::json!({ "type": "text", "text": "x", "muted": false })
        );
        assert!(serde_json::from_str::<WidgetNode>(r#"{"type":"chart"}"#).is_err());
    }

    #[test]
    fn widget_defaults_fill_in_the_quiet_fields() {
        let heading: WidgetNode = serde_json::from_str(r#"{"type":"text","text":"hi"}"#).unwrap();
        assert_eq!(
            heading,
            WidgetNode::Text {
                text: "hi".to_string(),
                muted: false
            }
        );

        let button: WidgetNode =
            serde_json::from_str(r#"{"type":"button","id":"go","label":"Go"}"#).unwrap();
        assert_eq!(
            button,
            WidgetNode::Button {
                id: "go".to_string(),
                label: "Go".to_string(),
                icon: None,
                style: ButtonStyle::Default,
            }
        );

        let badge: WidgetNode = serde_json::from_str(r#"{"type":"badge","text":"3"}"#).unwrap();
        assert_eq!(
            badge,
            WidgetNode::Badge {
                text: "3".to_string(),
                tone: BadgeTone::Neutral
            }
        );

        let row: WidgetNode = serde_json::from_str(r#"{"type":"row","children":[]}"#).unwrap();
        assert_eq!(
            row,
            WidgetNode::Row {
                children: Vec::new(),
                gap: None
            }
        );
    }

    #[test]
    fn widget_helpers_walk_nested_children() {
        let panel = WidgetNode::Column {
            children: vec![
                WidgetNode::Button {
                    id: "top".to_string(),
                    label: "Top".to_string(),
                    icon: None,
                    style: ButtonStyle::Default,
                },
                WidgetNode::Row {
                    children: vec![
                        WidgetNode::ListItem {
                            title: "A".to_string(),
                            subtitle: None,
                            trailing: None,
                            action_id: Some("row-a".to_string()),
                        },
                        WidgetNode::Text {
                            text: "plain".to_string(),
                            muted: false,
                        },
                        WidgetNode::Button {
                            id: "nested".to_string(),
                            label: "Nested".to_string(),
                            icon: None,
                            style: ButtonStyle::Danger,
                        },
                    ],
                    gap: Some(4.0),
                },
            ],
            gap: None,
        };

        assert_eq!(panel.action_ids(), ["top", "row-a", "nested"]);
        assert_eq!(panel.children().len(), 2);
        assert!(WidgetNode::Divider.children().is_empty());
        assert!(WidgetNode::Divider.action_ids().is_empty());
    }

    #[test]
    fn button_styles_and_badge_tones_use_lowercase_names() {
        for (style, name) in [
            (ButtonStyle::Default, "default"),
            (ButtonStyle::Accent, "accent"),
            (ButtonStyle::Danger, "danger"),
        ] {
            assert_eq!(
                serde_json::to_value(style).unwrap(),
                serde_json::json!(name)
            );
        }
        for (tone, name) in [
            (BadgeTone::Neutral, "neutral"),
            (BadgeTone::Accent, "accent"),
            (BadgeTone::Success, "success"),
            (BadgeTone::Warning, "warning"),
            (BadgeTone::Danger, "danger"),
        ] {
            assert_eq!(serde_json::to_value(tone).unwrap(), serde_json::json!(name));
        }
        assert_eq!(ButtonStyle::default(), ButtonStyle::Default);
        assert_eq!(BadgeTone::default(), BadgeTone::Neutral);
    }

    #[test]
    fn a_response_needs_only_what_it_shows() {
        let decoded: PluginResponse = serde_json::from_str("{}").unwrap();
        assert_eq!(decoded, PluginResponse::default());
        assert_eq!(decoded.api_version, API_VERSION);
        assert!(!decoded.is_error());
        assert_eq!(decoded.error_message(), None);

        let raw = r#"{
            "api_version": 1,
            "status": { "error": "rate limited" },
            "pill": { "title": "Weather", "icon": "sparkle", "badge": "21°" },
            "pod": { "label": "Rain in 20m", "progress": 0.3, "active": true },
            "panel": [{ "type": "heading", "text": "Istanbul" }],
            "toast": { "title": "Rain", "body": "Take an umbrella", "duration_ms": 4000 }
        }"#;
        let decoded: PluginResponse = serde_json::from_str(raw).unwrap();
        assert!(decoded.is_error());
        assert_eq!(decoded.error_message(), Some("rate limited"));
        let pill = decoded.pill.as_ref().unwrap();
        assert_eq!(pill.title, "Weather");
        assert_eq!(pill.subtitle, None);
        assert_eq!(pill.accent, None);
        let pod = decoded.pod.as_ref().unwrap();
        assert!(pod.active);
        assert_eq!(pod.progress, Some(0.3));
        assert_eq!(decoded.panel.len(), 1);
        assert_eq!(decoded.toast.as_ref().unwrap().duration_ms, Some(4000));

        let round_trip: PluginResponse =
            serde_json::from_str(&serde_json::to_string(&decoded).unwrap()).unwrap();
        assert_eq!(round_trip, decoded);
    }

    #[test]
    fn status_variants_use_lowercase_names_and_a_tagged_error() {
        assert_eq!(
            serde_json::to_value(PluginStatus::Ok).unwrap(),
            serde_json::json!("ok")
        );
        assert_eq!(
            serde_json::to_value(PluginStatus::Loading).unwrap(),
            serde_json::json!("loading")
        );
        assert_eq!(
            serde_json::to_value(PluginStatus::error("nope")).unwrap(),
            serde_json::json!({ "error": "nope" })
        );
        assert!(!PluginStatus::Ok.is_error());
        assert!(!PluginStatus::Loading.is_error());
        assert!(PluginStatus::error("nope").is_error());
        assert_eq!(
            serde_json::from_str::<PluginStatus>("\"loading\"").unwrap(),
            PluginStatus::Loading
        );
    }
}
