use std::time::{Duration, Instant};

use crate::config::{TriggerConfig, WandPosition};

/// Physical pixel rectangle in Windows virtual desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PixelRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PixelRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    pub const fn is_valid(self) -> bool {
        self.width() > 0 && self.height() > 0
    }
}

/// Categorized keyboard activity received from the low-level keyboard hook.
/// Plaintext characters are never stored or forwarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum KeyActivityKind {
    TypingChar = 0,
    CommitOrDelimiter = 1,
    Paste = 2,
    BackspaceOrDelete = 3,
    ImeProcessKey = 4,
    NavigationOrCancel = 5,
    WhitespaceDelimiter = 6,
}

impl KeyActivityKind {
    pub const fn from_usize(v: usize) -> Option<Self> {
        match v {
            0 => Some(Self::TypingChar),
            1 => Some(Self::CommitOrDelimiter),
            2 => Some(Self::Paste),
            3 => Some(Self::BackspaceOrDelete),
            4 => Some(Self::ImeProcessKey),
            5 => Some(Self::NavigationOrCancel),
            6 => Some(Self::WhitespaceDelimiter),
            _ => None,
        }
    }
}

/// Tracks typing burst state and debounce eligibility for the active foreground window.
#[derive(Debug, Default)]
pub struct DebounceTracker {
    pub active_hwnd: isize,
    pub burst_chars: usize,
    pub saw_delimiter: bool,
    pub last_key_at: Option<Instant>,
    pub dismissed_for_burst: bool,
    pub ime_active: bool,
    pub wand_visible: bool,
}

impl DebounceTracker {
    pub fn reset_for_window(&mut self, hwnd: isize) {
        self.active_hwnd = hwnd;
        self.burst_chars = 0;
        self.saw_delimiter = false;
        self.last_key_at = None;
        self.dismissed_for_burst = false;
        self.ime_active = false;
        self.wand_visible = false;
    }

    pub fn dismiss_current_burst(&mut self) {
        self.dismissed_for_burst = true;
        self.wand_visible = false;
    }

    pub fn record_key(&mut self, hwnd: isize, kind: KeyActivityKind, now: Instant) {
        if hwnd != self.active_hwnd {
            self.reset_for_window(hwnd);
        }

        match kind {
            KeyActivityKind::TypingChar => {
                self.ime_active = false;
                self.burst_chars = self.burst_chars.saturating_add(1);
                self.last_key_at = Some(now);
                self.dismissed_for_burst = false;
            }
            KeyActivityKind::CommitOrDelimiter => {
                self.ime_active = false;
                self.saw_delimiter = true;
                self.burst_chars = self.burst_chars.saturating_add(1);
                self.last_key_at = Some(now);
                self.dismissed_for_burst = false;
            }
            KeyActivityKind::WhitespaceDelimiter => {
                self.ime_active = false;
                self.saw_delimiter = true;
                if self.burst_chars > 0 {
                    self.last_key_at = Some(now);
                    self.dismissed_for_burst = false;
                }
            }
            KeyActivityKind::Paste => {
                self.ime_active = false;
                self.saw_delimiter = true;
                // A paste can immediately introduce a full prompt.
                self.burst_chars = self.burst_chars.max(20);
                self.last_key_at = Some(now);
                self.dismissed_for_burst = false;
            }
            KeyActivityKind::BackspaceOrDelete => {
                self.ime_active = false;
                self.burst_chars = self.burst_chars.saturating_sub(1);
                self.last_key_at = Some(now);
            }
            KeyActivityKind::ImeProcessKey => {
                // Under Windows CJK IMEs, both composition and commit keys frequently
                // arrive as VK_PROCESSKEY. Do not latch `ime_active = true` here;
                // active candidate boxes are checked at debounce expiration via UI/DWM.
                self.ime_active = false;
                self.burst_chars = self.burst_chars.saturating_add(1);
                self.last_key_at = Some(now);
                self.dismissed_for_burst = false;
            }
            KeyActivityKind::NavigationOrCancel => {
                self.ime_active = false;
                self.wand_visible = false;
                self.last_key_at = None;
            }
        }
    }

    /// Returns true when the current burst has paused long enough and meets trigger conditions.
    pub fn should_trigger(&self, now: Instant, cfg: &TriggerConfig) -> bool {
        if !cfg.enabled || self.dismissed_for_burst || self.ime_active || self.active_hwnd == 0 {
            return false;
        }
        let Some(last) = self.last_key_at else {
            return false;
        };
        if now.duration_since(last) < Duration::from_millis(cfg.debounce_ms) {
            return false;
        }
        if cfg.only_after_delimiter && !self.saw_delimiter {
            return false;
        }
        // Any non-whitespace input activity (single letter, digit, punctuation, emoji, or CJK IME)
        // can qualify for inspection; exact trimmed length is checked against the active input box.
        self.burst_chars >= 1
    }
}

/// Converts a logical pixel size at 96-DPI baseline to physical pixels for `dpi`.
pub fn scale_px(logical: i32, dpi: u32) -> i32 {
    let safe_dpi = dpi.max(96) as i64;
    ((i64::from(logical) * safe_dpi + 48) / 96) as i32
}

/// Converts physical pixels at `dpi` back into 96-DPI logical pixels.
pub fn to_logical_px(physical: i32, dpi: u32) -> i32 {
    let safe_dpi = dpi.max(96) as i64;
    ((i64::from(physical) * 96 + safe_dpi / 2) / safe_dpi) as i32
}

/// Heuristic filter rejecting browser address bars, search bars, and tiny single-line inputs
/// while keeping real multi-line or wide AI prompt boxes.
pub fn is_likely_short_or_search_box(
    rect: PixelRect,
    dpi: u32,
    name: &str,
    automation_id: &str,
    class_name: &str,
) -> bool {
    if !rect.is_valid() {
        return true;
    }
    let logical_w = to_logical_px(rect.width(), dpi);
    let logical_h = to_logical_px(rect.height(), dpi);

    // Extremely tiny controls (e.g. spinboxes, table cells, 1-char boxes)
    if logical_w < 90 || logical_h < 16 {
        return true;
    }

    let name_l = name.to_ascii_lowercase();
    let id_l = automation_id.to_ascii_lowercase();
    let cls_l = class_name.to_ascii_lowercase();

    // Known browser omnibox / address bar markers
    let is_omnibox = cls_l.contains("omnibox")
        || id_l.contains("omnibox")
        || id_l.contains("urlbar")
        || id_l.contains("address")
        || name_l.contains("address and search bar")
        || name_l.contains("地址和搜索栏")
        || name_l == "search"
        || name_l == "搜索";

    if is_omnibox && logical_h < 56 {
        return true;
    }

    // Narrow single-line boxes (< 220dp wide and < 44dp tall) are usually search/filter fields.
    if logical_w < 220 && logical_h < 44 {
        return true;
    }

    false
}

/// Computes the physical pixel rectangle for the floating magic wand icon.
/// Places it near the outer bottom-right or top-right corner of `input_rect`,
/// tucking inward if needed and clamping strictly inside `work_area`.
pub fn compute_wand_rect(
    input_rect: PixelRect,
    work_area: PixelRect,
    dpi: u32,
    pos: WandPosition,
) -> PixelRect {
    let size = scale_px(34, dpi).max(28);
    let gap = scale_px(8, dpi);
    let edge_pad = scale_px(6, dpi);

    // Prefer outside right edge; if it overflows monitor right edge, tuck inside the input box.
    let mut left = input_rect.right + gap;
    if left + size + edge_pad > work_area.right {
        left = input_rect.right - size - gap;
    }

    let mut top = match pos {
        WandPosition::BottomRight => input_rect.bottom - size - scale_px(2, dpi),
        WandPosition::TopRight => input_rect.top + scale_px(2, dpi),
    };

    // Clamp strictly inside work_area (supports negative coordinates on secondary monitors).
    let min_x = work_area.left + edge_pad;
    let max_x = (work_area.right - size - edge_pad).max(min_x);
    let min_y = work_area.top + edge_pad;
    let max_y = (work_area.bottom - size - edge_pad).max(min_y);

    left = left.clamp(min_x, max_x);
    top = top.clamp(min_y, max_y);

    PixelRect::new(left, top, left + size, top + size)
}

/// Computes the physical pixel rectangle for the on-demand optimizer popup near `anchor_rect`.
/// Tries below `anchor_rect`, flips above if needed, and clamps strictly inside `work_area`.
pub fn compute_popup_rect(
    anchor_rect: PixelRect,
    work_area: PixelRect,
    dpi: u32,
    logical_w: i32,
    logical_h: i32,
) -> PixelRect {
    let margin = scale_px(10, dpi);
    let max_w = (work_area.width() - margin * 2).max(240);
    let max_h = (work_area.height() - margin * 2).max(200);

    let width = scale_px(logical_w, dpi).min(max_w);
    let height = scale_px(logical_h, dpi).min(max_h);
    let gap = scale_px(8, dpi);

    // Right-align with anchor by default, clamped to monitor work area.
    let mut left = anchor_rect.right - width;
    let min_x = work_area.left + margin;
    let max_x = (work_area.right - width - margin).max(min_x);
    left = left.clamp(min_x, max_x);

    // Prefer below anchor; flip above if bottom overflows work area and above has room.
    let below_top = anchor_rect.bottom + gap;
    let above_top = anchor_rect.top - height - gap;
    let mut top = if below_top + height + margin <= work_area.bottom {
        below_top
    } else if above_top >= work_area.top + margin {
        above_top
    } else {
        below_top
    };

    let min_y = work_area.top + margin;
    let max_y = (work_area.bottom - height - margin).max(min_y);
    top = top.clamp(min_y, max_y);

    PixelRect::new(left, top, left + width, top + height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_tracker_respects_ime_and_dismissal() {
        let cfg = TriggerConfig::default();
        let t0 = Instant::now();
        let mut tracker = DebounceTracker::default();

        // Chinese/CJK IME typing via VK_PROCESSKEY should trigger once typing pauses for 1000ms.
        tracker.record_key(100, KeyActivityKind::ImeProcessKey, t0);
        assert!(!tracker.should_trigger(t0 + Duration::from_millis(950), &cfg));
        assert!(tracker.should_trigger(t0 + Duration::from_millis(1000), &cfg));

        // Regular typing + commit delimiter also triggers cleanly after 1000ms debounce.
        tracker.record_key(100, KeyActivityKind::TypingChar, t0);
        tracker.record_key(100, KeyActivityKind::CommitOrDelimiter, t0);
        assert!(!tracker.should_trigger(t0 + Duration::from_millis(500), &cfg));
        assert!(tracker.should_trigger(t0 + Duration::from_millis(1000), &cfg));

        // Rapid re-typing pushes out the 1000ms deadline.
        let t1 = t0 + Duration::from_millis(700);
        tracker.record_key(100, KeyActivityKind::TypingChar, t1);
        assert!(!tracker.should_trigger(t0 + Duration::from_millis(1200), &cfg));
        assert!(tracker.should_trigger(t1 + Duration::from_millis(1000), &cfg));

        // Dismissing prevents re-appearing until new typing occurs.
        tracker.dismiss_current_burst();
        assert!(!tracker.should_trigger(t1 + Duration::from_millis(2000), &cfg));

        // Switching window resets state; bare Space/Enter does not trigger on empty burst.
        tracker.record_key(200, KeyActivityKind::WhitespaceDelimiter, t0);
        assert!(!tracker.should_trigger(t0 + Duration::from_millis(1200), &cfg));

        // Paste triggers immediately after debounce.
        tracker.record_key(200, KeyActivityKind::Paste, t0);
        assert!(tracker.should_trigger(t0 + Duration::from_millis(1000), &cfg));
    }

    #[test]
    fn short_box_heuristic_filters_omnibox_and_keeps_prompt_box() {
        // Browser omnibox
        assert!(is_likely_short_or_search_box(
            PixelRect::new(100, 40, 900, 74),
            96,
            "Address and search bar",
            "OmniboxViewViews",
            "OmniboxViewViews"
        ));
        // Tiny search box
        assert!(is_likely_short_or_search_box(
            PixelRect::new(100, 40, 260, 70),
            96,
            "Filter",
            "",
            "Edit"
        ));
        // Wide single-line or multiline AI chat prompt box
        assert!(!is_likely_short_or_search_box(
            PixelRect::new(300, 700, 960, 780),
            144,
            "Message ChatGPT",
            "prompt-textarea",
            "Chrome_WidgetWin_1"
        ));
    }

    #[test]
    fn wand_and_popup_clamp_across_secondary_high_dpi_monitor() {
        // Secondary monitor to the left of primary (-1920..0), 150% DPI (144)
        let work_area = PixelRect::new(-1920, 0, 0, 1040);
        // Input box right near the right edge of the secondary monitor
        let input = PixelRect::new(-700, 920, -10, 1020);

        let wand = compute_wand_rect(input, work_area, 144, WandPosition::BottomRight);
        assert!(wand.left >= work_area.left);
        assert!(wand.right <= work_area.right);
        assert!(wand.top >= work_area.top);
        assert!(wand.bottom <= work_area.bottom);

        let popup = compute_popup_rect(wand, work_area, 144, 540, 380);
        assert!(popup.left >= work_area.left);
        assert!(popup.right <= work_area.right);
        assert!(popup.top >= work_area.top);
        assert!(popup.bottom <= work_area.bottom);
        // Since wand is near bottom (y ~ 960..1011), popup must flip above wand.
        assert!(popup.bottom <= wand.top);
    }
}
