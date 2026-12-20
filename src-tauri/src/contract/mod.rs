pub mod dto;
pub mod errors;
pub mod events;
pub mod limits;
pub mod meta;
pub mod settings;

pub use dto::{
    AiMode, BootstrapSettingsSchemaDto, ContentLayout, DefaultPromptsDto, DisplayOrigin,
    EntityOrigin, FeedLayoutChoice, FetchPolicy, PublishedAtSource, SyncMode, SyncProtocol,
};
pub use errors::{ContractError, ErrorCode};
pub use events::{
    AiStreamEvent, AiStreamPayload, AppCloseAskPayload, LibraryUpdatedPayload, PlayerMediaAction,
    PlayerMediaPayload, RetentionHealthPayload, SyncActivityPayload, SyncErrorPayload,
    SyncOutboxPayload, SyncQueuePayload, AI_STREAM_EVENT, APP_CLOSE_ASK_EVENT,
    LIBRARY_UPDATED_EVENT, PLAYER_MEDIA_EVENT, RETENTION_HEALTH_EVENT, SYNC_ACTIVITY_EVENT,
    SYNC_ERROR_EVENT, SYNC_OUTBOX_EVENT, SYNC_QUEUE_EVENT,
};
pub use limits::*;
pub use meta::*;
pub use settings::{
    default_settings_json, sanitize_settings_patch, setting_descriptors, validate_setting_v2,
    SettingDescriptor, SettingScope, SettingValueRule,
};
