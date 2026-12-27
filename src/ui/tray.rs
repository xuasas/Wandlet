use tracing::warn;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, HICON, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, RegisterWindowMessageW,
    SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TrackPopupMenuEx,
};
use windows::core::{PCWSTR, w};

use crate::config::AppConfig;
use crate::error::Result;
use crate::i18n::{self, Lang};
use crate::ui::create_wand_hicon;
use crate::win_util;

pub const WM_APP_TRAY_CALLBACK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 50;

pub const TRAY_CMD_OPTIMIZE_NOW: usize = 1001;
pub const TRAY_CMD_TOGGLE_ENABLED: usize = 1002;
pub const TRAY_CMD_SETTINGS: usize = 1003;
pub const TRAY_CMD_OPEN_CONFIG: usize = 1004;
pub const TRAY_CMD_EXIT: usize = 1005;
pub const TRAY_CMD_OPEN_GITHUB: usize = 1006;
pub const TRAY_CMD_TOGGLE_LANG: usize = 1007;
pub const TRAY_CMD_UNDO_REPLACE: usize = 1008;
pub const TRAY_CMD_HISTORY: usize = 1009;
pub const TRAY_CMD_CHECK_UPDATE: usize = 1010;
pub const TRAY_CMD_TEMPLATE_BASE: usize = 2000;
pub const TRAY_CMD_PROFILE_BASE: usize = 3000;

/// Native Win32 system tray icon (`Shell_NotifyIconW`) with non-blocking Explorer restart recovery.
pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
    taskbar_created_msg: u32,
}

impl TrayIcon {
    pub fn create(hwnd: HWND, enabled: bool, lang: Lang) -> Result<Self> {
        let icon = create_wand_hicon(32)?;
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        let tray = Self {
            hwnd,
            icon,
            taskbar_created_msg,
        };
        if !tray.try_add_once(enabled, lang) {
            warn!("Initial Shell_NotifyIconW(NIM_ADD) failed; will retry via timer / TaskbarCreated");
        }
        Ok(tray)
    }

    pub fn taskbar_created_msg(&self) -> u32 {
        self.taskbar_created_msg
    }

    /// Non-blocking single attempt to re-add the tray icon after Explorer restart.
    pub fn try_add_once(&self, enabled: bool, lang: Lang) -> bool {
        if self.add_or_modify(NIM_ADD, enabled, lang) {
            return true;
        }
        let del_nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &del_nid);
        }
        self.add_or_modify(NIM_ADD, enabled, lang)
    }

    pub fn update_tooltip(&self, enabled: bool, lang: Lang) {
        if !self.add_or_modify(NIM_MODIFY, enabled, lang) {
            let _ = self.add_or_modify(NIM_ADD, enabled, lang);
        }
    }

    fn add_or_modify(
        &self,
        action: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE,
        enabled: bool,
        lang: Lang,
    ) -> bool {
        let tip = match (lang, enabled) {
            (Lang::Zh, true) => "Wandlet 提示词优化器（自动感知已开启）",
            (Lang::Zh, false) => "Wandlet 提示词优化器（自动感知已暂停）",
            (Lang::En, true) => "Wandlet Prompt Optimizer (Auto-sense On)",
            (Lang::En, false) => "Wandlet Prompt Optimizer (Auto-sense Paused)",
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY_CALLBACK,
            hIcon: self.icon,
            ..Default::default()
        };
        let tip_utf16: Vec<u16> = tip.encode_utf16().collect();
        let copy_len = tip_utf16.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip_utf16[..copy_len]);

        unsafe { Shell_NotifyIconW(action, &nid).as_bool() }
    }

    /// Displays the tray context menu and returns the chosen command ID (or `None`).
    pub fn show_context_menu(&self, cfg: &AppConfig, has_undo: bool) -> Option<usize> {
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return None;
        };
        let Ok(sub_tmpl) = (unsafe { CreatePopupMenu() }) else {
            unsafe {
                let _ = DestroyMenu(menu);
            }
            return None;
        };
        let sub_prof = if cfg.profiles.len() > 1 {
            unsafe { CreatePopupMenu().ok() }
        } else {
            None
        };

        let lang = i18n::resolve_lang(cfg.ui.language);
        let opt_label = win_util::to_wide_null(&match lang {
            Lang::Zh => format!("立即优化当前输入框 ({})", cfg.trigger.hotkey),
            Lang::En => format!("Optimize Active Input ({})", cfg.trigger.hotkey),
        });
        let undo_label = win_util::to_wide_null(i18n::tr(
            lang,
            "撤回上次替换",
            "Undo Last Replace",
        ));
        let toggle_label = win_util::to_wide_null(i18n::tr(lang, "启用自动感知", "Enable Auto-Sense"));
        let tmpl_label = win_util::to_wide_null(i18n::tr(lang, "切换提示词模板", "Prompt Template"));
        let prof_label = win_util::to_wide_null(i18n::tr(lang, "切换模型配置档", "API Profile"));
        let history_label = win_util::to_wide_null(i18n::tr(lang, "历史记录...", "History..."));
        let lang_label = win_util::to_wide_null(i18n::tr(
            lang,
            "切换界面语言 (English)",
            "Switch Language (简体中文)",
        ));
        let settings_label = win_util::to_wide_null(i18n::tr(lang, "设置...", "Settings..."));
        let update_label = win_util::to_wide_null(i18n::tr(lang, "检查更新...", "Check for Updates..."));
        let open_cfg_label = win_util::to_wide_null(i18n::tr(
            lang,
            "打开配置文件 (config.toml)",
            "Open Config (config.toml)",
        ));
        let (ws_mb, priv_mb) = win_util::current_process_memory_mb();
        let mem_label = win_util::to_wide_null(&match lang {
            Lang::Zh => format!("内存占用: {ws_mb:.1} MB (私有 {priv_mb:.1} MB)"),
            Lang::En => format!("Memory: {ws_mb:.1} MB (Private {priv_mb:.1} MB)"),
        });
        let github_label = win_util::to_wide_null(i18n::tr(
            lang,
            "★ GitHub 项目（喜欢就给个 Star）",
            "★ GitHub Repo (Star if helpful!)",
        ));
        let exit_label = win_util::to_wide_null(i18n::tr(lang, "退出 Wandlet", "Exit Wandlet"));

        unsafe {
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_OPTIMIZE_NOW, PCWSTR(opt_label.as_ptr()));
            let _ = AppendMenuW(
                menu,
                MF_STRING | if has_undo { MF_UNCHECKED } else { MF_GRAYED },
                TRAY_CMD_UNDO_REPLACE,
                PCWSTR(undo_label.as_ptr()),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING | if cfg.trigger.enabled { MF_CHECKED } else { MF_UNCHECKED },
                TRAY_CMD_TOGGLE_ENABLED,
                PCWSTR(toggle_label.as_ptr()),
            );

            for (idx, t) in cfg.templates.iter().enumerate() {
                let disp_name = i18n::display_template_name(lang, &t.id, &t.name);
                let item_w = win_util::to_wide_null(disp_name);
                let flags = MF_STRING
                    | if t.id == cfg.ui.active_template {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    };
                let _ = AppendMenuW(
                    sub_tmpl,
                    flags,
                    TRAY_CMD_TEMPLATE_BASE + idx,
                    PCWSTR(item_w.as_ptr()),
                );
            }
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                sub_tmpl.0 as usize,
                PCWSTR(tmpl_label.as_ptr()),
            );

            if let Some(sub_p) = sub_prof {
                for (idx, p) in cfg.profiles.iter().enumerate() {
                    let item_w = win_util::to_wide_null(&p.name);
                    let flags = MF_STRING
                        | if p.id == cfg.active_profile {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        };
                    let _ = AppendMenuW(
                        sub_p,
                        flags,
                        TRAY_CMD_PROFILE_BASE + idx,
                        PCWSTR(item_w.as_ptr()),
                    );
                }
                let _ = AppendMenuW(
                    menu,
                    MF_POPUP,
                    sub_p.0 as usize,
                    PCWSTR(prof_label.as_ptr()),
                );
            }

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_HISTORY, PCWSTR(history_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_TOGGLE_LANG, PCWSTR(lang_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_SETTINGS, PCWSTR(settings_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_UPDATE_ALIAS(), PCWSTR(update_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_OPEN_CONFIG, PCWSTR(open_cfg_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(mem_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_OPEN_GITHUB, PCWSTR(github_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_EXIT, PCWSTR(exit_label.as_ptr()));
        }

        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
        }

        let cmd = unsafe {
            TrackPopupMenuEx(
                menu,
                TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_BOTTOMALIGN.0,
                pt.x,
                pt.y,
                self.hwnd,
                None,
            )
        };

        unsafe {
            let _ = DestroyMenu(menu);
        }

        if cmd.0 > 0 {
            Some(cmd.0 as usize)
        } else {
            None
        }
    }
}

#[allow(non_snake_case)]
const fn TRAY_CMD_UPDATE_ALIAS() -> usize {
    TRAY_CMD_CHECK_UPDATE
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}
