#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#![allow(unsafe_op_in_unsafe_fn)]

//! Один процесс: иконка в трее + окно на нативном Win32, которое создаётся по требованию
//! и уничтожается при закрытии. Тема окна поддерживает системный режим и ручной выбор.
//!
//! Zapret и tgwsproxy скачиваются из GitHub Releases (latest) — ссылки на версии нигде не зашиты.

use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::env;
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, POINT, RECT,
    SYSTEMTIME, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawFocusRect, DrawTextW, Ellipse, FillRect, FrameRect, GetDC, GetStockObject, Polygon,
    GetDeviceCaps, HBRUSH, HDC, HFONT, InvalidateRect, LineTo, MoveToEx, RedrawWindow, ReleaseDC, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, UpdateWindow,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{GetBestInterface, GetIfEntry, MIB_IFROW};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, SERVICE_STATUS,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenProcess, TerminateProcess};
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, SetWindowTheme};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::Shell::{NOTIFYICONDATAW, ShellExecuteW, Shell_NotifyIconW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, FindWindowW, GetCursorPos, TrackPopupMenu,
    EnumWindows, GetClientRect, GetMessageW, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsDialogMessageW,
    IsWindowVisible, KillTimer, LoadCursorW, LoadIconW, LoadImageW, MSG, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, WNDCLASSEXW,
};

/// Канал проекта (новости и релизы). Личный аккаунт автора для связи по ошибкам: @fan4ez231.
const TELEGRAM_CHANNEL_URL: &str = "https://t.me/tgwszapret";
/// GitHub-репозиторий самой программы в формате "владелец/репозиторий" (для проверки обновлений).
/// Если в значении окажется YOUR_ (заглушка), проверка обновлений программы отключается.
const SELF_REPO: &str = "fan4ez/TgWsZapret";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const CONFIG_FILE_NAME: &str = "tgwszapret_config.json";
/// Папка конфига фиксирована (путь к «общей папке» хранится внутри самого конфига, поэтому от неё не зависит).
const CONFIG_DIR: &str = r"C:\tgwszapret";
const TASK_NAME: &str = "TGWSZapretLauncher";
const APP_MUTEX: &str = r"Local\TGWSZapretLauncherApp";
const GUI_CLASS: &str = "TGWSZapretLauncherWnd";
const SETTINGS_CLASS: &str = "TGWSZapretLauncherSettings";
const CTL_CLASS: &str = "TGWSZapretLauncherCtl";
const USER_AGENT: &str = "tgwszapret-launcher";
const CREATE_NO_WINDOW: u32 = 0x08000000;
/// Адреса для проверки стратегии zapret: (сервис, адрес). Достаточно любого HTTP-ответа — значит, соединение не режется.
/// У SoundCloud проверяется не только страница, но и адреса API и потокового звука: сайт может открываться,
/// а треки при этом не играть.
const PROBES: [(&str, &str); 12] = [
    ("Discord", "https://discord.com"),
    ("Discord", "https://discord.com/api/v10/gateway"),
    ("Discord", "https://cdn.discordapp.com"),
    ("Discord", "https://gateway.discord.gg"),
    ("YouTube", "https://www.youtube.com"),
    ("YouTube", "https://i.ytimg.com"),
    ("SoundCloud", "https://soundcloud.com"),
    ("SoundCloud", "https://api-v2.soundcloud.com"),
    ("SoundCloud", "https://a-v2.sndcdn.com"),
    ("SoundCloud", "https://i1.sndcdn.com"),
    ("SoundCloud", "https://cf-hls-media.sndcdn.com"),
    ("SoundCloud", "https://playback.media-streaming.soundcloud.cloud"),
];
/// Домены Discord и SoundCloud для списков zapret. Поддомены учитываются автоматически,
/// но адреса CDN и потоков перечислены явно, иначе страница может открываться,
/// а приложение или треки работать нестабильно.
const EXTRA_HOSTS: [&str; 33] = [
    "discord.com",
    "discord.gg",
    "discordapp.com",
    "discordcdn.com",
    "cdn.discordapp.com",
    "media.discordapp.net",
    "images-ext-1.discordapp.net",
    "gateway.discord.gg",
    "soundcloud.com",
    "sndcdn.com",
    "soundcloud.cloud",
    "soundcloud.app.goo.gl",
    "api-v2.soundcloud.com",
    "api.soundcloud.com",
    "api-auth.soundcloud.com",
    "secure.soundcloud.com",
    "dwt.soundcloud.com",
    "graph.soundcloud.com",
    "a-v2.sndcdn.com",
    "i1.sndcdn.com",
    "wave.sndcdn.com",
    "cf-media.sndcdn.com",
    "cf-hls-media.sndcdn.com",
    "cf-hls-opus-media.sndcdn.com",
    "assets.web.soundcloud.cloud",
    "playback.media-streaming.soundcloud.cloud",
    "license.media-streaming.soundcloud.cloud",
    "d15wdfb2rw9n2y.cloudfront.net",
    "d1hcxlifzhxzha.cloudfront.net",
    "d1ws1c3tu8ejje.cloudfront.net",
    "d2gff659so2qub.cloudfront.net",
    "d36lkcxq7qra7v.cloudfront.net",
    "dezyktpp25vy8.cloudfront.net",
];
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);

// ───────────────────────── модули ─────────────────────────

mod base;
mod net;
mod roblox;
mod ui;

use base::*;
use net::*;
use ui::*;

// ───────────────────────── запуск приложения ─────────────────────────

fn run_app(autostart_launch: bool, after_update: bool) {
    init_dpi();

    let mut got_instance = acquire_single_instance(APP_MUTEX);
    if !got_instance && after_update {
        // Перезапуск после обновления: ждём, пока завершится прежний процесс
        for _ in 0..50 {
            thread::sleep(Duration::from_millis(300));
            if acquire_single_instance(APP_MUTEX) {
                got_instance = true;
                break;
            }
        }
    }
    if !got_instance {
        // Уже работает в трее. При ручном запуске просто открываем его окно.
        if !autostart_launch && !signal_existing_instance() {
            let title = format!("TgWsZapret {APP_VERSION}");
            let text = "Уже запущен другой экземпляр TgWsZapret.\r\nЗакройте его через «Выход» в трее и снова запустите новый EXE.\r\n\r\nAnother TgWsZapret instance is running. Exit it from the tray, then launch the new EXE.";
            unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(&title).as_ptr(), 0x40); }
        }
        return;
    }
    migrate_legacy_config();

    unsafe {
        let ctl = create_controller_window();
        MAIN_HWND.store(ctl as isize, Ordering::Relaxed);
    }

    let (log_dir, hide_console) = {
        let g = gui();
        (g.cfg.default_dir.clone(), g.cfg.hide_console)
    };
    HIDE_CONSOLE.store(hide_console, Ordering::Relaxed);
    set_log_dir(&log_dir);
    prune_old_logs();
    let exe_path = env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    log(&format!("TgWsZapret {APP_VERSION} | PID {} | {} | {}",
        std::process::id(), exe_path, if autostart_launch { "Windows logon" } else { "Manual launch" }));

    if after_update {
        // Удаляем прежнюю версию, переименованную при обновлении
        thread::spawn(|| {
            if let Ok(exe) = env::current_exe() {
                let old = PathBuf::from(format!("{}.old", exe.display()));
                for _ in 0..20 {
                    if !old.exists() || fs::remove_file(&old).is_ok() {
                        break;
                    }
                    thread::sleep(Duration::from_secs(1));
                }
            }
        });

        // Компоненты, которые работали до обновления, снова ставим под наблюдение автоперезапуска
        let cfg = gui().cfg.clone();
        if cfg.use_zapret && component_running(Component::Zapret, "") {
            WANT_ZAPRET.store(true, Ordering::Relaxed);
            roblox::start_dns_fallback();
        }
        if cfg.use_tgws && component_running(Component::Tgws, &file_name_of(&cfg.tgws_file_path)) {
            WANT_TGWS.store(true, Ordering::Relaxed);
        }

        let msg = format!("Программа обновлена до версии {APP_VERSION}.");
        let exe_path = env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        report(format!("{msg} Файл: {exe_path}"));
        notify("Обновление программы", &msg);
    }

    // Меню по правому клику использует текущую тему приложения.
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| match event {
        TrayIconEvent::DoubleClick { .. } => post_to_main(WM_APP_OPEN),
        TrayIconEvent::Click {
            button: MouseButton::Right,
            button_state: MouseButtonState::Up,
            ..
        } => post_to_main(WM_APP_TRAYMENU),
        _ => {}
    }));

    if let Ok(tray) = TrayIconBuilder::new()
        .with_tooltip(format!("TgWsZapret {APP_VERSION}"))
        .with_icon(tray_icon())
        .build()
    {
        TRAY.with(|t| *t.borrow_mut() = Some(tray));
    }
    // Иконка в трее меняется в зависимости от состояния (проверка раз в 3 секунды)
    unsafe {
        update_tray_state();
        let hotkeys = gui().cfg.hotkeys;
        if hotkeys { configure_hotkeys(true); }
        SetTimer(MAIN_HWND.load(Ordering::Relaxed) as HWND, TIMER_TRAY, 3000, None);
    }

    // Ручной запуск — сразу показываем окно. Автозапуск — тихо в трей (если в настройках не включено «Открывать окно при автозапуске»).
    let show_on_autostart = gui().cfg.autostart_show_window;
    if !autostart_launch || show_on_autostart {
        unsafe { open_gui_window() };
    }

    if autostart_launch && !after_update {
        thread::spawn(|| start_with_options(true));
    }
    // Галочка автозапуска должна отражать реальное состояние задачи; заодно обновляем путь в задаче
    thread::spawn(move || {
        let real = autostart_task_exists();
        let changed = {
            let mut g = gui();
            if g.cfg.autostart != real {
                g.cfg.autostart = real;
                true
            } else {
                false
            }
        };
        if changed {
            persist_gui();
        }
        if real && !autostart_launch && !autostart_task_points_here() {
            let _ = set_autostart(true);
        }
        post_refresh();
    });

    // Фоновое автообновление: через 25 с после старта, затем раз в 6 часов
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(25));
        loop {
            run_updates(
                &[Component::Zapret, Component::Tgws],
                UpdateMode {
                    install_unmanaged: false,
                    respect_flags: true,
                    verbose: false,
                },
            );
            thread::sleep(UPDATE_CHECK_INTERVAL);
        }
    });

    thread::spawn(watchdog_loop);
    thread::spawn(vpn_monitor_loop);
    thread::spawn(site_watch_loop);

    // Проверка обновления самой программы: через 45 с после старта, затем раз в 12 часов
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(45));
        loop {
            run_self_update_check(false);
            thread::sleep(Duration::from_secs(12 * 3600));
        }
    });

    run_message_loop();
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--about" || a == "--version") {
        let path = env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        let info = format!("TgWsZapret {APP_VERSION}\r\n\r\nEXE: {path}");
        unsafe { MessageBoxW(null_mut(), wide(&info).as_ptr(), wide("TgWsZapret").as_ptr(), 0x40); }
        return;
    }
    let autostart_launch = args.iter().any(|a| a == "--autostart");
    let after_update = args.iter().any(|a| a == "--after-update");
    run_app(autostart_launch, after_update);
}
