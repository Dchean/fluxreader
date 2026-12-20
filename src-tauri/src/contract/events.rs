use serde::{Deserialize, Serialize};

pub const LIBRARY_UPDATED_EVENT: &str = "library:updated";
pub const SYNC_ACTIVITY_EVENT: &str = "sync:activity";
pub const SYNC_QUEUE_EVENT: &str = "sync:queue";
pub const SYNC_OUTBOX_EVENT: &str = "sync:outbox";
pub const SYNC_ERROR_EVENT: &str = "sync:error";
pub const RETENTION_HEALTH_EVENT: &str = "retention:health";
pub const PLAYER_MEDIA_EVENT: &str = "player:media";
pub const APP_CLOSE_ASK_EVENT: &str = "app:close-ask";
pub const AI_STREAM_EVENT: &str = "ai:stream";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LibraryUpdatedPayload {
    FeedRefresh {
        new_articles: u32,
        failed_feeds: u32,
    },
    RemoteSync {
        pulled_entries: u32,
        merged_states: u32,
    },
    Mutation,
    PortableRestore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncActivityPayload {
    pub id: u64,
    pub sequence: u64,
    pub source: String,
    pub phase: String,
    pub stage: Option<String>,
    pub outcome: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncQueuePayload {
    pub account_generation: u64,
    pub awaiting_binding: u64,
    pub pending: u64,
    pub retry_wait: u64,
    pub failed: u64,
    pub expired: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOutboxPayload {
    pub pending: u64,
    pub failed: u64,
    pub local_only: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncErrorPayload {
    pub source: Option<String>,
    pub stage: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionHealthPayload {
    pub healthy: bool,
    pub consecutive_failures: u32,
    pub last_failure: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayerMediaAction {
    Play,
    Pause,
    Toggle,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerMediaPayload {
    pub action: PlayerMediaAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCloseAskPayload {
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type", content = "data")]
pub enum AiStreamEvent {
    Delta(String),
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStreamPayload {
    pub request_id: String,
    pub event: AiStreamEvent,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn event_names_use_the_v2_semantic_namespace() {
        assert_eq!(LIBRARY_UPDATED_EVENT, "library:updated");
        assert_eq!(SYNC_ACTIVITY_EVENT, "sync:activity");
        assert_eq!(SYNC_QUEUE_EVENT, "sync:queue");
        assert_eq!(SYNC_OUTBOX_EVENT, "sync:outbox");
        assert_eq!(SYNC_ERROR_EVENT, "sync:error");
        assert_eq!(RETENTION_HEALTH_EVENT, "retention:health");
        assert_eq!(PLAYER_MEDIA_EVENT, "player:media");
        assert_eq!(APP_CLOSE_ASK_EVENT, "app:close-ask");
        assert_eq!(AI_STREAM_EVENT, "ai:stream");
    }

    #[test]
    fn library_updates_accept_mutations_and_reject_retired_local_state() {
        let mutation =
            serde_json::from_value::<LibraryUpdatedPayload>(json!({"kind": "mutation"})).unwrap();
        assert_eq!(
            serde_json::to_value(mutation).unwrap(),
            json!({"kind": "mutation"})
        );
        assert!(serde_json::from_value::<LibraryUpdatedPayload>(json!({
            "kind": "localState", "change": "body", "ok": true, "error": null
        }))
        .is_err());
    }

    #[test]
    fn sync_queue_payload_uses_the_v2_five_state_model() {
        let expected = json!({
            "accountGeneration": 3,
            "awaitingBinding": 1,
            "pending": 2,
            "retryWait": 3,
            "failed": 4,
            "expired": 5,
            "lastError": null
        });
        let queue = serde_json::from_value::<SyncQueuePayload>(expected.clone()).unwrap();
        assert_eq!(serde_json::to_value(queue).unwrap(), expected);
    }

    #[test]
    fn library_updates_are_tagged_and_use_camel_case_fields() {
        let payload = LibraryUpdatedPayload::FeedRefresh {
            new_articles: 4,
            failed_feeds: 1,
        };
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            json!({"kind": "feedRefresh", "newArticles": 4, "failedFeeds": 1})
        );
        let payload = LibraryUpdatedPayload::RemoteSync {
            pulled_entries: 2,
            merged_states: 3,
        };
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            json!({"kind": "remoteSync", "pulledEntries": 2, "mergedStates": 3})
        );
        assert_eq!(
            serde_json::to_value(LibraryUpdatedPayload::Mutation).unwrap(),
            json!({"kind": "mutation"})
        );
        assert_eq!(
            serde_json::to_value(LibraryUpdatedPayload::PortableRestore).unwrap(),
            json!({"kind": "portableRestore"})
        );
    }

    #[test]
    fn event_payloads_serialize_with_camel_case_names_and_values() {
        let activity = SyncActivityPayload {
            id: 1,
            sequence: 2,
            source: "manual".to_string(),
            phase: "content".to_string(),
            stage: Some("pull".to_string()),
            outcome: None,
            message: None,
        };
        let activity = serde_json::to_value(activity).unwrap();
        assert_eq!(activity["sequence"], 2);
        assert_eq!(activity["stage"], "pull");
        assert!(activity.get("account_generation").is_none());

        let outbox = serde_json::to_value(SyncOutboxPayload {
            pending: 1,
            failed: 2,
            local_only: 3,
            last_error: None,
        })
        .unwrap();
        assert_eq!(outbox["localOnly"], 3);
        let retention = serde_json::to_value(RetentionHealthPayload {
            healthy: false,
            consecutive_failures: 3,
            last_failure: Some("disk".to_string()),
        })
        .unwrap();
        assert_eq!(retention["consecutiveFailures"], 3);
        assert_eq!(retention["lastFailure"], "disk");
        assert_eq!(
            serde_json::to_value(PlayerMediaAction::Toggle).unwrap(),
            json!("toggle")
        );
        assert_eq!(
            serde_json::to_value(AppCloseAskPayload {
                request_id: "close-1".to_string()
            })
            .unwrap(),
            json!({"requestId": "close-1"})
        );
        assert_eq!(
            serde_json::to_value(AiStreamPayload {
                request_id: "ai-1".to_string(),
                event: AiStreamEvent::Delta("chunk".to_string()),
            })
            .unwrap(),
            json!({"requestId": "ai-1", "event": {"type": "delta", "data": "chunk"}})
        );
    }
}
