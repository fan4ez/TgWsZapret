#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#![allow(unsafe_op_in_unsafe_fn)]

//! Один процесс: иконка в трее + окно на нативном Win32, которое создаётся по требованию
//! и уничтожается при закрытии. Тема окна (светлая/тёмная) берётся из настроек Windows.
//!
//! Zapret и tgwsproxy скачиваются из GitHub Releases (latest) — ссылки на версии нигде не зашиты.

use serde::{Deserialize, Serialize};
use std::cell::Cell;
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
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, RECT, SYSTEMTIME,
    WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawFocusRect, DrawTextW, FillRect, FrameRect, GetDC,
    GetDeviceCaps, HBRUSH, HDC, HFONT, InvalidateRect, LineTo, MoveToEx, ReleaseDC, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, UpdateWindow,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, SERVICE_STATUS,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenProcess, TerminateProcess};
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, SetWindowTheme};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::{NOTIFYICONDATAW, ShellExecuteW, Shell_NotifyIconW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW,
    EnumWindows, GetClientRect, GetMessageW, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsDialogMessageW,
    IsWindowVisible, LoadCursorW, LoadIconW, LoadImageW, MSG, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW, SetCursor,
    SetForegroundWindow, SetWindowTextW, ShowWindow, TranslateMessage, WNDCLASSEXW,
};

const TELEGRAM_CHANNEL_URL: &str = "https://t.me/fan4ez231";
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
const PROBES: [(&str, &str); 10] = [
    ("Discord", "https://discord.com"),
    ("Discord", "https://cdn.discordapp.com"),
    ("YouTube", "https://www.youtube.com"),
    ("YouTube", "https://i.ytimg.com"),
    ("SoundCloud", "https://soundcloud.com"),
    ("SoundCloud", "https://api-v2.soundcloud.com"),
    ("SoundCloud", "https://a-v2.sndcdn.com"),
    ("SoundCloud", "https://i1.sndcdn.com"),
    ("SoundCloud", "https://cf-hls-media.sndcdn.com"),
    ("SoundCloud", "https://playback.media-streaming.soundcloud.cloud"),
];
/// Домены SoundCloud для списков zapret (по гайдам Flowseal #7449 и #10621). Поддомены учитываются автоматически,
/// но адреса, с которых идёт сам звук (потоковые CDN и cloudfront), перечислены явно: без них страница
/// открывается, а треки не играют.
const EXTRA_HOSTS: [&str; 25] = [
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

// ───────────────────────── утилиты ─────────────────────────

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hide_console_window(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

fn exe_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// true — мы первые; false — такой экземпляр уже запущен. Handle живёт до конца процесса.
fn acquire_single_instance(name: &str) -> bool {
    let w = wide(name);
    unsafe {
        let handle = CreateMutexW(null(), 0, w.as_ptr());
        if handle.is_null() {
            return true;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            return false;
        }
        true
    }
}

fn norm_path(s: &str) -> String {
    s.to_lowercase().replace('/', "\\")
}

fn path_under(path: &str, dir: &Path) -> bool {
    let d = norm_path(&dir.display().to_string());
    let prefix = format!("{}\\", d.trim_end_matches('\\'));
    norm_path(path).starts_with(&prefix)
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}

// ───────────────────────── журнал и уведомления ─────────────────────────

static LOG_DIR: Mutex<String> = Mutex::new(String::new());
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn set_log_dir(dir: &str) {
    *LOG_DIR.lock().unwrap_or_else(|e| e.into_inner()) = dir.to_string();
}

/// (год, месяц, день, час, минута, секунда) по местному времени
fn local_time_parts() -> (u16, u16, u16, u16, u16, u16) {
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        (st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond)
    }
}

/// Пишет строку в `<общая папка>\logs\tgwszapret-ГГГГ-ММ-ДД.log` в формате `[ГГГГ-ММ-ДД ЧЧ:ММ:СС] текст`.
/// Нельзя вызывать, пока удерживается блокировка `gui()`.
fn log(msg: &str) {
    let dir = LOG_DIR.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if dir.is_empty() {
        return;
    }
    let logs = Path::new(&dir).join("logs");
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if fs::create_dir_all(&logs).is_err() {
        return;
    }
    let (y, mo, d, h, mi, sec) = local_time_parts();
    let file = logs.join(format!("tgwszapret-{y:04}-{mo:02}-{d:02}.log"));
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(file) {
        let line = msg.replace(['\r', '\n'], " ");
        let _ = writeln!(f, "[{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{sec:02}] {line}");
    }
}

/// Удаляет логи старше 30 дней.
fn prune_old_logs() {
    let dir = LOG_DIR.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if dir.is_empty() {
        return;
    }
    let Ok(entries) = fs::read_dir(Path::new(&dir).join("logs")) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_log = path.extension().and_then(|e| e.to_str()) == Some("log");
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|age| age > Duration::from_secs(30 * 24 * 3600))
            .unwrap_or(false);
        if is_log && old {
            let _ = fs::remove_file(path);
        }
    }
}

/// Записывает событие в журнал и показывает его в строке статуса окна.
fn report(msg: impl Into<String>) {
    let m = msg.into();
    log(&m);
    set_status(m);
}

static NOTIFY_ID: AtomicU32 = AtomicU32::new(0x7000);

fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().collect();
    let n = w.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&w[..n]);
    dst[n] = 0;
}

/// Всплывающее уведомление Windows: на 10 секунд в трее появляется значок программы с сообщением.
fn notify(title: &str, msg: &str) {
    if !gui().cfg.notifications {
        return;
    }
    let hwnd = MAIN_HWND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    let t = title.to_string();
    let m = msg.to_string();
    let id = NOTIFY_ID.fetch_add(1, Ordering::Relaxed);
    thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(null());
        let mut icon = LoadIconW(hinst, 1usize as *const u16);
        if icon.is_null() {
            icon = LoadIconW(null_mut(), 32512usize as *const u16); // IDI_APPLICATION
        }

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd as HWND;
        nid.uID = id;
        nid.uFlags = 0x2 | 0x4 | 0x10; // NIF_ICON | NIF_TIP | NIF_INFO
        nid.hIcon = icon;
        copy_wide(&mut nid.szTip, "TGWS + Zapret Launcher");
        copy_wide(&mut nid.szInfoTitle, &t);
        copy_wide(&mut nid.szInfo, &m);
        nid.dwInfoFlags = 0x1; // NIIF_INFO

        if Shell_NotifyIconW(0, &nid) != 0 {
            // NIM_ADD
            thread::sleep(Duration::from_secs(10));
            Shell_NotifyIconW(2, &nid); // NIM_DELETE
        }
    });
}

// ───────────────────────── автозапуск ─────────────────────────

fn run_schtasks(args: &[&str]) -> io::Result<std::process::Output> {
    let mut cmd = Command::new("schtasks");
    cmd.args(args);
    hide_console_window(&mut cmd);
    cmd.output()
}

fn autostart_task_exists() -> bool {
    run_schtasks(&["/Query", "/TN", TASK_NAME])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn build_task_xml(exe: &str, dir: &str, user: &str) -> String {
    let command = xml_escape(&format!("\"{exe}\""));
    let dir = xml_escape(dir);
    let user = xml_escape(user);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>TGWS + Zapret Launcher autostart</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
      <Delay>PT10S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Enabled>true</Enabled>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>--autostart</Arguments>
      <WorkingDirectory>{dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#
    )
}

fn set_autostart(enabled: bool) -> Result<(), String> {
    if !enabled {
        let _ = run_schtasks(&["/Delete", "/TN", TASK_NAME, "/F"]);
        return Ok(());
    }

    let exe_path = env::current_exe().map_err(|e| format!("путь exe: {e}"))?;
    let exe_str = exe_path.display().to_string();
    let dir_str = exe_dir().display().to_string();

    let username = env::var("USERNAME").unwrap_or_default();
    let domain = env::var("USERDOMAIN").unwrap_or_default();
    let user = if domain.is_empty() {
        username
    } else {
        format!("{domain}\\{username}")
    };

    let xml = build_task_xml(&exe_str, &dir_str, &user);

    let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }

    let xml_path = env::temp_dir().join("tgwszapret_task.xml");
    fs::write(&xml_path, &bytes).map_err(|e| format!("временный xml: {e}"))?;

    let xml_path_str = xml_path.display().to_string();
    let result = run_schtasks(&["/Create", "/TN", TASK_NAME, "/XML", &xml_path_str, "/F"]);
    let _ = fs::remove_file(&xml_path);

    match result {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            Err(format!("ошибка автозапуска: {}", err.trim()))
        }
        Err(e) => Err(format!("schtasks: {e}")),
    }
}

// ───────────────────────── процессы ─────────────────────────

/// Завершает все процессы с указанным именем exe (без запуска taskkill). true — если хоть один завершён.
fn kill_process_by_name(exe_name: &str) -> bool {
    if exe_name.trim().is_empty() {
        return false;
    }
    let target = exe_name.to_lowercase();
    let mut killed = false;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
                if name == target {
                    let h = OpenProcess(0x0001, 0, entry.th32ProcessID); // PROCESS_TERMINATE
                    if !h.is_null() {
                        if TerminateProcess(h, 1) != 0 {
                            killed = true;
                        }
                        CloseHandle(h);
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    killed
}

fn is_process_running(exe_name: &str) -> bool {
    if exe_name.trim().is_empty() {
        return false;
    }
    let target = exe_name.to_lowercase();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
                if name == target {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
}

/// Останавливает службу (драйвер WinDivert) через API служб Windows, без запуска sc.exe.
fn stop_windivert_service(service_name: &str) {
    unsafe {
        let scm = OpenSCManagerW(null(), null(), 0x0001); // SC_MANAGER_CONNECT
        if scm.is_null() {
            return;
        }
        let svc = OpenServiceW(scm, wide(service_name).as_ptr(), 0x0020); // SERVICE_STOP
        if !svc.is_null() {
            let mut status: SERVICE_STATUS = std::mem::zeroed();
            ControlService(svc, 1, &mut status); // SERVICE_CONTROL_STOP
            CloseServiceHandle(svc);
        }
        CloseServiceHandle(scm);
    }
}

// ───────────────────────── конфиг ─────────────────────────

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone)]
struct SavedConfig {
    default_dir: String,
    zapret_bat_path: String,
    tgws_file_path: String,
    use_zapret: bool,
    use_tgws: bool,
    #[serde(default)]
    autostart: bool,
    #[serde(default = "default_true")]
    auto_update: bool,
    #[serde(default)]
    zapret_version: String,
    #[serde(default)]
    tgws_version: String,
    #[serde(default = "default_true")]
    auto_restart: bool,
    #[serde(default = "default_true")]
    notifications: bool,
    #[serde(default = "default_true")]
    check_app_updates: bool,
    #[serde(default)]
    skipped_app_version: String,
    #[serde(default = "default_true")]
    hide_console: bool,
    #[serde(default)]
    autostart_show_window: bool,
}

impl Default for SavedConfig {
    fn default() -> Self {
        Self {
            default_dir: r"C:\tgwszapret".to_string(),
            zapret_bat_path: String::new(),
            tgws_file_path: String::new(),
            use_zapret: true,
            use_tgws: true,
            autostart: false,
            auto_update: true,
            zapret_version: String::new(),
            tgws_version: String::new(),
            auto_restart: true,
            notifications: true,
            check_app_updates: true,
            skipped_app_version: String::new(),
            hide_console: true,
            autostart_show_window: false,
        }
    }
}

fn config_path() -> PathBuf {
    Path::new(CONFIG_DIR).join(CONFIG_FILE_NAME)
}

fn read_config(path: &Path) -> Option<SavedConfig> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<SavedConfig>(&text).ok())
}

fn load_config() -> SavedConfig {
    read_config(&config_path()).unwrap_or_default()
}

fn save_config(cfg: &SavedConfig) {
    let Ok(json) = serde_json::to_string_pretty(cfg) else {
        return;
    };
    let path = config_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    // Сначала во временный файл, затем переименование — чтобы сбой не оставил наполовину записанный конфиг
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, &json).is_ok() && fs::rename(&tmp, &path).is_err() {
        let _ = fs::write(&path, &json);
        let _ = fs::remove_file(&tmp);
    }
}

/// Переносит конфиг, лежавший рядом с exe (старые версии), в C:\tgwszapret и удаляет старый файл.
fn migrate_legacy_config() {
    let new_path = config_path();
    let old = exe_dir().join(CONFIG_FILE_NAME);
    if norm_path(&old.display().to_string()) == norm_path(&new_path.display().to_string()) || !old.is_file() {
        return;
    }
    if !new_path.exists() {
        if let Some(cfg) = read_config(&old) {
            save_config(&cfg);
        }
    }
    if new_path.exists() {
        let _ = fs::remove_file(&old);
    }
}

fn tray_icon() -> Icon {
    let size = unsafe { GetSystemMetrics(49) }.max(16) as u32; // SM_CXSMICON
    Icon::from_resource(1, Some((size, size))).unwrap_or_else(|_| build_tray_icon_image())
}

fn build_tray_icon_image() -> Icon {
    let width = 16u32;
    let height = 16u32;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);

    for top_y in 0..height {
        for x in 0..width {
            let is_border = x == 0 || top_y == 0 || x == width - 1 || top_y == height - 1;
            let vert_bar = (4..=5).contains(&x) && (3..=12).contains(&top_y);
            let top_bar = (4..=11).contains(&x) && (3..=4).contains(&top_y);
            let mid_bar = (4..=10).contains(&x) && (7..=8).contains(&top_y);
            let bot_bar = (4..=11).contains(&x) && (11..=12).contains(&top_y);

            let is_black = vert_bar || top_bar || mid_bar || bot_bar;
            if is_black {
                rgba.extend_from_slice(&[10, 10, 10, 255]);
            } else if is_border {
                rgba.extend_from_slice(&[210, 210, 210, 255]);
            } else {
                rgba.extend_from_slice(&[255, 255, 255, 255]);
            }
        }
    }

    Icon::from_rgba(rgba, width, height).expect("failed to create tray icon")
}

// ───────────────────────── компоненты: запуск / остановка ─────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Component {
    Zapret,
    Tgws,
}

impl Component {
    fn label(self) -> &'static str {
        match self {
            Component::Zapret => "zapret",
            Component::Tgws => "tgwsproxy",
        }
    }
    fn dir_name(self) -> &'static str {
        self.label()
    }
    fn repo(self) -> &'static str {
        match self {
            Component::Zapret => "Flowseal/zapret-discord-youtube",
            Component::Tgws => "Flowseal/tg-ws-proxy",
        }
    }
}

fn work_dir_for(default_dir: &str, target_path: &str) -> PathBuf {
    Path::new(target_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default_dir))
}

/// Скрывать консольное окно zapret (настройка «Скрывать окно консоли zapret»).
static HIDE_CONSOLE: AtomicBool = AtomicBool::new(true);

unsafe extern "system" fn hide_zapret_window_proc(hwnd: HWND, _lparam: LPARAM) -> i32 {
    let mut buf = [0u16; 128];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n > 0 && IsWindowVisible(hwnd) != 0 {
        let title = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
        // Батники zapret открывают winws.exe в окне с заголовком «zapret: <имя стратегии>»
        if title.starts_with("zapret:") {
            ShowWindow(hwnd, 0); // SW_HIDE
        }
    }
    1
}

/// Несколько секунд после запуска прячет окно консоли zapret (оно появляется не сразу).
fn spawn_console_hider() {
    thread::spawn(|| {
        for _ in 0..40 {
            unsafe {
                EnumWindows(Some(hide_zapret_window_proc), 0);
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}

fn launch_component(comp: Component, default_dir: &str, path: &str) -> Result<(), String> {
    let work_dir = work_dir_for(default_dir, path);
    match comp {
        Component::Zapret => {
            // raw_arg + двойные кавычки: иначе cmd ломается на путях вида "general (ALT).bat"
            let mut cmd = Command::new("cmd");
            cmd.raw_arg(format!("/D /C \"\"{path}\"\"")).current_dir(work_dir);
            hide_console_window(&mut cmd);
            let result = cmd.spawn().map(|_| ()).map_err(|e| e.to_string());
            if result.is_ok() && HIDE_CONSOLE.load(Ordering::Relaxed) {
                spawn_console_hider();
            }
            result
        }
        Component::Tgws => {
            let mut cmd = Command::new(path);
            cmd.current_dir(work_dir);
            hide_console_window(&mut cmd);
            cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
        }
    }
}

fn component_running(comp: Component, tgws_name: &str) -> bool {
    match comp {
        Component::Zapret => is_process_running("winws.exe") || is_process_running("winws64.exe"),
        Component::Tgws => is_process_running(tgws_name),
    }
}

fn stop_component(comp: Component, tgws_name: &str) -> bool {
    match comp {
        Component::Zapret => {
            let a = kill_process_by_name("winws.exe");
            let b = kill_process_by_name("winws64.exe");
            stop_windivert_service("windivert");
            stop_windivert_service("windivert14");
            a || b
        }
        Component::Tgws => {
            let a = kill_process_by_name(tgws_name);
            let b = kill_process_by_name("TgWsProxy_windows.exe");
            a || b
        }
    }
}

struct StartOutcome {
    message: String,
    zapret_ok: bool,
    tgws_ok: bool,
}

fn start_failed(message: impl Into<String>) -> StartOutcome {
    StartOutcome {
        message: message.into(),
        zapret_ok: false,
        tgws_ok: false,
    }
}

fn start_selected(cfg: &SavedConfig) -> StartOutcome {
    if !cfg.use_zapret && !cfg.use_tgws {
        return start_failed("Ничего не выбрано: отметь Zapret и/или tgwsproxy.");
    }

    if cfg.use_zapret {
        if cfg.zapret_bat_path.trim().is_empty() {
            return start_failed("Укажи путь к .bat файлу zapret (или нажми «Скачать / обновить zapret»).");
        }
        if !Path::new(&cfg.zapret_bat_path).is_file() {
            return start_failed(format!("Не найден батник zapret: {}", cfg.zapret_bat_path));
        }
    }

    if cfg.use_tgws {
        if cfg.tgws_file_path.trim().is_empty() {
            return start_failed("Укажи путь к файлу tgwsproxy (или нажми «Скачать / обновить tgwsproxy»).");
        }
        if !Path::new(&cfg.tgws_file_path).is_file() {
            return start_failed(format!("Не найден файл tgwsproxy: {}", cfg.tgws_file_path));
        }
    }

    let mut started: Vec<&str> = Vec::new();
    let mut already: Vec<&str> = Vec::new();
    let mut zapret_ok = false;
    let mut tgws_ok = false;

    if cfg.use_zapret {
        if component_running(Component::Zapret, "") {
            already.push("zapret");
            zapret_ok = true;
        } else if let Err(e) = launch_component(Component::Zapret, &cfg.default_dir, &cfg.zapret_bat_path) {
            return start_failed(format!("Ошибка запуска zapret: {e}"));
        } else {
            started.push("zapret");
            zapret_ok = true;
        }
    }

    if cfg.use_tgws {
        let name = file_name_of(&cfg.tgws_file_path);
        if component_running(Component::Tgws, &name) {
            already.push("tgwsproxy");
            tgws_ok = true;
        } else if let Err(e) = launch_component(Component::Tgws, &cfg.default_dir, &cfg.tgws_file_path) {
            return StartOutcome {
                message: format!("Ошибка запуска tgwsproxy: {e}"),
                zapret_ok,
                tgws_ok: false,
            };
        } else {
            started.push("tgwsproxy");
            tgws_ok = true;
        }
    }

    let message = match (started.is_empty(), already.is_empty()) {
        (false, true) => format!("Запущено: {}", started.join(" + ")),
        (false, false) => format!("Запущено: {}. Уже работало: {}", started.join(" + "), already.join(" + ")),
        (true, false) => format!("Уже запущено: {}", already.join(" + ")),
        (true, true) => "Нечего запускать.".to_string(),
    };

    StartOutcome {
        message,
        zapret_ok,
        tgws_ok,
    }
}

fn stop_all(cfg: &SavedConfig) -> String {
    let name = file_name_of(&cfg.tgws_file_path);
    stop_component(Component::Tgws, &name);
    let killed = stop_component(Component::Zapret, "");
    if killed {
        "Остановка выполнена (zapret и tgwsproxy остановлены).".to_string()
    } else {
        "Остановка выполнена.".to_string()
    }
}

// ───────────────────────── обновления с GitHub ─────────────────────────

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

struct LatestRelease {
    tag: String,
    asset_name: String,
    url: String,
}

struct UpdateResult {
    changed: bool,
    path: String,
    version: String,
    message: String,
}

/// `overall` — жёсткий предел на весь запрос (включая скачивание тела), чтобы ничего не висело вечно.
fn http_agent(overall: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .timeout(overall)
        .build()
}

fn pick_asset(comp: Component, assets: &[GhAsset]) -> Option<&GhAsset> {
    match comp {
        Component::Zapret => assets.iter().find(|a| a.name.to_lowercase().ends_with(".zip")),
        Component::Tgws => {
            let exes: Vec<&GhAsset> = assets
                .iter()
                .filter(|a| a.name.to_lowercase().ends_with(".exe"))
                .collect();
            exes.iter()
                .copied()
                .find(|a| a.name.eq_ignore_ascii_case("TgWsProxy_windows.exe"))
                .or_else(|| {
                    exes.iter().copied().find(|a| {
                        let n = a.name.to_lowercase();
                        n.contains("windows") && !n.contains('7')
                    })
                })
                .or_else(|| exes.first().copied())
        }
    }
}

fn fetch_latest_release(comp: Component) -> Result<LatestRelease, String> {
    let api = format!("https://api.github.com/repos/{}/releases/latest", comp.repo());
    let text = http_agent(Duration::from_secs(30))
        .get(&api)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("GitHub API: {e}"))?
        .into_string()
        .map_err(|e| format!("ответ GitHub: {e}"))?;

    let rel: GhRelease =
        serde_json::from_str(&text).map_err(|e| format!("разбор ответа GitHub: {e}"))?;

    let asset = pick_asset(comp, &rel.assets)
        .ok_or_else(|| format!("в релизе {} нет подходящего файла", rel.tag_name))?;

    Ok(LatestRelease {
        tag: rel.tag_name.clone(),
        asset_name: asset.name.clone(),
        url: asset.browser_download_url.clone(),
    })
}

fn norm_version(v: &str) -> String {
    v.trim().trim_start_matches(|c| c == 'v' || c == 'V').to_string()
}

fn same_version(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && norm_version(a) == norm_version(b)
}

/// Качает на диск потоком и сообщает прогресс (МБ), чтобы в окне было видно, что происходит.
fn download_to_file(url: &str, dest: &Path, label: &str, progress: &dyn Fn(String)) -> Result<(), String> {
    progress(format!("Скачиваю {label}..."));

    let resp = http_agent(Duration::from_secs(1800))
        .get(url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("сеть: {e}"))?;

    let total: u64 = resp
        .header("Content-Length")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);

    let mut reader = resp.into_reader();
    let mut file = File::create(dest).map_err(|e| format!("временный файл: {e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut done: u64 = 0;
    let mut last_report: Option<Instant> = None;

    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("загрузка прервана: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("запись: {e}"))?;
        done += n as u64;

        let due = last_report
            .map(|t| t.elapsed() > Duration::from_millis(300))
            .unwrap_or(true);
        if due {
            last_report = Some(Instant::now());
            let done_mb = done as f64 / 1_048_576.0;
            if total > 0 {
                progress(format!(
                    "Скачиваю {label}: {done_mb:.1} / {:.1} МБ",
                    total as f64 / 1_048_576.0
                ));
            } else {
                progress(format!("Скачиваю {label}: {done_mb:.1} МБ"));
            }
        }
    }
    Ok(())
}

/// Распаковка zip. Общая корневая папка архива срезается, чтобы структура не менялась между версиями.
/// Существующие пользовательские списки (*-user.txt) не перезаписываются.
fn extract_zip(zip_path: &Path, out_dir: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| format!("открытие архива: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(io::BufReader::new(file)).map_err(|e| format!("архив ZIP: {e}"))?;

    let mut names: Vec<(PathBuf, bool)> = Vec::new();
    for i in 0..archive.len() {
        let f = archive.by_index(i).map_err(|e| format!("элемент ZIP: {e}"))?;
        if let Some(n) = f.enclosed_name() {
            names.push((n.to_path_buf(), f.is_dir()));
        }
    }

    let root = names
        .first()
        .and_then(|(n, _)| n.components().next())
        .map(|c| c.as_os_str().to_os_string());
    let strip = match &root {
        Some(r) => names.iter().all(|(n, is_dir)| {
            n.components()
                .next()
                .map(|c| c.as_os_str() == r.as_os_str())
                .unwrap_or(false)
                && (n.components().count() >= 2 || *is_dir)
        }),
        None => false,
    };

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("элемент ZIP: {e}"))?;
        let Some(name) = file.enclosed_name().map(|n| n.to_path_buf()) else {
            continue;
        };
        let rel: PathBuf = if strip {
            name.components().skip(1).collect()
        } else {
            name
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = out_dir.join(&rel);

        if file.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| format!("папка: {e}"))?;
            continue;
        }

        let lower_name = rel
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        if lower_name.ends_with("-user.txt") && out_path.exists() {
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("родительская папка: {e}"))?;
        }
        let mut outfile = File::create(&out_path).map_err(|e| format!("создание {}: {e}", rel.display()))?;
        io::copy(&mut file, &mut outfile).map_err(|e| format!("запись {}: {e}", rel.display()))?;
    }
    Ok(())
}

fn replace_file(src: &Path, dest: &Path) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..6 {
        let _ = fs::remove_file(dest);
        match fs::rename(src, dest) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = e.to_string();
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
    Err(format!("замена файла: {last}"))
}

fn collect_files_with_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if path
                .extension()
                .and_then(|s| s.to_str())
                .map(|e| e.eq_ignore_ascii_case(ext))
                .unwrap_or(false)
            {
                out.push(path);
            }
        } else if path.is_dir() {
            collect_files_with_ext(&path, ext, out);
        }
    }
}

fn lower_file_name(p: &Path) -> String {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase()
}

/// Оставляет текущий .bat, если он на месте, иначе ищет general.bat (потом любой не service*.bat).
fn pick_zapret_bat(managed: &Path, current: &str) -> Result<String, String> {
    if !current.trim().is_empty() && Path::new(current).is_file() && path_under(current, managed) {
        return Ok(current.to_string());
    }
    let mut all: Vec<PathBuf> = Vec::new();
    collect_files_with_ext(managed, "bat", &mut all);
    all.sort();

    let best = all
        .iter()
        .find(|p| lower_file_name(p) == "general.bat")
        .or_else(|| all.iter().find(|p| !lower_file_name(p).starts_with("service")))
        .or_else(|| all.first());

    best.map(|p| p.display().to_string())
        .ok_or_else(|| format!("в {} не найден .bat — выбери файл вручную", managed.display()))
}

/// Проверяет последний релиз и при необходимости ставит его.
/// `install_unmanaged = true` — ставим в общую папку, даже если путь был задан вручную (нажата кнопка).
/// `false` — трогаем только установку, лежащую в общей папке.
fn update_component(
    comp: Component,
    cfg: &SavedConfig,
    install_unmanaged: bool,
    progress: &dyn Fn(String),
) -> Result<UpdateResult, String> {
    let (cur_path, cur_ver) = match comp {
        Component::Zapret => (cfg.zapret_bat_path.clone(), cfg.zapret_version.clone()),
        Component::Tgws => (cfg.tgws_file_path.clone(), cfg.tgws_version.clone()),
    };
    let managed = Path::new(&cfg.default_dir).join(comp.dir_name());
    let cur_exists = !cur_path.trim().is_empty() && Path::new(&cur_path).is_file();
    let cur_managed = cur_exists && path_under(&cur_path, &managed);

    let unchanged = |message: String| UpdateResult {
        changed: false,
        path: cur_path.clone(),
        version: cur_ver.clone(),
        message,
    };

    if !install_unmanaged && !cur_managed {
        return Ok(unchanged(format!("{}: автообновление пропущено", comp.label())));
    }

    let latest = fetch_latest_release(comp)?;

    if cur_managed && same_version(&cur_ver, &latest.tag) {
        return Ok(unchanged(format!(
            "{}: уже последняя версия ({})",
            comp.label(),
            latest.tag
        )));
    }

    fs::create_dir_all(&managed).map_err(|e| format!("создание папки {}: {e}", managed.display()))?;
    let tmp = managed.join(".download.tmp");
    let label = format!("{} {}", comp.label(), latest.tag);
    if let Err(e) = download_to_file(&latest.url, &tmp, &label, progress) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    let old_tgws_name = file_name_of(&cur_path);
    let stop_name = if old_tgws_name.is_empty() {
        latest.asset_name.clone()
    } else {
        old_tgws_name
    };

    progress(format!("Устанавливаю {label}..."));
    let was_running = component_running(comp, &stop_name);
    if was_running {
        stop_component(comp, &stop_name);
        thread::sleep(Duration::from_millis(1500));
    }

    let install_res: Result<String, String> = match comp {
        Component::Zapret => extract_zip(&tmp, &managed).and_then(|_| pick_zapret_bat(&managed, &cur_path)),
        Component::Tgws => {
            let dest = managed.join(&latest.asset_name);
            replace_file(&tmp, &dest).map(|_| dest.display().to_string())
        }
    };
    let _ = fs::remove_file(&tmp);

    let final_path = match &install_res {
        Ok(p) => p.clone(),
        Err(_) => cur_path.clone(),
    };
    if was_running && Path::new(&final_path).is_file() {
        let _ = launch_component(comp, &cfg.default_dir, &final_path);
    }

    let new_path = install_res?;

    // Если у tgwsproxy поменялось имя файла — убираем старый exe из общей папки
    if comp == Component::Tgws && cur_managed && norm_path(&cur_path) != norm_path(&new_path) {
        let _ = fs::remove_file(&cur_path);
    }

    let message = if cur_ver.trim().is_empty() {
        format!("{} установлен: {}", comp.label(), latest.tag)
    } else {
        format!("{} обновлён: {} → {}", comp.label(), cur_ver, latest.tag)
    };

    Ok(UpdateResult {
        changed: true,
        path: new_path,
        version: latest.tag,
        message,
    })
}

fn apply_result(cfg: &mut SavedConfig, comp: Component, r: &UpdateResult) {
    match comp {
        Component::Zapret => {
            cfg.zapret_bat_path = r.path.clone();
            cfg.zapret_version = r.version.clone();
        }
        Component::Tgws => {
            cfg.tgws_file_path = r.path.clone();
            cfg.tgws_version = r.version.clone();
        }
    }
}

// ───────────────────────── общее состояние приложения ─────────────────────────

struct AppState {
    cfg: SavedConfig,
    status: String,
    busy: bool,
}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

fn gui() -> MutexGuard<'static, AppState> {
    STATE
        .get_or_init(|| {
            Mutex::new(AppState {
                cfg: load_config(),
                status: "Готов к запуску.".to_string(),
                busy: false,
            })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn persist_gui() {
    let cfg = gui().cfg.clone();
    set_log_dir(&cfg.default_dir);
    HIDE_CONSOLE.store(cfg.hide_console, Ordering::Relaxed);
    save_config(&cfg);
}

fn set_status(msg: impl Into<String>) {
    gui().status = msg.into();
}

// Сообщения скрытого окна-контроллера (живёт всё время работы процесса, принимает команды от потоков)
const WM_APP_REFRESH: u32 = 0x8000 + 1;
const WM_APP_OPEN: u32 = 0x8000 + 2;
const WM_APP_QUIT: u32 = 0x8000 + 3;

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static GUI_HWND: AtomicIsize = AtomicIsize::new(0);

fn post_to_main(msg: u32) {
    let h = MAIN_HWND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            PostMessageW(h as HWND, msg, 0, 0);
        }
    }
}

fn post_refresh() {
    post_to_main(WM_APP_REFRESH);
}

struct UpdateMode {
    install_unmanaged: bool,
    respect_flags: bool,
    verbose: bool,
}

/// Выполняется в фоновом потоке. Статус и прогресс видны в окне (если оно открыто).
fn run_updates(comps: &[Component], mode: UpdateMode) {
    {
        let mut g = gui();
        if g.busy {
            if mode.verbose {
                g.status = "Загрузка уже выполняется, подожди немного.".to_string();
            }
            drop(g);
            post_refresh();
            return;
        }
        g.busy = true;
    }
    post_refresh();

    for &comp in comps {
        let cfg = gui().cfg.clone();
        if mode.respect_flags {
            if !cfg.auto_update {
                break;
            }
            let used = match comp {
                Component::Zapret => cfg.use_zapret,
                Component::Tgws => cfg.use_tgws,
            };
            if !used {
                continue;
            }
        }

        if mode.verbose {
            set_status(format!("Проверяю последний релиз {}...", comp.label()));
            post_refresh();
        }

        let progress = |s: String| {
            set_status(s);
            post_refresh();
        };

        match update_component(comp, &cfg, mode.install_unmanaged, &progress) {
            Ok(r) => {
                {
                    let mut g = gui();
                    if r.changed {
                        apply_result(&mut g.cfg, comp, &r);
                    }
                    if mode.verbose || r.changed {
                        g.status = r.message.clone();
                    }
                }
                if r.changed {
                    persist_gui();
                    log(&r.message);
                    notify("Обновление", &r.message);
                } else if mode.verbose {
                    log(&r.message);
                }
            }
            Err(e) => {
                let msg = format!("Не удалось обновить {}: {e}", comp.label());
                log(&msg);
                set_status(msg);
            }
        }
        post_refresh();
    }

    gui().busy = false;
    post_refresh();
}

// Какие компоненты пользователь запустил и хочет держать запущенными (для автоперезапуска)
static WANT_ZAPRET: AtomicBool = AtomicBool::new(false);
static WANT_TGWS: AtomicBool = AtomicBool::new(false);
// «Остановить всё» прерывает подбор стратегии
static CANCEL: AtomicBool = AtomicBool::new(false);
static SELECTING: AtomicBool = AtomicBool::new(false);

fn do_start() {
    if SELECTING.load(Ordering::Relaxed) {
        set_status("Идёт подбор стратегии — подожди или нажми «Остановить всё».");
        post_refresh();
        return;
    }
    let cfg = gui().cfg.clone();
    let out = start_selected(&cfg);
    WANT_ZAPRET.store(out.zapret_ok, Ordering::Relaxed);
    WANT_TGWS.store(out.tgws_ok, Ordering::Relaxed);
    report(out.message);
    post_refresh();
}

fn do_stop() {
    CANCEL.store(true, Ordering::Relaxed);
    WANT_ZAPRET.store(false, Ordering::Relaxed);
    WANT_TGWS.store(false, Ordering::Relaxed);
    let cfg = gui().cfg.clone();
    let msg = stop_all(&cfg);
    report(msg);
    post_refresh();
}

// ───────────────────────── обновление самой программы ─────────────────────────

static SELF_UPDATING: AtomicBool = AtomicBool::new(false);

const BOX_INFO: u32 = 0x40 | 0x1_0000 | 0x4_0000; // MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST
const BOX_ASK: u32 = 0x4 | 0x40 | 0x1_0000 | 0x4_0000; // + MB_YESNO

fn message_box(title: &str, text: &str, style: u32) -> i32 {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), style) }
}

fn parse_version(v: &str) -> Vec<u64> {
    let nv = norm_version(v);
    let core = nv.split(|c: char| c == '-' || c == '+').next().unwrap_or("");
    core.split('.')
        .map(|p| p.trim().parse::<u64>().unwrap_or(0))
        .collect()
}

fn is_newer(latest: &str, current: &str) -> bool {
    let a = parse_version(latest);
    let b = parse_version(current);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn fetch_self_release() -> Result<LatestRelease, String> {
    let api = format!("https://api.github.com/repos/{SELF_REPO}/releases/latest");
    let text = http_agent(Duration::from_secs(30))
        .get(&api)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("GitHub API: {e}"))?
        .into_string()
        .map_err(|e| format!("ответ GitHub: {e}"))?;

    let rel: GhRelease =
        serde_json::from_str(&text).map_err(|e| format!("разбор ответа GitHub: {e}"))?;

    let asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("tgwszapret.exe"))
        .or_else(|| rel.assets.iter().find(|a| a.name.to_lowercase().ends_with(".exe")))
        .ok_or_else(|| format!("в релизе {} нет .exe файла", rel.tag_name))?;

    Ok(LatestRelease {
        tag: rel.tag_name.clone(),
        asset_name: asset.name.clone(),
        url: asset.browser_download_url.clone(),
    })
}

/// Скачивает новую версию, подменяет exe (запущенный файл можно переименовать) и запускает её.
fn install_self_update(latest: &LatestRelease) -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| format!("путь к программе: {e}"))?;
    let dir = exe
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let tmp = PathBuf::from(format!("{}.update.tmp", exe.display()));
    let old = PathBuf::from(format!("{}.old", exe.display()));

    let progress = |s: String| {
        set_status(s);
        post_refresh();
    };

    let label = format!("программу {}", latest.tag);
    if let Err(e) = download_to_file(&latest.url, &tmp, &label, &progress) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    // Простая проверка, что скачано именно приложение Windows
    let mut hdr = [0u8; 2];
    let big_enough = fs::metadata(&tmp).map(|m| m.len() > 500_000).unwrap_or(false);
    let has_mz = File::open(&tmp)
        .and_then(|mut f| f.read_exact(&mut hdr))
        .is_ok()
        && &hdr == b"MZ";
    if !big_enough || !has_mz {
        let _ = fs::remove_file(&tmp);
        return Err("скачанный файл повреждён или не является программой".to_string());
    }

    progress("Устанавливаю обновление программы...".to_string());
    let _ = fs::remove_file(&old);
    if let Err(e) = fs::rename(&exe, &old) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("переименование текущей версии: {e}"));
    }
    if let Err(e) = fs::rename(&tmp, &exe) {
        let _ = fs::rename(&old, &exe);
        let _ = fs::remove_file(&tmp);
        return Err(format!("установка новой версии: {e}"));
    }

    let mut cmd = Command::new(&exe);
    cmd.arg("--after-update").current_dir(&dir);
    if GUI_HWND.load(Ordering::Relaxed) == 0 {
        // Окно не было открыто — после обновления тоже тихо уходим в трей
        cmd.arg("--autostart");
    }
    if let Err(e) = cmd.spawn() {
        return Err(format!(
            "новая версия установлена, но не запустилась ({e}). Запусти программу вручную."
        ));
    }
    Ok(())
}

fn self_update_flow(manual: bool) {
    let latest = match fetch_self_release() {
        Ok(l) => l,
        Err(e) => {
            log(&format!("Проверка обновления программы: {e}"));
            if manual {
                message_box(
                    "Обновление программы",
                    &format!("Не удалось проверить обновление:\n{e}"),
                    BOX_INFO,
                );
            }
            return;
        }
    };

    if !is_newer(&latest.tag, APP_VERSION) {
        log(&format!(
            "Проверка обновления программы: установлена последняя версия ({APP_VERSION})"
        ));
        if manual {
            message_box(
                "Обновление программы",
                &format!("У вас последняя версия программы ({APP_VERSION})."),
                BOX_INFO,
            );
        }
        return;
    }

    // Если пользователь уже отказался именно от этой версии — автоматически не беспокоим
    if !manual && same_version(&gui().cfg.skipped_app_version, &latest.tag) {
        return;
    }

    log(&format!(
        "Доступна новая версия программы: {} (установлена {APP_VERSION})",
        latest.tag
    ));
    let text = format!(
        "Доступна новая версия программы: {}\nУстановлена: {APP_VERSION}\n\nОбновить сейчас? Программа перезапустится, zapret и tgwsproxy продолжат работать.",
        latest.tag
    );
    if message_box("Обновление программы", &text, BOX_ASK) != 6 {
        if !manual {
            gui().cfg.skipped_app_version = latest.tag.clone();
            persist_gui();
        }
        return;
    }

    {
        let mut g = gui();
        if g.busy {
            drop(g);
            message_box(
                "Обновление программы",
                "Сейчас выполняется другая операция. Повтори обновление чуть позже.",
                BOX_INFO,
            );
            return;
        }
        g.busy = true;
    }
    post_refresh();

    match install_self_update(&latest) {
        Ok(()) => {
            log(&format!("Программа обновлена до {}, перезапуск", latest.tag));
            post_to_main(WM_APP_QUIT);
        }
        Err(e) => {
            gui().busy = false;
            let msg = format!("Не удалось обновить программу: {e}");
            report(msg.clone());
            post_refresh();
            message_box("Обновление программы", &msg, BOX_INFO);
        }
    }
}

/// `manual = true` — запрос пользователя (показывает результат окнами), `false` — фоновая проверка.
fn run_self_update_check(manual: bool) {
    if SELF_REPO.contains("YOUR_") {
        if manual {
            message_box(
                "Обновление программы",
                "Не указан репозиторий программы: задай константу SELF_REPO в main.rs.",
                BOX_INFO,
            );
        }
        return;
    }
    if !manual && !gui().cfg.check_app_updates {
        return;
    }
    if SELF_UPDATING.swap(true, Ordering::SeqCst) {
        return;
    }
    self_update_flow(manual);
    SELF_UPDATING.store(false, Ordering::SeqCst);
}

// ───────────────────────── автоподбор стратегии zapret ─────────────────────────

/// Дописывает в файл строки, которых там ещё нет. Возвращает, сколько добавлено.
fn append_missing_lines(path: &Path, lines: &[&str]) -> Result<usize, String> {
    let existing = fs::read_to_string(path).unwrap_or_default();
    let have: HashSet<String> = existing.lines().map(|l| l.trim().to_lowercase()).collect();
    let missing: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !have.contains(&l.to_lowercase()))
        .collect();
    if missing.is_empty() {
        return Ok(0);
    }

    let mut text = String::new();
    if !existing.is_empty() && !existing.ends_with('\n') {
        text.push('\n');
    }
    for l in &missing {
        text.push_str(l);
        text.push('\n');
    }

    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(text.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(missing.len())
}

/// Добавляет домены SoundCloud в пользовательский список zapret (lists\list-general-user.txt).
/// Если ни один батник не подключает этот файл, дополнительно дописывает их в lists\list-general.txt.
fn ensure_extra_hosts(zapret_root: &Path) -> Result<usize, String> {
    let mut txts: Vec<PathBuf> = Vec::new();
    collect_files_with_ext(zapret_root, "txt", &mut txts);
    let general = txts
        .iter()
        .find(|p| lower_file_name(p) == "list-general.txt")
        .cloned()
        .ok_or_else(|| "не найден lists\\list-general.txt".to_string())?;
    let dir = general
        .parent()
        .map(PathBuf::from)
        .ok_or_else(|| "не удалось определить папку lists".to_string())?;

    let mut bats: Vec<PathBuf> = Vec::new();
    collect_files_with_ext(zapret_root, "bat", &mut bats);
    let user_list_used = bats.iter().any(|b| {
        fs::read(b)
            .map(|bytes| {
                String::from_utf8_lossy(&bytes)
                    .to_lowercase()
                    .contains("list-general-user")
            })
            .unwrap_or(false)
    });

    let mut added = append_missing_lines(&dir.join("list-general-user.txt"), &EXTRA_HOSTS)?;
    if !user_list_used {
        added += append_missing_lines(&general, &EXTRA_HOSTS)?;
    }
    Ok(added)
}

fn probe_url(url: &str) -> bool {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(5))
        .timeout(Duration::from_secs(8))
        .build();
    match agent.get(url).set("User-Agent", USER_AGENT).call() {
        Ok(_) => true,
        // Любой HTTP-ответ (даже 403/404) означает, что соединение с сайтом не заблокировано
        Err(ureq::Error::Status(_, _)) => true,
        Err(_) => false,
    }
}

/// Проверяет все адреса из PROBES параллельно (каждый на новом соединении). Результаты идут в порядке PROBES.
fn probe_all() -> Vec<bool> {
    let handles: Vec<thread::JoinHandle<bool>> = PROBES
        .iter()
        .map(|p| {
            let url = p.1.to_string();
            thread::spawn(move || probe_url(&url))
        })
        .collect();
    handles.into_iter().map(|h| h.join().unwrap_or(false)).collect()
}

fn service_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for p in PROBES.iter() {
        if !names.contains(&p.0) {
            names.push(p.0);
        }
    }
    names
}

/// Сервис считается рабочим, только если открылись ВСЕ его адреса.
fn service_ok(results: &[bool], service: &str) -> bool {
    PROBES
        .iter()
        .enumerate()
        .filter(|(_, p)| p.0 == service)
        .all(|(i, _)| results.get(i).copied().unwrap_or(false))
}

/// Оценка: полностью рабочий сервис весит больше любого числа отдельных адресов.
fn probe_score(results: &[bool]) -> usize {
    let hosts = results.iter().filter(|ok| **ok).count();
    let services = service_names()
        .iter()
        .filter(|name| service_ok(results, name))
        .count();
    services * 100 + hosts
}

fn max_score() -> usize {
    service_names().len() * 100 + PROBES.len()
}

fn probe_summary(results: &[bool]) -> String {
    service_names()
        .iter()
        .map(|name| format!("{name} {}", if service_ok(results, name) { "✓" } else { "✗" }))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Ждёт `ms` миллисекунд; false — если нажали «Остановить всё».
fn sleep_cancellable(ms: u64) -> bool {
    let mut left = ms;
    while left > 0 {
        if CANCEL.load(Ordering::Relaxed) {
            return false;
        }
        let step = left.min(250);
        thread::sleep(Duration::from_millis(step));
        left -= step;
    }
    !CANCEL.load(Ordering::Relaxed)
}

fn restore_zapret(was_running: bool, prev_bat: &str, default_dir: &str) {
    if was_running && Path::new(prev_bat).is_file() {
        let _ = launch_component(Component::Zapret, default_dir, prev_bat);
    }
}

fn run_autoselect() {
    {
        let mut g = gui();
        if g.busy {
            g.status = "Подожди: сейчас выполняется другая операция.".to_string();
            drop(g);
            post_refresh();
            return;
        }
        g.busy = true;
    }
    CANCEL.store(false, Ordering::Relaxed);
    SELECTING.store(true, Ordering::Relaxed);
    post_refresh();

    autoselect_inner();

    SELECTING.store(false, Ordering::Relaxed);
    gui().busy = false;
    post_refresh();
}

fn autoselect_inner() {
    let cfg = gui().cfg.clone();
    let managed = Path::new(&cfg.default_dir).join(Component::Zapret.dir_name());
    let root = if !cfg.zapret_bat_path.trim().is_empty() && Path::new(&cfg.zapret_bat_path).is_file() {
        work_dir_for(&cfg.default_dir, &cfg.zapret_bat_path)
    } else {
        managed
    };

    let mut all: Vec<PathBuf> = Vec::new();
    collect_files_with_ext(&root, "bat", &mut all);
    all.sort();
    let mut candidates: Vec<PathBuf> = all
        .into_iter()
        .filter(|p| lower_file_name(p).starts_with("general"))
        .collect();
    // По гайдам Flowseal для SoundCloud лучше всего подходят варианты «FAKE TLS AUTO» и «ALT» — пробуем их первыми
    candidates.sort_by_key(|p| {
        let n = lower_file_name(p);
        let rank = if n.contains("fake tls auto") {
            0
        } else if n.contains("alt") {
            1
        } else {
            2
        };
        (rank, n)
    });

    if candidates.is_empty() {
        report("Подбор невозможен: не найдено ни одного general*.bat. Сначала скачай zapret.");
        return;
    }

    match ensure_extra_hosts(&root) {
        Ok(added) if added > 0 => log(&format!(
            "Подбор: в списки zapret добавлены домены SoundCloud (записей: {added})"
        )),
        Ok(_) => {}
        Err(e) => log(&format!("Подбор: не удалось добавить домены SoundCloud в списки zapret: {e}")),
    }

    let perfect = max_score();
    let n = candidates.len();
    let was_running = component_running(Component::Zapret, "");
    let prev = cfg.zapret_bat_path.clone();
    log(&format!("Подбор стратегии: найдено вариантов — {n}"));

    stop_component(Component::Zapret, "");
    if !sleep_cancellable(1000) {
        report("Подбор отменён.");
        return;
    }

    set_status("Подбор: проверяю доступность сайтов без zapret...");
    post_refresh();
    let baseline_res = probe_all();
    let baseline = probe_score(&baseline_res);
    log(&format!("Подбор: без zapret — {}", probe_summary(&baseline_res)));
    if baseline == perfect {
        report("Без zapret все проверочные сайты и так открываются — подбирать нечего.");
        restore_zapret(was_running, &prev, &cfg.default_dir);
        return;
    }

    let mut best: Option<(PathBuf, usize, Vec<bool>)> = None;
    for (i, bat) in candidates.iter().enumerate() {
        let bat_str = bat.display().to_string();
        let name = file_name_of(&bat_str);
        set_status(format!("Подбор стратегии {}/{}: {name}", i + 1, n));
        post_refresh();

        stop_component(Component::Zapret, "");
        if !sleep_cancellable(800) {
            break;
        }
        if let Err(e) = launch_component(Component::Zapret, &cfg.default_dir, &bat_str) {
            log(&format!("Подбор: {name} — не запустился: {e}"));
            continue;
        }
        if !sleep_cancellable(6000) {
            break;
        }
        if !component_running(Component::Zapret, "") {
            log(&format!("Подбор: {name} — winws.exe не появился"));
            continue;
        }

        let res = probe_all();
        let score = probe_score(&res);
        log(&format!("Подбор: {name} — {}", probe_summary(&res)));
        if score > baseline && best.as_ref().map(|(_, s, _)| score > *s).unwrap_or(true) {
            best = Some((bat.clone(), score, res));
        }
        if score == perfect {
            break;
        }
    }

    stop_component(Component::Zapret, "");
    if CANCEL.load(Ordering::Relaxed) {
        report("Подбор отменён.");
        return;
    }

    match best {
        Some((bat, _score, res)) => {
            let path = bat.display().to_string();
            gui().cfg.zapret_bat_path = path.clone();
            persist_gui();
            let started = launch_component(Component::Zapret, &cfg.default_dir, &path).is_ok();
            WANT_ZAPRET.store(started, Ordering::Relaxed);
            let mut msg = format!(
                "Выбрана стратегия: {} ({}){}",
                file_name_of(&path),
                probe_summary(&res),
                if started { "" } else { ", но запустить не удалось" }
            );
            if !service_ok(&res, "SoundCloud") {
                msg.push_str(
                    ". SoundCloud открывается не полностью: смени DNS в Windows на 1.1.1.1 и включи Secure DNS в браузере",
                );
            }
            report(msg.clone());
            notify("Подбор стратегии", &msg);
        }
        None => {
            restore_zapret(was_running, &prev, &cfg.default_dir);
            let msg = "Подобрать не удалось: ни одна стратегия не улучшила доступность сайтов.";
            report(msg);
            notify("Подбор стратегии", msg);
        }
    }
}

// ───────────────────────── автоперезапуск при падении ─────────────────────────

fn watchdog_loop() {
    let mut history: [Vec<Instant>; 2] = [Vec::new(), Vec::new()];
    loop {
        thread::sleep(Duration::from_secs(10));

        let (cfg, busy) = {
            let g = gui();
            (g.cfg.clone(), g.busy)
        };
        // Во время обновления / подбора компоненты останавливаются намеренно
        if busy || !cfg.auto_restart {
            continue;
        }

        for (idx, comp) in [Component::Zapret, Component::Tgws].into_iter().enumerate() {
            let (want, path, name) = match comp {
                Component::Zapret => (
                    WANT_ZAPRET.load(Ordering::Relaxed),
                    cfg.zapret_bat_path.clone(),
                    String::new(),
                ),
                Component::Tgws => (
                    WANT_TGWS.load(Ordering::Relaxed),
                    cfg.tgws_file_path.clone(),
                    file_name_of(&cfg.tgws_file_path),
                ),
            };
            if !want || component_running(comp, &name) {
                continue;
            }

            history[idx].retain(|t| t.elapsed() < Duration::from_secs(600));
            if history[idx].len() >= 5 {
                match comp {
                    Component::Zapret => WANT_ZAPRET.store(false, Ordering::Relaxed),
                    Component::Tgws => WANT_TGWS.store(false, Ordering::Relaxed),
                }
                history[idx].clear();
                let msg = format!(
                    "{} постоянно падает (5 перезапусков за 10 минут) — автоперезапуск отключён.",
                    comp.label()
                );
                report(msg.clone());
                notify("Автоперезапуск", &msg);
                post_refresh();
                continue;
            }
            history[idx].push(Instant::now());

            if !Path::new(&path).is_file() {
                match comp {
                    Component::Zapret => WANT_ZAPRET.store(false, Ordering::Relaxed),
                    Component::Tgws => WANT_TGWS.store(false, Ordering::Relaxed),
                }
                report(format!("{}: файл запуска не найден, автоперезапуск отключён.", comp.label()));
                post_refresh();
                continue;
            }

            match launch_component(comp, &cfg.default_dir, &path) {
                Ok(()) => {
                    let msg = format!("{} остановился — запущен заново.", comp.label());
                    report(msg.clone());
                    notify("Автоперезапуск", &msg);
                    post_refresh();
                    thread::sleep(Duration::from_secs(6));
                }
                Err(e) => {
                    report(format!("Не удалось перезапустить {}: {e}", comp.label()));
                    post_refresh();
                }
            }
        }
    }
}

// ───────────────────────── тема (светлая / тёмная) ─────────────────────────

fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

fn system_uses_dark() -> bool {
    unsafe {
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let val = wide("AppsUseLightTheme");
        let mut data: u32 = 1;
        let mut size: u32 = 4;
        let rc = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            0x10, // RRF_RT_REG_DWORD
            null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut size,
        );
        rc == 0 && data == 0
    }
}

#[derive(Clone, Copy)]
struct Theme {
    dark: bool,
    bg: u32,
    text: u32,
    btn_bg: u32,
    btn_border: u32,
    btn_pressed: u32,
    disabled: u32,
    link: u32,
    accent: u32,
    box_bg: u32,
    box_border: u32,
    bg_brush: isize,
    edit_brush: isize,
}

unsafe fn make_theme(dark: bool) -> Theme {
    if dark {
        let bg = rgb(32, 32, 32);
        let edit_bg = rgb(45, 45, 45);
        Theme {
            dark,
            bg,
            text: rgb(240, 240, 240),
            btn_bg: rgb(55, 55, 55),
            btn_border: rgb(95, 95, 95),
            btn_pressed: rgb(75, 75, 75),
            disabled: rgb(120, 120, 120),
            link: rgb(90, 175, 255),
            accent: rgb(0, 120, 215),
            box_bg: edit_bg,
            box_border: rgb(150, 150, 150),
            bg_brush: CreateSolidBrush(bg) as isize,
            edit_brush: CreateSolidBrush(edit_bg) as isize,
        }
    } else {
        let bg = rgb(240, 240, 240);
        let edit_bg = rgb(255, 255, 255);
        Theme {
            dark,
            bg,
            text: rgb(0, 0, 0),
            btn_bg: rgb(225, 225, 225),
            btn_border: rgb(173, 173, 173),
            btn_pressed: rgb(204, 228, 247),
            disabled: rgb(150, 150, 150),
            link: rgb(0, 120, 215),
            accent: rgb(0, 120, 215),
            box_bg: edit_bg,
            box_border: rgb(80, 80, 80),
            bg_brush: CreateSolidBrush(bg) as isize,
            edit_brush: CreateSolidBrush(edit_bg) as isize,
        }
    }
}

thread_local! {
    static THEME: Cell<Option<Theme>> = Cell::new(None);
}

// ───────────────────────── окно (Win32) ─────────────────────────

const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
const MAIN_STYLE: u32 = 0x00C0_0000 | 0x0008_0000 | 0x0002_0000; // CAPTION | SYSMENU | MINIMIZEBOX
const BS_OWNERDRAW: u32 = 0x0B;
const ES_AUTOHSCROLL: u32 = 0x80;
const SS_RIGHT: u32 = 0x02;
const SS_NOTIFY: u32 = 0x100;

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_CLOSE: u32 = 0x0010;
const WM_SETCURSOR: u32 = 0x0020;
const WM_SETFONT: u32 = 0x0030;
const WM_GETFONT: u32 = 0x0031;
const WM_DRAWITEM: u32 = 0x002B;
const WM_COMMAND: u32 = 0x0111;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const BN_CLICKED: u32 = 0;
const EN_KILLFOCUS: u32 = 0x0200;

const ID_EDIT_DIR: i32 = 101;
const ID_BTN_DIR: i32 = 102;
const ID_BTN_UPD_ZAPRET: i32 = 103;
const ID_BTN_UPD_TGWS: i32 = 104;
const ID_LINK_TG: i32 = 105;
const ID_CHK_ZAPRET: i32 = 106;
const ID_CHK_TGWS: i32 = 107;
const ID_CHK_AUTOSTART: i32 = 108;
const ID_CHK_AUTOUPD: i32 = 109;
const ID_EDIT_BAT: i32 = 110;
const ID_BTN_BAT: i32 = 111;
const ID_EDIT_TGWS: i32 = 112;
const ID_BTN_TGWS: i32 = 113;
const ID_BTN_START: i32 = 114;
const ID_BTN_STOP: i32 = 115;
const ID_BTN_SELECT: i32 = 116;
const ID_CHK_RESTART: i32 = 117;
const ID_CHK_NOTIFY: i32 = 118;
const ID_BTN_GEAR: i32 = 119;
const ID_BTN_SETTINGS_CLOSE: i32 = 120;
const ID_CHK_APPUPD: i32 = 121;
const ID_BTN_CHECK_APP: i32 = 122;
const ID_CHK_AUTOSTART_WINDOW: i32 = 123;
const ID_CHK_HIDE_CONSOLE: i32 = 124;

const CLIENT_W: i32 = 560;
const CLIENT_H: i32 = 404;
const SETTINGS_W: i32 = 400;
const SETTINGS_H: i32 = 280;

static DPI: AtomicI32 = AtomicI32::new(96);

fn sc(v: i32) -> i32 {
    (v as i64 * DPI.load(Ordering::Relaxed) as i64 / 96) as i32
}

fn init_dpi() {
    unsafe {
        let hdc = GetDC(null_mut());
        if !hdc.is_null() {
            let dpi = GetDeviceCaps(hdc, 88); // LOGPIXELSX
            if dpi > 0 {
                DPI.store(dpi, Ordering::Relaxed);
            }
            ReleaseDC(null_mut(), hdc);
        }
    }
}

#[derive(Clone, Copy)]
struct Ui {
    edit_dir: isize,
    edit_bat: isize,
    edit_tgws: isize,
    chk_zapret: isize,
    chk_tgws: isize,
    btn_select: isize,
    btn_upd_zapret: isize,
    btn_upd_tgws: isize,
    status: isize,
    versions: isize,
    link: isize,
    font: isize,
    font_link: isize,
}

thread_local! {
    static UI: Cell<Option<Ui>> = Cell::new(None);
}

#[derive(Clone, Copy)]
struct SettingsUi {
    chk_autostart: isize,
    chk_autoupd: isize,
    chk_restart: isize,
    chk_notify: isize,
    chk_appupd: isize,
    chk_autostart_window: isize,
    chk_hide_console: isize,
    font: isize,
}

thread_local! {
    static SETTINGS_UI: Cell<Option<SettingsUi>> = Cell::new(None);
}

static SETTINGS_HWND: AtomicIsize = AtomicIsize::new(0);

unsafe fn mk(
    parent: HWND,
    font: HFONT,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    (x, y, w, h): (i32, i32, i32, i32),
    id: i32,
) -> isize {
    let hinst = GetModuleHandleW(null());
    let cls = wide(class);
    let txt = wide(text);
    let hwnd = CreateWindowExW(
        ex_style,
        cls.as_ptr(),
        txt.as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        sc(x),
        sc(y),
        sc(w),
        sc(h),
        parent,
        id as usize as *mut c_void,
        hinst,
        null(),
    );
    SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
    hwnd as isize
}

unsafe fn label(parent: HWND, font: HFONT, text: &str, rect: (i32, i32, i32, i32)) -> isize {
    mk(parent, font, "STATIC", text, 0, 0, rect, 0)
}

unsafe fn edit(parent: HWND, font: HFONT, rect: (i32, i32, i32, i32), id: i32) -> isize {
    let h = mk(parent, font, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL, WS_EX_CLIENTEDGE, rect, id);
    if THEME.get().map(|t| t.dark).unwrap_or(false) {
        SetWindowTheme(h as HWND, wide("DarkMode_CFD").as_ptr(), null());
    }
    h
}

unsafe fn button(parent: HWND, font: HFONT, text: &str, rect: (i32, i32, i32, i32), id: i32) -> isize {
    mk(parent, font, "BUTTON", text, WS_TABSTOP | BS_OWNERDRAW, 0, rect, id)
}

unsafe fn checkbox(parent: HWND, font: HFONT, text: &str, rect: (i32, i32, i32, i32), id: i32) -> isize {
    mk(parent, font, "BUTTON", text, WS_TABSTOP | BS_OWNERDRAW, 0, rect, id)
}

unsafe fn make_font_face(face: &str, pt: i32, underline: bool) -> HFONT {
    CreateFontW(
        -(pt * DPI.load(Ordering::Relaxed) / 72),
        0,
        0,
        0,
        400,
        0,
        if underline { 1 } else { 0 },
        0,
        1,
        0,
        0,
        5,
        0,
        wide(face).as_ptr(),
    )
}

unsafe fn make_font(underline: bool) -> HFONT {
    make_font_face("Segoe UI", 9, underline)
}

unsafe fn create_controls(hwnd: HWND) {
    let font = make_font(false);
    let font_link = make_font(true);

    label(hwnd, font, "Общая папка (куда качать и складывать):", (12, 12, 496, 18));
    // Шестерёнка — в правом верхнем углу (значок рисуется в draw_item)
    button(hwnd, font, "Настройки", (516, 6, 32, 24), ID_BTN_GEAR);
    let edit_dir = edit(hwnd, font, (12, 32, 440, 24), ID_EDIT_DIR);
    button(hwnd, font, "Папка...", (460, 32, 88, 24), ID_BTN_DIR);

    let btn_upd_zapret = button(hwnd, font, "Скачать / обновить zapret", (12, 66, 200, 28), ID_BTN_UPD_ZAPRET);
    let btn_upd_tgws = button(hwnd, font, "Скачать / обновить tgwsproxy", (220, 66, 220, 28), ID_BTN_UPD_TGWS);

    label(hwnd, font, "Что запустить:", (12, 106, 536, 18));
    let chk_zapret = checkbox(hwnd, font, "Zapret (.bat)", (12, 126, 200, 20), ID_CHK_ZAPRET);
    let chk_tgws = checkbox(hwnd, font, "tgwsproxy", (220, 126, 200, 20), ID_CHK_TGWS);

    label(hwnd, font, "Путь к .bat файлу zapret:", (12, 158, 536, 18));
    let edit_bat = edit(hwnd, font, (12, 178, 440, 24), ID_EDIT_BAT);
    button(hwnd, font, "Выбрать .bat...", (460, 178, 88, 24), ID_BTN_BAT);

    label(hwnd, font, "Путь к файлу tgwsproxy:", (12, 212, 536, 18));
    let edit_tgws = edit(hwnd, font, (12, 232, 440, 24), ID_EDIT_TGWS);
    button(hwnd, font, "Выбрать файл...", (460, 232, 88, 24), ID_BTN_TGWS);

    button(hwnd, font, "Запустить выбранное", (12, 270, 170, 30), ID_BTN_START);
    button(hwnd, font, "Остановить всё", (190, 270, 140, 30), ID_BTN_STOP);
    let btn_select = button(hwnd, font, "Подобрать стратегию", (338, 270, 210, 30), ID_BTN_SELECT);

    let status = label(hwnd, font, "", (12, 312, 536, 36));
    let versions = label(hwnd, font, "", (12, 354, 536, 18));

    label(hwnd, font, "Закрытие окна не останавливает zapret и tgwsproxy.", (12, 376, 360, 18));
    // Ссылка в правом нижнем углу: просто голубой подчёркнутый текст
    let link = mk(
        hwnd,
        font_link,
        "STATIC",
        "Telegram: @fan4ez231",
        SS_RIGHT | SS_NOTIFY,
        0,
        (376, 376, 172, 18),
        ID_LINK_TG,
    );

    UI.set(Some(Ui {
        edit_dir,
        edit_bat,
        edit_tgws,
        chk_zapret,
        chk_tgws,
        btn_select,
        btn_upd_zapret,
        btn_upd_tgws,
        status,
        versions,
        link,
        font: font as isize,
        font_link: font_link as isize,
    }));
}

unsafe fn get_text(h: isize) -> String {
    let hwnd = h as HWND;
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe fn set_text_if_changed(h: isize, s: &str) {
    if get_text(h) != s {
        SetWindowTextW(h as HWND, wide(s).as_ptr());
    }
}

unsafe fn invalidate(h: isize) {
    InvalidateRect(h as HWND, null(), 1);
}

fn check_state(id: i32) -> bool {
    let g = gui();
    match id {
        ID_CHK_ZAPRET => g.cfg.use_zapret,
        ID_CHK_TGWS => g.cfg.use_tgws,
        ID_CHK_AUTOSTART => g.cfg.autostart,
        ID_CHK_AUTOUPD => g.cfg.auto_update,
        ID_CHK_RESTART => g.cfg.auto_restart,
        ID_CHK_NOTIFY => g.cfg.notifications,
        ID_CHK_APPUPD => g.cfg.check_app_updates,
        ID_CHK_AUTOSTART_WINDOW => g.cfg.autostart_show_window,
        ID_CHK_HIDE_CONSOLE => g.cfg.hide_console,
        _ => false,
    }
}

unsafe fn refresh_ui() {
    let Some(ui) = UI.get() else {
        return;
    };
    let (cfg, status, busy) = {
        let g = gui();
        (g.cfg.clone(), g.status.clone(), g.busy)
    };

    set_text_if_changed(ui.edit_dir, &cfg.default_dir);
    set_text_if_changed(ui.edit_bat, &cfg.zapret_bat_path);
    set_text_if_changed(ui.edit_tgws, &cfg.tgws_file_path);
    if let Some(sui) = SETTINGS_UI.get() {
        invalidate(sui.chk_autostart);
        EnableWindow(sui.chk_autostart_window as HWND, if cfg.autostart { 1 } else { 0 });
    }

    set_text_if_changed(ui.status, &format!("Статус: {status}"));

    let zv = if cfg.zapret_version.is_empty() { "—" } else { cfg.zapret_version.as_str() };
    let tv = if cfg.tgws_version.is_empty() { "—" } else { cfg.tgws_version.as_str() };
    set_text_if_changed(ui.versions, &format!("Установлено: zapret {zv}, tgwsproxy {tv}"));

    let enable = if busy { 0 } else { 1 };
    EnableWindow(ui.btn_upd_zapret as HWND, enable);
    EnableWindow(ui.btn_upd_tgws as HWND, enable);
    EnableWindow(ui.btn_select as HWND, enable);
}

unsafe fn sync_from_controls() {
    let Some(ui) = UI.get() else {
        return;
    };
    let d = get_text(ui.edit_dir);
    let b = get_text(ui.edit_bat);
    let t = get_text(ui.edit_tgws);
    {
        let mut g = gui();
        g.cfg.default_dir = d.trim().trim_matches('"').to_string();
        g.cfg.zapret_bat_path = b.trim().trim_matches('"').to_string();
        g.cfg.tgws_file_path = t.trim().trim_matches('"').to_string();
    }
    persist_gui();
}

fn pick_folder_dialog(current: &str) -> Option<String> {
    let mut dialog = rfd::FileDialog::new();
    let start = PathBuf::from(current);
    if start.exists() {
        dialog = dialog.set_directory(start);
    }
    dialog.pick_folder().map(|p| p.display().to_string())
}

fn pick_file_dialog(current: &str, fallback_dir: &str, filter_name: &str, exts: &[&str]) -> Option<String> {
    let mut dialog = rfd::FileDialog::new().add_filter(filter_name, exts);
    let start_dir: PathBuf = Path::new(current)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(fallback_dir));
    if start_dir.exists() {
        dialog = dialog.set_directory(start_dir);
    }
    dialog.pick_file().map(|p| p.display().to_string())
}

fn request_update(comp: Component) {
    thread::spawn(move || {
        run_updates(
            &[comp],
            UpdateMode {
                install_unmanaged: true,
                respect_flags: false,
                verbose: true,
            },
        );
    });
}

unsafe fn toggle_flag(id: i32, ctrl: isize) {
    {
        let mut g = gui();
        match id {
            ID_CHK_ZAPRET => g.cfg.use_zapret = !g.cfg.use_zapret,
            ID_CHK_TGWS => g.cfg.use_tgws = !g.cfg.use_tgws,
            ID_CHK_AUTOUPD => g.cfg.auto_update = !g.cfg.auto_update,
            ID_CHK_RESTART => g.cfg.auto_restart = !g.cfg.auto_restart,
            ID_CHK_NOTIFY => g.cfg.notifications = !g.cfg.notifications,
            ID_CHK_APPUPD => g.cfg.check_app_updates = !g.cfg.check_app_updates,
            ID_CHK_AUTOSTART_WINDOW => g.cfg.autostart_show_window = !g.cfg.autostart_show_window,
            ID_CHK_HIDE_CONSOLE => g.cfg.hide_console = !g.cfg.hide_console,
            _ => {}
        }
    }
    persist_gui();
    invalidate(ctrl);
}

unsafe fn on_command(wparam: WPARAM) {
    let id = (wparam & 0xFFFF) as i32;
    let code = ((wparam >> 16) & 0xFFFF) as u32;
    let Some(ui) = UI.get() else {
        return;
    };

    match id {
        ID_EDIT_DIR | ID_EDIT_BAT | ID_EDIT_TGWS => {
            if code == EN_KILLFOCUS {
                sync_from_controls();
            }
        }
        ID_BTN_DIR if code == BN_CLICKED => {
            let cur = gui().cfg.default_dir.clone();
            if let Some(folder) = pick_folder_dialog(&cur) {
                {
                    let mut g = gui();
                    g.cfg.default_dir = folder.clone();
                    g.status = format!("Общая папка: {folder}");
                }
                persist_gui();
                refresh_ui();
            }
        }
        ID_BTN_UPD_ZAPRET if code == BN_CLICKED => {
            sync_from_controls();
            request_update(Component::Zapret);
        }
        ID_BTN_UPD_TGWS if code == BN_CLICKED => {
            sync_from_controls();
            request_update(Component::Tgws);
        }
        ID_LINK_TG if code == BN_CLICKED => {
            ShellExecuteW(
                null_mut(),
                wide("open").as_ptr(),
                wide(TELEGRAM_CHANNEL_URL).as_ptr(),
                null(),
                null(),
                1,
            );
        }
        ID_CHK_ZAPRET if code == BN_CLICKED => toggle_flag(id, ui.chk_zapret),
        ID_CHK_TGWS if code == BN_CLICKED => toggle_flag(id, ui.chk_tgws),
        ID_BTN_GEAR if code == BN_CLICKED => {
            let parent = GUI_HWND.load(Ordering::Relaxed);
            if parent != 0 {
                open_settings_window(parent as HWND);
            }
        }
        ID_BTN_BAT if code == BN_CLICKED => {
            let (cur, def) = {
                let g = gui();
                (g.cfg.zapret_bat_path.clone(), g.cfg.default_dir.clone())
            };
            if let Some(p) = pick_file_dialog(&cur, &def, "Batch script", &["bat", "cmd"]) {
                {
                    let mut g = gui();
                    g.cfg.zapret_bat_path = p.clone();
                    g.status = format!("Выбран файл: {p}");
                }
                persist_gui();
                refresh_ui();
            }
        }
        ID_BTN_TGWS if code == BN_CLICKED => {
            let (cur, def) = {
                let g = gui();
                (g.cfg.tgws_file_path.clone(), g.cfg.default_dir.clone())
            };
            if let Some(p) = pick_file_dialog(&cur, &def, "Executable / Script", &["exe", "bat", "cmd"]) {
                {
                    let mut g = gui();
                    g.cfg.tgws_file_path = p.clone();
                    g.status = format!("Выбран файл: {p}");
                }
                persist_gui();
                refresh_ui();
            }
        }
        ID_BTN_SELECT if code == BN_CLICKED => {
            sync_from_controls();
            set_status("Подбор стратегии: запускаю...");
            refresh_ui();
            thread::spawn(run_autoselect);
        }
        ID_BTN_START if code == BN_CLICKED => {
            sync_from_controls();
            set_status("Запускаю...");
            refresh_ui();
            thread::spawn(do_start);
        }
        ID_BTN_STOP if code == BN_CLICKED => {
            sync_from_controls();
            set_status("Останавливаю...");
            refresh_ui();
            thread::spawn(do_stop);
        }
        _ => {}
    }
}

unsafe fn fill_rect(hdc: HDC, rc: &RECT, color: u32) {
    let b = CreateSolidBrush(color);
    FillRect(hdc, rc, b);
    DeleteObject(b);
}

unsafe fn frame_rect(hdc: HDC, rc: &RECT, color: u32) {
    let b = CreateSolidBrush(color);
    FrameRect(hdc, rc, b);
    DeleteObject(b);
}

/// Отрисовка кнопок и чекбоксов (owner-draw) в цветах текущей темы.
unsafe fn draw_item(lparam: LPARAM) {
    let Some(t) = THEME.get() else {
        return;
    };
    let di = &*(lparam as *const DRAWITEMSTRUCT);
    let hdc = di.hDC;
    let rc = di.rcItem;
    let id = di.CtlID as i32;
    let pressed = di.itemState & 0x1 != 0;
    let disabled = di.itemState & 0x4 != 0;
    let focused = di.itemState & 0x10 != 0;
    let text = get_text(di.hwndItem as isize);

    let font = SendMessageW(di.hwndItem, WM_GETFONT, 0, 0);
    let old_font = SelectObject(hdc, font as *mut c_void);
    SetBkMode(hdc, 1); // TRANSPARENT
    SetTextColor(hdc, if disabled { t.disabled } else { t.text });

    let is_check = matches!(
        id,
        ID_CHK_ZAPRET | ID_CHK_TGWS | ID_CHK_AUTOSTART | ID_CHK_AUTOUPD | ID_CHK_RESTART | ID_CHK_NOTIFY
            | ID_CHK_APPUPD
            | ID_CHK_AUTOSTART_WINDOW
            | ID_CHK_HIDE_CONSOLE
    );

    if is_check {
        fill_rect(hdc, &rc, t.bg);

        let size = sc(14);
        let left = rc.left + sc(1);
        let top = rc.top + (rc.bottom - rc.top - size) / 2;
        let box_rc = RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        };

        let checked = check_state(id);
        if checked {
            let c = if disabled { t.disabled } else { t.accent };
            fill_rect(hdc, &box_rc, c);
            frame_rect(hdc, &box_rc, c);

            let pen = CreatePen(0, sc(2).max(2), rgb(255, 255, 255));
            let old_pen = SelectObject(hdc, pen);
            MoveToEx(hdc, left + sc(3), top + sc(7), null_mut());
            LineTo(hdc, left + sc(6), top + sc(10));
            LineTo(hdc, left + sc(11), top + sc(4));
            SelectObject(hdc, old_pen);
            DeleteObject(pen);
        } else {
            fill_rect(hdc, &box_rc, t.box_bg);
            frame_rect(hdc, &box_rc, if disabled { t.disabled } else { t.box_border });
        }

        let mut text_rc = RECT {
            left: box_rc.right + sc(8),
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        };
        DrawTextW(hdc, wide(&text).as_ptr(), -1, &mut text_rc, 0x4 | 0x20); // VCENTER | SINGLELINE

        if focused {
            let f = RECT {
                left: text_rc.left - sc(2),
                top: rc.top + sc(1),
                right: rc.right,
                bottom: rc.bottom - sc(1),
            };
            DrawFocusRect(hdc, &f);
        }
    } else {
        let bg = if pressed { t.btn_pressed } else { t.btn_bg };
        fill_rect(hdc, &rc, bg);
        frame_rect(hdc, &rc, t.btn_border);

        let mut text_rc = rc;
        if id == ID_BTN_GEAR {
            // Шестерёнка: символ U+2699 шрифтом Segoe UI Symbol (рисуется цветом текста темы)
            let gear_font = make_font_face("Segoe UI Symbol", 12, false);
            let prev_font = SelectObject(hdc, gear_font);
            DrawTextW(hdc, wide("\u{2699}").as_ptr(), -1, &mut text_rc, 0x1 | 0x4 | 0x20);
            SelectObject(hdc, prev_font);
            DeleteObject(gear_font);
        } else {
            DrawTextW(hdc, wide(&text).as_ptr(), -1, &mut text_rc, 0x1 | 0x4 | 0x20); // CENTER | VCENTER | SINGLELINE
        }

        if focused {
            let f = RECT {
                left: rc.left + sc(3),
                top: rc.top + sc(3),
                right: rc.right - sc(3),
                bottom: rc.bottom - sc(3),
            };
            DrawFocusRect(hdc, &f);
        }
    }

    SelectObject(hdc, old_font);
}

unsafe extern "system" fn gui_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            GUI_HWND.store(hwnd as isize, Ordering::Relaxed);
            create_controls(hwnd);
            refresh_ui();
            0
        }
        WM_ERASEBKGND => {
            if let Some(t) = THEME.get() {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, t.bg_brush as HBRUSH);
                1
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(t) = THEME.get() {
                let is_link = UI.get().map(|u| u.link == lparam as isize).unwrap_or(false);
                SetTextColor(wparam as HDC, if is_link { t.link } else { t.text });
                SetBkColor(wparam as HDC, t.bg);
                t.bg_brush as LRESULT
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CTLCOLOREDIT => {
            if let Some(t) = THEME.get() {
                SetTextColor(wparam as HDC, t.text);
                SetBkColor(wparam as HDC, if t.dark { rgb(45, 45, 45) } else { rgb(255, 255, 255) });
                t.edit_brush as LRESULT
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DRAWITEM => {
            draw_item(lparam);
            1
        }
        WM_SETCURSOR => {
            let over_link = UI.get().map(|u| u.link == wparam as isize).unwrap_or(false);
            if over_link && (lparam & 0xFFFF) == 1 {
                SetCursor(LoadCursorW(null_mut(), 32649usize as *const u16)); // IDC_HAND
                1
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_COMMAND => {
            on_command(wparam);
            0
        }
        WM_CLOSE => {
            sync_from_controls();
            close_settings_window();
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            close_settings_window();
            if let Some(ui) = UI.get() {
                DeleteObject(ui.font as *mut c_void);
                DeleteObject(ui.font_link as *mut c_void);
            }
            if let Some(t) = THEME.get() {
                DeleteObject(t.bg_brush as *mut c_void);
                DeleteObject(t.edit_brush as *mut c_void);
            }
            UI.set(None);
            THEME.set(None);
            GUI_HWND.store(0, Ordering::Relaxed);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ───────────────────────── окно настроек ─────────────────────────

unsafe fn close_settings_window() {
    let st = SETTINGS_HWND.load(Ordering::Relaxed);
    if st != 0 {
        DestroyWindow(st as HWND);
    }
}

unsafe fn toggle_autostart(ctrl: isize) {
    let want = !check_state(ID_CHK_AUTOSTART);
    match set_autostart(want) {
        Ok(()) => {
            {
                let mut g = gui();
                g.cfg.autostart = want;
                g.status = if want {
                    "Автозапуск включён.".to_string()
                } else {
                    "Автозапуск выключен.".to_string()
                };
            }
            persist_gui();
            log(if want { "Автозапуск включён" } else { "Автозапуск выключен" });
            if let Some(sui) = SETTINGS_UI.get() {
                EnableWindow(sui.chk_autostart_window as HWND, if want { 1 } else { 0 });
                invalidate(sui.chk_autostart_window);
            }
        }
        Err(e) => {
            log(&e);
            set_status(e);
        }
    }
    invalidate(ctrl);
    refresh_ui();
}

unsafe fn create_settings_controls(hwnd: HWND) {
    let font = make_font(false);
    let autostart_on = gui().cfg.autostart;

    let chk_autostart = checkbox(
        hwnd,
        font,
        "Автозапуск с Windows (запуск программы в трей)",
        (16, 16, 368, 20),
        ID_CHK_AUTOSTART,
    );
    // Зависит от автозапуска: без него недоступна (серая)
    let chk_autostart_window = checkbox(
        hwnd,
        font,
        "Открывать окно при автозапуске",
        (40, 44, 344, 20),
        ID_CHK_AUTOSTART_WINDOW,
    );
    EnableWindow(chk_autostart_window as HWND, if autostart_on { 1 } else { 0 });

    let chk_autoupd = checkbox(
        hwnd,
        font,
        "Автообновление zapret и tgwsproxy (с GitHub)",
        (16, 72, 368, 20),
        ID_CHK_AUTOUPD,
    );
    let chk_restart = checkbox(hwnd, font, "Автоперезапуск при падении", (16, 100, 368, 20), ID_CHK_RESTART);
    let chk_hide_console = checkbox(
        hwnd,
        font,
        "Скрывать окно консоли zapret",
        (16, 128, 368, 20),
        ID_CHK_HIDE_CONSOLE,
    );
    let chk_notify = checkbox(hwnd, font, "Уведомления", (16, 156, 368, 20), ID_CHK_NOTIFY);
    let chk_appupd = checkbox(
        hwnd,
        font,
        "Проверять обновления программы",
        (16, 184, 368, 20),
        ID_CHK_APPUPD,
    );

    label(
        hwnd,
        font,
        &format!("Версия программы: {APP_VERSION}"),
        (16, 216, 368, 18),
    );
    button(hwnd, font, "Проверить обновление", (16, 240, 200, 28), ID_BTN_CHECK_APP);
    button(hwnd, font, "Закрыть", (288, 240, 96, 28), ID_BTN_SETTINGS_CLOSE);

    SETTINGS_UI.set(Some(SettingsUi {
        chk_autostart,
        chk_autoupd,
        chk_restart,
        chk_notify,
        chk_appupd,
        chk_autostart_window,
        chk_hide_console,
        font: font as isize,
    }));
}

unsafe fn on_settings_command(hwnd: HWND, wparam: WPARAM) {
    let id = (wparam & 0xFFFF) as i32;
    let code = ((wparam >> 16) & 0xFFFF) as u32;
    let Some(ui) = SETTINGS_UI.get() else {
        return;
    };

    match id {
        ID_CHK_AUTOSTART if code == BN_CLICKED => toggle_autostart(ui.chk_autostart),
        ID_CHK_AUTOUPD if code == BN_CLICKED => toggle_flag(id, ui.chk_autoupd),
        ID_CHK_RESTART if code == BN_CLICKED => toggle_flag(id, ui.chk_restart),
        ID_CHK_NOTIFY if code == BN_CLICKED => toggle_flag(id, ui.chk_notify),
        ID_CHK_APPUPD if code == BN_CLICKED => toggle_flag(id, ui.chk_appupd),
        ID_CHK_AUTOSTART_WINDOW if code == BN_CLICKED => toggle_flag(id, ui.chk_autostart_window),
        ID_CHK_HIDE_CONSOLE if code == BN_CLICKED => toggle_flag(id, ui.chk_hide_console),
        ID_BTN_CHECK_APP if code == BN_CLICKED => {
            thread::spawn(|| run_self_update_check(true));
        }
        ID_BTN_SETTINGS_CLOSE if code == BN_CLICKED => {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        2 => {
            // IDCANCEL — клавиша Esc
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        _ => {}
    }
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            SETTINGS_HWND.store(hwnd as isize, Ordering::Relaxed);
            create_settings_controls(hwnd);
            0
        }
        WM_ERASEBKGND => {
            if let Some(t) = THEME.get() {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, t.bg_brush as HBRUSH);
                1
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DRAWITEM => {
            draw_item(lparam);
            1
        }
        WM_CTLCOLORSTATIC => {
            if let Some(t) = THEME.get() {
                SetTextColor(wparam as HDC, t.text);
                SetBkColor(wparam as HDC, t.bg);
                t.bg_brush as LRESULT
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_COMMAND => {
            on_settings_command(hwnd, wparam);
            0
        }
        WM_CLOSE => {
            // Возвращаем доступность главному окну до уничтожения настроек, чтобы фокус не ушёл в другое приложение
            let owner = GUI_HWND.load(Ordering::Relaxed);
            if owner != 0 {
                EnableWindow(owner as HWND, 1);
            }
            DestroyWindow(hwnd);
            if owner != 0 {
                SetForegroundWindow(owner as HWND);
            }
            0
        }
        WM_DESTROY => {
            if let Some(ui) = SETTINGS_UI.get() {
                DeleteObject(ui.font as *mut c_void);
            }
            SETTINGS_UI.set(None);
            SETTINGS_HWND.store(0, Ordering::Relaxed);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Открывает окно настроек поверх главного (главное на время настроек недоступно).
unsafe fn open_settings_window(parent: HWND) {
    let existing = SETTINGS_HWND.load(Ordering::Relaxed);
    if existing != 0 {
        SetForegroundWindow(existing as HWND);
        return;
    }
    let Some(t) = THEME.get() else {
        return;
    };

    let hinst = GetModuleHandleW(null());
    let class = wide(SETTINGS_CLASS);
    let icon = load_app_icon(false);
    let icon_small = load_app_icon(true);

    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: 0x0003, // CS_HREDRAW | CS_VREDRAW
        lpfnWndProc: Some(settings_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: icon,
        hCursor: LoadCursorW(null_mut(), 32512usize as *const u16), // IDC_ARROW
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
        hIconSm: icon_small,
    };
    RegisterClassExW(&wc);

    let style: u32 = 0x00C0_0000 | 0x0008_0000; // CAPTION | SYSMENU
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: sc(SETTINGS_W),
        bottom: sc(SETTINGS_H),
    };
    AdjustWindowRectEx(&mut rc, style, 0, 0);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    // По центру главного окна
    let mut prc: RECT = std::mem::zeroed();
    GetWindowRect(parent, &mut prc);
    let x = prc.left + ((prc.right - prc.left) - w) / 2;
    let y = prc.top + ((prc.bottom - prc.top) - h) / 2;

    let title = wide("Настройки");
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        title.as_ptr(),
        style,
        x,
        y,
        w,
        h,
        parent,
        null_mut(),
        hinst,
        null(),
    );
    if hwnd.is_null() {
        return;
    }

    let flag: i32 = if t.dark { 1 } else { 0 };
    DwmSetWindowAttribute(hwnd, 20, &flag as *const i32 as *const c_void, 4);
    DwmSetWindowAttribute(hwnd, 19, &flag as *const i32 as *const c_void, 4);

    EnableWindow(parent, 0);
    ShowWindow(hwnd, 5); // SW_SHOW
    UpdateWindow(hwnd);
    SetForegroundWindow(hwnd);
}

/// Иконка приложения из ресурсов exe нужного размера (большая — для Alt+Tab/панели задач, малая — для заголовка окна).
unsafe fn load_app_icon(small: bool) -> *mut c_void {
    let hinst = GetModuleHandleW(null());
    let metric = if small { 49 } else { 11 }; // SM_CXSMICON / SM_CXICON
    let size = GetSystemMetrics(metric);
    let icon = LoadImageW(hinst, 1usize as *const u16, 1, size, size, 0); // IMAGE_ICON
    if icon.is_null() {
        LoadIconW(null_mut(), 32512usize as *const u16) // IDI_APPLICATION
    } else {
        icon
    }
}

/// Создаёт окно (или выводит уже открытое на передний план). Вызывать только из главного потока.
unsafe fn open_gui_window() {
    let existing = GUI_HWND.load(Ordering::Relaxed);
    if existing != 0 {
        let settings = SETTINGS_HWND.load(Ordering::Relaxed);
        if settings != 0 {
            SetForegroundWindow(settings as HWND);
            return;
        }
        ShowWindow(existing as HWND, 9); // SW_RESTORE
        SetForegroundWindow(existing as HWND);
        return;
    }

    let dark = system_uses_dark();
    THEME.set(Some(make_theme(dark)));

    let hinst = GetModuleHandleW(null());
    let class = wide(GUI_CLASS);
    let icon = load_app_icon(false);
    let icon_small = load_app_icon(true);

    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: 0x0003, // CS_HREDRAW | CS_VREDRAW
        lpfnWndProc: Some(gui_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: icon,
        hCursor: LoadCursorW(null_mut(), 32512usize as *const u16), // IDC_ARROW
        hbrBackground: null_mut(), // фон рисуем сами (WM_ERASEBKGND) в цвете темы
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
        hIconSm: icon_small,
    };
    RegisterClassExW(&wc); // повторная регистрация вернёт 0 — это нормально

    let mut rc = RECT {
        left: 0,
        top: 0,
        right: sc(CLIENT_W),
        bottom: sc(CLIENT_H),
    };
    AdjustWindowRectEx(&mut rc, MAIN_STYLE, 0, 0);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let x = ((GetSystemMetrics(0) - w) / 2).max(0);
    let y = ((GetSystemMetrics(1) - h) / 2).max(0);

    let title = wide("TGWS + Zapret Launcher");
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        title.as_ptr(),
        MAIN_STYLE,
        x,
        y,
        w,
        h,
        null_mut(),
        null_mut(),
        hinst,
        null(),
    );
    if hwnd.is_null() {
        if let Some(t) = THEME.get() {
            DeleteObject(t.bg_brush as *mut c_void);
            DeleteObject(t.edit_brush as *mut c_void);
        }
        THEME.set(None);
        return;
    }

    // Тёмный заголовок окна (20 — Win10 20H1+/Win11, 19 — более ранние сборки Win10)
    let flag: i32 = if dark { 1 } else { 0 };
    DwmSetWindowAttribute(hwnd, 20, &flag as *const i32 as *const c_void, 4);
    DwmSetWindowAttribute(hwnd, 19, &flag as *const i32 as *const c_void, 4);

    ShowWindow(hwnd, 5); // SW_SHOW
    UpdateWindow(hwnd);
    SetForegroundWindow(hwnd);
}

/// Невидимое окно-контроллер: принимает команды из потоков и от второго запуска программы.
unsafe extern "system" fn ctl_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_APP_OPEN => {
            open_gui_window();
            0
        }
        WM_APP_REFRESH => {
            refresh_ui();
            0
        }
        WM_APP_QUIT => {
            let g = GUI_HWND.load(Ordering::Relaxed);
            if g != 0 {
                sync_from_controls();
                close_settings_window();
                DestroyWindow(g as HWND);
            }
            log("Выход из программы");
            persist_gui();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn create_controller_window() -> HWND {
    let hinst = GetModuleHandleW(null());
    let class = wide(CTL_CLASS);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(ctl_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
        hIconSm: null_mut(),
    };
    RegisterClassExW(&wc);
    // HWND_MESSAGE (-3): окно без интерфейса, только для сообщений
    CreateWindowExW(
        0,
        class.as_ptr(),
        null(),
        0,
        0,
        0,
        0,
        0,
        (-3isize) as HWND,
        null_mut(),
        hinst,
        null(),
    )
}

/// Второй запуск программы просит уже работающий экземпляр открыть окно.
fn signal_existing_instance() {
    unsafe {
        let class = wide(CTL_CLASS);
        let h = FindWindowExW((-3isize) as HWND, null_mut(), class.as_ptr(), null());
        if !h.is_null() {
            PostMessageW(h, WM_APP_OPEN, 0, 0);
        }
    }
}

fn run_message_loop() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            let st = SETTINGS_HWND.load(Ordering::Relaxed);
            if st != 0 && IsDialogMessageW(st as HWND, &msg) != 0 {
                continue;
            }
            let g = GUI_HWND.load(Ordering::Relaxed);
            if g != 0 && IsDialogMessageW(g as HWND, &msg) != 0 {
                continue; // Tab / стрелки / пробел для элементов окна
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// ───────────────────────── запуск приложения ─────────────────────────

fn run_app(autostart_launch: bool, after_update: bool) {
    init_dpi();

    migrate_legacy_config();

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
        if !autostart_launch {
            signal_existing_instance();
        }
        return;
    }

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
    log(if autostart_launch {
        "Запуск программы (автозапуск с Windows)"
    } else {
        "Запуск программы"
    });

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
        }
        if cfg.use_tgws && component_running(Component::Tgws, &file_name_of(&cfg.tgws_file_path)) {
            WANT_TGWS.store(true, Ordering::Relaxed);
        }

        let msg = format!("Программа обновлена до версии {APP_VERSION}.");
        report(msg.clone());
        notify("Обновление программы", &msg);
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
        if real && !autostart_launch {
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

    // Проверка обновления самой программы: через 45 с после старта, затем раз в 12 часов
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(45));
        loop {
            run_self_update_check(false);
            thread::sleep(Duration::from_secs(12 * 3600));
        }
    });

    let tray_menu = Menu::new();
    let item_show = MenuItem::new("Открыть окно", true, None);
    let item_start = MenuItem::new("Запустить выбранное", true, None);
    let item_stop = MenuItem::new("Остановить всё", true, None);
    let item_update = MenuItem::new("Проверить обновления компонентов", true, None);
    let item_selfupd = MenuItem::new("Проверить обновление программы", true, None);
    let item_exit = MenuItem::new("Выход", true, None);

    let id_show = item_show.id().clone();
    let id_start = item_start.id().clone();
    let id_stop = item_stop.id().clone();
    let id_update = item_update.id().clone();
    let id_selfupd = item_selfupd.id().clone();
    let id_exit = item_exit.id().clone();

    let _ = tray_menu.append_items(&[
        &item_show,
        &item_start,
        &item_stop,
        &item_update,
        &item_selfupd,
        &PredefinedMenuItem::separator(),
        &item_exit,
    ]);

    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == id_show {
            post_to_main(WM_APP_OPEN);
        } else if event.id == id_start {
            thread::spawn(do_start);
        } else if event.id == id_stop {
            thread::spawn(do_stop);
        } else if event.id == id_update {
            thread::spawn(|| {
                run_updates(
                    &[Component::Zapret, Component::Tgws],
                    UpdateMode {
                        install_unmanaged: false,
                        respect_flags: false,
                        verbose: true,
                    },
                );
            });
        } else if event.id == id_selfupd {
            thread::spawn(|| run_self_update_check(true));
        } else if event.id == id_exit {
            post_to_main(WM_APP_QUIT);
        }
    }));

    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if matches!(event, TrayIconEvent::DoubleClick { .. }) {
            post_to_main(WM_APP_OPEN);
        }
    }));

    let _tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_menu_on_left_click(false)
        .with_tooltip("TGWS + Zapret Launcher")
        .with_icon(tray_icon())
        .build()
        .ok();

    // Ручной запуск — сразу показываем окно. Автозапуск — тихо в трей (если в настройках не включено «Открывать окно при автозапуске»).
    let show_on_autostart = gui().cfg.autostart_show_window;
    if !autostart_launch || show_on_autostart {
        unsafe { open_gui_window() };
    }

    run_message_loop();
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let autostart_launch = args.iter().any(|a| a == "--autostart");
    let after_update = args.iter().any(|a| a == "--after-update");
    run_app(autostart_launch, after_update);
}
