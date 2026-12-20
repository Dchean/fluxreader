//! Enum-dispatched sync protocol normalization layer (Google Reader + Fever).

pub mod fever;
pub mod greader;
pub mod types;

pub use fever::parse_fever_items_json;
pub use greader::{parse_greader_item_id, parse_greader_items_json};
pub use types::{
    effective_fetch_policy, CanonicalRemoteEntry, DirectEntry, EffectiveFetchPolicy,
    ProviderCapabilities, ProviderKind, RemoteFolder, RemoteState, RemoteSubscription,
};

use crate::contract::ContractError;

pub fn parse_remote_items_json(
    provider: ProviderKind,
    raw: &str,
    fetched_at_ms: i64,
) -> Result<Vec<CanonicalRemoteEntry>, ContractError> {
    match provider {
        ProviderKind::GReader => parse_greader_items_json(raw, fetched_at_ms),
        ProviderKind::Fever => parse_fever_items_json(raw, fetched_at_ms),
    }
}
