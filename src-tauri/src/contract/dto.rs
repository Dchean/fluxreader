use crate::contract::limits::{DEFAULT_SUMMARY_PROMPT, DEFAULT_TRANSLATE_PROMPT};
use crate::contract::settings::{setting_descriptors, SettingDescriptor};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentLayout {
    Article,
    Social,
    Image,
    Podcast,
    Notification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FeedLayoutChoice {
    Inherit,
    Article,
    Social,
    Image,
    Podcast,
    Notification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiMode {
    Inherit,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FetchPolicy {
    Inherit,
    Remote,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncMode {
    #[serde(rename = "follow_remote")]
    FollowRemote,
    #[serde(rename = "local_direct")]
    LocalDirect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntityOrigin {
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DisplayOrigin {
    Direct,
    Remote,
    Readability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishedAtSource {
    Feed,
    FeedClamped,
    InferredFetch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncProtocol {
    Greader,
    Fever,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefaultPromptsDto {
    pub summary_prompt: String,
    pub translate_prompt: String,
}

impl Default for DefaultPromptsDto {
    fn default() -> Self {
        Self {
            summary_prompt: DEFAULT_SUMMARY_PROMPT.to_string(),
            translate_prompt: DEFAULT_TRANSLATE_PROMPT.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapSettingsSchemaDto {
    pub settings: Vec<SettingDescriptor>,
}

impl Default for BootstrapSettingsSchemaDto {
    fn default() -> Self {
        Self {
            settings: setting_descriptors().to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::settings::SettingScope;
    use serde_json::{json, to_value};

    #[test]
    fn enum_values_match_the_frozen_v2_wire_contract() {
        assert_eq!(
            to_value([
                ContentLayout::Article,
                ContentLayout::Social,
                ContentLayout::Image,
                ContentLayout::Podcast,
                ContentLayout::Notification,
            ])
            .unwrap(),
            json!(["article", "social", "image", "podcast", "notification"])
        );
        assert_eq!(
            to_value([
                FeedLayoutChoice::Inherit,
                FeedLayoutChoice::Article,
                FeedLayoutChoice::Social,
                FeedLayoutChoice::Image,
                FeedLayoutChoice::Podcast,
                FeedLayoutChoice::Notification,
            ])
            .unwrap(),
            json!([
                "inherit",
                "article",
                "social",
                "image",
                "podcast",
                "notification"
            ])
        );
        assert_eq!(
            to_value([AiMode::Inherit, AiMode::On, AiMode::Off]).unwrap(),
            json!(["inherit", "on", "off"])
        );
        assert_eq!(
            to_value([
                FetchPolicy::Inherit,
                FetchPolicy::Remote,
                FetchPolicy::Direct,
            ])
            .unwrap(),
            json!(["inherit", "remote", "direct"])
        );
        assert_eq!(
            to_value([SyncMode::FollowRemote, SyncMode::LocalDirect]).unwrap(),
            json!(["follow_remote", "local_direct"])
        );
        assert_eq!(
            to_value([EntityOrigin::Local, EntityOrigin::Remote]).unwrap(),
            json!(["local", "remote"])
        );
        assert_eq!(
            to_value([
                DisplayOrigin::Direct,
                DisplayOrigin::Remote,
                DisplayOrigin::Readability,
            ])
            .unwrap(),
            json!(["direct", "remote", "readability"])
        );
        assert_eq!(
            to_value([
                PublishedAtSource::Feed,
                PublishedAtSource::FeedClamped,
                PublishedAtSource::InferredFetch,
            ])
            .unwrap(),
            json!(["feed", "feed_clamped", "inferred_fetch"])
        );
        assert_eq!(
            to_value([SyncProtocol::Greader, SyncProtocol::Fever]).unwrap(),
            json!(["greader", "fever"])
        );
    }

    #[test]
    fn bootstrap_dtos_use_camel_case_fields_and_shared_schema_data() {
        let prompts = to_value(DefaultPromptsDto::default()).unwrap();
        assert!(prompts.get("summaryPrompt").is_some());
        assert!(prompts.get("translatePrompt").is_some());
        assert!(prompts.get("summary_prompt").is_none());

        let schema = to_value(BootstrapSettingsSchemaDto::default()).unwrap();
        assert_eq!(schema["settings"].as_array().unwrap().len(), 29);
        let first = &schema["settings"][0];
        assert!(first.get("defaultValue").is_some());
        assert!(first.get("default_value").is_none());
        assert!(first.get("rule").is_some());
        assert_eq!(to_value(SettingScope::Portable).unwrap(), json!("portable"));
        assert_eq!(to_value(SettingScope::Device).unwrap(), json!("device"));
    }
}
