use crate::contract::errors::{ContractError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::OnceLock;

const FONT_FAMILY_DEFAULT: &str = "\"Segoe UI Variable Text\", \"Segoe UI\", \"Microsoft YaHei UI\", \"Microsoft YaHei\", system-ui, sans-serif";
const STARTUP_VIEW_VALUES: &[&str] = &["unread", "all", "today", "starred"];
const THEME_MODE_VALUES: &[&str] = &["light", "dark", "auto"];
const PALETTE_VALUES: &[&str] = &["blue", "zinc", "purple", "emerald", "terracotta"];
const OPEN_MODE_VALUES: &[&str] = &["rss", "fulltext"];
const SYNC_MODE_VALUES: &[&str] = &["follow_remote", "local_direct"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingScope {
    Portable,
    Device,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SettingValueRule {
    Boolean,
    Number { min: f64, max: f64, integer: bool },
    String { non_empty: bool },
    Enum { values: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingDescriptor {
    pub key: String,
    pub default_value: Value,
    pub rule: SettingValueRule,
    pub scope: SettingScope,
}

#[derive(Clone, Copy)]
enum DefaultValue {
    Boolean(bool),
    Integer(i64),
    Text(&'static str),
}

#[derive(Clone, Copy)]
enum RuleDefinition {
    Boolean,
    Number { min: f64, max: f64, integer: bool },
    String { non_empty: bool },
    Enum { values: &'static [&'static str] },
}

#[derive(Clone, Copy)]
struct SettingDefinition {
    key: &'static str,
    default_value: DefaultValue,
    rule: RuleDefinition,
    scope: SettingScope,
}

impl SettingDefinition {
    const fn boolean(key: &'static str, default: bool, scope: SettingScope) -> Self {
        Self {
            key,
            default_value: DefaultValue::Boolean(default),
            rule: RuleDefinition::Boolean,
            scope,
        }
    }

    const fn number(
        key: &'static str,
        default: i64,
        min: f64,
        max: f64,
        integer: bool,
        scope: SettingScope,
    ) -> Self {
        Self {
            key,
            default_value: DefaultValue::Integer(default),
            rule: RuleDefinition::Number { min, max, integer },
            scope,
        }
    }

    const fn string(key: &'static str, default: &'static str, scope: SettingScope) -> Self {
        Self {
            key,
            default_value: DefaultValue::Text(default),
            rule: RuleDefinition::String { non_empty: true },
            scope,
        }
    }

    const fn enumeration(
        key: &'static str,
        default: &'static str,
        values: &'static [&'static str],
        scope: SettingScope,
    ) -> Self {
        Self {
            key,
            default_value: DefaultValue::Text(default),
            rule: RuleDefinition::Enum { values },
            scope,
        }
    }
}

const PORTABLE: SettingScope = SettingScope::Portable;
const DEVICE: SettingScope = SettingScope::Device;

const SETTING_DEFINITIONS: &[SettingDefinition] = &[
    SettingDefinition::boolean("autoRefresh", true, PORTABLE),
    SettingDefinition::number("refreshInterval", 30, 5.0, 720.0, true, PORTABLE),
    SettingDefinition::number("fetchConcurrency", 4, 1.0, 16.0, true, PORTABLE),
    SettingDefinition::boolean("markReadOnOpen", true, PORTABLE),
    SettingDefinition::boolean("markReadOnScrollBottom", false, PORTABLE),
    SettingDefinition::boolean("markReadOnScrollOut", false, PORTABLE),
    SettingDefinition::boolean("autoStart", false, DEVICE),
    SettingDefinition::enumeration("startupView", "unread", STARTUP_VIEW_VALUES, PORTABLE),
    SettingDefinition::boolean("hideReadOnStartup", true, PORTABLE),
    SettingDefinition::enumeration("themeMode", "dark", THEME_MODE_VALUES, PORTABLE),
    SettingDefinition::enumeration("palette", "blue", PALETTE_VALUES, PORTABLE),
    SettingDefinition::string("fontFamily", FONT_FAMILY_DEFAULT, PORTABLE),
    SettingDefinition::number("fontSize", 16, 13.0, 24.0, true, PORTABLE),
    SettingDefinition::number("lineHeight", 180, 130.0, 240.0, true, PORTABLE),
    SettingDefinition::number("maxWidth", 860, 560.0, 1100.0, true, PORTABLE),
    SettingDefinition::number("listWidth", 320, 280.0, 420.0, true, PORTABLE),
    SettingDefinition::boolean("showReadTime", true, PORTABLE),
    SettingDefinition::enumeration("defaultOpenMode", "rss", OPEN_MODE_VALUES, PORTABLE),
    SettingDefinition::boolean("articleAutoSummary", false, PORTABLE),
    SettingDefinition::boolean("articleAutoTranslate", false, PORTABLE),
    SettingDefinition::boolean("socialAutoTranslate", false, PORTABLE),
    SettingDefinition::boolean("notificationAutoSummary", false, PORTABLE),
    SettingDefinition::boolean("notificationAutoTranslate", false, PORTABLE),
    SettingDefinition::boolean("closeToTray", true, PORTABLE),
    SettingDefinition::boolean("closePromptShown", false, DEVICE),
    SettingDefinition::boolean("notifyOnNewArticles", false, PORTABLE),
    SettingDefinition::boolean("autoSync", true, PORTABLE),
    SettingDefinition::enumeration("syncMode", "follow_remote", SYNC_MODE_VALUES, PORTABLE),
    SettingDefinition::number("readBodyRetentionDays", 0, 0.0, 3650.0, true, PORTABLE),
];

static SETTING_DESCRIPTORS: OnceLock<Vec<SettingDescriptor>> = OnceLock::new();

pub fn setting_descriptors() -> &'static [SettingDescriptor] {
    SETTING_DESCRIPTORS.get_or_init(|| {
        SETTING_DEFINITIONS
            .iter()
            .map(|definition| SettingDescriptor {
                key: definition.key.to_string(),
                default_value: definition.default_value.as_json_value(),
                rule: definition.rule.as_public_rule(),
                scope: definition.scope,
            })
            .collect()
    })
}

pub fn validate_setting_v2(key: &str, value: &Value) -> Result<(), ContractError> {
    let Some(definition) = SETTING_DEFINITIONS.iter().find(|item| item.key == key) else {
        return Err(setting_validation_error(key));
    };
    let is_valid = match definition.rule {
        RuleDefinition::Boolean => value.is_boolean(),
        RuleDefinition::Number { min, max, integer } => {
            value
                .as_f64()
                .is_some_and(|number| number.is_finite() && number >= min && number <= max)
                && (!integer || value.as_f64().is_some_and(|number| number.fract() == 0.0))
        }
        RuleDefinition::String { non_empty } => value
            .as_str()
            .is_some_and(|text| !non_empty || !text.trim().is_empty()),
        RuleDefinition::Enum { values } => {
            value.as_str().is_some_and(|text| values.contains(&text))
        }
    };
    if is_valid {
        Ok(())
    } else {
        Err(setting_validation_error(key))
    }
}

pub fn default_settings_json() -> Value {
    let mut settings = Map::new();
    for definition in SETTING_DEFINITIONS {
        settings.insert(
            definition.key.to_string(),
            definition.default_value.as_json_value(),
        );
    }
    Value::Object(settings)
}

pub fn sanitize_settings_patch(patch: &Value) -> Result<Value, ContractError> {
    let Some(patch) = patch.as_object() else {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "设置补丁必须是 JSON 对象",
        ));
    };
    let mut sanitized = Map::new();
    for (key, value) in patch {
        validate_setting_v2(key, value)?;
        sanitized.insert(key.clone(), value.clone());
    }
    Ok(Value::Object(sanitized))
}

fn setting_validation_error(key: &str) -> ContractError {
    ContractError::new(
        ErrorCode::Validate,
        format!("设置 {key} 的名称、类型或值无效"),
    )
}

impl DefaultValue {
    fn as_json_value(self) -> Value {
        match self {
            Self::Boolean(value) => Value::Bool(value),
            Self::Integer(value) => Value::Number(value.into()),
            Self::Text(value) => Value::String(value.to_string()),
        }
    }
}

impl RuleDefinition {
    fn as_public_rule(self) -> SettingValueRule {
        match self {
            Self::Boolean => SettingValueRule::Boolean,
            Self::Number { min, max, integer } => SettingValueRule::Number { min, max, integer },
            Self::String { non_empty } => SettingValueRule::String { non_empty },
            Self::Enum { values } => SettingValueRule::Enum {
                values: values.iter().map(|value| (*value).to_string()).collect(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn all_setting_defaults_are_valid_and_match_the_complete_schema() {
        let defaults = default_settings_json();
        let values = defaults.as_object().unwrap();
        assert_eq!(values.len(), 29);
        assert_eq!(setting_descriptors().len(), 29);
        for (key, value) in values {
            validate_setting_v2(key, value).unwrap();
        }
        assert_eq!(defaults["syncMode"], "follow_remote");
        assert_eq!(defaults["refreshInterval"], 30);
        assert_eq!(defaults["fetchConcurrency"], 4);
        assert_eq!(
            defaults["fontFamily"],
            "\"Segoe UI Variable Text\", \"Segoe UI\", \"Microsoft YaHei UI\", \"Microsoft YaHei\", system-ui, sans-serif"
        );
    }

    #[test]
    fn numeric_and_enum_boundaries_follow_the_v2_schema() {
        assert!(validate_setting_v2("listWidth", &json!(279)).is_err());
        assert!(validate_setting_v2("listWidth", &json!(280)).is_ok());
        assert!(validate_setting_v2("listWidth", &json!(420)).is_ok());
        assert!(validate_setting_v2("listWidth", &json!(421)).is_err());
        assert!(validate_setting_v2("listWidth", &json!(320.5)).is_err());
        assert!(validate_setting_v2("fetchConcurrency", &json!(3.5)).is_err());
        assert!(validate_setting_v2("fontSize", &json!(16.5)).is_err());
        assert!(validate_setting_v2("lineHeight", &json!(180.5)).is_err());
        assert!(validate_setting_v2("maxWidth", &json!(860.5)).is_err());
        assert!(validate_setting_v2("refreshInterval", &json!(5)).is_ok());
        assert!(validate_setting_v2("refreshInterval", &json!(720)).is_ok());
        assert!(validate_setting_v2("refreshInterval", &json!(4)).is_err());
        assert!(validate_setting_v2("refreshInterval", &json!(721)).is_err());
        assert!(validate_setting_v2("refreshInterval", &json!(5.5)).is_err());
        assert!(validate_setting_v2("readBodyRetentionDays", &json!(0)).is_ok());
        assert!(validate_setting_v2("readBodyRetentionDays", &json!(3650)).is_ok());
        assert!(validate_setting_v2("readBodyRetentionDays", &json!(-1)).is_err());
        assert!(validate_setting_v2("readBodyRetentionDays", &json!(1.5)).is_err());
        assert!(validate_setting_v2("syncMode", &json!("follow_remote")).is_ok());
        assert!(validate_setting_v2("syncMode", &json!("local_direct")).is_ok());
        assert!(validate_setting_v2("syncMode", &json!("direct")).is_err());
        assert!(validate_setting_v2("syncMode", &json!("hybrid")).is_err());
        assert!(validate_setting_v2("fontFamily", &json!(" ")).is_err());
        assert!(validate_setting_v2("fontFamily", &json!("Segoe UI")).is_ok());
    }

    #[test]
    fn only_device_local_settings_have_device_scope() {
        let device_keys = setting_descriptors()
            .iter()
            .filter(|descriptor| descriptor.scope == SettingScope::Device)
            .map(|descriptor| descriptor.key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(device_keys, ["autoStart", "closePromptShown"]);
    }

    #[test]
    fn font_family_rule_serializes_non_empty_in_camel_case() {
        let descriptor = setting_descriptors()
            .iter()
            .find(|descriptor| descriptor.key == "fontFamily")
            .unwrap();
        let descriptor = serde_json::to_value(descriptor).unwrap();
        assert_eq!(
            descriptor["rule"],
            json!({"type": "string", "nonEmpty": true})
        );
        assert!(descriptor["rule"].get("non_empty").is_none());
    }

    #[test]
    fn patch_sanitization_validates_every_key_and_value() {
        let patch = json!({"listWidth": 320, "syncMode": "local_direct"});
        assert_eq!(sanitize_settings_patch(&patch).unwrap(), patch);
        assert!(sanitize_settings_patch(&json!({"listWidth": 500})).is_err());
        assert!(sanitize_settings_patch(&json!({"unknown": true})).is_err());
        assert!(sanitize_settings_patch(&json!(["not", "an", "object"])).is_err());
    }
}
