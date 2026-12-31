//! Сеть: обновления zapret и tgwsproxy, обновление программы, автоподбор стратегии

use super::*;

// ───────────────────────── Обновления с GitHub ─────────────────────────

#[derive(Deserialize)]
pub(crate) struct GhAsset {
    pub(crate) name: String,
    pub(crate) browser_download_url: String,
}

#[derive(Deserialize)]
pub(crate) struct GhRelease {
    pub(crate) tag_name: String,
    pub(crate) assets: Vec<GhAsset>,
}

pub(crate) struct LatestRelease {
    pub(crate) tag: String,
    pub(crate) asset_name: String,
    pub(crate) url: String,
}

pub(crate) struct UpdateResult {
    pub(crate) changed: bool,
    pub(crate) path: String,
    pub(crate) version: String,
    pub(crate) message: String,
    /// Для обновления: прежняя версия; для отката: версия, с которой откатились
    pub(crate) prev_version: String,
    pub(crate) prev_path: String,
    /// Прежняя версия сохранена для отката
    pub(crate) backed_up: bool,
}

/// `overall` — жёсткий предел на весь запрос (включая скачивание тела), чтобы ничего не висело вечно.
pub(crate) fn http_agent(overall: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .timeout(overall)
        .build()
}

pub(crate) fn pick_asset(comp: Component, assets: &[GhAsset]) -> Option<&GhAsset> {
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

pub(crate) fn fetch_latest_release(comp: Component) -> Result<LatestRelease, String> {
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

pub(crate) fn norm_version(v: &str) -> String {
    v.trim().trim_start_matches(|c| c == 'v' || c == 'V').to_string()
}

pub(crate) fn same_version(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && norm_version(a) == norm_version(b)
}

/// Качает на диск потоком и сообщает прогресс (МБ), чтобы в окне было видно, что происходит.
pub(crate) fn download_to_file(url: &str, dest: &Path, label: &str, progress: &dyn Fn(String)) -> Result<(), String> {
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
pub(crate) fn extract_zip(zip_path: &Path, out_dir: &Path) -> Result<(), String> {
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

pub(crate) fn replace_file(src: &Path, dest: &Path) -> Result<(), String> {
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

pub(crate) fn collect_files_with_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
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

pub(crate) fn lower_file_name(p: &Path) -> String {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase()
}

/// Оставляет текущий .bat, если он на месте, иначе ищет general.bat (потом любой не service*.bat).
pub(crate) fn pick_zapret_bat(managed: &Path, current: &str) -> Result<String, String> {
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
pub(crate) fn update_component(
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
        prev_version: String::new(),
        prev_path: String::new(),
        backed_up: false,
    };

    if !install_unmanaged && !cur_managed {
        return Ok(unchanged(format!("{}: автообновление пропущено", comp.label())));
    }

    let latest = fetch_latest_release(comp)?;

    // После отката автообновление пропускает ту версию, с которой откатились (ручное обновление её установит)
    let skip_ver = match comp {
        Component::Zapret => cfg.zapret_skip_version.clone(),
        Component::Tgws => cfg.tgws_skip_version.clone(),
    };
    if !install_unmanaged && same_version(&skip_ver, &latest.tag) {
        return Ok(unchanged(format!(
            "{}: версия {} пропущена после отката",
            comp.label(),
            latest.tag
        )));
    }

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
    let restart = pause_for_maintenance(comp, &stop_name);
    if restart.is_some() {
        thread::sleep(Duration::from_millis(1500));
    }

    // Сохраняем текущую версию для отката (если она лежит в общей папке)
    let mut backed_up = false;
    if cur_managed {
        let backup_root = Path::new(&cfg.default_dir).join("backups");
        let backup_res: Result<(), String> = match comp {
            Component::Zapret => backup_zapret(&managed, &backup_root.join("zapret")),
            Component::Tgws => backup_tgws(&cur_path, &backup_root.join("tgwsproxy")),
        };
        match backup_res {
            Ok(()) => backed_up = true,
            Err(e) => log(&format!("Резервная копия {} не создана: {e}", comp.label())),
        }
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
    resume_after_maintenance(comp, restart, &cfg.default_dir, &final_path);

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
        prev_version: cur_ver.clone(),
        prev_path: cur_path.clone(),
        backed_up,
    })
}

pub(crate) fn apply_result(cfg: &mut SavedConfig, comp: Component, r: &UpdateResult) {
    match comp {
        Component::Zapret => {
            cfg.zapret_bat_path = r.path.clone();
            cfg.zapret_version = r.version.clone();
            if r.backed_up {
                cfg.zapret_prev_version = r.prev_version.clone();
                cfg.zapret_prev_path = r.prev_path.clone();
            }
        }
        Component::Tgws => {
            cfg.tgws_file_path = r.path.clone();
            cfg.tgws_version = r.version.clone();
            if r.backed_up {
                cfg.tgws_prev_version = r.prev_version.clone();
                cfg.tgws_prev_path = r.prev_path.clone();
            }
        }
    }
}

// ───────────────────────── резервные копии и откат версий ─────────────────────────

pub(crate) fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy().ends_with(".tmp") {
            continue; // временные файлы загрузки
        }
        let to = dst.join(&name);
        if from.is_dir() {
            copy_dir_all(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Копирует всю папку zapret в backups\zapret (прежняя копия заменяется).
pub(crate) fn backup_zapret(managed: &Path, backup: &Path) -> Result<(), String> {
    if !managed.is_dir() {
        return Err("папка zapret не найдена".to_string());
    }
    let _ = fs::remove_dir_all(backup);
    copy_dir_all(managed, backup).map_err(|e| e.to_string())
}

/// Копирует текущий exe tgwsproxy в backups\tgwsproxy (прежняя копия заменяется).
pub(crate) fn backup_tgws(cur_path: &str, backup_dir: &Path) -> Result<(), String> {
    let src = Path::new(cur_path);
    let name = src.file_name().ok_or_else(|| "нет имени файла".to_string())?;
    let _ = fs::remove_dir_all(backup_dir);
    fs::create_dir_all(backup_dir).map_err(|e| e.to_string())?;
    fs::copy(src, backup_dir.join(name)).map(|_| ()).map_err(|e| e.to_string())
}

/// Возвращает предыдущую версию из резервной копии. Пользовательские списки (*-user.txt) остаются из текущей версии.
pub(crate) fn rollback_component(comp: Component, cfg: &SavedConfig) -> Result<UpdateResult, String> {
    let (prev_ver, prev_path, cur_ver, cur_path) = match comp {
        Component::Zapret => (
            cfg.zapret_prev_version.clone(),
            cfg.zapret_prev_path.clone(),
            cfg.zapret_version.clone(),
            cfg.zapret_bat_path.clone(),
        ),
        Component::Tgws => (
            cfg.tgws_prev_version.clone(),
            cfg.tgws_prev_path.clone(),
            cfg.tgws_version.clone(),
            cfg.tgws_file_path.clone(),
        ),
    };
    if prev_ver.trim().is_empty() || prev_path.trim().is_empty() {
        return Err("нет сохранённой предыдущей версии".to_string());
    }
    let managed = Path::new(&cfg.default_dir).join(comp.dir_name());
    let backup = Path::new(&cfg.default_dir).join("backups").join(comp.dir_name());
    if !backup.is_dir() {
        return Err("резервная копия не найдена".to_string());
    }

    // Откат работает только с управляемой установкой и полной резервной копией.
    // Не удаляем произвольный файл, если пользователь сменил путь к компоненту.
    let invalid_path = || "пути компонентов изменились; откат недоступен".to_string();
    let managed_real = fs::canonicalize(&managed).map_err(|_| invalid_path())?;
    let current_real = fs::canonicalize(&cur_path).map_err(|_| invalid_path())?;
    if !current_real.is_file() || !path_under(&current_real.display().to_string(), &managed_real) {
        return Err(invalid_path());
    }
    let prev_rel = Path::new(&prev_path).strip_prefix(&managed).map_err(|_| invalid_path())?;
    if prev_rel.as_os_str().is_empty()
        || !prev_rel.components().all(|p| matches!(p, std::path::Component::Normal(_)))
        || (comp == Component::Tgws && prev_rel.components().count() != 1)
    {
        return Err(invalid_path());
    }
    let backup_real = fs::canonicalize(&backup).map_err(|_| "резервная копия не найдена".to_string())?;
    let saved_file = fs::canonicalize(backup.join(prev_rel)).map_err(|_| "резервный файл не найден".to_string())?;
    if !saved_file.is_file() || !path_under(&saved_file.display().to_string(), &backup_real) {
        return Err("резервный файл не найден".to_string());
    }

    let stop_name = file_name_of(&cur_path);
    let restart = pause_for_maintenance(comp, &stop_name);
    if restart.is_some() {
        thread::sleep(Duration::from_millis(1500));
    }

    let restore: Result<String, String> = match comp {
        Component::Zapret => (|| {
            let mut lists: Vec<PathBuf> = Vec::new();
            collect_files_with_ext(&managed, "txt", &mut lists);
            lists.retain(|p| lower_file_name(p).ends_with("-user.txt"));

            let hold = managed.with_file_name("zapret.rollback");
            let _ = fs::remove_dir_all(&hold);
            if managed.exists() {
                fs::rename(&managed, &hold).map_err(|e| format!("перенос текущей версии: {e}"))?;
            }
            if let Err(e) = fs::rename(&backup, &managed) {
                let _ = fs::rename(&hold, &managed);
                return Err(format!("восстановление: {e}"));
            }
            // Пользовательские списки возвращаем из текущей версии (она сейчас лежит в hold)
            for p in &lists {
                if let Ok(rel) = p.strip_prefix(&managed) {
                    let from = hold.join(rel);
                    let to = managed.join(rel);
                    if let Some(parent) = to.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::copy(&from, &to);
                }
            }
            let _ = fs::remove_dir_all(&hold);
            Ok(prev_path.clone())
        })(),
        Component::Tgws => (|| {
            let name = file_name_of(&prev_path);
            let src = backup.join(&name);
            if !src.is_file() {
                return Err("резервный файл не найден".to_string());
            }
            fs::create_dir_all(&managed).map_err(|e| format!("папка: {e}"))?;
            let dest = managed.join(&name);
            let tmp = managed.join(".rollback.tmp");
            fs::copy(&src, &tmp).map_err(|e| format!("копирование: {e}"))?;
            replace_file(&tmp, &dest)?;
            if norm_path(&cur_path) != norm_path(&dest.display().to_string()) {
                let _ = fs::remove_file(&cur_path);
            }
            let _ = fs::remove_dir_all(&backup);
            Ok(dest.display().to_string())
        })(),
    };

    let launch_path = match &restore {
        Ok(p) => p.clone(),
        Err(_) => cur_path.clone(),
    };
    resume_after_maintenance(comp, restart, &cfg.default_dir, &launch_path);

    let new_path = restore?;
    Ok(UpdateResult {
        changed: true,
        path: new_path,
        version: prev_ver.clone(),
        message: format!("{} откачен: {} → {}", comp.label(), cur_ver, prev_ver),
        prev_version: cur_ver,
        prev_path: String::new(),
        backed_up: false,
    })
}

pub(crate) fn apply_rollback(cfg: &mut SavedConfig, comp: Component, r: &UpdateResult) {
    match comp {
        Component::Zapret => {
            cfg.zapret_bat_path = r.path.clone();
            cfg.zapret_version = r.version.clone();
            cfg.zapret_prev_version.clear();
            cfg.zapret_prev_path.clear();
            cfg.zapret_skip_version = r.prev_version.clone();
        }
        Component::Tgws => {
            cfg.tgws_file_path = r.path.clone();
            cfg.tgws_version = r.version.clone();
            cfg.tgws_prev_version.clear();
            cfg.tgws_prev_path.clear();
            cfg.tgws_skip_version = r.prev_version.clone();
        }
    }
}

// ───────────────────────── Обновление самой программы ─────────────────────────

pub(crate) static SELF_UPDATING: AtomicBool = AtomicBool::new(false);

pub(crate) const BOX_INFO: u32 = 0x40 | 0x1_0000 | 0x4_0000; // MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST
pub(crate) const BOX_ASK: u32 = 0x4 | 0x40 | 0x1_0000 | 0x4_0000; // + MB_YESNO

pub(crate) fn message_box(title: &str, text: &str, style: u32) -> i32 {
    unsafe { MessageBoxW(null_mut(), wide(&translate(text)).as_ptr(), wide(&translate(title)).as_ptr(), style) }
}

pub(crate) fn parse_version(v: &str) -> Vec<u64> {
    let nv = norm_version(v);
    let core = nv.split(|c: char| c == '-' || c == '+').next().unwrap_or("");
    core.split('.')
        .map(|p| p.trim().parse::<u64>().unwrap_or(0))
        .collect()
}

pub(crate) fn is_newer(latest: &str, current: &str) -> bool {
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

pub(crate) fn fetch_self_release() -> Result<LatestRelease, String> {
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
pub(crate) fn install_self_update(latest: &LatestRelease) -> Result<(), String> {
    let current = env::current_exe().map_err(|e| format!("путь к программе: {e}"))?;
    let default_dir = gui().cfg.default_dir.clone();
    let fallback = Path::new(&default_dir).join("tgwszapret.exe");

    // Ставим на место текущего exe. Если его там уже нет (файл перенесли или удалили, либо запускали из архива),
    // замену сделать нельзя — тогда ставим в общую папку, а новая версия сама поправит автозапуск.
    let in_place = current.is_file();
    let target = if in_place { current.clone() } else { fallback.clone() };
    let dir = target
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&dir).map_err(|e| format!("создание папки {}: {e}", dir.display()))?;
    let tmp = PathBuf::from(format!("{}.update.tmp", target.display()));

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
    let mut moved = !in_place;
    let placed: PathBuf = if in_place {
        let old = PathBuf::from(format!("{}.old", current.display()));
        let _ = fs::remove_file(&old);
        match fs::rename(&current, &old) {
            Ok(()) => {
                if let Err(e) = fs::rename(&tmp, &current) {
                    let _ = fs::rename(&old, &current);
                    let _ = fs::remove_file(&tmp);
                    return Err(format!("установка новой версии: {e}"));
                }
                current.clone()
            }
            Err(_) => {
                // Нет прав на запись рядом с программой — ставим в общую папку
                moved = true;
                if let Some(parent) = fallback.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::remove_file(&fallback);
                let copied = fs::copy(&tmp, &fallback);
                let _ = fs::remove_file(&tmp);
                copied.map_err(|e| format!("установка в {}: {e}", fallback.display()))?;
                fallback.clone()
            }
        }
    } else {
        replace_file(&tmp, &fallback)?;
        fallback.clone()
    };

    if moved {
        log(&format!(
            "Программа установлена в новое место: {} (прежний файл недоступен)",
            placed.display()
        ));
    }

    let work_dir = placed
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut cmd = Command::new(&placed);
    cmd.arg("--after-update").current_dir(&work_dir);
    if !moved && GUI_HWND.load(Ordering::Relaxed) == 0 {
        // Окно не было открыто — после обновления тоже тихо уходим в трей.
        // При переносе exe запускаем без этого флага: новая версия обновит путь автозапуска.
        cmd.arg("--autostart");
    }
    if let Err(e) = cmd.spawn() {
        return Err(format!(
            "новая версия установлена, но не запустилась ({e}). Запусти программу вручную: {}",
            placed.display()
        ));
    }
    Ok(())
}

pub(crate) fn self_update_flow(manual: bool) {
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
pub(crate) fn run_self_update_check(manual: bool) {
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

// ───────────────────────── Автоподбор стратегии zapret ─────────────────────────

/// Дописывает в файл строки, которых там ещё нет. Возвращает, сколько добавлено.
pub(crate) fn append_missing_lines(path: &Path, lines: &[&str]) -> Result<usize, String> {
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

/// Добавляет домены Discord и SoundCloud в пользовательский список zapret (lists\list-general-user.txt).
/// Если ни один батник не подключает этот файл, дополнительно дописывает их в lists\list-general.txt.
pub(crate) fn ensure_extra_hosts(zapret_root: &Path) -> Result<usize, String> {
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

pub(crate) fn probe_url(url: &str, secs: u64) -> bool {
    // Маршрут и CDN могут кратко менять состояние. Две попытки уменьшают
    // ложные провалы диагностики, но не маскируют устойчивую ошибку.
    for attempt in 0..2 {
        let timeout = if attempt == 0 { secs } else { secs.max(2) / 2 };
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(timeout))
            .timeout_read(Duration::from_secs(timeout))
            .timeout(Duration::from_secs(timeout + 2))
            .build();
        match agent.get(url).set("User-Agent", USER_AGENT).call() {
            Ok(_) => return true,
            // Любой HTTP-ответ (даже 403/404) означает, что соединение с сайтом не заблокировано
            Err(ureq::Error::Status(_, _)) => return true,
            Err(_) if attempt == 0 => thread::sleep(Duration::from_millis(150)),
            Err(_) => {}
        }
    }
    false
}

pub(crate) static DIAGNOSTICS_RUNNING: AtomicBool = AtomicBool::new(false);

/// Получает внешний IPv4/IPv6 через несколько независимых сервисов.
pub(crate) fn public_ip() -> Option<String> {
    for url in [
        "https://api.ipify.org",
        "https://ifconfig.me/ip",
        "https://icanhazip.com",
    ] {
        let Ok(response) = http_agent(Duration::from_secs(8))
            .get(url)
            .set("User-Agent", USER_AGENT)
            .call()
        else {
            continue;
        };
        let Ok(text) = response.into_string() else {
            continue;
        };
        let value = text.trim();
        if value.parse::<std::net::IpAddr>().is_ok() {
            return Some(value.to_string());
        }
    }
    None
}

pub(crate) fn run_diagnostics() {
    if DIAGNOSTICS_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    post_refresh();
    let cfg = gui().cfg.clone();
    let vpn = detect_vpn().unwrap_or_else(|| translate("не обнаружен"));
    let proxy = detect_system_proxy().unwrap_or_else(|| translate("не обнаружен"));
    let ip = public_ip().unwrap_or_else(|| translate("не определён"));
    let zapret = component_running(Component::Zapret, "");
    let tgws = component_running(Component::Tgws, &file_name_of(&cfg.tgws_file_path));
    let state = |running| translate(if running { "работает" } else { "остановлен" });
    let policy = translate(if cfg.vpn_pause { "вкл." } else { "выкл." });
    let mut lines = vec![
        format!("zapret: {}", state(zapret)),
        format!("tgwsproxy: {}", state(tgws)),
        format!("VPN: {vpn}"),
        format!("Прокси: {proxy}"),
        format!("Внешний IP: {ip}"),
        format!("{}: {policy}", translate("Пауза zapret при VPN")),
    ];
    lines.extend(roblox::diagnose_images());
    let summary = lines.join("\r\n");
    log(&format!("Диагностика | {}", lines.join(" | ")));
    let title = wide(&translate("Диагностика"));
    let text = wide(&summary);
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), BOX_INFO); }
    DIAGNOSTICS_RUNNING.store(false, Ordering::Release);
    post_refresh();
}

/// Быстрая предпроверка: по одному ключевому адресу каждого сервиса (Discord, YouTube, SoundCloud) — индексы в PROBES.
pub(crate) const QUICK_PROBES: [usize; 3] = [0, 2, 4];

/// Проверяет адреса из PROBES с указанными индексами параллельно (каждый на новом соединении) с тайм-аутом `secs`.
pub(crate) fn probe_indices(indices: &[usize], secs: u64) -> Vec<bool> {
    let handles: Vec<thread::JoinHandle<bool>> = indices
        .iter()
        .map(|&i| {
            let url = PROBES[i].1.to_string();
            thread::spawn(move || probe_url(&url, secs))
        })
        .collect();
    handles.into_iter().map(|h| h.join().unwrap_or(false)).collect()
}

/// Проверяет все адреса из PROBES. Результаты идут в порядке PROBES.
pub(crate) fn probe_all() -> Vec<bool> {
    let all: Vec<usize> = (0..PROBES.len()).collect();
    probe_indices(&all, 5)
}

pub(crate) fn service_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for p in PROBES.iter() {
        if !names.contains(&p.0) {
            names.push(p.0);
        }
    }
    names
}

/// Сервис считается рабочим, только если открылись ВСЕ его адреса.
pub(crate) fn service_ok(results: &[bool], service: &str) -> bool {
    PROBES
        .iter()
        .enumerate()
        .filter(|(_, p)| p.0 == service)
        .all(|(i, _)| results.get(i).copied().unwrap_or(false))
}

/// Оценка: полностью рабочий сервис весит больше любого числа отдельных адресов.
pub(crate) fn probe_score(results: &[bool]) -> usize {
    let hosts = results.iter().filter(|ok| **ok).count();
    let services = service_names()
        .iter()
        .filter(|name| service_ok(results, name))
        .count();
    services * 100 + hosts
}

pub(crate) fn max_score() -> usize {
    service_names().len() * 100 + PROBES.len()
}

pub(crate) fn probe_summary(results: &[bool]) -> String {
    service_names()
        .iter()
        .map(|name| format!("{name} {}", if service_ok(results, name) { "✓" } else { "✗" }))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Ждёт `ms` миллисекунд; false — если нажали «Остановить всё».
pub(crate) fn sleep_cancellable(ms: u64) -> bool {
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

/// Ждёт, пока zapret появится в списке процессов (want_running = true) или исчезнет (false), но не дольше max_ms.
/// true — нужное состояние достигнуто. Прерывается по «Остановить всё».
pub(crate) fn wait_zapret(want_running: bool, max_ms: u64) -> bool {
    let mut waited = 0;
    while waited < max_ms {
        if component_running(Component::Zapret, "") == want_running {
            return true;
        }
        if CANCEL.load(Ordering::Relaxed) {
            return false;
        }
        thread::sleep(Duration::from_millis(150));
        waited += 150;
    }
    component_running(Component::Zapret, "") == want_running
}

pub(crate) fn restore_zapret(was_running: bool, prev_bat: &str, default_dir: &str) {
    if was_running && Path::new(prev_bat).is_file() {
        let _ = launch_component(Component::Zapret, default_dir, prev_bat);
    }
}

pub(crate) fn run_autoselect() {
    {
        let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if vpn_blocks_zapret() {
            report("zapret приостановлен из-за активного VPN.");
            post_refresh();
            return;
        }
        let mut g = gui();
        if g.busy {
            g.status = "Подожди: сейчас выполняется другая операция.".to_string();
            drop(g);
            post_refresh();
            return;
        }
        g.busy = true;
        CANCEL.store(false, Ordering::Relaxed);
        SELECTING.store(true, Ordering::Relaxed);
    }
    post_refresh();

    autoselect_inner();

    SELECTING.store(false, Ordering::Relaxed);
    gui().busy = false;
    post_refresh();
}

pub(crate) fn autoselect_inner() {
    if let Some(name) = detect_vpn() {
        report(format!(
            "Включён VPN ({name}): подбор стратегии нужно делать без VPN. Отключи VPN и повтори."
        ));
        return;
    }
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
    // Порядок проверки: сначала стратегия, которая подошла в прошлый раз (если она рабочая, подбор закончится сразу),
    // затем по гайдам Flowseal варианты «FAKE TLS AUTO» и «ALT», потом остальные
    let last = cfg.last_strategy.to_lowercase();
    candidates.sort_by_key(|p| {
        let n = lower_file_name(p);
        let rank: i32 = if !last.is_empty() && n == last {
            -1
        } else if n.contains("fake tls auto") {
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
            "Подбор: в списки zapret добавлены домены Discord и SoundCloud (записей: {added})"
        )),
        Ok(_) => {}
        Err(e) => log(&format!("Подбор: не удалось добавить домены Discord и SoundCloud в списки zapret: {e}")),
    }

    let perfect = max_score();
    let n = candidates.len();
    let was_running = component_running(Component::Zapret, "");
    let prev = cfg.zapret_bat_path.clone();
    log(&format!("Подбор стратегии: найдено вариантов — {n}"));

    stop_component(Component::Zapret, "");
    wait_zapret(false, 2500);
    if CANCEL.load(Ordering::Relaxed) {
        report("Подбор отменён.");
        return;
    }

    set_status("Подбор: проверяю доступность сайтов без zapret...");
    post_refresh();
    let baseline_res = probe_all();
    let baseline = probe_score(&baseline_res);
    log(&format!("Подбор: без zapret — {}", probe_summary(&baseline_res)));
    if baseline == perfect {
        let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if CANCEL.load(Ordering::Relaxed) {
            report("Подбор отменён.");
            return;
        }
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
        wait_zapret(false, 2500);
        let result = {
            let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if CANCEL.load(Ordering::Relaxed) {
                break;
            }
            launch_component(Component::Zapret, &cfg.default_dir, &bat_str)
        };
        if let Err(e) = result {
            log(&format!("Подбор: {name} — не запустился: {e}"));
            continue;
        }
        // Ждём появления процесса (обычно 1–2 секунды), а не фиксированные 6 секунд
        if !wait_zapret(true, 6000) {
            if CANCEL.load(Ordering::Relaxed) {
                break;
            }
            log(&format!("Подбор: {name} — процесс zapret не появился"));
            continue;
        }
        // Даём драйверу перехвата подключиться
        if !sleep_cancellable(1500) {
            break;
        }

        // Быстрая предпроверка: если не открылся ни один из трёх ключевых сайтов, стратегия не подходит
        let quick = probe_indices(&QUICK_PROBES, 3);
        if !quick.iter().any(|ok| *ok) {
            log(&format!("Подбор: {name} — ни один ключевой сайт не открылся"));
            continue;
        }
        // Полная проверка остальных адресов — только для подходящих стратегий
        let rest: Vec<usize> = (0..PROBES.len()).filter(|i| !QUICK_PROBES.contains(i)).collect();
        let rest_res = probe_indices(&rest, 5);
        let mut res = vec![false; PROBES.len()];
        for (k, &i) in QUICK_PROBES.iter().enumerate() {
            res[i] = quick[k];
        }
        for (k, &i) in rest.iter().enumerate() {
            res[i] = rest_res[k];
        }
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
    let _operation = START_STOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if CANCEL.load(Ordering::Relaxed) {
        report("Подбор отменён.");
        return;
    }

    match best {
        Some((bat, _score, res)) => {
            let path = bat.display().to_string();
            {
                let mut g = gui();
                g.cfg.zapret_bat_path = path.clone();
                g.cfg.last_strategy = file_name_of(&path);
            }
            persist_gui();
            let started = launch_component(Component::Zapret, &cfg.default_dir, &path).is_ok();
            WANT_ZAPRET.store(started, Ordering::Relaxed);
            if started {
                roblox::start_dns_fallback();
            }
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
