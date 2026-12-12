use thiserror::Error;

/// Unified application error type for Wandlet.
#[derive(Debug, Error)]
pub enum WandletError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("invalid hotkey '{0}': {1}")]
    Hotkey(String, String),

    #[error("LLM request failed: {0}")]
    Llm(String),

    #[error("text bridge failed: {0}")]
    TextBridge(String),

    #[error("clipboard error: {0}")]
    Clipboard(String),

    #[error("Win32 API error in {context}: {source}")]
    Win32 {
        context: &'static str,
        #[source]
        source: windows::core::Error,
    },
}

pub type Result<T> = std::result::Result<T, WandletError>;
