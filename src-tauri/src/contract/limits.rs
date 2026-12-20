pub const MAX_IMAGE_FETCH_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_IMAGE_IPC_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_ACTIVE_IMAGE_REQUESTS_COUNT: usize = 4;
pub const MAX_IMAGE_REQUEST_ID_BYTES: usize = 128;
pub const IMAGE_FETCH_TIMEOUT_SECS: u64 = 30;
pub const MAX_FEED_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_LOCAL_CONTENT_BYTES: usize = 32 * 1024 * 1024;

pub const SUMMARY_MAX_OUTPUT_TOKENS_COUNT: u32 = 1024;
pub const TRANSLATE_MAX_OUTPUT_TOKENS_COUNT: u32 = 4096;
pub const SUMMARY_INPUT_MAX_BYTES: usize = 64 * 1024;
pub const TRANSLATE_SEGMENT_MAX_BYTES: usize = 8192;
pub const AI_SEGMENT_POLICY_VERSION: &str = "v3-list-boundaries-8192";
pub const DEFAULT_SUMMARY_PROMPT: &str = "你是一名资讯编辑。请用简洁的中文总结这篇文章，输出 3-5 个要点，每个要点一行，以 - 开头。不要重复文章标题。";
pub const DEFAULT_TRANSLATE_PROMPT: &str = "你是一名专业译者。请把用户提供的 HTML 片段翻译成简体中文：保留所有 HTML 标签和属性原样不动，只翻译标签内的文本内容。直接输出翻译后的 HTML，不要任何解释或代码块包裹。";

pub const SESSION_CACHE_TTL_SECS: u64 = 600;
pub const STATE_PUSH_DEBOUNCE_MS: u64 = 800;
pub const STATE_PUSH_RETRY_MIN_SECS: u64 = 5;
pub const STATE_PUSH_RETRY_MAX_SECS: u64 = 300;
pub const STATE_PUSH_IDLE_TICK_SECS: u64 = 30;
pub const FULL_REFRESH_FOOTPRINT_SECS: u64 = 90;
pub const SCHEDULER_TICK_SECS: u64 = 60;
pub const RETENTION_VISIBLE_FAILURE_COUNT: u32 = 3;
pub const RETENTION_SLICE_SCAN_LIMIT_COUNT: usize = 64;
pub const RETENTION_SLICE_RELEASE_LIMIT_COUNT: usize = 8;
pub const RETENTION_SLICE_BUDGET_MS: u64 = 15;
pub const FUTURE_PUBLISH_CLAMP_MS: i64 = 24 * 60 * 60 * 1000;
pub const DB_SNAPSHOT_KEEP_COUNT: usize = 10;
pub const DIAGNOSTIC_RING_SLICE_BYTES: usize = 256 * 1024;
pub const DIAGNOSTIC_RING_SLICE_COUNT: usize = 3;
pub const PORTABLE_BLOCK_TARGET_BYTES: usize = 1024 * 1024;
pub const PORTABLE_BLOCK_LIMIT_BYTES: usize = 128 * 1024 * 1024;
pub const PORTABLE_ROW_LIMIT_COUNT: u64 = 1_000_000;
pub const CLOSE_ASK_ACK_TIMEOUT_SECS: u64 = 10;
pub const EXIT_DRAIN_TIMEOUT_SECS: u64 = 3;

pub const RECONCILE_FEED_TIME_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const RECONCILE_FALLBACK_TIME_WINDOW_MS: u64 = 48 * 60 * 60 * 1000;
pub const RECONCILE_L4_MIN_TITLE_CHARS_COUNT: usize = 4;
pub const BODY_HYSTERESIS_MIN_DELTA_CHARS_COUNT: usize = 80;
pub const BODY_HYSTERESIS_RATIO_DIVISOR: usize = 5;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_match_the_frozen_v2_contract() {
        assert_eq!(MAX_IMAGE_FETCH_BYTES, 25 * 1024 * 1024);
        assert_eq!(MAX_IMAGE_IPC_BYTES, 25 * 1024 * 1024);
        assert_eq!(MAX_ACTIVE_IMAGE_REQUESTS_COUNT, 4);
        assert_eq!(MAX_IMAGE_REQUEST_ID_BYTES, 128);
        assert_eq!(IMAGE_FETCH_TIMEOUT_SECS, 30);
        assert_eq!(MAX_FEED_BODY_BYTES, 16 * 1024 * 1024);
        assert_eq!(MAX_LOCAL_CONTENT_BYTES, 32 * 1024 * 1024);
        assert_eq!(SUMMARY_MAX_OUTPUT_TOKENS_COUNT, 1024);
        assert_eq!(TRANSLATE_MAX_OUTPUT_TOKENS_COUNT, 4096);
        assert_eq!(SUMMARY_INPUT_MAX_BYTES, 64 * 1024);
        assert_eq!(TRANSLATE_SEGMENT_MAX_BYTES, 8192);
        assert_eq!(SESSION_CACHE_TTL_SECS, 600);
        assert_eq!(STATE_PUSH_DEBOUNCE_MS, 800);
        assert_eq!(STATE_PUSH_RETRY_MIN_SECS, 5);
        assert_eq!(STATE_PUSH_RETRY_MAX_SECS, 300);
        assert_eq!(STATE_PUSH_IDLE_TICK_SECS, 30);
        assert_eq!(FULL_REFRESH_FOOTPRINT_SECS, 90);
        assert_eq!(SCHEDULER_TICK_SECS, 60);
        assert_eq!(RETENTION_VISIBLE_FAILURE_COUNT, 3);
        assert_eq!(RETENTION_SLICE_SCAN_LIMIT_COUNT, 64);
        assert_eq!(RETENTION_SLICE_RELEASE_LIMIT_COUNT, 8);
        assert_eq!(RETENTION_SLICE_BUDGET_MS, 15);
        assert_eq!(FUTURE_PUBLISH_CLAMP_MS, 86_400_000);
        assert_eq!(DB_SNAPSHOT_KEEP_COUNT, 10);
        assert_eq!(DIAGNOSTIC_RING_SLICE_BYTES, 256 * 1024);
        assert_eq!(DIAGNOSTIC_RING_SLICE_COUNT, 3);
        assert_eq!(PORTABLE_BLOCK_TARGET_BYTES, 1024 * 1024);
        assert_eq!(PORTABLE_BLOCK_LIMIT_BYTES, 128 * 1024 * 1024);
        assert_eq!(PORTABLE_ROW_LIMIT_COUNT, 1_000_000);
        assert_eq!(CLOSE_ASK_ACK_TIMEOUT_SECS, 10);
        assert_eq!(EXIT_DRAIN_TIMEOUT_SECS, 3);
        assert_eq!(RECONCILE_FEED_TIME_WINDOW_MS, 7 * 24 * 60 * 60 * 1000);
        assert_eq!(RECONCILE_FALLBACK_TIME_WINDOW_MS, 48 * 60 * 60 * 1000);
        assert_eq!(RECONCILE_L4_MIN_TITLE_CHARS_COUNT, 4);
        assert_eq!(BODY_HYSTERESIS_MIN_DELTA_CHARS_COUNT, 80);
        assert_eq!(BODY_HYSTERESIS_RATIO_DIVISOR, 5);
        assert_eq!(AI_SEGMENT_POLICY_VERSION, "v3-list-boundaries-8192");
    }

    #[test]
    fn default_prompts_match_the_existing_ai_commands() {
        assert_eq!(
            DEFAULT_SUMMARY_PROMPT,
            "你是一名资讯编辑。请用简洁的中文总结这篇文章，输出 3-5 个要点，每个要点一行，以 - 开头。不要重复文章标题。"
        );
        assert_eq!(
            DEFAULT_TRANSLATE_PROMPT,
            "你是一名专业译者。请把用户提供的 HTML 片段翻译成简体中文：保留所有 HTML 标签和属性原样不动，只翻译标签内的文本内容。直接输出翻译后的 HTML，不要任何解释或代码块包裹。"
        );
    }
}
