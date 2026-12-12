use windows::Win32::Globalization::GetUserDefaultUILanguage;

use crate::config::LanguageMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

/// Maps a Win32 `LANGID` to `Lang::Zh` when primary language ID is `LANG_CHINESE` (`0x04`),
/// otherwise falls back to `Lang::En`.
pub const fn lang_from_win32_langid(lang_id: u16) -> Lang {
    if (lang_id & 0x03FF) == 0x04 {
        Lang::Zh
    } else {
        Lang::En
    }
}

/// Detects the current Windows user interface language (`GetUserDefaultUILanguage`).
pub fn detect_system_lang() -> Lang {
    // SAFETY: `GetUserDefaultUILanguage` takes no pointers and returns a Win32 `LANGID`.
    let id = unsafe { GetUserDefaultUILanguage() };
    lang_from_win32_langid(id)
}

/// Resolves the effective UI language from user preference (`Auto` detects Windows UI language).
pub fn resolve_lang(mode: LanguageMode) -> Lang {
    match mode {
        LanguageMode::Auto => detect_system_lang(),
        LanguageMode::Zh => Lang::Zh,
        LanguageMode::En => Lang::En,
    }
}

/// Selects localized UI text for `lang`.
pub const fn tr<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// Returns a display-friendly template name in `lang` for built-in template IDs,
/// preserving any custom-renamed or user-created template names verbatim.
pub fn display_template_name<'a>(lang: Lang, id: &str, current_name: &'a str) -> &'a str {
    if lang == Lang::Zh {
        return current_name;
    }
    match (id, current_name) {
        ("structured", "结构化增强") => "Structured",
        ("concise", "精简提炼") => "Concise",
        ("roleplay", "专家角色") => "Expert Role",
        ("coding", "编程开发") => "Coding Agent",
        ("english", "英文专业版") => "Pro English",
        _ => current_name,
    }
}

/// Translates built-in provider labels when displaying in English.
pub fn localized_provider_label(lang: Lang, provider: &str) -> &str {
    if lang == Lang::Zh {
        return provider;
    }
    match provider {
        "通义千问" => "Qwen",
        "Ollama / 本地" => "Ollama / Local",
        "自定义接口" => "Custom",
        "未知供应商" => "Unknown",
        _ => provider,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_langid_maps_chinese_and_non_chinese_locales() {
        assert_eq!(lang_from_win32_langid(0x0804), Lang::Zh); // zh-CN
        assert_eq!(lang_from_win32_langid(0x0404), Lang::Zh); // zh-TW
        assert_eq!(lang_from_win32_langid(0x0C04), Lang::Zh); // zh-HK
        assert_eq!(lang_from_win32_langid(0x0409), Lang::En); // en-US
        assert_eq!(lang_from_win32_langid(0x0809), Lang::En); // en-GB
        assert_eq!(lang_from_win32_langid(0x0411), Lang::En); // ja-JP fallback
    }

    #[test]
    fn resolve_lang_and_template_display_names_work() {
        assert_eq!(resolve_lang(LanguageMode::Zh), Lang::Zh);
        assert_eq!(resolve_lang(LanguageMode::En), Lang::En);
        assert_eq!(tr(Lang::Zh, "设置", "Settings"), "设置");
        assert_eq!(tr(Lang::En, "设置", "Settings"), "Settings");

        assert_eq!(
            display_template_name(Lang::En, "coding", "编程开发"),
            "Coding Agent"
        );
        assert_eq!(
            display_template_name(Lang::En, "coding", "My Custom"),
            "My Custom"
        );
        assert_eq!(
            localized_provider_label(Lang::En, "通义千问"),
            "Qwen"
        );
    }
}
