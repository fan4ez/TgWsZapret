//! Интерфейс: тема, главное окно, окно настроек

use super::*;

// ───────────────────────── Тема ─────────────────────────

pub(crate) fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

pub(crate) fn system_uses_dark() -> bool {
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
pub(crate) struct Theme {
    mode: ThemeMode,
    pub(crate) dark: bool,
    pub(crate) bg: u32,
    pub(crate) text: u32,
    pub(crate) btn_bg: u32,
    pub(crate) btn_border: u32,
    pub(crate) btn_pressed: u32,
    pub(crate) disabled: u32,
    pub(crate) accent: u32,
    pub(crate) box_bg: u32,
    pub(crate) box_border: u32,
    pub(crate) bg_brush: isize,
    pub(crate) edit_brush: isize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThemeMode {
    Light,
    Dark,
    Oled,
    Mint,
    Indigo,
    Sunset,
    Rose,
}

fn configured_theme(cfg: &SavedConfig) -> Option<ThemeMode> {
    let named = match cfg.theme.trim().to_ascii_lowercase().as_str() {
        "light" => Some(ThemeMode::Light),
        "dark" => Some(ThemeMode::Dark),
        "oled" => Some(ThemeMode::Oled),
        "mint" => Some(ThemeMode::Mint),
        "indigo" => Some(ThemeMode::Indigo),
        "sunset" => Some(ThemeMode::Sunset),
        "rose" => Some(ThemeMode::Rose),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    cfg.dark_mode.map(|dark| match (dark, cfg.oled) {
        (false, _) => ThemeMode::Light,
        (true, false) => ThemeMode::Dark,
        (true, true) => ThemeMode::Oled,
    })
}

fn current_theme() -> ThemeMode {
    let mode = configured_theme(&gui().cfg);
    mode.unwrap_or_else(|| if system_uses_dark() { ThemeMode::Dark } else { ThemeMode::Light })
}

unsafe fn make_theme(mode: ThemeMode) -> Theme {
    let palette = match mode {
        ThemeMode::Light => (false, rgb(244, 246, 249), rgb(255, 255, 255), rgb(0, 0, 0),
            rgb(255, 255, 255), rgb(190, 199, 212), rgb(204, 228, 247), rgb(150, 150, 150),
            rgb(0, 120, 215), rgb(80, 80, 80)),
        ThemeMode::Dark => (true, rgb(25, 28, 34), rgb(37, 42, 50), rgb(240, 240, 240),
            rgb(42, 47, 56), rgb(67, 75, 88), rgb(59, 67, 80), rgb(120, 120, 120),
            rgb(0, 120, 215), rgb(150, 150, 150)),
        ThemeMode::Oled => (true, rgb(0, 0, 0), rgb(12, 12, 12), rgb(240, 240, 240),
            rgb(18, 18, 18), rgb(60, 60, 60), rgb(35, 35, 35), rgb(120, 120, 120),
            rgb(0, 160, 255), rgb(150, 150, 150)),
        ThemeMode::Mint => (true, rgb(18, 34, 32), rgb(25, 49, 45), rgb(237, 255, 249),
            rgb(31, 61, 56), rgb(56, 108, 97), rgb(42, 83, 76), rgb(145, 180, 170),
            rgb(66, 211, 170), rgb(92, 145, 131)),
        ThemeMode::Indigo => (true, rgb(22, 24, 44), rgb(31, 34, 64), rgb(241, 242, 255),
            rgb(44, 48, 85), rgb(82, 90, 153), rgb(57, 63, 110), rgb(145, 148, 185),
            rgb(125, 132, 255), rgb(110, 117, 180)),
        ThemeMode::Sunset => (true, rgb(42, 26, 27), rgb(61, 36, 37), rgb(255, 243, 238),
            rgb(82, 43, 43), rgb(147, 74, 63), rgb(111, 58, 56), rgb(190, 150, 145),
            rgb(255, 137, 102), rgb(172, 100, 91)),
        ThemeMode::Rose => (true, rgb(40, 24, 35), rgb(60, 34, 52), rgb(255, 241, 249),
            rgb(80, 43, 68), rgb(145, 77, 117), rgb(107, 59, 91), rgb(190, 145, 170),
            rgb(242, 117, 181), rgb(172, 96, 142)),
    };
    let (dark, bg, edit_bg, text, btn_bg, btn_border, btn_pressed, disabled, accent, box_border) = palette;
    Theme {
        mode,
        dark,
        bg,
        text,
        btn_bg,
        btn_border,
        btn_pressed,
        disabled,
        accent,
        box_bg: edit_bg,
        box_border,
        bg_brush: CreateSolidBrush(bg) as isize,
        edit_brush: CreateSolidBrush(edit_bg) as isize,
    }
}

thread_local! {
    pub(crate) static THEME: Cell<Option<Theme>> = Cell::new(None);
}

// ───────────────────────── Окно (Win32) ─────────────────────────

pub(crate) const WS_CHILD: u32 = 0x4000_0000;
pub(crate) const WS_VISIBLE: u32 = 0x1000_0000;
pub(crate) const WS_TABSTOP: u32 = 0x0001_0000;
pub(crate) const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
pub(crate) const MAIN_STYLE: u32 = 0x00C0_0000 | 0x0008_0000 | 0x0002_0000; // CAPTION | SYSMENU | MINIMIZEBOX
pub(crate) const BS_OWNERDRAW: u32 = 0x0B;
pub(crate) const ES_AUTOHSCROLL: u32 = 0x80;

pub(crate) const WM_CREATE: u32 = 0x0001;
pub(crate) const WM_DESTROY: u32 = 0x0002;
pub(crate) const WM_ERASEBKGND: u32 = 0x0014;
pub(crate) const WM_CLOSE: u32 = 0x0010;
pub(crate) const WM_SETFONT: u32 = 0x0030;
pub(crate) const WM_GETFONT: u32 = 0x0031;
pub(crate) const WM_DRAWITEM: u32 = 0x002B;
pub(crate) const WM_COMMAND: u32 = 0x0111;
pub(crate) const WM_TIMER: u32 = 0x0113;
pub(crate) const TIMER_STATE: usize = 1;
pub(crate) const WM_CTLCOLOREDIT: u32 = 0x0133;
pub(crate) const WM_CTLCOLORSTATIC: u32 = 0x0138;
pub(crate) const BN_CLICKED: u32 = 0;
pub(crate) const EN_KILLFOCUS: u32 = 0x0200;

pub(crate) const ID_EDIT_DIR: i32 = 101;
pub(crate) const ID_BTN_DIR: i32 = 102;
pub(crate) const ID_BTN_UPD_ZAPRET: i32 = 103;
pub(crate) const ID_BTN_UPD_TGWS: i32 = 104;
const ID_BTN_TELEGRAM: i32 = 105;
pub(crate) const ID_CHK_ZAPRET: i32 = 106;
pub(crate) const ID_CHK_TGWS: i32 = 107;
pub(crate) const ID_CHK_AUTOSTART: i32 = 108;
pub(crate) const ID_CHK_AUTOUPD: i32 = 109;
pub(crate) const ID_EDIT_BAT: i32 = 110;
pub(crate) const ID_BTN_BAT: i32 = 111;
pub(crate) const ID_EDIT_TGWS: i32 = 112;
pub(crate) const ID_BTN_TGWS: i32 = 113;
pub(crate) const ID_BTN_START: i32 = 114;
pub(crate) const ID_BTN_STOP: i32 = 115;
pub(crate) const ID_BTN_SELECT: i32 = 116;
pub(crate) const ID_CHK_RESTART: i32 = 117;
pub(crate) const ID_CHK_NOTIFY: i32 = 118;
pub(crate) const ID_BTN_GEAR: i32 = 119;
pub(crate) const ID_BTN_SETTINGS_CLOSE: i32 = 120;
pub(crate) const ID_CHK_APPUPD: i32 = 121;
pub(crate) const ID_BTN_CHECK_APP: i32 = 122;
pub(crate) const ID_CHK_AUTOSTART_WINDOW: i32 = 123;
pub(crate) const ID_CHK_HIDE_CONSOLE: i32 = 124;
pub(crate) const ID_BTN_THEME: i32 = 125;
pub(crate) const ID_CHK_THEME_AUTO: i32 = 126;

pub(crate) const CLIENT_W: i32 = 600;
const ROW_TOP: i32 = 125;
const ROW_STEP: i32 = 88;
const ROW_HEIGHT: i32 = 78;
pub(crate) const ID_CHK_COMPONENT_AUTO: i32 = 150;
pub(crate) const ID_CHK_HOTKEYS: i32 = 151;
pub(crate) const ID_BTN_LANGUAGE: i32 = 152;
pub(crate) const ID_BTN_LOGS: i32 = 153;
pub(crate) const ID_CHK_CUSTOM: i32 = 154;
pub(crate) const ID_BTN_CUSTOM: i32 = 161;
pub(crate) const ID_EDIT_CUSTOM: i32 = 162;
pub(crate) const ID_BTN_HOTKEY_SAVE: i32 = 163;
pub(crate) const ID_BTN_HOTKEY_RESET: i32 = 164;
pub(crate) const ID_CHK_CUSTOM_SELECTED: i32 = 165;
pub(crate) const ID_BTN_CUSTOM_CLEAR: i32 = 166;
pub(crate) const ID_BTN_STOP_ZAPRET: i32 = 167;
pub(crate) const ID_BTN_STOP_TGWS: i32 = 168;
pub(crate) const ID_BTN_STOP_CUSTOM: i32 = 169;
const ID_CHK_ROBLOX_DNS: i32 = 173;
const ID_CHK_VPN_PAUSE: i32 = 174;
const ID_BTN_START_ZAPRET: i32 = 175;
const ID_BTN_START_TGWS: i32 = 176;
const ID_BTN_START_CUSTOM: i32 = 177;
const ID_BTN_DIAGNOSTICS: i32 = 178;
pub(crate) const ID_BTN_LOG_REFRESH: i32 = 155;
pub(crate) const ID_BTN_LOG_FOLDER: i32 = 156;
pub(crate) const ID_BTN_LOG_CLOSE: i32 = 157;
pub(crate) const ID_BTN_LOG_COPY: i32 = 158;
pub(crate) const ID_BTN_ROLLBACK_ZAPRET: i32 = 159;
pub(crate) const ID_BTN_ROLLBACK_TGWS: i32 = 160;
pub(crate) const SETTINGS_W: i32 = 440;
pub(crate) const SETTINGS_H: i32 = 604;

pub(crate) static DPI: AtomicI32 = AtomicI32::new(96);

pub(crate) fn sc(v: i32) -> i32 {
    (v as i64 * DPI.load(Ordering::Relaxed) as i64 / 96) as i32
}

pub(crate) fn init_dpi() {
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
pub(crate) struct Ui {
    pub(crate) edit_dir: isize,
    pub(crate) edit_bat: isize,
    pub(crate) edit_tgws: isize,
    pub(crate) chk_zapret: isize,
    pub(crate) chk_tgws: isize,
    pub(crate) btn_select: isize,
    pub(crate) btn_upd_zapret: isize,
    pub(crate) btn_upd_tgws: isize,
    pub(crate) status: isize,
    pub(crate) versions: isize,
    pub(crate) stat_zapret: isize,
    pub(crate) stat_tgws: isize,
    stat_custom: isize,
    pub(crate) timer_zapret: isize,
    pub(crate) timer_tgws: isize,
    timer_custom: isize,
    pub(crate) btn_rollback_zapret: isize,
    pub(crate) btn_rollback_tgws: isize,
    pub(crate) custom_check: isize,
    pub(crate) custom_path: isize,
    pub(crate) custom_button: isize,
    pub(crate) custom_clear: isize,
    pub(crate) custom_stop: isize,
    custom_start: isize,
    start_all: isize,
    stop_all: isize,
    diagnostics: isize,
    pub(crate) font_heading: isize,
    pub(crate) font_timer: isize,
    pub(crate) font: isize,
}

thread_local! {
    static LAYOUT_CUSTOM: Cell<Option<bool>> = const { Cell::new(None) };
    static CUSTOM_RUNNING: Cell<bool> = const { Cell::new(false) };
    pub(crate) static UI: Cell<Option<Ui>> = Cell::new(None);
    /// Состояние (zapret работает, tgwsproxy работает, идёт подбор стратегии) для окраски индикаторов
    pub(crate) static RUN_STATE: Cell<(bool, bool, bool)> = Cell::new((false, false, false));
}

#[derive(Clone, Copy)]
pub(crate) struct SettingsUi {
    pub(crate) chk_autostart: isize,
    pub(crate) chk_autoupd: isize,
    pub(crate) chk_restart: isize,
    pub(crate) chk_notify: isize,
    pub(crate) chk_appupd: isize,
    pub(crate) chk_autostart_window: isize,
    pub(crate) chk_hide_console: isize,
    pub(crate) chk_theme_auto: isize,
    chk_roblox_dns: isize,
    chk_vpn_pause: isize,
    pub(crate) chk_components: isize,
    pub(crate) chk_hotkeys: isize,
    pub(crate) chk_custom: isize,
    pub(crate) hotkey_edits: [isize; 3],
    pub(crate) font: isize,
}

thread_local! {
    pub(crate) static SETTINGS_UI: Cell<Option<SettingsUi>> = Cell::new(None);
}

pub(crate) static SETTINGS_HWND: AtomicIsize = AtomicIsize::new(0);

pub(crate) unsafe fn mk(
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
    let txt = wide(&translate(text));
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

pub(crate) unsafe fn label(parent: HWND, font: HFONT, text: &str, rect: (i32, i32, i32, i32)) -> isize {
    mk(parent, font, "STATIC", text, 0, 0, rect, 0)
}

pub(crate) unsafe fn edit(parent: HWND, font: HFONT, rect: (i32, i32, i32, i32), id: i32) -> isize {
    let h = mk(parent, font, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL, WS_EX_CLIENTEDGE, rect, id);
    if THEME.get().map(|t| t.dark).unwrap_or(false) {
        SetWindowTheme(h as HWND, wide("DarkMode_CFD").as_ptr(), null());
    }
    h
}

pub(crate) unsafe fn button(parent: HWND, font: HFONT, text: &str, rect: (i32, i32, i32, i32), id: i32) -> isize {
    mk(parent, font, "BUTTON", text, WS_TABSTOP | BS_OWNERDRAW, 0, rect, id)
}

pub(crate) unsafe fn checkbox(parent: HWND, font: HFONT, text: &str, rect: (i32, i32, i32, i32), id: i32) -> isize {
    mk(parent, font, "BUTTON", text, WS_TABSTOP | BS_OWNERDRAW, 0, rect, id)
}

pub(crate) unsafe fn make_font_face(face: &str, pt: i32, underline: bool) -> HFONT {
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

pub(crate) unsafe fn make_font(underline: bool) -> HFONT {
    make_font_face("Segoe UI", 9, underline)
}

pub(crate) unsafe fn create_controls(hwnd: HWND) {
    let font = make_font(false);
    let font_heading = make_font_face("Segoe UI Semibold", 16, false);
    let font_timer = make_font_face("Consolas", 11, false);

    label(hwnd, font_heading, "TgWsZapret", (12, 8, 320, 28));
    label(hwnd, font, &format!("v{APP_VERSION}"), (12, 39, 350, 18));
    button(hwnd, font, "Канал Telegram", (428, 12, 34, 30), ID_BTN_TELEGRAM);
    button(hwnd, font, "Настройки", (470, 12, 34, 30), ID_BTN_GEAR);
    button(hwnd, font, "Язык", (512, 12, 34, 30), ID_BTN_LANGUAGE);
    button(hwnd, font, "Тема", (554, 12, 34, 30), ID_BTN_THEME);

    label(hwnd, font, "Общая папка", (12, 65, 576, 18));
    let edit_dir = edit(hwnd, font, (12, 85, 480, 26), ID_EDIT_DIR);
    button(hwnd, font, "Папка...", (500, 85, 88, 26), ID_BTN_DIR);

    let rows = [
        ("zapret", [ID_CHK_ZAPRET, ID_EDIT_BAT, ID_BTN_BAT, ID_BTN_START_ZAPRET, ID_BTN_STOP_ZAPRET]),
        ("tgwsproxy", [ID_CHK_TGWS, ID_EDIT_TGWS, ID_BTN_TGWS, ID_BTN_START_TGWS, ID_BTN_STOP_TGWS]),
        ("Своя программа", [ID_CHK_CUSTOM_SELECTED, ID_EDIT_CUSTOM, ID_BTN_CUSTOM, ID_BTN_START_CUSTOM, ID_BTN_STOP_CUSTOM]),
    ];
    let mut y = ROW_TOP;
    let row_controls = rows.map(|(name, [check, path, browse, start, stop])| {
        let check = checkbox(hwnd, font, name, (22, y + 9, 146, 24), check);
        let status = label(hwnd, font, "● ...", (174, y + 12, 166, 20));
        let timer = label(hwnd, font_timer, "--:--:--", (344, y + 10, 78, 24));
        let start = button(hwnd, font, "Запустить", (426, y + 8, 72, 26), start);
        let stop = button(hwnd, font, "Остановить", (506, y + 8, 72, 26), stop);
        let path = edit(hwnd, font, (22, y + 42, 250, 26), path);
        let browse = button(hwnd, font, "Выбрать...", (280, y + 42, 84, 26), browse);
        y += ROW_STEP;
        (check, status, timer, start, stop, path, browse)
    });
    let (chk_zapret, stat_zapret, timer_zapret, _, _, edit_bat, _) = row_controls[0];
    let (chk_tgws, stat_tgws, timer_tgws, _, _, edit_tgws, _) = row_controls[1];
    let (custom_check, stat_custom, timer_custom, custom_start, custom_stop, custom_path, custom_button) = row_controls[2];
    SendMessageW(custom_path as HWND, 0x00CF, 1, 0); // EM_SETREADONLY

    let update = |index, update_id, rollback_id| {
        let y = ROW_TOP + index * ROW_STEP + 42;
        (
            button(hwnd, font, "Установить / обновить", (372, y, 126, 26), update_id),
            button(hwnd, font, "Откат", (506, y, 72, 26), rollback_id),
        )
    };
    let (btn_upd_zapret, btn_rollback_zapret) = update(0, ID_BTN_UPD_ZAPRET, ID_BTN_ROLLBACK_ZAPRET);
    let (btn_upd_tgws, btn_rollback_tgws) = update(1, ID_BTN_UPD_TGWS, ID_BTN_ROLLBACK_TGWS);
    let custom_clear = button(hwnd, font, "Очистить", (506, ROW_TOP + 2 * ROW_STEP + 42, 72, 26), ID_BTN_CUSTOM_CLEAR);

    let y = footer_top(gui().cfg.custom_enabled);
    let start_all = button(hwnd, font, "Запустить выбранное", (12, y, 154, 30), ID_BTN_START);
    let stop_all = button(hwnd, font, "Остановить всё", (174, y, 126, 30), ID_BTN_STOP);
    let btn_select = button(hwnd, font, "Подбор стратегии", (308, y, 134, 30), ID_BTN_SELECT);
    let diagnostics = button(hwnd, font, "Диагностика", (450, y, 138, 30), ID_BTN_DIAGNOSTICS);
    let status = label(hwnd, font, "", (12, y + 40, 576, 31));
    let versions = label(hwnd, font, "", (12, y + 74, 576, 18));

    UI.set(Some(Ui {
        edit_dir, edit_bat, edit_tgws, chk_zapret, chk_tgws, btn_select,
        btn_upd_zapret, btn_upd_tgws, status, versions, stat_zapret, stat_tgws, stat_custom,
        timer_zapret, timer_tgws, timer_custom, btn_rollback_zapret, btn_rollback_tgws,
        custom_check, custom_path, custom_button, custom_clear, custom_stop, custom_start,
        start_all, stop_all, diagnostics, font_heading: font_heading as isize,
        font_timer: font_timer as isize, font: font as isize,
    }));
}

fn footer_top(custom: bool) -> i32 {
    ROW_TOP + (2 + i32::from(custom)) * ROW_STEP + 2
}

unsafe fn main_window_rect(custom: bool) -> RECT {
    let mut rect = RECT { left: 0, top: 0, right: sc(CLIENT_W), bottom: sc(footer_top(custom) + 99) };
    AdjustWindowRectEx(&mut rect, MAIN_STYLE, 0, 0);
    rect
}

unsafe fn update_main_layout(ui: Ui, custom: bool) {
    if LAYOUT_CUSTOM.replace(Some(custom)) == Some(custom) {
        return;
    }
    for h in [ui.custom_check, ui.custom_path, ui.custom_button, ui.custom_clear,
        ui.custom_start, ui.custom_stop, ui.stat_custom, ui.timer_custom]
    {
        ShowWindow(h as HWND, if custom { 8 } else { 0 }); // SW_SHOWNA / SW_HIDE
    }
    let hwnd = GUI_HWND.load(Ordering::Relaxed) as HWND;
    let mut client: RECT = std::mem::zeroed();
    let y = footer_top(custom);
    GetClientRect(hwnd, &mut client);
    if client.bottom == sc(y + 99) {
        return;
    }
    for (h, x, offset) in [(ui.start_all, 12, 0), (ui.stop_all, 174, 0), (ui.btn_select, 308, 0),
        (ui.diagnostics, 450, 0), (ui.status, 12, 40), (ui.versions, 12, 74)]
    {
        SetWindowPos(h as HWND, null_mut(), sc(x), sc(y + offset), 0, 0, 0x0015);
    }
    let rect = main_window_rect(custom);
    SetWindowPos(hwnd, null_mut(), 0, 0, rect.right - rect.left, rect.bottom - rect.top, 0x0016);
}
/// Обновляет индикаторы «работает / остановлен». Во время подбора стратегии zapret намеренно перезапускается,
/// поэтому вместо «работает» показывается красное «идёт подбор стратегии».
pub(crate) unsafe fn update_run_state() {
    let Some(ui) = UI.get() else {
        return;
    };
    let prev = RUN_STATE.get();
    let selecting = SELECTING.load(Ordering::Relaxed);
    let (tgws_name, custom_path, vpn_pause) = {
        let g = gui();
        (file_name_of(&g.cfg.tgws_file_path),
            if g.cfg.custom_enabled { g.cfg.custom_path.clone() } else { String::new() },
            g.cfg.vpn_pause)
    };
    let ages = component_ages(&tgws_name, &custom_path);
    let (zapret, tgws) = (ages[0].0, ages[1].0);
    RUN_STATE.set((zapret, tgws, selecting));
    if CUSTOM_RUNNING.replace(ages[2].0) != ages[2].0 {
        invalidate(ui.stat_custom);
        invalidate(ui.timer_custom);
    }
    if prev.2 != selecting {
        // Цвет строки статуса и индикатора зависит от режима — перерисовать, даже если текст тот же
        invalidate(ui.status);
        invalidate(ui.stat_zapret);
    }

    let status_text = |running: bool| {
        format!("●  {}", translate(if running { "работает" } else { "остановлен" }))
    };
    let zapret_text = if selecting {
        format!("●  {}", translate("Подбор стратегии"))
    } else if !zapret && vpn_pause && VPN_ACTIVE.load(Ordering::Relaxed) {
        format!("●  {}", translate("приостановлен (VPN)"))
    } else { status_text(zapret) };
    let timer_text = |state: (bool, Option<u64>)| {
        if state.0 { state.1.map(format_uptime).unwrap_or_else(|| "--:--:--".into()) }
        else { "00:00:00".into() }
    };
    set_text_if_changed(ui.stat_zapret, &zapret_text);
    set_text_if_changed(ui.stat_tgws, &status_text(tgws));
    set_text_if_changed(ui.stat_custom, &status_text(ages[2].0));
    set_text_if_changed(ui.timer_zapret, &if selecting { "--:--:--".into() } else { timer_text(ages[0]) });
    set_text_if_changed(ui.timer_tgws, &timer_text(ages[1]));
    set_text_if_changed(ui.timer_custom, &timer_text(ages[2]));
    if prev != RUN_STATE.get() {
        for h in [ui.stat_zapret, ui.stat_tgws, ui.timer_zapret, ui.timer_tgws] { invalidate(h); }
    }
}

pub(crate) unsafe fn get_text(h: isize) -> String {
    let hwnd = h as HWND;
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub(crate) unsafe fn set_text_if_changed(h: isize, s: &str) {
    if get_text(h) != s {
        SetWindowTextW(h as HWND, wide(s).as_ptr());
    }
}

pub(crate) unsafe fn invalidate(h: isize) {
    InvalidateRect(h as HWND, null(), 1);
}

pub(crate) fn check_state(id: i32) -> bool {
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
        ID_CHK_THEME_AUTO => configured_theme(&g.cfg).is_none(),
        ID_CHK_ROBLOX_DNS => g.cfg.roblox_dns,
        ID_CHK_VPN_PAUSE => g.cfg.vpn_pause,
        ID_CHK_COMPONENT_AUTO => g.cfg.autostart_components,
        ID_CHK_HOTKEYS => g.cfg.hotkeys,
        ID_CHK_CUSTOM => g.cfg.custom_enabled,
        ID_CHK_CUSTOM_SELECTED => g.cfg.custom_selected,
        _ => false,
    }
}

pub(crate) unsafe fn refresh_ui() {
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
    set_text_if_changed(ui.custom_path, &cfg.custom_path);
    update_main_layout(ui, cfg.custom_enabled);
    let has_path = !cfg.custom_path.trim().is_empty();
    EnableWindow(ui.custom_check as HWND, has_path as i32);
    EnableWindow(ui.custom_clear as HWND, has_path as i32);
    EnableWindow(ui.custom_stop as HWND, has_path as i32);
    EnableWindow(ui.custom_start as HWND, has_path as i32);
    invalidate(ui.custom_check);
    if let Some(sui) = SETTINGS_UI.get() {
        invalidate(sui.chk_autostart);
        invalidate(sui.chk_components);
        EnableWindow(sui.chk_components as HWND, cfg.autostart as i32);
        EnableWindow(sui.chk_autostart_window as HWND, if cfg.autostart { 1 } else { 0 });
    }

    set_text_if_changed(ui.status, &format!("{}: {}", translate("Статус"), translate(&status)));

    let zv = if cfg.zapret_version.is_empty() { "—" } else { cfg.zapret_version.as_str() };
    let tv = if cfg.tgws_version.is_empty() { "—" } else { cfg.tgws_version.as_str() };
    set_text_if_changed(ui.versions, &format!("{}: zapret {zv}, tgwsproxy {tv}", translate("Установлено")));

    let enable = if busy { 0 } else { 1 };
    EnableWindow(ui.btn_upd_zapret as HWND, enable);
    EnableWindow(ui.btn_upd_tgws as HWND, enable);
    EnableWindow(ui.btn_select as HWND, enable);
    EnableWindow(ui.btn_rollback_zapret as HWND, rollback_available(&cfg, Component::Zapret, busy) as i32);
    EnableWindow(ui.btn_rollback_tgws as HWND, rollback_available(&cfg, Component::Tgws, busy) as i32);
    EnableWindow(ui.diagnostics as HWND, (!DIAGNOSTICS_RUNNING.load(Ordering::Relaxed)) as i32);

    update_run_state();
}

pub(crate) unsafe fn sync_from_controls() {
    let Some(ui) = UI.get() else {
        return;
    };
    let [dir, bat, tgws] = [ui.edit_dir, ui.edit_bat, ui.edit_tgws]
        .map(|control| get_text(control).trim().trim_matches('"').to_owned());
    {
        let mut g = gui();
        if g.cfg.default_dir == dir && g.cfg.zapret_bat_path == bat && g.cfg.tgws_file_path == tgws {
            return;
        }
        g.cfg.default_dir = dir;
        g.cfg.zapret_bat_path = bat;
        g.cfg.tgws_file_path = tgws;
    }
    persist_gui();
}

pub(crate) fn pick_folder_dialog(current: &str) -> Option<String> {
    let mut dialog = rfd::FileDialog::new();
    let start = PathBuf::from(current);
    if start.exists() {
        dialog = dialog.set_directory(start);
    }
    dialog.pick_folder().map(|p| p.display().to_string())
}

pub(crate) fn pick_file_dialog(current: &str, fallback_dir: &str, filter_name: &str, exts: &[&str]) -> Option<String> {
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

pub(crate) fn request_update(comp: Component) {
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

pub(crate) unsafe fn toggle_flag(id: i32, ctrl: isize) {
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
            ID_CHK_COMPONENT_AUTO => g.cfg.autostart_components = !g.cfg.autostart_components,
            ID_CHK_CUSTOM => {
                g.cfg.custom_enabled = !g.cfg.custom_enabled;
                if !g.cfg.custom_enabled {
                    CUSTOM_LAUNCH_GENERATION.fetch_add(1, Ordering::SeqCst);
                }
            }
            ID_CHK_CUSTOM_SELECTED => {
                if g.cfg.custom_enabled && !g.cfg.custom_path.trim().is_empty() {
                    g.cfg.custom_selected = !g.cfg.custom_selected;
                    if !g.cfg.custom_selected {
                        CUSTOM_LAUNCH_GENERATION.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
            _ => {}
        }
    }
    persist_gui();
    invalidate(ctrl);
    post_refresh();
}

pub(crate) unsafe fn on_command(wparam: WPARAM, lparam: LPARAM) {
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
        ID_BTN_TELEGRAM if code == BN_CLICKED => {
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
        ID_CHK_CUSTOM_SELECTED if code == BN_CLICKED => toggle_flag(id, ui.custom_check),
        ID_BTN_LANGUAGE if code == BN_CLICKED => change_language(),
        ID_BTN_CUSTOM if code == BN_CLICKED => {
            let cfg = gui().cfg.clone();
            if let Some(path) = pick_file_dialog(&cfg.custom_path, &cfg.default_dir, "Executable", &["exe"]) {
                {
                    let mut g = gui();
                    if g.cfg.custom_path != path {
                        CUSTOM_LAUNCH_GENERATION.fetch_add(1, Ordering::SeqCst);
                        g.cfg.custom_path = path;
                    }
                }
                persist_gui();
                refresh_ui();
            }
        }
        ID_BTN_CUSTOM_CLEAR if code == BN_CLICKED => {
            {
                let mut g = gui();
                g.cfg.custom_path.clear();
                g.cfg.custom_selected = false;
                CUSTOM_LAUNCH_GENERATION.fetch_add(1, Ordering::SeqCst);
            }
            persist_gui();
            refresh_ui();
        }
        ID_BTN_ROLLBACK_ZAPRET if code == BN_CLICKED => confirm_rollback(Component::Zapret),
        ID_BTN_ROLLBACK_TGWS if code == BN_CLICKED => confirm_rollback(Component::Tgws),
        ID_BTN_THEME if code == BN_CLICKED => show_theme_menu(lparam as HWND),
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
        ID_BTN_START_ZAPRET | ID_BTN_START_TGWS if code == BN_CLICKED => {
            sync_from_controls();
            let comp = if id == ID_BTN_START_ZAPRET { Component::Zapret } else { Component::Tgws };
            thread::spawn(move || start_components(false, Some(comp)));
        }
        ID_BTN_START_CUSTOM if code == BN_CLICKED => {
            thread::spawn(do_start_custom);
        }
        ID_BTN_DIAGNOSTICS if code == BN_CLICKED => {
            sync_from_controls();
            thread::spawn(run_diagnostics);
        }
        ID_BTN_STOP if code == BN_CLICKED => {
            sync_from_controls();
            set_status("Останавливаю...");
            refresh_ui();
            thread::spawn(do_stop);
        }
        ID_BTN_STOP_ZAPRET | ID_BTN_STOP_TGWS if code == BN_CLICKED => {
            sync_from_controls();
            let comp = if id == ID_BTN_STOP_ZAPRET { Component::Zapret } else { Component::Tgws };
            thread::spawn(move || do_stop_component(comp));
        }
        ID_BTN_STOP_CUSTOM if code == BN_CLICKED => {
            thread::spawn(do_stop_custom);
        }
        _ => {}
    }
}

pub(crate) unsafe fn fill_rect(hdc: HDC, rc: &RECT, color: u32) {
    let b = CreateSolidBrush(color);
    FillRect(hdc, rc, b);
    DeleteObject(b);
}

pub(crate) unsafe fn frame_rect(hdc: HDC, rc: &RECT, color: u32) {
    let b = CreateSolidBrush(color);
    FrameRect(hdc, rc, b);
    DeleteObject(b);
}

/// Отрисовка кнопок и чекбоксов (owner-draw) в цветах текущей темы.
pub(crate) unsafe fn draw_item(lparam: LPARAM) {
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
            | ID_CHK_THEME_AUTO | ID_CHK_COMPONENT_AUTO | ID_CHK_HOTKEYS | ID_CHK_CUSTOM | ID_CHK_CUSTOM_SELECTED
            | ID_CHK_ROBLOX_DNS | ID_CHK_VPN_PAUSE
    );

    if is_check {
        let panel = matches!(id, ID_CHK_ZAPRET | ID_CHK_TGWS | ID_CHK_CUSTOM_SELECTED);
        fill_rect(hdc, &rc, if panel { t.box_bg } else { t.bg });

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
        let primary = matches!(id, ID_BTN_START | ID_BTN_START_ZAPRET | ID_BTN_START_TGWS | ID_BTN_START_CUSTOM);
        let bg = if primary {
            if pressed { rgb(0, 95, 170) } else { t.accent }
        } else if pressed {
            t.btn_pressed
        } else {
            t.btn_bg
        };
        fill_rect(hdc, &rc, bg);
        frame_rect(hdc, &rc, if primary { t.accent } else { t.btn_border });
        if primary && !disabled {
            SetTextColor(hdc, rgb(255, 255, 255));
        }

        let mut text_rc = rc;
        if id == ID_BTN_TELEGRAM {
            draw_telegram(hdc, &rc);
        } else if matches!(id, ID_BTN_THEME | ID_BTN_GEAR | ID_BTN_LANGUAGE) {
            // Солнце (U+2600) или луна (U+263E) шрифтом Segoe UI Symbol цветом текста темы.
            // В тёмной теме показываем солнце (нажатие включит светлую), в светлой — луну.
            let glyph = match id {
                ID_BTN_GEAR => "\u{2699}",
                ID_BTN_LANGUAGE => "\u{1F310}",
                _ if t.mode == ThemeMode::Oled => "\u{25D0}",
                _ if t.dark => "\u{263E}",
                _ => "\u{2600}",
            };
            let gear_font = make_font_face("Segoe UI Symbol", 12, false);
            let prev_font = SelectObject(hdc, gear_font);
            DrawTextW(hdc, wide(glyph).as_ptr(), -1, &mut text_rc, 0x1 | 0x4 | 0x20);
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

unsafe fn draw_telegram(hdc: HDC, rect: &RECT) {
    let cx = (rect.left + rect.right) / 2;
    let cy = (rect.top + rect.bottom) / 2;
    let blue = CreateSolidBrush(rgb(34, 158, 217));
    let white = CreateSolidBrush(rgb(255, 255, 255));
    let old_brush = SelectObject(hdc, blue);
    let old_pen = SelectObject(hdc, GetStockObject(8)); // NULL_PEN
    Ellipse(hdc, cx - sc(10), cy - sc(10), cx + sc(10), cy + sc(10));
    SelectObject(hdc, white);
    let plane = [(-7, 0), (7, -6), (4, 6), (0, 3), (-2, 5), (-2, 1)]
        .map(|(x, y)| POINT { x: cx + sc(x), y: cy + sc(y) });
    Polygon(hdc, plane.as_ptr(), plane.len() as i32);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    DeleteObject(blue);
    DeleteObject(white);
}

pub(crate) unsafe extern "system" fn gui_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            GUI_HWND.store(hwnd as isize, Ordering::Relaxed);
            create_controls(hwnd);
            refresh_ui();
            SetTimer(hwnd, TIMER_STATE, 1000, None);
            0
        }
        WM_TIMER => {
            if wparam == TIMER_STATE {
                update_run_state();
            }
            0
        }
        0x001A => { // WM_SETTINGCHANGE
            if configured_theme(&gui().cfg).is_none() {
                apply_theme(current_theme());
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => {
            if let Some(t) = THEME.get() {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, t.bg_brush as HBRUSH);
                let count = if LAYOUT_CUSTOM.get().unwrap_or(false) { 3 } else { 2 };
                for index in 0..count {
                    let y = ROW_TOP + index * ROW_STEP;
                    let panel = RECT { left: sc(12), top: sc(y), right: sc(588), bottom: sc(y + ROW_HEIGHT) };
                    fill_rect(wparam as HDC, &panel, t.box_bg);
                    frame_rect(wparam as HDC, &panel, t.btn_border);
                }
                1
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(t) = THEME.get() {
                let h = lparam as isize;
                let green = if t.dark { rgb(74, 222, 128) } else { rgb(22, 140, 70) };
                let red = if t.dark { rgb(248, 113, 113) } else { rgb(200, 30, 30) };
                let selecting = RUN_STATE.get().2;
                let color = match UI.get() {
                    Some(u) if selecting && (u.stat_zapret == h || u.timer_zapret == h || u.status == h) => red,
                    Some(u) if u.stat_zapret == h || u.timer_zapret == h => {
                        if RUN_STATE.get().0 { green } else if VPN_ACTIVE.load(Ordering::Relaxed) && gui().cfg.vpn_pause { if t.dark { rgb(251,191,36) } else { rgb(180,110,0) } } else { t.disabled }
                    }
                    Some(u) if u.stat_tgws == h || u.timer_tgws == h => {
                        if RUN_STATE.get().1 { green } else { t.disabled }
                    }
                    Some(u) if u.stat_custom == h || u.timer_custom == h => {
                        if CUSTOM_RUNNING.get() { green } else { t.disabled }
                    }
                    _ => t.text,
                };
                SetTextColor(wparam as HDC, color);
                let panel = UI.get().map(|u| [u.stat_zapret, u.stat_tgws, u.stat_custom,
                    u.timer_zapret, u.timer_tgws, u.timer_custom, u.custom_path].contains(&h)).unwrap_or(false);
                SetBkColor(wparam as HDC, if panel { t.box_bg } else { t.bg });
                if panel { t.edit_brush as LRESULT } else { t.bg_brush as LRESULT }
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CTLCOLOREDIT => {
            if let Some(t) = THEME.get() {
                SetTextColor(wparam as HDC, t.text);
                SetBkColor(wparam as HDC, t.box_bg);
                t.edit_brush as LRESULT
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DRAWITEM => {
            draw_item(lparam);
            1
        }
        WM_COMMAND => {
            on_command(wparam, lparam);
            0
        }
        WM_CLOSE => {
            sync_from_controls();
            close_settings_window();
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            close_logs_window();
            KillTimer(hwnd, TIMER_STATE);
            close_settings_window();
            if let Some(ui) = UI.get() {
                DeleteObject(ui.font as *mut c_void);
                DeleteObject(ui.font_heading as *mut c_void);
                DeleteObject(ui.font_timer as *mut c_void);
            }
            if let Some(t) = THEME.get() {
                DeleteObject(t.bg_brush as *mut c_void);
                DeleteObject(t.edit_brush as *mut c_void);
            }
            UI.set(None);
            LAYOUT_CUSTOM.set(None);
            CUSTOM_RUNNING.set(false);
            THEME.set(None);
            GUI_HWND.store(0, Ordering::Relaxed);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ───────────────────────── Окно настроек ─────────────────────────

pub(crate) unsafe fn close_settings_window() {
    let st = SETTINGS_HWND.load(Ordering::Relaxed);
    if st != 0 {
        SendMessageW(st as HWND, WM_CLOSE, 0, 0);
    }
}

pub(crate) unsafe fn toggle_autostart(ctrl: isize) {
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
                EnableWindow(sui.chk_components as HWND, want as i32);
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

pub(crate) unsafe fn create_settings_controls(hwnd: HWND) {
    let font = make_font(false);
    let autostart_on = gui().cfg.autostart;

    let chk_autostart = checkbox(
        hwnd,
        font,
        "Автозапуск с Windows (запуск программы в трей)",
        (16, 16, 408, 20),
        ID_CHK_AUTOSTART,
    );
    // Зависит от автозапуска: без него недоступна (серая)
    let chk_autostart_window = checkbox(
        hwnd,
        font,
        "Открывать окно при автозапуске",
        (40, 44, 384, 20),
        ID_CHK_AUTOSTART_WINDOW,
    );
    EnableWindow(chk_autostart_window as HWND, if autostart_on { 1 } else { 0 });

    let chk_autoupd = checkbox(
        hwnd,
        font,
        "Автообновление zapret и tgwsproxy (с GitHub)",
        (16, 72, 408, 20),
        ID_CHK_AUTOUPD,
    );
    let chk_restart = checkbox(hwnd, font, "Автоперезапуск при падении", (16, 100, 408, 20), ID_CHK_RESTART);
    let chk_hide_console = checkbox(
        hwnd,
        font,
        "Скрывать окно консоли zapret",
        (16, 128, 408, 20),
        ID_CHK_HIDE_CONSOLE,
    );
    let chk_notify = checkbox(hwnd, font, "Уведомления", (16, 156, 408, 20), ID_CHK_NOTIFY);
    let chk_appupd = checkbox(
        hwnd,
        font,
        "Проверять обновления программы",
        (16, 184, 408, 20),
        ID_CHK_APPUPD,
    );
    let chk_theme_auto = checkbox(
        hwnd,
        font,
        "Тема как в Windows",
        (16, 212, 408, 20),
        ID_CHK_THEME_AUTO,
    );

    let chk_components = checkbox(hwnd, font, "Запускать выбранные компоненты с Windows", (16, 240, 408, 20), ID_CHK_COMPONENT_AUTO);
    EnableWindow(chk_components as HWND, autostart_on as i32);
    let chk_hotkeys = checkbox(hwnd, font, "Глобальные горячие клавиши", (16, 268, 408, 20), ID_CHK_HOTKEYS);
    let chk_custom = checkbox(hwnd, font, "Показывать слот своей программы", (16, 292, 408, 20), ID_CHK_CUSTOM);
    label(hwnd, font, "Формат: Ctrl+Alt+F9 или Ctrl+Shift+K", (16, 317, 408, 18));
    let bindings = gui().cfg.hotkey_bindings.clone();
    let hotkey_edits = ["Открыть окно", "Запустить выбранное", "Остановить всё"].map(|action| {
        let i = match action { "Открыть окно" => 0, "Запустить выбранное" => 1, _ => 2 };
        let y = 340 + i as i32 * 30;
        label(hwnd, font, action, (16, y + 3, 184, 20));
        let e = edit(hwnd, font, (204, y, 220, 24), 170 + i as i32);
        set_text_if_changed(e, &bindings[i]);
        e
    });
    button(hwnd, font, "Сохранить клавиши", (16, 432, 202, 28), ID_BTN_HOTKEY_SAVE);
    button(hwnd, font, "По умолчанию", (226, 432, 198, 28), ID_BTN_HOTKEY_RESET);
    let chk_roblox_dns = checkbox(hwnd, font, "Картинки Roblox через OpenDNS (файл hosts)", (16, 468, 408, 20), ID_CHK_ROBLOX_DNS);
    let chk_vpn_pause = checkbox(hwnd, font, "Приостанавливать zapret при активном VPN", (16, 496, 408, 20), ID_CHK_VPN_PAUSE);
    label(hwnd, font, &format!("{}: {APP_VERSION}", translate("Версия программы")), (16, 524, 408, 18));
    button(hwnd, font, "Проверить обновление", (16, 554, 170, 28), ID_BTN_CHECK_APP);
    button(hwnd, font, "Журнал", (194, 554, 104, 28), ID_BTN_LOGS);
    button(hwnd, font, "Закрыть", (306, 554, 118, 28), ID_BTN_SETTINGS_CLOSE);

    SETTINGS_UI.set(Some(SettingsUi {
        chk_autostart,
        chk_autoupd,
        chk_restart,
        chk_notify,
        chk_appupd,
        chk_autostart_window,
        chk_hide_console,
        chk_theme_auto,
        chk_roblox_dns,
        chk_vpn_pause,
        chk_components,
        chk_hotkeys, chk_custom, hotkey_edits,
        font: font as isize,
    }));
}

pub(crate) unsafe fn change_language() {
    sync_from_controls();
    { let mut g = gui(); g.cfg.english = !g.cfg.english; }
    persist_gui();
    post_to_main(WM_APP_LANGUAGE);
}

pub(crate) unsafe fn on_settings_command(hwnd: HWND, wparam: WPARAM) {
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
        ID_CHK_THEME_AUTO if code == BN_CLICKED => toggle_theme_auto(),
        ID_CHK_VPN_PAUSE if code == BN_CLICKED => {
            let enabled = !check_state(ID_CHK_VPN_PAUSE);
            gui().cfg.vpn_pause = enabled;
            persist_gui();
            invalidate(ui.chk_vpn_pause);
            thread::spawn(reconcile_vpn);
        }
        ID_CHK_ROBLOX_DNS if code == BN_CLICKED => {
            let enabled = !check_state(ID_CHK_ROBLOX_DNS);
            gui().cfg.roblox_dns = enabled;
            persist_gui();
            invalidate(ui.chk_roblox_dns);
            if !enabled {
                roblox::stop_dns_fallback();
            } else if WANT_ZAPRET.load(Ordering::Relaxed) {
                roblox::start_dns_fallback();
            }
        }
        ID_CHK_COMPONENT_AUTO if code == BN_CLICKED => toggle_flag(id, ui.chk_components),
        ID_CHK_HOTKEYS if code == BN_CLICKED => {
            let enabled = !check_state(ID_CHK_HOTKEYS);
            configure_hotkeys(enabled);
            invalidate(ui.chk_hotkeys);
        }
        ID_CHK_CUSTOM if code == BN_CLICKED => {
            toggle_flag(id, ui.chk_custom);
        }
        ID_BTN_HOTKEY_SAVE if code == BN_CLICKED => {
            save_hotkey_bindings(ui.hotkey_edits.map(|h| get_text(h).trim().to_string()));
        }
        ID_BTN_HOTKEY_RESET if code == BN_CLICKED => {
            for (h, text) in ui.hotkey_edits.into_iter().zip(default_hotkey_bindings()) { set_text_if_changed(h, &text); }
            save_hotkey_bindings(default_hotkey_bindings());
        }
        ID_BTN_LOGS if code == BN_CLICKED => {
            close_settings_window();
            open_logs_window();
        }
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

pub(crate) unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
        WM_CTLCOLOREDIT => {
            if let Some(t) = THEME.get() {
                SetTextColor(wparam as HDC, t.text);
                SetBkColor(wparam as HDC, t.box_bg);
                t.edit_brush as LRESULT
            } else { DefWindowProcW(hwnd, msg, wparam, lparam) }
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
pub(crate) unsafe fn open_settings_window(parent: HWND) {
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

    let title = wide(&translate("Настройки"));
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

    set_titlebar_theme(hwnd, t.mode);

    EnableWindow(parent, 0);
    ShowWindow(hwnd, 5); // SW_SHOW
    UpdateWindow(hwnd);
    SetForegroundWindow(hwnd);
}

unsafe fn set_titlebar_theme(hwnd: HWND, mode: ThemeMode) {
    let dark = i32::from(mode != ThemeMode::Light);
    if DwmSetWindowAttribute(hwnd, 20, (&dark as *const i32).cast(), 4) != 0 {
        DwmSetWindowAttribute(hwnd, 19, (&dark as *const i32).cast(), 4);
    }
    let caption = match mode {
        ThemeMode::Light => rgb(255, 255, 255),
        ThemeMode::Dark => rgb(25, 28, 34),
        ThemeMode::Oled => rgb(0, 0, 0),
        ThemeMode::Mint => rgb(18, 54, 49),
        ThemeMode::Indigo => rgb(31, 34, 70),
        ThemeMode::Sunset => rgb(62, 34, 35),
        ThemeMode::Rose => rgb(59, 31, 51),
    };
    DwmSetWindowAttribute(hwnd, 35, (&caption as *const u32).cast(), 4); // DWMWA_CAPTION_COLOR
}

unsafe fn apply_theme(mode: ThemeMode) {
    let Some(old) = THEME.get() else {
        return;
    };
    if old.mode == mode {
        return;
    }
    let theme = make_theme(mode);
    THEME.set(Some(theme));
    DeleteObject(old.bg_brush as *mut c_void);
    DeleteObject(old.edit_brush as *mut c_void);

    let main = GUI_HWND.load(Ordering::Relaxed);
    let settings = SETTINGS_HWND.load(Ordering::Relaxed);
    for h in [main, settings, LOGS_HWND.get()] {
        if h != 0 {
            set_titlebar_theme(h as HWND, mode);
        }
    }

    let dark = theme.dark;
    if let Some(ui) = UI.get() {
        for e in [ui.edit_dir, ui.edit_bat, ui.edit_tgws, ui.custom_path, LOG_EDIT.get()] {
            if e == 0 { continue; }
            if dark {
                SetWindowTheme(e as HWND, wide("DarkMode_CFD").as_ptr(), null());
            } else {
                SetWindowTheme(e as HWND, null(), null());
            }
        }
    }

    if let Some(ui) = SETTINGS_UI.get() {
        for e in ui.hotkey_edits {
            if dark { SetWindowTheme(e as HWND, wide("DarkMode_CFD").as_ptr(), null()); }
            else { SetWindowTheme(e as HWND, null(), null()); }
        }
    }

    for h in [main, settings, LOGS_HWND.get()] {
        if h != 0 {
            // RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW
            RedrawWindow(h as HWND, null(), null_mut(), 0x1 | 0x4 | 0x400 | 0x80 | 0x100);
        }
    }
}

unsafe fn select_theme(mode: Option<ThemeMode>) {
    {
        let mut g = gui();
        g.cfg.theme = mode.map(theme_key).unwrap_or_default().to_string();
        g.cfg.dark_mode = mode.map(|mode| mode != ThemeMode::Light);
        g.cfg.oled = mode == Some(ThemeMode::Oled);
    }
    persist_gui();
    apply_theme(current_theme());
    if let Some(sui) = SETTINGS_UI.get() {
        invalidate(sui.chk_theme_auto);
    }
}

unsafe fn show_theme_menu(button: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    set_menu_theme(current_theme() != ThemeMode::Light);
    let choices = [
        (None, "Как в Windows"),
        (Some(ThemeMode::Light), "Светлая"),
        (Some(ThemeMode::Dark), "Тёмная"),
        (Some(ThemeMode::Oled), "OLED"),
        (Some(ThemeMode::Mint), "Мята"),
        (Some(ThemeMode::Indigo), "Индиго"),
        (Some(ThemeMode::Sunset), "Закат"),
        (Some(ThemeMode::Rose), "Роза"),
    ];
    let selected = configured_theme(&gui().cfg);
    for (index, (mode, label)) in choices.iter().enumerate() {
        let flags = if *mode == selected { 0x0008 } else { 0 }; // MF_CHECKED
        AppendMenuW(menu, flags, index + 1, wide(&translate(label)).as_ptr());
    }
    let mut rc: RECT = std::mem::zeroed();
    if GetWindowRect(button, &mut rc) != 0 {
        let owner = GUI_HWND.load(Ordering::Relaxed) as HWND;
        // TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN
        let command = TrackPopupMenu(menu, 0x0100 | 0x0080 | 0x0008, rc.right, rc.bottom, 0, owner, null());
        if command > 0 && (command as usize) <= choices.len() {
            select_theme(choices[command as usize - 1].0);
        }
    }
    DestroyMenu(menu);
}

/// Галочка «Тема как в Windows»: включена — тема следует системной, выключена — остаётся выбранная сейчас.
pub(crate) unsafe fn toggle_theme_auto() {
    let auto_now = configured_theme(&gui().cfg).is_none();
    if auto_now {
        select_theme(Some(current_theme()));
    } else {
        select_theme(None);
    }
}

fn theme_key(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
        ThemeMode::Oled => "oled",
        ThemeMode::Mint => "mint",
        ThemeMode::Indigo => "indigo",
        ThemeMode::Sunset => "sunset",
        ThemeMode::Rose => "rose",
    }
}

/// Иконка приложения из ресурсов exe нужного размера (большая — для Alt+Tab/панели задач, малая — для заголовка окна).
pub(crate) unsafe fn load_app_icon(small: bool) -> *mut c_void {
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
pub(crate) unsafe fn open_gui_window() {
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

    let mode = current_theme();
    THEME.set(Some(make_theme(mode)));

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

    let rc = main_window_rect(gui().cfg.custom_enabled);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let x = ((GetSystemMetrics(0) - w) / 2).max(0);
    let y = ((GetSystemMetrics(1) - h) / 2).max(0);

    let title = wide(&format!("TgWsZapret v{APP_VERSION}"));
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

    set_titlebar_theme(hwnd, mode);

    ShowWindow(hwnd, 5); // SW_SHOW
    UpdateWindow(hwnd);
    SetForegroundWindow(hwnd);
}

// ───── меню в трее (с темой) ─────

pub(crate) const TRAY_SHOW: usize = 1;
pub(crate) const TRAY_START: usize = 2;
pub(crate) const TRAY_STOP: usize = 3;
pub(crate) const TRAY_UPDATE: usize = 4;
pub(crate) const TRAY_SELFUPD: usize = 5;
pub(crate) const TRAY_EXIT: usize = 6;
pub(crate) const TRAY_ROLLBACK_ZAPRET: usize = 9;
pub(crate) const TRAY_ROLLBACK_TGWS: usize = 10;

/// Какая тема сейчас применена к контекстным меню: -1 — ещё не применялась, 0 — светлая, 1 — тёмная.
pub(crate) static MENU_DARK: AtomicI32 = AtomicI32::new(-1);

/// Применяет светлую/тёмную тему к контекстным меню процесса. Используются недокументированные функции
/// uxtheme.dll (SetPreferredAppMode — порядковый номер 135, FlushMenuThemes — 136), как в проводнике Windows 10/11.
/// Если функций нет (старая сборка Windows), меню просто остаётся светлым.
pub(crate) unsafe fn set_menu_theme(dark: bool) {
    let want = if dark { 1 } else { 0 };
    if MENU_DARK.swap(want, Ordering::Relaxed) == want {
        return;
    }
    let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    if let Some(f) = GetProcAddress(lib, 135usize as *const u8) {
        let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
        set_mode(if dark { 2 } else { 3 }); // 2 — ForceDark, 3 — ForceLight
    }
    if let Some(f) = GetProcAddress(lib, 136usize as *const u8) {
        let flush: unsafe extern "system" fn() = std::mem::transmute(f);
        flush();
    }
}

/// Показывает меню иконки в трее у курсора; тема меню — как у программы (или у Windows, если выбрано «как в Windows»).
pub(crate) fn rollback_available(cfg: &SavedConfig, comp: Component, busy: bool) -> bool {
    let (version, path) = match comp {
        Component::Zapret => (&cfg.zapret_prev_version, &cfg.zapret_prev_path),
        Component::Tgws => (&cfg.tgws_prev_version, &cfg.tgws_prev_path),
    };
    !busy && !version.trim().is_empty() && !path.trim().is_empty()
        && Path::new(&cfg.default_dir).join("backups").join(comp.dir_name()).is_dir()
}

pub(crate) unsafe fn confirm_rollback(comp: Component) {
    sync_from_controls();
    let available = { let g = gui(); rollback_available(&g.cfg, comp, g.busy) };
    if !available { return; }
    let prompt = match comp {
        Component::Zapret => "Восстановить предыдущую версию zapret?",
        Component::Tgws => "Восстановить предыдущую версию tgwsproxy?",
    };
    if message_box("Откат версии", prompt, BOX_ASK | 0x100) == 6 {
        thread::spawn(move || run_rollback(comp));
    }
}

pub(crate) unsafe fn show_tray_menu(hwnd: HWND) {
    set_menu_theme(current_theme() != ThemeMode::Light);

    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let items: [(usize, &str); 6] = [
        (TRAY_SHOW, "Открыть окно"),
        (TRAY_START, "Запустить выбранное"),
        (TRAY_STOP, "Остановить всё"),
        (TRAY_UPDATE, "Проверить обновления компонентов"),
        (TRAY_SELFUPD, "Проверить обновление программы"),
        (7, "Подобрать стратегию"),
    ];
    for (id, text) in items {
        AppendMenuW(menu, 0, id, wide(&translate(text)).as_ptr()); // MF_STRING
    }
    AppendMenuW(menu, 0x0800, 0, null()); // MF_SEPARATOR
    let (cfg, busy) = {
        let g = gui();
        (g.cfg.clone(), g.busy)
    };
    for (id, comp, text) in [
        (TRAY_ROLLBACK_ZAPRET, Component::Zapret, "Откатить zapret"),
        (TRAY_ROLLBACK_TGWS, Component::Tgws, "Откатить tgwsproxy"),
    ] {
        let available = rollback_available(&cfg, comp, busy);
        let flags = if available { 0 } else { 0x0001 }; // MF_GRAYED
        AppendMenuW(menu, flags, id, wide(&translate(text)).as_ptr());
    }
    AppendMenuW(menu, 0x0800, 0, null()); // MF_SEPARATOR
    AppendMenuW(menu, 0, TRAY_EXIT, wide(&translate("Выход")).as_ptr());

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    // Без этого меню не закрывается по клику вне него
    SetForegroundWindow(hwnd);
    // TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN
    let cmd = TrackPopupMenu(menu, 0x0100 | 0x0002 | 0x0020, pt.x, pt.y, 0, hwnd, null());
    PostMessageW(hwnd, 0, 0, 0); // WM_NULL — рекомендуется после TrackPopupMenu
    DestroyMenu(menu);

    match cmd as usize {
        TRAY_SHOW => open_gui_window(),
        7 => { sync_from_controls(); thread::spawn(run_autoselect); }
        TRAY_START => {
            sync_from_controls();
            thread::spawn(do_start);
        }
        TRAY_STOP => {
            thread::spawn(do_stop);
        }
        TRAY_UPDATE => {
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
        }
        TRAY_SELFUPD => {
            thread::spawn(|| run_self_update_check(true));
        }
        TRAY_ROLLBACK_ZAPRET | TRAY_ROLLBACK_TGWS => {
            let comp = if cmd as usize == TRAY_ROLLBACK_ZAPRET { Component::Zapret } else { Component::Tgws };
            open_gui_window();
            confirm_rollback(comp);
        }
        TRAY_EXIT => {
            PostMessageW(hwnd, WM_APP_QUIT, 0, 0);
        }
        _ => {}
    }
}

/// Невидимое окно-контроллер: принимает команды из потоков и от второго запуска программы.
pub(crate) unsafe extern "system" fn ctl_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_APP_BUILD_ID => BUILD_ID as LRESULT,
        WM_TIMER if wparam == TIMER_TRAY => { update_tray_state(); 0 }
        0x0312 => { // WM_HOTKEY
            if !gui().cfg.hotkeys { return 0; }
            match wparam {
                201 => open_gui_window(),
                202 => { sync_from_controls(); thread::spawn(do_start); }
                203 => { thread::spawn(do_stop); }
                _ => {}
            }
            0
        }
        WM_APP_LANGUAGE => {
            let reopen_settings = SETTINGS_HWND.load(Ordering::Relaxed) != 0;
            let g = GUI_HWND.load(Ordering::Relaxed);
            if g != 0 {
                close_settings_window();
                DestroyWindow(g as HWND);
            }
            open_gui_window();
            let g = GUI_HWND.load(Ordering::Relaxed);
            if reopen_settings && g != 0 { open_settings_window(g as HWND); }
            0
        }
        WM_APP_OPEN => {
            open_gui_window();
            0
        }
        WM_APP_REFRESH => {
            refresh_ui();
            0
        }
        WM_APP_TRAYMENU => {
            show_tray_menu(hwnd);
            0
        }
        WM_APP_QUIT => {
            roblox::stop_dns_fallback();
            let g = GUI_HWND.load(Ordering::Relaxed);
            if g != 0 {
                sync_from_controls();
                close_settings_window();
                DestroyWindow(g as HWND);
            }
            unregister_hotkeys();
            KillTimer(hwnd, TIMER_TRAY);
            TRAY.with(|t| { t.borrow_mut().take(); });
            log("Выход из программы");
            persist_gui();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub(crate) unsafe fn create_controller_window() -> HWND {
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
    // Скрытое окно верхнего уровня (не показывается и не попадает на панель задач). Оно принимает команды
    // из потоков и владеет контекстным меню трея: только у такого окна меню закрывается по клику вне него.
    CreateWindowExW(
        0x80, // WS_EX_TOOLWINDOW
        class.as_ptr(),
        null(),
        0x8000_0000, // WS_POPUP
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        hinst,
        null(),
    )
}

/// Открываем уже работающий экземпляр только если он подтвердил тот же build ID.
pub(crate) fn signal_existing_instance() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW;
    unsafe {
        let class = wide(CTL_CLASS);
        let h = FindWindowW(class.as_ptr(), null());
        if h.is_null() { return false; }
        let mut build = 0usize;
        let ok = SendMessageTimeoutW(h, WM_APP_BUILD_ID, 0, 0, 0x0002, 1000, &mut build);
        if ok == 0 || build != BUILD_ID { return false; }
        PostMessageW(h, WM_APP_OPEN, 0, 0) != 0
    }
}

pub(crate) fn run_message_loop() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            let logs = LOGS_HWND.get();
            if logs != 0 && IsDialogMessageW(logs as HWND, &msg) != 0 { continue; }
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

// Translation of launcher controls. Detailed backend diagnostics are preserved verbatim.
pub(crate) fn translate(text: &str) -> String {
    if !gui().cfg.english { return text.to_string(); }
    match text {
        "Автозапуск компонентов" => "Component startup".to_string(),
        "Горячие клавиши" => "Hotkeys".to_string(),
        "вкл." => "on".to_string(),
        "выкл." => "off".to_string(),
        "Время работы (ч:м:с)" => "Uptime (h:m:s)".to_string(),
        "Копировать всё" => "Copy all".to_string(),
        "Откат" => "Rollback".to_string(),
        "Общая папка (куда качать и складывать):" => "Shared folder (downloads and files):".to_string(),
        "Тема" => "Theme".to_string(),
        "Формат: Ctrl+Alt+F9 или Ctrl+Shift+K" => "Format: Ctrl+Alt+F9 or Ctrl+Shift+K".into(),
        "Язык" => "Language".into(),
        "Своя программа" => "Custom app".into(),
        "Выбрать..." => "Browse...".into(),
        "Очистить" => "Clear".into(),
        "Показывать слот своей программы" => "Show custom app slot".into(),
        "Сохранить клавиши" => "Save shortcuts".into(),
        "По умолчанию" => "Reset defaults".into(),
        "Клавиши сохранены." => "Shortcuts saved.".into(),
        "Неверные или повторяющиеся сочетания. Пример: Ctrl+Alt+F9. Используйте Ctrl, Alt, Shift, Win и A–Z, 0–9 или F1–F11." => "Invalid or duplicate shortcuts. Example: Ctrl+Alt+F9. Use Ctrl, Alt, Shift, Win and A–Z, 0–9 or F1–F11.".into(),
        "Укажи существующий файл своей программы." => "Choose an existing custom app file.".into(),
        "Настройки" => "Settings".to_string(),
        "Папка..." => "Folder...".to_string(),
        "Скачать / обновить zapret" => "Download / update zapret".to_string(),
        "Скачать / обновить tgwsproxy" => "Download / update tgwsproxy".to_string(),
        "Что запустить:" => "Components to start:".to_string(),
        "Путь к .bat файлу zapret:" => "Path to zapret .bat file:".to_string(),
        "Выбрать .bat..." => "Select .bat...".to_string(),
        "Путь к файлу tgwsproxy:" => "Path to tgwsproxy file:".to_string(),
        "Выбрать файл..." => "Select file...".to_string(),
        "Запустить выбранное" => "Start selected".to_string(),
        "Остановить всё" => "Stop all".to_string(),
        "Остановить" => "Stop".into(),
        "Остановить zapret" => "Stop zapret".into(),
        "Остановить tgwsproxy" => "Stop tgwsproxy".into(),
        "Своя программа: остановка запрошена." => "Custom app: stop requested.".into(),
        "Своя программа: отложенный запуск отменён. Запущенный процесс не найден или недоступен." =>
            "Custom app: pending launch cancelled. No accessible running process found.".into(),
        "Подобрать стратегию" => "Select strategy".to_string(),
        "Закрытие окна не останавливает zapret и tgwsproxy." => "Closing this window does not stop the components.".to_string(),
        "Канал: t.me/tgwszapret" => "Channel: t.me/tgwszapret".to_string(),
        "работает" => "running".to_string(),
        "остановлен" => "stopped".to_string(),
        "идёт подбор стратегии..." => "selecting strategy...".to_string(),
        "приостановлен (VPN)" => "paused (VPN)".to_string(),
        "Автозапуск с Windows (запуск программы в трей)" => "Start launcher with Windows (in tray)".to_string(),
        "Открывать окно при автозапуске" => "Open window on Windows logon".to_string(),
        "Автообновление zapret и tgwsproxy (с GitHub)" => "Auto-update zapret and tgwsproxy (GitHub)".to_string(),
        "Автоперезапуск при падении" => "Restart after crash".to_string(),
        "Скрывать окно консоли zapret" => "Hide zapret console".to_string(),
        "Уведомления" => "Notifications".to_string(),
        "Проверять обновления программы" => "Check for launcher updates".to_string(),
        "Тема как в Windows" | "Как в Windows" => "Use Windows theme".into(),
        "Светлая" => "Light".into(),
        "Тёмная" => "Dark".into(),
        "OLED" => "OLED".into(),
        "Мята" => "Mint".into(),
        "Индиго" => "Indigo".into(),
        "Закат" => "Sunset".into(),
        "Роза" => "Rose".into(),
        "Картинки Roblox через OpenDNS (файл hosts)" => "Roblox images via OpenDNS (hosts file)".into(),
        "Приостанавливать zapret при активном VPN" => "Pause zapret while VPN is active".into(),
        "Канал Telegram" => "Telegram channel".into(),
        "Общая папка" => "Shared folder".into(),
        "Запустить" => "Start".into(),
        "Установить / обновить" => "Install / update".into(),
        "Диагностика" => "Diagnostics".into(),
        "Пауза zapret при VPN" => "Pause zapret on VPN".into(),
        "не обнаружен" => "not detected".into(),
        "нет адреса" => "no address".into(),
        "соединение не установлено" => "connection failed".into(),
        "Загрузка картинки Roblox" => "Roblox image download".into(),
        "API миниатюр не вернул ссылку на CDN" => "Thumbnail API returned no CDN URL".into(),
        "изображение получено" => "image received".into(),
        "CDN не вернул изображение" => "CDN returned no image".into(),
        "zapret приостановлен из-за активного VPN." => "zapret is paused while VPN is active.".into(),
        "Своя программа уже запущена." => "The custom app is already running.".into(),
        "Запуск своей программы запрошен." => "Custom app launch requested.".into(),
        "Пауза VPN завершена: zapret запущен снова" => "VPN pause ended: zapret restarted.".into(),
        "Пауза VPN завершена, но запустить zapret не удалось" => "VPN pause ended, but zapret could not restart.".into(),
        "Пауза VPN завершена. zapret остаётся выключенным" => "VPN pause ended. zapret is still stopped.".into(),
        "Запускать выбранные компоненты с Windows" => "Start selected components with Windows".to_string(),
        "Глобальные горячие клавиши" => "Global hotkeys".to_string(),
        "Версия программы" => "Launcher version".to_string(),
        "Проверить обновление" => "Check for update".to_string(),
        "Закрыть" => "Close".to_string(),
        "Журнал" => "Logs".to_string(),
        "Открыть окно" => "Open window".to_string(),
        "Проверить обновления компонентов" => "Check component updates".to_string(),
        "Проверить обновление программы" => "Check launcher update".to_string(),
        "Выход" => "Exit".to_string(),
        "Статус" => "Status".to_string(),
        "Установлено" => "Installed".to_string(),
        "Готов к запуску." => "Ready.".to_string(),
        "Запускаю..." => "Starting...".to_string(),
        "Останавливаю..." => "Stopping...".to_string(),
        "Автозапуск включён." => "Windows startup enabled.".to_string(),
        "Автозапуск выключен." => "Windows startup disabled.".to_string(),
        "Сейчас выполняется другая операция, подожди немного." => "Another operation is in progress.".to_string(),
        "Нечего запускать." => "Nothing to start.".to_string(),
        "Подбор стратегии: запускаю..." => "Strategy selection: starting...".to_string(),
        "Обновить журнал" => "Refresh log".to_string(),
        "Папка логов" => "Log folder".to_string(),
        "Нет записей за сегодня." => "No entries for today.".to_string(),
        "Горячие клавиши заняты другой программой." => "Hotkeys are already in use by another application.".to_string(),
        "Горячие клавиши включены." => "Hotkeys enabled.".to_string(),
        "Горячие клавиши выключены." => "Hotkeys disabled.".to_string(),
        "Запуск программы" => "Launcher started".to_string(),
        "Запуск программы (автозапуск с Windows)" => "Launcher started at Windows logon".to_string(),
        "Работает" => "Running".to_string(),
        "Остановлен" => "Stopped".to_string(),
        "Подбор стратегии" => "Selecting strategy".to_string(),
        "Пауза VPN" => "VPN pause".to_string(),
        "Запуск" => "Start".to_string(),
        "Обновление" => "Update".to_string(),
        "Обновление программы" => "Launcher update".to_string(),
        "Автоперезапуск" => "Auto-restart".to_string(),
        "Проверка сайтов" => "Website check".to_string(),
        "Откат версии" => "Rollback".to_string(),
        "Откатить zapret" => "Roll back zapret".to_string(),
        "Откатить tgwsproxy" => "Roll back tgwsproxy".to_string(),
        "Восстановить предыдущую версию zapret?" => "Restore the previous zapret version?".to_string(),
        "Восстановить предыдущую версию tgwsproxy?" => "Restore the previous tgwsproxy version?".to_string(),
        "пути компонентов изменились; откат недоступен" => "Component paths have changed; rollback is unavailable".to_string(),
        "Ничего не выбрано: отметь хотя бы один компонент." => "Nothing selected. Select at least one component.".to_string(),
        "Укажи путь к .bat файлу zapret (или нажми «Скачать / обновить zapret»)." => "Select a zapret .bat file or use Download / update zapret.".to_string(),
        "Укажи путь к файлу tgwsproxy (или нажми «Скачать / обновить tgwsproxy»)." => "Select the tgwsproxy file or use Download / update tgwsproxy.".to_string(),
        "Остановка выполнена (zapret и tgwsproxy остановлены)." => "Stopped zapret and tgwsproxy.".to_string(),
        "Остановка выполнена." => "Stopped.".to_string(),
        "Загрузка уже выполняется, подожди немного." => "A download is already in progress.".to_string(),
        "Идёт подбор стратегии — подожди или нажми «Остановить всё»." => "Strategy selection in progress. Wait or click Stop all.".to_string(),
        "Автозапуск выбранных компонентов" => "Starting selected components on Windows logon".to_string(),
        "VPN отключён: zapret запущен снова" => "VPN disconnected: zapret restarted".to_string(),
        "VPN отключён, но запустить zapret не удалось" => "VPN disconnected, but zapret could not be started".to_string(),
        "VPN отключён. zapret остаётся выключенным (запусти его вручную)" => "VPN disconnected. Start zapret manually if needed.".to_string(),
        "Устанавливаю обновление программы..." => "Installing launcher update...".to_string(),
        "Сейчас выполняется другая операция. Повтори обновление чуть позже." => "Another operation is in progress. Try updating later.".to_string(),
        "Не указан репозиторий программы: задай константу SELF_REPO в main.rs." => "Launcher repository missing: configure SELF_REPO in main.rs.".to_string(),
        "Подожди: сейчас выполняется другая операция." => "Another operation is in progress.".to_string(),
        "Подбор невозможен: не найдено ни одного general*.bat. Сначала скачай zapret." => "No general*.bat scripts found. Download zapret first.".to_string(),
        "Подбор отменён." => "Strategy selection cancelled.".to_string(),
        "Подбор: проверяю доступность сайтов без zapret..." => "Testing website connectivity without zapret...".to_string(),
        "Без zapret все проверочные сайты и так открываются — подбирать нечего." => "All test websites are already reachable without zapret.".to_string(),
        "Подобрать не удалось: ни одна стратегия не улучшила доступность сайтов." => "No strategy improved website connectivity.".to_string(),
        "нет сохранённой предыдущей версии" => "No previous version saved".to_string(),
        "резервная копия не найдена" => "Backup not found".to_string(),
        "резервный файл не найден" => "Backup file not found".to_string(),
        "скачанный файл повреждён или не является программой" => "Downloaded file is damaged or is not an executable".to_string(),
        "папка zapret не найдена" => "Zapret folder not found".to_string(),
        "Похоже, Discord, YouTube и SoundCloud перестали открываться при запущенном zapret (например, после смены провайдера или сети).\n\nПодобрать стратегию заново?" => "Discord, YouTube and SoundCloud seem unreachable while zapret is running (for example, after changing networks or providers).\n\nSelect a strategy again?".to_string(),
        _ => {
            if text.contains(" | ") { return text.split(" | ").map(translate).collect::<Vec<_>>().join(" | "); }
            // Common dynamic status templates; unrecognized technical details remain as originally logged.
            let mut value = text.to_string();
            for (ru, en) in [
                ("Запущено: ", "Started: "), ("Общая папка: ", "Shared folder: "),
                ("Остановка запрошена: ", "Stop requested: "),
                ("Процесс не найден или недоступен: ", "Process not found or inaccessible: "),
                ("Выбран файл: ", "Selected file: "), ("Ошибка запуска ", "Start error: "),
                ("Не найден файл ", "File not found: "), ("Не найден батник ", "Batch script not found: "),
                (". Уже запущен: ", ". Already running: "), (" уже запущены.", " already running."),
                (" уже запущен.", " already running."), ("Скачиваю ", "Downloading "),
                ("Устанавливаю ", "Installing "), ("Проверяю последний релиз ", "Checking latest release of "),
                ("Не удалось обновить ", "Could not update "), ("Не удалось перезапустить ", "Could not restart "),
                ("Не удалось откатить ", "Could not roll back "), ("Откатываю ", "Rolling back "),
                ("Подбор стратегии ", "Strategy selection "), ("Выбрана стратегия: ", "Selected strategy: "),
                ("Программа обновлена до версии ", "Launcher updated to version "), (". Файл: ", ". File: "),
                ("Доступна новая версия программы: ", "New launcher version available: "),
                ("У вас последняя версия программы (", "You have the latest launcher version ("),
                ("Не удалось проверить обновление:", "Could not check for update:"),
                ("\nУстановлена: ", "\nInstalled: "),
                ("Обновить сейчас? Программа перезапустится, zapret и tgwsproxy продолжат работать.", "Update now? The launcher will restart; zapret and tgwsproxy will continue running."),
                (" установлен: ", " installed: "), (" обновлён: ", " updated: "),
                (" откачен: ", " rolled back: "), (": уже последняя версия (", ": already up to date ("),
                (": автообновление пропущено", ": auto-update skipped"), (" МБ", " MB"),
                ("остановился — запущен заново.", "stopped and was restarted."),
                ("файл запуска не найден, автоперезапуск отключён.", "launch file not found; auto-restart disabled."),
            ] { value = value.replace(ru, en); }
            value
        }
    }
}

pub(crate) const TIMER_TRAY: usize = 2;
pub(crate) const WM_APP_LANGUAGE: u32 = 0x8000 + 5;
pub(crate) const WM_APP_BUILD_ID: u32 = 0x8000 + 7;
pub(crate) const BUILD_ID: usize = 0x06000000;
thread_local! {
    pub(crate) static TRAY: RefCell<Option<TrayIcon>> = RefCell::new(None);
    pub(crate) static LOGS_HWND: Cell<isize> = Cell::new(0);
    pub(crate) static LOG_EDIT: Cell<isize> = Cell::new(0);
    pub(crate) static LOG_FONT: Cell<isize> = Cell::new(0);
}
pub(crate) static TRAY_STATE: AtomicI32 = AtomicI32::new(-1);

pub(crate) unsafe fn update_tray_state() {
    let (english, tgws_name) = {
        let g = gui();
        (g.cfg.english, file_name_of(&g.cfg.tgws_file_path))
    };
    let state = if SELECTING.load(Ordering::Relaxed) { 3 }
    else if PAUSED_BY_VPN.load(Ordering::Relaxed) { 2 }
    else {
        let running = if UI.get().is_some() {
            let (zapret, tgws, _) = RUN_STATE.get();
            zapret || tgws
        } else {
            let [winws, winws64, winws2] = ZAPRET_PROCESSES;
            any_process_running(&[winws, winws64, winws2, &tgws_name])
        };
        i32::from(running)
    };
    let key = state + if english { 4 } else { 0 };
    if TRAY_STATE.load(Ordering::Relaxed) == key { return; }
    TRAY.with(|t| {
        if let Some(tray) = t.borrow_mut().as_mut() {
            let size = GetSystemMetrics(49).max(16) as u32;
            let icon = Icon::from_resource((state + 1) as u16, Some((size, size))).unwrap_or_else(|_| tray_icon());
            let tooltip = format!("TgWsZapret {APP_VERSION} — {}", translate(["Остановлен", "Работает", "Пауза VPN", "Подбор стратегии"][state as usize]));
            if tray.set_icon(Some(icon)).is_ok() && tray.set_tooltip(Some(tooltip)).is_ok() {
                TRAY_STATE.store(key, Ordering::Relaxed);
            }
        }
    });
}

pub(crate) unsafe fn unregister_hotkeys() {
    let hwnd = MAIN_HWND.load(Ordering::Relaxed) as HWND;
    for id in 201..=203 { UnregisterHotKey(hwnd, id); }
}

// Require at least one modifier and a single supported key. Windows reserves some combinations.
pub(crate) fn parse_hotkey(text: &str) -> Option<(u32, u32)> {
    let mut modifiers = 0u32;
    let mut key = None;
    for part in text.split('+').map(|s| s.trim().to_ascii_uppercase()) {
        let bit = match part.as_str() { "ALT" => 1, "CTRL" | "CONTROL" => 2, "SHIFT" => 4, "WIN" => 8, _ => 0 };
        if bit != 0 {
            if modifiers & bit != 0 { return None; }
            modifiers |= bit;
        } else {
            if key.is_some() { return None; }
            let bytes = part.as_bytes();
            key = if bytes.len() == 1 && (bytes[0].is_ascii_uppercase() || bytes[0].is_ascii_digit()) {
                Some(bytes[0] as u32)
            } else if let Some(n) = part.strip_prefix('F').and_then(|s| s.parse::<u32>().ok()) {
                // F12 is reserved by Windows for the debugger.
                if (1..=11).contains(&n) { Some(0x6F + n) } else { None }
            } else { None };
            if key.is_none() { return None; }
        }
    }
    if modifiers == 0 { return None; }
    Some((modifiers, key?))
}

pub(crate) fn validated_hotkeys(bindings: &[String; 3]) -> Option<[(u32, u32); 3]> {
    let keys = [parse_hotkey(&bindings[0])?, parse_hotkey(&bindings[1])?, parse_hotkey(&bindings[2])?];
    if keys[0] == keys[1] || keys[0] == keys[2] || keys[1] == keys[2] { return None; }
    Some(keys)
}

pub(crate) unsafe fn register_bindings(bindings: &[String; 3]) -> bool {
    let Some(keys) = validated_hotkeys(bindings) else { return false; };
    let hwnd = MAIN_HWND.load(Ordering::Relaxed) as HWND;
    if hwnd.is_null() { return false; }
    let ok = keys.into_iter().enumerate().all(|(i, (mods, key))| RegisterHotKey(hwnd, 201 + i as i32, mods | 0x4000, key) != 0);
    if !ok { unregister_hotkeys(); }
    ok
}

pub(crate) unsafe fn configure_hotkeys(enabled: bool) {
    unregister_hotkeys();
    let bindings = gui().cfg.hotkey_bindings.clone();
    let ok = !enabled || register_bindings(&bindings);
    gui().cfg.hotkeys = enabled && ok;
    persist_gui();
    if !ok {
        report("Горячие клавиши заняты другой программой.");
        message_box("Глобальные горячие клавиши", "Горячие клавиши заняты другой программой.", BOX_INFO);
    } else {
        report(if enabled { "Горячие клавиши включены." } else { "Горячие клавиши выключены." });
    }
    post_refresh();
}

pub(crate) unsafe fn save_hotkey_bindings(bindings: [String; 3]) {
    if validated_hotkeys(&bindings).is_none() {
        message_box("Глобальные горячие клавиши", "Неверные или повторяющиеся сочетания. Пример: Ctrl+Alt+F9. Используйте Ctrl, Alt, Shift, Win и A–Z, 0–9 или F1–F11.", BOX_INFO);
        return;
    }
    let (old, enabled) = { let g = gui(); (g.cfg.hotkey_bindings.clone(), g.cfg.hotkeys) };
    if enabled {
        unregister_hotkeys();
        if !register_bindings(&bindings) {
            let restored = register_bindings(&old);
            gui().cfg.hotkeys = restored;
            persist_gui();
            if let Some(ui) = SETTINGS_UI.get() {
                invalidate(ui.chk_hotkeys);
                for (h, text) in ui.hotkey_edits.into_iter().zip(old.iter()) { set_text_if_changed(h, text); }
            }
            message_box("Глобальные горячие клавиши", "Горячие клавиши заняты другой программой.", BOX_INFO);
            post_refresh();
            return;
        }
    }
    gui().cfg.hotkey_bindings = bindings;
    persist_gui();
    report("Клавиши сохранены.");
    message_box("Глобальные горячие клавиши", "Клавиши сохранены.", BOX_INFO);
    post_refresh();
}

#[cfg(test)]
mod hotkey_tests {
    use super::*;
    #[test]
    fn parse_and_validate() {
        assert_eq!(parse_hotkey("Ctrl+Alt+F9"), Some((3, 0x78)));
        assert_eq!(parse_hotkey("Shift+Win+A"), Some((12, 65)));
        for s in ["A", "Ctrl+Alt", "Ctrl+Ctrl+A", "Ctrl+F12", "Ctrl+A+B", "Ctrl+"] { assert!(parse_hotkey(s).is_none()); }
        assert!(validated_hotkeys(&default_hotkey_bindings()).is_some());
        assert!(validated_hotkeys(&["Ctrl+A".into(), "ctrl+a".into(), "Ctrl+B".into()]).is_none());
    }
}

pub(crate) unsafe fn refresh_logs() {
    let edit = LOG_EDIT.get();
    if edit == 0 { return; }
    let text = latest_log_text();
    let text = if text.is_empty() { translate("Нет записей за сегодня.") } else { text };
    set_text_if_changed(edit, &text);
    let len = text.encode_utf16().count();
    SendMessageW(edit as HWND, 0x00B1, len, len as LPARAM); // EM_SETSEL
    SendMessageW(edit as HWND, 0x00B7, 0, 0); // EM_SCROLLCARET
}

pub(crate) unsafe fn close_logs_window() {
    let hwnd = LOGS_HWND.get();
    if hwnd != 0 { DestroyWindow(hwnd as HWND); }
}

pub(crate) unsafe extern "system" fn logs_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            LOGS_HWND.set(hwnd as isize);
            let font = make_font(false);
            LOG_FONT.set(font as isize);
            let edit = mk(hwnd, font, "EDIT", "", WS_TABSTOP | 0x0004 | 0x0800 | 0x0040 | 0x00200000, WS_EX_CLIENTEDGE, (12,12,596,342), 0);
            LOG_EDIT.set(edit);
            if THEME.get().map(|t| t.dark).unwrap_or(false) {
                SetWindowTheme(edit as HWND, wide("DarkMode_CFD").as_ptr(), null());
            }
            SendMessageW(edit as HWND, 0x00C5, 256 * 1024, 0); // EM_SETLIMITTEXT
            button(hwnd, font, "Обновить журнал", (12,364,160,28), ID_BTN_LOG_REFRESH);
            button(hwnd, font, "Папка логов", (180,364,144,28), ID_BTN_LOG_FOLDER);
            button(hwnd, font, "Копировать всё", (332,364,172,28), ID_BTN_LOG_COPY);
            button(hwnd, font, "Закрыть", (512,364,96,28), ID_BTN_LOG_CLOSE);
            refresh_logs();
            0
        }
        WM_COMMAND => {
            match (wparam & 0xFFFF) as i32 {
                ID_BTN_LOG_REFRESH => refresh_logs(),
                ID_BTN_LOG_COPY => {
                    let edit = LOG_EDIT.get() as HWND;
                    if !edit.is_null() {
                        SendMessageW(edit, 0x00B1, 0, -1); // EM_SETSEL
                        SendMessageW(edit, 0x0301, 0, 0); // WM_COPY
                    }
                }
                ID_BTN_LOG_FOLDER => {
                    let dir = LOG_DIR.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let path = Path::new(&dir).join("logs");
                    if fs::create_dir_all(&path).is_ok() {
                        ShellExecuteW(hwnd, wide("open").as_ptr(), wide(&path.to_string_lossy()).as_ptr(), null(), null(), 1);
                    }
                }
                ID_BTN_LOG_CLOSE | 2 => { DestroyWindow(hwnd); }
                _ => {}
            }
            0
        }
        WM_ERASEBKGND => {
            if let Some(t) = THEME.get() {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, t.bg_brush as HBRUSH);
                1
            } else { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            if let Some(t) = THEME.get() {
                SetTextColor(wparam as HDC, t.text);
                SetBkColor(wparam as HDC, t.box_bg);
                t.edit_brush as LRESULT
            } else { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DRAWITEM => { draw_item(lparam); 1 }
        WM_CLOSE => { DestroyWindow(hwnd); 0 }
        WM_DESTROY => {
            LOGS_HWND.set(0);
            LOG_EDIT.set(0);
            let font = LOG_FONT.replace(0);
            if font != 0 { DeleteObject(font as *mut c_void); }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

pub(crate) unsafe fn open_logs_window() {
    if LOGS_HWND.get() != 0 { SetForegroundWindow(LOGS_HWND.get() as HWND); return; }
    let owner = GUI_HWND.load(Ordering::Relaxed) as HWND;
    if owner.is_null() { return; }
    let hinst = GetModuleHandleW(null());
    let class = wide("TGWSZapretLogs");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32, style: 3, lpfnWndProc: Some(logs_proc),
        cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst, hIcon: load_app_icon(false),
        hCursor: LoadCursorW(null_mut(), 32512usize as *const u16), hbrBackground: null_mut(),
        lpszMenuName: null(), lpszClassName: class.as_ptr(), hIconSm: load_app_icon(true),
    };
    RegisterClassExW(&wc);
    let style = 0x00C0_0000 | 0x0008_0000;
    let mut rc = RECT { left: 0, top: 0, right: sc(620), bottom: sc(404) };
    AdjustWindowRectEx(&mut rc, style, 0, 0);
    let w = rc.right - rc.left; let h = rc.bottom - rc.top;
    let hwnd = CreateWindowExW(0, class.as_ptr(), wide(&translate("Журнал")).as_ptr(), style,
        ((GetSystemMetrics(0)-w)/2).max(0), ((GetSystemMetrics(1)-h)/2).max(0), w, h,
        owner, null_mut(), hinst, null());
    if !hwnd.is_null() {
        if let Some(theme) = THEME.get() {
            set_titlebar_theme(hwnd, theme.mode);
        }
        ShowWindow(hwnd, 5); UpdateWindow(hwnd); SetForegroundWindow(hwnd);
    }
}

