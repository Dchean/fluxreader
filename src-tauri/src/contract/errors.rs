use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorCode {
    Internal,
    Network,
    RateLimited,
    NotFound,
    Db,
    Migration,
    Json,
    Parse,
    Auth,
    ProtectedSetting,
    UnsupportedDatabase,
    ImageBusy,
    ImageCancelled,
    ImageGone,
    ImageFetch,
    BadImageUrl,
    BadImageRequest,
    ResponseTooLarge,
    Validate,
    Protocol,
    Opml,
    Duplicate,
    NotConnected,
    AiNotConfigured,
    AiStream,
    CredentialEncrypt,
    CredentialDecrypt,
    PortableFormat,
    StalePreview,
}

impl ErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::Network => "network",
            Self::RateLimited => "rateLimited",
            Self::NotFound => "notFound",
            Self::Db => "db",
            Self::Migration => "migration",
            Self::Json => "json",
            Self::Parse => "parse",
            Self::Auth => "auth",
            Self::ProtectedSetting => "protectedSetting",
            Self::UnsupportedDatabase => "unsupportedDatabase",
            Self::ImageBusy => "imageBusy",
            Self::ImageCancelled => "imageCancelled",
            Self::ImageGone => "imageGone",
            Self::ImageFetch => "imageFetch",
            Self::BadImageUrl => "badImageUrl",
            Self::BadImageRequest => "badImageRequest",
            Self::ResponseTooLarge => "responseTooLarge",
            Self::Validate => "validate",
            Self::Protocol => "protocol",
            Self::Opml => "opml",
            Self::Duplicate => "duplicate",
            Self::NotConnected => "notConnected",
            Self::AiNotConfigured => "aiNotConfigured",
            Self::AiStream => "aiStream",
            Self::CredentialEncrypt => "credentialEncrypt",
            Self::CredentialDecrypt => "credentialDecrypt",
            Self::PortableFormat => "portableFormat",
            Self::StalePreview => "stalePreview",
        }
    }

    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::Network | Self::RateLimited | Self::ImageBusy | Self::ImageFetch | Self::AiStream
        )
    }

    pub fn from_wire_code(code: &str) -> Option<Self> {
        Some(match code {
            "internal" => Self::Internal,
            "network" => Self::Network,
            "rateLimited" => Self::RateLimited,
            "notFound" => Self::NotFound,
            "db" => Self::Db,
            "migration" => Self::Migration,
            "json" => Self::Json,
            "parse" => Self::Parse,
            "auth" => Self::Auth,
            "protectedSetting" => Self::ProtectedSetting,
            "unsupportedDatabase" | "unsupported_database" => Self::UnsupportedDatabase,
            "imageBusy" => Self::ImageBusy,
            "imageCancelled" => Self::ImageCancelled,
            "imageGone" => Self::ImageGone,
            "imageFetch" => Self::ImageFetch,
            "badImageUrl" => Self::BadImageUrl,
            "badImageRequest" => Self::BadImageRequest,
            "responseTooLarge" => Self::ResponseTooLarge,
            "validate" | "invalidSettings" | "backupDialog" => Self::Validate,
            "folder_not_found" => Self::NotFound,
            "protocol" => Self::Protocol,
            "opml" => Self::Opml,
            "duplicate" => Self::Duplicate,
            "notConnected" => Self::NotConnected,
            "aiNotConfigured" => Self::AiNotConfigured,
            "aiStream" => Self::AiStream,
            "credentialEncrypt" => Self::CredentialEncrypt,
            "credentialDecrypt" | "credentialCorrupt" => Self::CredentialDecrypt,
            "backup" | "dbWriterIdentity" | "dbWriterRecovery" => Self::Db,
            "portableFormat" => Self::PortableFormat,
            "stalePreview" => Self::StalePreview,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    pub target: Option<String>,
    #[serde(skip)]
    is_auth: bool,
}

impl ContractError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code.is_retryable(),
            target: None,
            is_auth: code == ErrorCode::Auth,
        }
    }

    pub fn auth(mut self) -> Self {
        self.is_auth = true;
        self
    }

    pub fn auth_if(mut self, is_auth: bool) -> Self {
        self.is_auth = is_auth;
        self
    }

    pub fn is_auth_failure(&self) -> bool {
        self.is_auth
    }

    pub fn with_target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
}

impl std::fmt::Display for ContractError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "[{}] {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for ContractError {}

impl From<ContractError> for crate::error::AppError {
    fn from(error: ContractError) -> Self {
        Self::new(error.code.as_str(), error.message).auth_if(error.is_auth)
    }
}

impl TryFrom<&crate::error::AppError> for ContractError {
    type Error = &'static str;

    fn try_from(error: &crate::error::AppError) -> Result<Self, Self::Error> {
        let code = ErrorCode::from_wire_code(&error.code).ok_or("unknown contract error code")?;
        Ok(Self::new(code, error.message.clone()).auth_if(error.is_auth_failure()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ERROR_CODES: &[ErrorCode] = &[
        ErrorCode::Internal,
        ErrorCode::Network,
        ErrorCode::RateLimited,
        ErrorCode::NotFound,
        ErrorCode::Db,
        ErrorCode::Migration,
        ErrorCode::Json,
        ErrorCode::Parse,
        ErrorCode::Auth,
        ErrorCode::ProtectedSetting,
        ErrorCode::UnsupportedDatabase,
        ErrorCode::ImageBusy,
        ErrorCode::ImageCancelled,
        ErrorCode::ImageGone,
        ErrorCode::ImageFetch,
        ErrorCode::BadImageUrl,
        ErrorCode::BadImageRequest,
        ErrorCode::ResponseTooLarge,
        ErrorCode::Validate,
        ErrorCode::Protocol,
        ErrorCode::Opml,
        ErrorCode::Duplicate,
        ErrorCode::NotConnected,
        ErrorCode::AiNotConfigured,
        ErrorCode::AiStream,
        ErrorCode::CredentialEncrypt,
        ErrorCode::CredentialDecrypt,
        ErrorCode::PortableFormat,
        ErrorCode::StalePreview,
    ];

    #[test]
    fn error_codes_have_stable_camel_case_wire_names() {
        let expected = [
            "internal",
            "network",
            "rateLimited",
            "notFound",
            "db",
            "migration",
            "json",
            "parse",
            "auth",
            "protectedSetting",
            "unsupportedDatabase",
            "imageBusy",
            "imageCancelled",
            "imageGone",
            "imageFetch",
            "badImageUrl",
            "badImageRequest",
            "responseTooLarge",
            "validate",
            "protocol",
            "opml",
            "duplicate",
            "notConnected",
            "aiNotConfigured",
            "aiStream",
            "credentialEncrypt",
            "credentialDecrypt",
            "portableFormat",
            "stalePreview",
        ];
        for (code, expected) in ERROR_CODES.iter().zip(expected) {
            assert_eq!(code.as_str(), expected);
            assert_eq!(serde_json::to_value(code).unwrap(), json!(expected));
            assert!(!code.as_str().starts_with("localSync"));
            assert_eq!(ErrorCode::from_wire_code(expected), Some(*code));
        }
        assert_eq!(ERROR_CODES.len(), expected.len());
        assert_eq!(ErrorCode::from_wire_code("localSyncConflict"), None);
        assert_eq!(
            ErrorCode::from_wire_code("unsupported_database"),
            Some(ErrorCode::UnsupportedDatabase)
        );
        assert_eq!(
            ErrorCode::from_wire_code("invalidSettings"),
            Some(ErrorCode::Validate)
        );
        assert_eq!(
            ErrorCode::from_wire_code("folder_not_found"),
            Some(ErrorCode::NotFound)
        );
        assert_eq!(ErrorCode::from_wire_code("backup"), Some(ErrorCode::Db));
    }

    #[test]
    fn contract_errors_convert_without_changing_the_legacy_app_error_wire_shape() {
        let contract_error = ContractError::new(ErrorCode::Network, "offline").with_target("feed");
        let payload = serde_json::to_value(&contract_error).unwrap();
        assert_eq!(payload["retryable"], true);
        assert_eq!(payload["target"], "feed");

        let app_error: crate::error::AppError = contract_error.into();
        assert_eq!(
            serde_json::to_value(&app_error).unwrap(),
            json!({"code": "network", "message": "offline"})
        );
        let restored = ContractError::try_from(&app_error).unwrap();
        assert_eq!(restored.code, ErrorCode::Network);
        assert!(restored.retryable);
        assert_eq!(restored.target, None);
    }

    #[test]
    fn retryability_is_defined_by_error_semantics() {
        assert!(ErrorCode::Network.is_retryable());
        assert!(ErrorCode::RateLimited.is_retryable());
        assert!(ErrorCode::ImageBusy.is_retryable());
        assert!(ErrorCode::ImageFetch.is_retryable());
        assert!(ErrorCode::AiStream.is_retryable());
        assert!(!ErrorCode::ImageCancelled.is_retryable());
        assert!(!ErrorCode::Validate.is_retryable());
    }

    #[test]
    fn authenticated_network_error_preserves_its_marker_across_contract_round_trip() {
        let original = crate::error::AppError::network("401").auth();
        let contract = ContractError::try_from(&original).unwrap();
        assert!(contract.is_auth_failure());
        let wire = serde_json::to_value(&contract).unwrap();
        assert!(wire.get("isAuth").is_none());
        assert!(wire.get("is_auth").is_none());
        let restored: crate::error::AppError = contract.into();
        assert!(restored.is_auth_failure());
        assert_eq!(restored.code, "network");
        assert_eq!(restored.message, "401");
    }

    #[test]
    fn auth_error_code_sets_the_authentication_marker_by_default() {
        let contract = ContractError::new(ErrorCode::Auth, "invalid credentials");
        assert!(contract.is_auth_failure());
        let app_error: crate::error::AppError = contract.into();
        assert!(app_error.is_auth_failure());
    }

    #[test]
    fn auth_helpers_set_only_the_in_process_marker() {
        let marked = ContractError::new(ErrorCode::Network, "401").auth();
        assert!(marked.is_auth_failure());
        assert!(!marked.clone().auth_if(false).is_auth_failure());
        assert!(marked.clone().auth_if(true).is_auth_failure());
        let wire = serde_json::to_value(marked).unwrap();
        assert_eq!(
            wire,
            json!({"code": "network", "message": "401", "retryable": true, "target": null})
        );
    }
}
