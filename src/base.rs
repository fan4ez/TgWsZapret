//! Основа: утилиты, журнал, автозапуск, процессы, настройки, запуск компонентов, состояние, автоперезапуск

use super::*;

// ───────────────────────── Утилиты ─────────────────────────

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn hide_console_window(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub(crate) fn exe_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// true — мы первые; false — такой экземпляр уже запущен. Handle живёт до конца процесса.
pub(crate) fn acquire_single_instance(name: &str) -> bool {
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

pub(crate) fn norm_path(s: &str) -> String {
    s.to_lowercase().replace('/', "\\")
}

pub(crate) fn path_under(path: &str, dir: &Path) -> bool {
    let d = norm_path(&dir.display().to_string());
    let prefix = format!("{}\\", d.trim_end_matches('\\'));
    norm_path(path).starts_with(&prefix)
}

pub(crate) fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}

// ───────────────────────── Журнал и уведомления ─────────────────────────

pub(crate) static LOG_DIR: Mutex<String> = Mutex::new(String::new());
pub(crate) static LOG_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn set_log_dir(dir: &str) {
    *LOG_DIR.lock().unwrap_or_else(|e| e.into_inner()) = dir.to_string();
}

/// (год, месяц, день, час, минута, секунда) по местному времени
pub(crate) fn local_time_parts() -> (u16, u16, u16, u16, u16, u16) {
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        (st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond)
    }
}

/// Пишет строку в `<общая папка>\logs\tgwszapret-ГГГГ-ММ-ДД.log` в формате `[ГГГГ-ММ-ДД ЧЧ:ММ:СС] текст`.
/// Нельзя вызывать, пока удерживается блокировка `gui()`.
pub(crate) fn log(msg: &str) {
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
pub(crate) fn prune_old_logs() {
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
pub(crate) fn report(msg: impl Into<String>) {
    let m = msg.into();
    log(&m);
    set_status(m);
}

pub(crate) static NOTIFY_ID: AtomicU32 = AtomicU32::new(0x7000);

pub(crate) fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().collect();
    let n = w.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&w[..n]);
    dst[n] = 0;
}

/// Всплывающее уведомление Windows: на 10 секунд в трее появляется значок программы с сообщением.
pub(crate) fn notify(title: &str, msg: &str) {
    if !gui().cfg.notifications {
        return;
    }
    let hwnd = MAIN_HWND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    let t = translate(title);
    let m = translate(msg);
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

// ───────────────────────── Автозапуск ─────────────────────────

pub(crate) fn run_schtasks(args: &[&str]) -> io::Result<std::process::Output> {
    let mut cmd = Command::new("schtasks");
    cmd.args(args);
    hide_console_window(&mut cmd);
    cmd.output()
}

pub(crate) fn autostart_task_exists() -> bool {
    run_schtasks(&["/Query", "/TN", TASK_NAME])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// true, если задача автозапуска уже указывает на этот exe (тогда её не нужно пересоздавать при каждом запуске).
/// Если вывод schtasks не удалось сопоставить (например, путь с не-ASCII символами), вернёт false —
/// задача просто будет перезаписана.
pub(crate) fn autostart_task_points_here() -> bool {
    let Ok(exe) = env::current_exe() else {
        return false;
    };
    let Ok(out) = run_schtasks(&["/Query", "/TN", TASK_NAME, "/XML"]) else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    String::from_utf8_lossy(&out.stdout)
        .to_lowercase()
        .contains(&exe.display().to_string().to_lowercase())
}

pub(crate) fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub(crate) fn build_task_xml(exe: &str, dir: &str, user: &str) -> String {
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

pub(crate) fn set_autostart(enabled: bool) -> Result<(), String> {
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

// ───────────────────────── Процессы ─────────────────────────

fn find_process(names: &[&str], mut on_match: impl FnMut(u32) -> bool) -> bool {
    let targets: Vec<String> = names
        .iter()
        .filter(|n| !n.trim().is_empty())
        .map(|n| n.to_lowercase())
        .collect();
    if targets.is_empty() {
        return false;
    }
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
                if targets.contains(&name) && on_match(entry.th32ProcessID) {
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

pub(crate) fn any_process_running(names: &[&str]) -> bool {
    find_process(names, |_| true)
}

fn kill_processes(names: &[&str], path: Option<&Path>) -> bool {
    use windows_sys::Win32::System::Threading::{
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };

    let mut terminated = false;
    find_process(names, |pid| {
        if pid == std::process::id() {
            return false;
        }
        unsafe {
            let access = PROCESS_TERMINATE | if path.is_some() {
                PROCESS_QUERY_LIMITED_INFORMATION
            } else {
                0
            };
            let process = OpenProcess(access, 0, pid);
            if process.is_null() {
                return false;
            }
            let path_matches = path.is_none_or(|target| process_matches_path(process, target));
            if path_matches && TerminateProcess(process, 1) != 0 {
                terminated = true;
            }
            CloseHandle(process);
        }
        false
    });
    terminated
}

unsafe fn process_matches_path(process: windows_sys::Win32::Foundation::HANDLE, target: &Path) -> bool {
    use windows_sys::Win32::System::Threading::QueryFullProcessImageNameW;
    let mut image = vec![0; 32_768];
    let mut len = image.len() as u32;
    QueryFullProcessImageNameW(process, 0, image.as_mut_ptr(), &mut len) != 0
        && fs::canonicalize(String::from_utf16_lossy(&image[..len as usize]))
            .is_ok_and(|actual| actual == target)
}

fn custom_program_running(path: &str) -> bool {
    let Ok(target) = fs::canonicalize(path.trim()) else { return false; };
    let name = target.file_name().and_then(|name| name.to_str()).unwrap_or("");
    find_process(&[name], |pid| unsafe {
        let process = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if process.is_null() {
            return false;
        }
        let matches = process_matches_path(process, &target);
        CloseHandle(process);
        matches
    })
}

fn stop_custom_program(cfg: &SavedConfig) -> bool {
    fs::canonicalize(cfg.custom_path.trim()).is_ok_and(|target| {
        let name = target.file_name().and_then(|name| name.to_str()).unwrap_or("");
        kill_processes(&[name], Some(&target))
    })
}

pub(crate) fn is_process_running(exe_name: &str) -> bool {
    any_process_running(&[exe_name])
}

pub(crate) fn stop_windivert_service(service_name: &str) {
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

// ───────────────────────── Конфиг ─────────────────────────

pub(crate) fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct SavedConfig {
    #[serde(default)]
    pub(crate) english: bool,
    #[serde(default)]
    pub(crate) hotkeys: bool,
    #[serde(default)]
    pub(crate) autostart_components: bool,
    #[serde(default = "default_hotkey_bindings")]
    pub(crate) hotkey_bindings: [String; 3],
    pub(crate) default_dir: String,
    pub(crate) zapret_bat_path: String,
    pub(crate) tgws_file_path: String,
    pub(crate) use_zapret: bool,
    pub(crate) use_tgws: bool,
    #[serde(default)]
    pub(crate) autostart: bool,
    #[serde(default = "default_true")]
    pub(crate) auto_update: bool,
    #[serde(default)]
    pub(crate) zapret_version: String,
    #[serde(default)]
    pub(crate) tgws_version: String,
    #[serde(default = "default_true")]
    pub(crate) auto_restart: bool,
    #[serde(default = "default_true")]
    pub(crate) notifications: bool,
    #[serde(default = "default_true")]
    pub(crate) check_app_updates: bool,
    #[serde(default)]
    pub(crate) skipped_app_version: String,
    #[serde(default = "default_true")]
    pub(crate) hide_console: bool,
    #[serde(default)]
    pub(crate) autostart_show_window: bool,
    /// None — тема как в Windows; Some(true/false) — тёмная/светлая тема
    #[serde(default)]
    pub(crate) dark_mode: Option<bool>,
    /// Имя .bat последней удачно подобранной стратегии (при следующем подборе проверяется первой)
    #[serde(default)]
    pub(crate) last_strategy: String,
    /// Полностью чёрный фон в тёмной теме (для OLED-мониторов)
    #[serde(default)]
    pub(crate) oled: bool,
    /// Выбранная цветовая тема. Пустое значение сохраняет совместимость со старыми конфигурациями.
    #[serde(default)]
    pub(crate) theme: String,
    #[serde(default)]
    pub(crate) roblox_dns: bool,
    /// Останавливать zapret при включении VPN
    #[serde(default)]
    pub(crate) vpn_pause: bool,
    /// Запускать zapret снова после отключения VPN
    #[serde(default = "default_true")]
    pub(crate) vpn_resume: bool,
    /// Следить за доступностью сайтов и предлагать подбор стратегии
    #[serde(default)]
    pub(crate) site_watch: bool,
    #[serde(default)]
    pub(crate) zapret_prev_version: String,
    #[serde(default)]
    pub(crate) tgws_prev_version: String,
    #[serde(default)]
    pub(crate) zapret_prev_path: String,
    #[serde(default)]
    pub(crate) tgws_prev_path: String,
    /// Версии, с которых откатились: автообновление их пропускает
    #[serde(default)]
    pub(crate) zapret_skip_version: String,
    #[serde(default)]
    pub(crate) tgws_skip_version: String,
    /// Показывать слот своей программы в главном окне.
    #[serde(default)]
    pub(crate) custom_enabled: bool,
    /// Независимая галочка запуска. В старых конфигах отсутствует (выкл.).
    #[serde(default)]
    pub(crate) custom_selected: bool,
    #[serde(default)]
    pub(crate) custom_path: String,
    #[serde(default)]
    pub(crate) custom_args: String,
    /// Задержка после запуска zapret, секунд
    #[serde(default = "default_custom_delay")]
    pub(crate) custom_delay: u32,
    /// Запускать с правами администратора (по умолчанию — без повышения прав)
    #[serde(default)]
    pub(crate) custom_admin: bool,
    /// Закрывать свою программу при «Остановить всё»
    #[serde(default)]
    pub(crate) custom_stop: bool,
}

pub(crate) fn default_hotkey_bindings() -> [String; 3] {
    ["Ctrl+Alt+F9", "Ctrl+Alt+F10", "Ctrl+Alt+F11"].map(str::to_string)
}

pub(crate) fn default_custom_delay() -> u32 {
    5
}

impl Default for SavedConfig {
    fn default() -> Self {
        Self {
            english: false,
            hotkeys: false,
            autostart_components: false,
            hotkey_bindings: default_hotkey_bindings(),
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
            dark_mode: None,
            last_strategy: String::new(),
            oled: false,
            theme: String::new(),
            roblox_dns: false,
            vpn_pause: false,
            vpn_resume: true,
            site_watch: false,
            zapret_prev_version: String::new(),
            tgws_prev_version: String::new(),
            zapret_prev_path: String::new(),
            tgws_prev_path: String::new(),
            zapret_skip_version: String::new(),
            tgws_skip_version: String::new(),
            custom_enabled: false,
            custom_selected: false,
            custom_path: String::new(),
            custom_args: String::new(),
            custom_delay: 5,
            custom_admin: false,
            custom_stop: false,
        }
    }
}

pub(crate) fn config_path() -> PathBuf {
    Path::new(CONFIG_DIR).join(CONFIG_FILE_NAME)
}

pub(crate) fn read_config(path: &Path) -> Option<SavedConfig> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<SavedConfig>(&text).ok())
}

pub(crate) fn load_config() -> SavedConfig {
    read_config(&config_path()).unwrap_or_default()
}

pub(crate) fn save_config(cfg: &SavedConfig) {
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
pub(crate) fn migrate_legacy_config() {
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

pub(crate) fn tray_icon() -> Icon {
    let size = unsafe { GetSystemMetrics(49) }.max(16) as u32; // SM_CXSMICON
    Icon::from_resource(1, Some((size, size))).unwrap_or_else(|_| build_tray_icon_image())
}

pub(crate) fn build_tray_icon_image() -> Icon {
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

// ───────────────────────── Компоненты: запуск / остановка ─────────────────────────

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Component {
    Zapret,
    Tgws,
}

impl Component {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Component::Zapret => "zapret",
            Component::Tgws => "tgwsproxy",
        }
    }
    pub(crate) fn dir_name(self) -> &'static str {
        self.label()
    }
    pub(crate) fn repo(self) -> &'static str {
        match self {
            Component::Zapret => "Flowseal/zapret-discord-youtube",
            Component::Tgws => "Flowseal/tg-ws-proxy",
        }
    }
}

pub(crate) fn work_dir_for(default_dir: &str, target_path: &str) -> PathBuf {
    Path::new(target_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default_dir))
}

/// Скрывать консольное окно zapret (настройка «Скрывать окно консоли zapret»).
pub(crate) static HIDE_CONSOLE: AtomicBool = AtomicBool::new(true);

pub(crate) unsafe extern "system" fn hide_zapret_window_proc(hwnd: HWND, _lparam: LPARAM) -> i32 {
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
pub(crate) fn spawn_console_hider() {
    thread::spawn(|| {
        for _ in 0..40 {
            unsafe {
                EnumWindows(Some(hide_zapret_window_proc), 0);
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}

pub(crate) fn launch_component(comp: Component, default_dir: &str, path: &str) -> Result<(), String> {
    let work_dir = work_dir_for(default_dir, path);
    match comp {
        Component::Zapret => {
            if vpn_blocks_zapret() {
                return Err("запуск приостановлен из-за активного VPN".into());
            }
            // raw_arg + двойные кавычки: иначе cmd ломается на путях вида "general (ALT).bat"
            let mut cmd = Command::new("cmd");
            cmd.raw_arg(format!("/D /C \"\"{path}\"\"")).current_dir(work_dir);
            hide_console_window(&mut cmd);
            let child = cmd.spawn().map_err(|e| e.to_string())?;
            mark_launched(comp, child);
            if HIDE_CONSOLE.load(Ordering::Relaxed) {
                spawn_console_hider();
            }
        }
        Component::Tgws => {
            let mut cmd = Command::new(path);
            cmd.current_dir(work_dir);
            hide_console_window(&mut cmd);
            let child = cmd.spawn().map_err(|e| e.to_string())?;
            mark_launched(comp, child);
        }
    }
    Ok(())
}

struct ComponentLaunch {
    child: std::process::Child,
    started_at: Instant,
}

static LAUNCHED: Mutex<[Option<ComponentLaunch>; 2]> = Mutex::new([None, None]);

pub(crate) fn comp_index(comp: Component) -> usize {
    match comp {
        Component::Zapret => 0,
        Component::Tgws => 1,
    }
}

fn mark_launched(comp: Component, child: std::process::Child) {
    LAUNCHED.lock().unwrap_or_else(|e| e.into_inner())[comp_index(comp)] =
        Some(ComponentLaunch { child, started_at: Instant::now() });
}

fn stop_launched(comp: Component) -> bool {
    let launch = LAUNCHED.lock().unwrap_or_else(|e| e.into_inner())[comp_index(comp)].take();
    let Some(mut launch) = launch else { return false; };
    if matches!(launch.child.try_wait(), Ok(Some(_))) || launch.child.kill().is_err() {
        return false;
    }
    let _ = launch.child.wait();
    true
}

fn recently_launched(comp: Component) -> bool {
    LAUNCHED.lock().unwrap_or_else(|e| e.into_inner())[comp_index(comp)]
        .as_ref()
        .is_some_and(|launch| launch.started_at.elapsed() < Duration::from_secs(8))
}

/// Запущен сейчас или только что запускался (процесс мог ещё не появиться).
pub(crate) fn component_active(comp: Component, tgws_name: &str) -> bool {
    component_running(comp, tgws_name) || recently_launched(comp)
}

/// Процессы обхода zapret: winws.exe (zapret 1.x), winws64.exe и winws2.exe (zapret 2.x, ядро Lua).
pub(crate) const ZAPRET_PROCESSES: [&str; 3] = ["winws.exe", "winws64.exe", "winws2.exe"];

pub(crate) fn component_running(comp: Component, tgws_name: &str) -> bool {
    match comp {
        Component::Zapret => any_process_running(&ZAPRET_PROCESSES),
        Component::Tgws => is_process_running(tgws_name),
    }
}

pub(crate) fn stop_component(comp: Component, tgws_name: &str) -> bool {
    let stopped_child = stop_launched(comp);
    let stopped_by_name = match comp {
        Component::Zapret => {
            let killed = kill_processes(&ZAPRET_PROCESSES, None);
            stop_windivert_service("windivert");
            stop_windivert_service("windivert14");
            killed
        }
        Component::Tgws => {
            kill_processes(&[tgws_name, "TgWsProxy_windows.exe"], None)
        }
    };
    stopped_child || stopped_by_name
}

pub(crate) struct StartOutcome {
    pub(crate) message: String,
    pub(crate) zapret_ok: bool,
    pub(crate) tgws_ok: bool,
}

pub(crate) fn start_failed(message: impl Into<String>) -> StartOutcome {
    StartOutcome {
        message: message.into(),
        zapret_ok: false,
        tgws_ok: false,
    }
}

pub(crate) fn custom_launch_selected(cfg: &SavedConfig) -> bool {
    cfg.custom_enabled && cfg.custom_selected
}

pub(crate) fn start_selected(cfg: &SavedConfig) -> StartOutcome {
    let custom_selected = custom_launch_selected(cfg);
    let vpn_blocked = cfg.use_zapret && vpn_blocks_zapret();
    if vpn_blocked && (component_active(Component::Zapret, "") || WANT_ZAPRET.load(Ordering::Relaxed)) {
        // Если VPN включили до нажатия «Запустить», не оставляем уже работающий
        // zapret ждать следующего прохода фонового монитора.
        stop_component(Component::Zapret, "");
        WANT_ZAPRET.store(false, Ordering::Relaxed);
        PAUSED_BY_VPN.store(true, Ordering::Relaxed);
        roblox::stop_dns_fallback();
    }
    if !cfg.use_zapret && !cfg.use_tgws && !custom_selected {
        return start_failed("Ничего не выбрано: отметь хотя бы один компонент.");
    }

    if custom_selected && (cfg.custom_path.trim().is_empty() || !Path::new(&cfg.custom_path).is_file()) {
        return start_failed("Укажи существующий файл своей программы.");
    }

    if cfg.use_zapret && !vpn_blocked {
        if cfg.zapret_bat_path.trim().is_empty() {
            return start_failed("Укажи путь к .bat файлу zapret (или нажми «Скачать / обновить zapret»).");
        }
        if !Path::new(&cfg.zapret_bat_path).is_file() {
            return start_failed(format!("Не найден батник zapret: {}", cfg.zapret_bat_path));
        }
        let zapret_root = work_dir_for(&cfg.default_dir, &cfg.zapret_bat_path);
        if zapret_root.is_dir() {
            if let Err(error) = ensure_extra_hosts(&zapret_root) {
                log(&format!("Не удалось обновить списки Discord и SoundCloud: {error}"));
            }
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

    if cfg.use_zapret && !vpn_blocked {
        if component_active(Component::Zapret, "") {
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
        if component_active(Component::Tgws, &name) {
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

    let mut message = match (started.is_empty(), already.is_empty()) {
        (false, true) => format!("Запущено: {}", started.join(" + ")),
        (false, false) => format!("Запущено: {}. Уже запущен: {}", started.join(" + "), already.join(" + ")),
        (true, false) => {
            if already.len() == 1 {
                format!("{} уже запущен.", already[0])
            } else {
                format!("{} уже запущены.", already.join(" и "))
            }
        }
        (true, true) if custom_selected || vpn_blocked => String::new(),
        (true, true) => "Нечего запускать.".to_string(),
    };

    if custom_selected && !cfg.custom_path.trim().is_empty() {
        schedule_custom_launch(cfg);
        if !message.is_empty() { message.push_str(". "); }
        message.push_str(&format!("Своя программа: запуск через {} с", cfg.custom_delay));
    }
    if vpn_blocked {
        if !message.is_empty() { message.push_str(" | "); }
        message.push_str("zapret приостановлен из-за активного VPN.");
    }

    StartOutcome {
        message,
        zapret_ok,
        tgws_ok,
    }
}

pub(crate) fn stop_all(cfg: &SavedConfig) -> String {
    let name = file_name_of(&cfg.tgws_file_path);
    stop_component(Component::Tgws, &name);
    stop_component(Component::Zapret, "");
    if cfg.custom_enabled && cfg.custom_stop && !cfg.custom_path.trim().is_empty() {
        stop_custom_program(cfg);
    }
    "Остановка выполнена.".to_string()
}

// ───────────────────────── Общее состояние приложения ─────────────────────────

pub(crate) struct AppState {
    pub(crate) cfg: SavedConfig,
    pub(crate) status: String,
    pub(crate) busy: bool,
}

pub(crate) static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

pub(crate) fn gui() -> MutexGuard<'static, AppState> {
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

pub(crate) static CONFIG_SAVE_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn persist_gui() {
    let _save = CONFIG_SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = gui().cfg.clone();
    set_log_dir(&cfg.default_dir);
    HIDE_CONSOLE.store(cfg.hide_console, Ordering::Relaxed);
    save_config(&cfg);
}

pub(crate) fn set_status(msg: impl Into<String>) {
    gui().status = msg.into();
}

// Сообщения скрытого окна-контроллера (живёт всё время работы процесса, принимает команды от потоков)
pub(crate) const WM_APP_REFRESH: u32 = 0x8000 + 1;
pub(crate) const WM_APP_OPEN: u32 = 0x8000 + 2;
pub(crate) const WM_APP_QUIT: u32 = 0x8000 + 3;
pub(crate) const WM_APP_TRAYMENU: u32 = 0x8000 + 4;

pub(crate) static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
pub(crate) static GUI_HWND: AtomicIsize = AtomicIsize::new(0);

pub(crate) fn post_to_main(msg: u32) {
    let h = MAIN_HWND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            PostMessageW(h as HWND, msg, 0, 0);
        }
    }
}

pub(crate) fn post_refresh() {
    post_to_main(WM_APP_REFRESH);
}

pub(crate) struct UpdateMode {
    pub(crate) install_unmanaged: bool,
    pub(crate) respect_flags: bool,
    pub(crate) verbose: bool,
}

/// Выполняется в фоновом потоке. Статус и прогресс видны в окне (если оно открыто).
pub(crate) fn run_updates(comps: &[Component], mode: UpdateMode) {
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
pub(crate) static WANT_ZAPRET: AtomicBool = AtomicBool::new(false);
pub(crate) static WANT_TGWS: AtomicBool = AtomicBool::new(false);
// «Остановить всё» прерывает подбор стратегии
pub(crate) static CANCEL: AtomicBool = AtomicBool::new(false);
pub(crate) static SELECTING: AtomicBool = AtomicBool::new(false);

pub(crate) static START_STOP_LOCK: Mutex<()> = Mutex::new(());
static STOP_GENERATIONS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

pub(crate) fn pause_for_maintenance(comp: Component, name: &str) -> Option<u32> {
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !component_running(comp, name) {
        return None;
    }
    stop_component(comp, name);
    Some(STOP_GENERATIONS[comp_index(comp)].load(Ordering::Relaxed))
}

pub(crate) fn resume_after_maintenance(comp: Component, generation: Option<u32>, dir: &str, path: &str) {
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if generation == Some(STOP_GENERATIONS[comp_index(comp)].load(Ordering::Relaxed))
        && Path::new(path).is_file()
    {
        let _ = launch_component(comp, dir, path);
    }
}

pub(crate) fn do_start() {
    start_with_options(false);
}

pub(crate) fn start_with_options(automatic: bool) {
    start_components(automatic, None);
}

pub(crate) fn start_components(automatic: bool, only: Option<Component>) {
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if SELECTING.load(Ordering::Relaxed) {
        set_status("Идёт подбор стратегии — подожди или нажми «Остановить всё».");
        post_refresh();
        return;
    }
    let mut cfg = {
        let mut g = gui();
        if g.busy {
            drop(g);
            report("Сейчас выполняется другая операция, подожди немного.");
            post_refresh();
            return;
        }
        if automatic && !g.cfg.autostart_components {
            return;
        }
        g.busy = true;
        g.cfg.clone()
    };
    if automatic {
        // Windows logon starts only the selected components, not an arbitrary custom program.
        cfg.custom_enabled = false;
        log("Автозапуск выбранных компонентов");
    }
    if let Some(comp) = only {
        cfg.use_zapret = comp == Component::Zapret;
        cfg.use_tgws = comp == Component::Tgws;
        cfg.custom_enabled = false;
    }
    let out = if automatic {
        // Missing files for one selected component must not prevent starting the other.
        let mut messages = Vec::new();
        let mut zapret_ok = false;
        let mut tgws_ok = false;
        for (z, t) in [(true, false), (false, true)] {
            if (z && !cfg.use_zapret) || (t && !cfg.use_tgws) { continue; }
            let mut one = cfg.clone();
            one.use_zapret = z;
            one.use_tgws = t;
            let out = start_selected(&one);
            zapret_ok |= out.zapret_ok;
            tgws_ok |= out.tgws_ok;
            messages.push(out.message);
        }
        StartOutcome { message: if messages.is_empty() { "Нечего запускать.".into() } else { messages.join(" | ") }, zapret_ok, tgws_ok }
    } else { start_selected(&cfg) };
    if only != Some(Component::Tgws) {
        WANT_ZAPRET.store(out.zapret_ok, Ordering::Relaxed);
    }
    if only != Some(Component::Zapret) {
        WANT_TGWS.store(out.tgws_ok, Ordering::Relaxed);
    }
    if out.zapret_ok {
        PAUSED_BY_VPN.store(false, Ordering::Relaxed);
        roblox::start_dns_fallback();
    }
    // Если окна нет (запуск из трея) — сообщаем результат уведомлением
    if GUI_HWND.load(Ordering::Relaxed) == 0 {
        notify("Запуск", &out.message);
    }
    report(out.message);
    gui().busy = false;
    post_refresh();
}

pub(crate) fn do_stop() {
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    CUSTOM_LAUNCH_GENERATION.fetch_add(1, Ordering::SeqCst);
    disable_component_restart(Component::Zapret);
    disable_component_restart(Component::Tgws);
    let cfg = gui().cfg.clone();
    let msg = stop_all(&cfg);
    report(msg);
    post_refresh();
}

// Call while holding START_STOP_LOCK so a restart cannot slip past a manual stop.
fn disable_component_restart(comp: Component) {
    STOP_GENERATIONS[comp_index(comp)].fetch_add(1, Ordering::Relaxed);
    match comp {
        Component::Zapret => {
            CANCEL.store(true, Ordering::Relaxed);
            PAUSED_BY_VPN.store(false, Ordering::Relaxed);
            WANT_ZAPRET.store(false, Ordering::Relaxed);
            roblox::stop_dns_fallback();
        }
        Component::Tgws => WANT_TGWS.store(false, Ordering::Relaxed),
    }
}

pub(crate) fn do_stop_component(comp: Component) {
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let was_pending = comp == Component::Zapret
        && (SELECTING.load(Ordering::Relaxed) || PAUSED_BY_VPN.load(Ordering::Relaxed));
    disable_component_restart(comp);
    let name = file_name_of(&gui().cfg.tgws_file_path);
    let stopped = stop_component(comp, &name);
    let message = if stopped || was_pending { "Остановка запрошена" } else { "Процесс не найден или недоступен" };
    report(format!("{message}: {}", comp.label()));
    post_refresh();
}

pub(crate) fn do_stop_custom() {
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    CUSTOM_LAUNCH_GENERATION.fetch_add(1, Ordering::SeqCst);
    let cfg = gui().cfg.clone();
    let stopped = !cfg.custom_path.trim().is_empty() && stop_custom_program(&cfg);
    report(if stopped { "Своя программа: остановка запрошена." }
        else { "Своя программа: отложенный запуск отменён. Запущенный процесс не найден или недоступен." });
    post_refresh();
}

// ───────────────────────── Автоперезапуск при падении ─────────────────────────

pub(crate) fn watchdog_loop() {
    let mut history: [Vec<Instant>; 2] = [Vec::new(), Vec::new()];
    loop {
        thread::sleep(Duration::from_secs(10));

        // Ничего не запущено через программу — контролировать нечего (не копируем конфиг и не берём блокировку)
        if !WANT_ZAPRET.load(Ordering::Relaxed) && !WANT_TGWS.load(Ordering::Relaxed) {
            continue;
        }

        for (idx, comp) in [Component::Zapret, Component::Tgws].into_iter().enumerate() {
            let operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let cfg = {
                let g = gui();
                if g.busy || !g.cfg.auto_restart {
                    break;
                }
                g.cfg.clone()
            };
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
            if !want || (comp == Component::Zapret && cfg.vpn_pause && VPN_ACTIVE.load(Ordering::Relaxed))
                || component_running(comp, &name)
            {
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

            let result = launch_component(comp, &cfg.default_dir, &path);
            drop(operation);
            match result {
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

// ───────────────────────── VPN: приостановка zapret ─────────────────────────

/// zapret остановлен программой из-за включённого VPN (и будет возвращён после его отключения)
pub(crate) static PAUSED_BY_VPN: AtomicBool = AtomicBool::new(false);
/// Интернет-трафик сейчас идёт через VPN
pub(crate) static VPN_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Признаки VPN-адаптера в его описании.
pub(crate) const VPN_HINTS: &[&str] = &[
    "wintun",
    "wireguard",
    "amnezia",
    "tap-windows",
    "tap-win32",
    "openvpn",
    "nordlynx",
    "nordvpn",
    "expressvpn",
    "protonvpn",
    "proton",
    "mullvad",
    "windscribe",
    "surfshark",
    "warp",
    "tailscale",
    "zerotier",
    "hamachi",
    "radmin",
    "sing-tun",
    "meta tunnel",
    "clash",
    "v2ray",
    "xray",
    "hiddify",
    "outline",
    "vpn",
    "wan miniport (l2tp)",
    "wan miniport (pptp)",
    "wan miniport (sstp)",
    "wan miniport (ikev2)",
];

/// Адаптеры, которые VPN не считаются (виртуальные машины, PPPoE провайдера и т.п.).
pub(crate) const NOT_VPN: &[&str] = &[
    "hyper-v", "vmware", "virtualbox", "vethernet", "loopback", "pppoe", "teredo", "6to4", "isatap", "ip-https",
];

/// Если интернет-трафик идёт через VPN-адаптер, возвращает его описание. Смотрим именно на адаптер, через который
/// идёт маршрут в интернет, а не просто на наличие VPN-адаптеров в системе (иначе были бы ложные срабатывания
/// от Hyper-V, Docker, VirtualBox).
pub(crate) fn detect_vpn() -> Option<String> {
    let mut previous = None;
    for destination in [[1, 1, 1, 1], [8, 8, 8, 8], [9, 9, 9, 9]] {
        let mut index: u32 = 0;
        if unsafe { GetBestInterface(u32::from_ne_bytes(destination), &mut index) } != 0
            || previous == Some(index)
        {
            continue;
        }
        previous = Some(index);
        let mut row: MIB_IFROW = unsafe { std::mem::zeroed() };
        row.dwIndex = index;
        if unsafe { GetIfEntry(&mut row) } != 0 {
            continue;
        }
        // Не учитываем отключённые или неактивные виртуальные адаптеры. Они часто
        // остаются в системе после удаления VPN и давали ложные срабатывания.
        if row.dwOperStatus != 1 { // IF_OPER_STATUS_OPERATIONAL
            continue;
        }
        let len = (row.dwDescrLen as usize).min(row.bDescr.len());
        let raw = String::from_utf8_lossy(&row.bDescr[..len]).to_string();
        let descr = raw.trim_end_matches('\0').trim().to_string();
        if is_vpn_interface(&descr, row.dwType == 131) { // IF_TYPE_TUNNEL
            return Some(if descr.is_empty() { "VPN".to_string() } else { descr });
        }
    }
    detect_system_proxy().or_else(detect_proxy_process)
}

/// Определяет прокси Windows и прокси, переданный через окружение. VPN-клиенты
/// в proxy-режиме часто не создают отдельный сетевой адаптер.
pub(crate) fn detect_system_proxy() -> Option<String> {
    unsafe {
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
        let enabled_name = wide("ProxyEnable");
        let mut enabled: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        let enabled_ok = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            enabled_name.as_ptr(),
            0x10,
            null_mut(),
            &mut enabled as *mut u32 as *mut c_void,
            &mut size,
        ) == 0;
        if enabled_ok && enabled != 0 {
            let proxy_name = wide("ProxyServer");
            let mut buffer = vec![0u16; 2048];
            let mut bytes = (buffer.len() * size_of::<u16>()) as u32;
            if RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                proxy_name.as_ptr(),
                0x2,
                null_mut(),
                buffer.as_mut_ptr() as *mut c_void,
                &mut bytes,
            ) == 0
            {
                let len = (bytes as usize / size_of::<u16>()).saturating_sub(1);
                let value = String::from_utf16_lossy(&buffer[..len.min(buffer.len())])
                    .trim()
                    .to_string();
                if !value.is_empty() {
                    return Some(format!("системный прокси: {value}"));
                }
            }
            return Some("системный прокси включён".to_string());
        }
    }

    for key in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
        if let Ok(value) = env::var(key) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(format!("прокси окружения: {value}"));
            }
        }
    }
    None
}

const PROXY_CORE_PROCESSES: &[(&str, &str)] = &[
    ("xray.exe", "xray"),
    ("v2ray.exe", "v2ray"),
    ("sing-box.exe", "sing-box"),
    ("mihomo.exe", "mihomo"),
    ("clash.exe", "clash"),
    ("clash-meta.exe", "clash-meta"),
    ("tun2socks.exe", "tun2socks"),
    ("hysteria.exe", "hysteria"),
    ("naive.exe", "naiveproxy"),
];

fn detect_proxy_process() -> Option<String> {
    PROXY_CORE_PROCESSES.iter().find_map(|(process, label)| {
        any_process_running(&[*process]).then(|| format!("proxy-клиент: {label}"))
    })
}

fn is_vpn_interface(description: &str, tunnel: bool) -> bool {
    let lower = description.to_lowercase();
    let hinted = VPN_HINTS.iter().any(|k| lower.contains(k));
    let known_tunnel = tunnel && ["wireguard", "wintun", "openvpn", "amnezia", "nordlynx", "tailscale", "sing-tun"]
        .iter()
        .any(|k| lower.contains(k));
    !NOT_VPN.iter().any(|k| lower.contains(k)) && (hinted || known_tunnel)
}

pub(crate) fn vpn_blocks_zapret() -> bool {
    let enabled = gui().cfg.vpn_pause;
    enabled && detect_vpn().is_some()
}

pub(crate) fn vpn_monitor_loop() {
    loop {
        reconcile_vpn();
        thread::sleep(Duration::from_secs(3));
    }
}

pub(crate) fn reconcile_vpn() {
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let detected = detect_vpn();
    VPN_ACTIVE.store(detected.is_some(), Ordering::Relaxed);
    let (pause, resume, busy) = {
        let g = gui();
        (g.cfg.vpn_pause, g.cfg.vpn_resume, g.busy)
    };

    if let Some(name) = detected.filter(|_| pause) {
        if SELECTING.load(Ordering::Relaxed) {
            CANCEL.store(true, Ordering::Relaxed);
        }
        if component_active(Component::Zapret, "") || WANT_ZAPRET.load(Ordering::Relaxed) {
            // Batch-файл может породить winws отдельным процессом. Одного вызова
            // stop_component недостаточно, поэтому ждём фактического завершения
            // и повторяем остановку в течение короткого окна.
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                stop_component(Component::Zapret, "");
                if !component_running(Component::Zapret, "") && !recently_launched(Component::Zapret) {
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }
            if component_running(Component::Zapret, "") {
                report("VPN обнаружен, но процесс zapret ещё не завершился");
                return;
            }
            WANT_ZAPRET.store(false, Ordering::Relaxed);
            PAUSED_BY_VPN.store(true, Ordering::Relaxed);
            roblox::stop_dns_fallback();
            let msg = format!("Включён VPN ({name}): zapret приостановлен");
            report(msg.clone());
            notify("VPN", &msg);
            post_refresh();
        }
    } else if !busy && PAUSED_BY_VPN.swap(false, Ordering::Relaxed) {
        if resume {
            let cfg = gui().cfg.clone();
            let running = component_active(Component::Zapret, "")
                || (Path::new(&cfg.zapret_bat_path).is_file()
                    && launch_component(Component::Zapret, &cfg.default_dir, &cfg.zapret_bat_path).is_ok());
            if running {
                WANT_ZAPRET.store(true, Ordering::Relaxed);
                roblox::start_dns_fallback();
                let msg = "Пауза VPN завершена: zapret запущен снова";
                report(msg);
                notify("VPN", msg);
            } else {
                report("Пауза VPN завершена, но запустить zapret не удалось");
            }
        } else {
            report("Пауза VPN завершена. zapret остаётся выключенным");
        }
        post_refresh();
    }
}

// ───────────────────────── фоновая проверка сайтов ─────────────────────────

/// true, если открылся хотя бы один из ключевых сайтов (Discord, YouTube, SoundCloud).
pub(crate) fn key_sites_ok() -> bool {
    probe_indices(&QUICK_PROBES, 4).iter().any(|ok| *ok)
}

/// Раз в 10 минут проверяет, что при запущенном zapret открываются ключевые сайты. Если не открывается ни один
/// (дважды подряд) — предлагает подобрать стратегию заново. Предложение не чаще раза в 3 часа.
pub(crate) fn site_watch_loop() {
    let mut last_prompt: Option<Instant> = None;
    thread::sleep(Duration::from_secs(120));
    loop {
        thread::sleep(Duration::from_secs(600));

        let (enabled, busy) = {
            let g = gui();
            (g.cfg.site_watch, g.busy)
        };
        if !enabled
            || busy
            || SELECTING.load(Ordering::Relaxed)
            || PAUSED_BY_VPN.load(Ordering::Relaxed)
            || VPN_ACTIVE.load(Ordering::Relaxed)
            || !WANT_ZAPRET.load(Ordering::Relaxed)
            || !component_running(Component::Zapret, "")
        {
            continue;
        }
        if let Some(t) = last_prompt {
            if t.elapsed() < Duration::from_secs(3 * 3600) {
                continue;
            }
        }
        // Нет интернета вообще — это не вина zapret, ничего не предлагаем
        if !probe_url("https://www.msftconnecttest.com/connecttest.txt", 4) {
            continue;
        }
        if key_sites_ok() {
            continue;
        }
        thread::sleep(Duration::from_secs(60));
        if key_sites_ok() {
            continue;
        }

        last_prompt = Some(Instant::now());
        log("Фоновая проверка: при запущенном zapret не открывается ни один ключевой сайт");
        let text = "Похоже, Discord, YouTube и SoundCloud перестали открываться при запущенном zapret (например, после смены провайдера или сети).\n\nПодобрать стратегию заново?";
        if message_box("Проверка сайтов", text, BOX_ASK) == 6 {
            run_autoselect();
        }
    }
}

// ───────────────────────── откат версий ─────────────────────────

pub(crate) fn run_rollback(comp: Component) {
    {
        let mut g = gui();
        if g.busy {
            g.status = "Сейчас выполняется другая операция, подожди немного.".to_string();
            drop(g);
            post_refresh();
            return;
        }
        g.busy = true;
    }
    post_refresh();

    let cfg = gui().cfg.clone();
    set_status(format!("Откатываю {}...", comp.label()));
    post_refresh();

    match rollback_component(comp, &cfg) {
        Ok(r) => {
            {
                let mut g = gui();
                apply_rollback(&mut g.cfg, comp, &r);
                g.status = r.message.clone();
            }
            persist_gui();
            log(&r.message);
            notify("Откат версии", &r.message);
        }
        Err(e) => {
            report(format!("Не удалось откатить {}: {e}", comp.label()));
        }
    }

    gui().busy = false;
    post_refresh();
}

// ───────────────────────── своя программа ─────────────────────────

/// Запускает пользовательскую программу. По умолчанию — без повышения прав (наша программа работает от
/// администратора, а запущенное ею наследует эти права, поэтому здесь запуск идёт через проводник Windows).
pub(crate) fn launch_custom(cfg: &SavedConfig) -> Result<(), String> {
    let path = cfg.custom_path.trim();
    if path.is_empty() || !Path::new(path).is_file() {
        return Err(format!("файл не найден: {path}"));
    }
    let args = cfg.custom_args.trim();
    let work_dir = work_dir_for(&cfg.default_dir, path);

    if cfg.custom_admin {
        let mut cmd = Command::new(path);
        if !args.is_empty() {
            cmd.raw_arg(args);
        }
        cmd.current_dir(work_dir);
        return cmd.spawn().map(|_| ()).map_err(|e| e.to_string());
    }

    let mut cmd = if args.is_empty() {
        let mut c = Command::new("explorer.exe");
        c.arg(path);
        c
    } else {
        // runas /trustlevel:0x20000 — запуск с обычными правами пользователя
        let mut c = Command::new("runas.exe");
        c.raw_arg(format!("/trustlevel:0x20000 \"\"{path}\" {args}\""));
        c
    };
    hide_console_window(&mut cmd);
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Запускает свою программу в фоне через заданную задержку (не блокирует запуск zapret).
pub(crate) static CUSTOM_LAUNCH_GENERATION: AtomicU32 = AtomicU32::new(0);

pub(crate) fn do_start_custom() {
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    CUSTOM_LAUNCH_GENERATION.fetch_add(1, Ordering::SeqCst);
    let cfg = gui().cfg.clone();
    if cfg.custom_enabled {
        report(start_custom(&cfg));
        post_refresh();
    }
}

fn start_custom(cfg: &SavedConfig) -> String {
    if custom_program_running(&cfg.custom_path) {
        return "Своя программа уже запущена.".into();
    }
    match launch_custom(cfg) {
        Ok(()) => "Запуск своей программы запрошен.".into(),
        Err(e) => format!("Не удалось запустить свою программу: {e}"),
    }
}

pub(crate) fn schedule_custom_launch(cfg: &SavedConfig) {
    let generation = CUSTOM_LAUNCH_GENERATION.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    let cfg = cfg.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(cfg.custom_delay as u64));
        let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if CUSTOM_LAUNCH_GENERATION.load(Ordering::SeqCst) != generation { return; }
        { let g = gui(); if !custom_launch_selected(&g.cfg) || g.cfg.custom_path != cfg.custom_path { return; } }
        report(start_custom(&cfg));
        post_refresh();
    });
}

// Current process ages, independent of the launcher window or launcher restarts.
// A missing age means a process was found but its creation time was inaccessible.
pub(crate) fn component_ages(tgws_name: &str, custom_path: &str) -> [(bool, Option<u64>); 3] {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let mut result = [(false, None::<u64>); 3];
    let custom_name = file_name_of(custom_path).to_lowercase();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .ok().map(|d| d.as_secs().saturating_add(11_644_473_600));
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return result; }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let len = e.szExeFile.iter().position(|&x| x == 0).unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                let mut matches = [
                    ZAPRET_PROCESSES.iter().any(|n| name.eq_ignore_ascii_case(n)),
                    name.eq_ignore_ascii_case(tgws_name),
                    !custom_name.is_empty() && name.to_lowercase() == custom_name,
                ];
                if matches.iter().any(|&matched| matched) {
                    let h = OpenProcess(0x1000, 0, e.th32ProcessID); // PROCESS_QUERY_LIMITED_INFORMATION
                    if matches[2] {
                        matches[2] = !h.is_null() && fs::canonicalize(custom_path)
                            .is_ok_and(|target| process_matches_path(h, &target));
                    }
                    let mut age = None;
                    if !h.is_null() {
                        let (mut created, mut exit, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
                        if GetProcessTimes(h, &mut created, &mut exit, &mut kernel, &mut user) != 0 {
                            let ticks = ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
                            age = now.map(|now| now.saturating_sub(ticks / 10_000_000));
                        }
                        CloseHandle(h);
                    }
                    for (state, matched) in result.iter_mut().zip(matches) {
                        if matched {
                            state.0 = true;
                            state.1 = state.1.max(age);
                        }
                    }
                }
                if Process32NextW(snap, &mut e) == 0 { break; }
            }
        }
        CloseHandle(snap);
    }
    result
}

pub(crate) fn format_uptime(seconds: u64) -> String {
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

pub(crate) fn latest_log_text() -> String {
    use std::io::{Seek, SeekFrom};
    let dir = LOG_DIR.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (y, m, d, _, _, _) = local_time_parts();
    let path = Path::new(&dir).join("logs").join(format!("tgwszapret-{y:04}-{m:02}-{d:02}.log"));
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(mut f) = File::open(path) else { return String::new(); };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(128 * 1024);
    if f.seek(SeekFrom::Start(start)).is_err() { return String::new(); }
    let mut data = Vec::new();
    if f.take(128 * 1024).read_to_end(&mut data).is_err() { return String::new(); }
    if start > 0 {
        if let Some(i) = data.iter().position(|&b| b == b'\n') { data.drain(..=i); }
    }
    String::from_utf8_lossy(&data).replace("\r\n", "\n").replace('\n', "\r\n")
}

#[cfg(test)]
mod feature_tests {
    use super::*;
    #[test]
    fn uptime_format() {
        assert_eq!(format_uptime(0), "00:00:00");
        assert_eq!(format_uptime(3661), "01:01:01");
        assert_eq!(format_uptime(90061), "25:01:01");
    }

    #[test]
    fn vpn_adapter_detection_ignores_local_virtual_adapters() {
        assert!(is_vpn_interface("WireGuard Tunnel", false));
        assert!(is_vpn_interface("Company VPN tunnel", true));
        assert!(!is_vpn_interface("Company tunnel driver", true));
        assert!(!is_vpn_interface("Hyper-V Virtual Ethernet Adapter", true));
        assert!(!is_vpn_interface("Intel Ethernet", false));
    }
    #[test]
    fn migration_defaults() {
        let mut value = serde_json::to_value(SavedConfig::default()).unwrap();
        for key in ["english", "hotkeys", "autostart_components", "hotkey_bindings", "custom_selected"] {
            value.as_object_mut().unwrap().remove(key);
        }
        let cfg: SavedConfig = serde_json::from_value(value).unwrap();
        assert_eq!(cfg.hotkey_bindings, default_hotkey_bindings());
        assert!(!cfg.english && !cfg.hotkeys && !cfg.autostart_components);
        assert!(!cfg.custom_enabled && !cfg.custom_selected);
    }
    #[test]
    fn custom_slot_visibility_and_selection_are_independent() {
        let mut cfg = SavedConfig::default();
        cfg.custom_enabled = true;
        assert!(!custom_launch_selected(&cfg));
        cfg.custom_selected = true;
        assert!(custom_launch_selected(&cfg));
        cfg.custom_enabled = false;
        assert!(!custom_launch_selected(&cfg));
    }
}
