pub const APP_NAME: &str = "FluxReader";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RSS_USER_AGENT: &str = concat!(
    "FluxReader/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/Dchean/fluxreader; RSS reader)"
);
pub const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
pub const IMAGE_PROXY_USER_AGENT: &str = concat!(
    "FluxReader/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/Dchean/fluxreader; image proxy)"
);
pub const GITHUB_API_BASE: &str = "https://api.github.com";
pub const RELEASES_LATEST_PATH: &str = "/repos/Dchean/fluxreader/releases/latest";
pub const REPOSITORY_HOME_URL: &str = "https://github.com/Dchean/fluxreader";
pub const TRUSTED_RELEASES_URL: &str = "https://github.com/Dchean/fluxreader/releases";
pub const DB_FILE_NAME_V3: &str = "fluxreader-v3.db";
pub const PORTABLE_MAGIC_V5: &[u8; 16] = b"FLUXREADER-BK5\0\0";
pub const PORTABLE_FORMAT_V5: u32 = 5;

pub const fn rss_user_agent() -> &'static str {
    RSS_USER_AGENT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_user_agent_uses_package_version() {
        let user_agent = rss_user_agent();
        assert!(user_agent.contains(APP_VERSION));
        assert!(!user_agent.contains("FluxReader/0.1 (+https://github.com/fluxreader; RSS reader)"));
        assert_eq!(user_agent, RSS_USER_AGENT);
    }

    #[test]
    fn portable_metadata_has_the_v5_wire_values() {
        assert_eq!(PORTABLE_MAGIC_V5, b"FLUXREADER-BK5\0\0");
        assert_eq!(PORTABLE_MAGIC_V5.len(), 16);
        assert_eq!(PORTABLE_FORMAT_V5, 5);
        assert_eq!(DB_FILE_NAME_V3, "fluxreader-v3.db");
    }
}
