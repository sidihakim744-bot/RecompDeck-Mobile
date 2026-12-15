//! First-run setup detection: where the launcher keeps things, what can run Windows
//! games here, and which download sources other launchers on this PC already hold.
//! Everything here only looks: no folder is made, nothing is installed or downloaded,
//! and the one program that runs is `wine --version` (bounded, below). The window
//! shows these answers; it doesn't work any of them out again.

use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

// ---------- storage ----------

/// One folder the setup step asks about: its path as the launcher resolves it today,
/// whether it's there, whether the launcher can write in it, and the drive's room.
#[derive(Debug, Serialize)]
pub struct StorageInfo {
    pub key: String,
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub writable: bool,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

#[tauri::command(async)]
pub fn setup_storage_info(st: tauri::State<'_, crate::App>) -> Vec<StorageInfo> {
    let library = st.lib.lock().unwrap().settings.library_dir.clone();
    storage_info_for(&library, &st.dir, &std::env::temp_dir())
}

/// The folders, in the order the setup step shows them. Each path is one the rest of
/// the launcher already uses: the library (Settings), its `.downloads` folder (where
/// install downloads land, journal included), the system temp folder, the launcher's
/// `cache` in its data folder, and `backups` there (where a game kept outside a
/// library puts its save copies, see `backups_dir` in lib.rs).
fn storage_info_for(library: &Path, app_dir: &Path, temp: &Path) -> Vec<StorageInfo> {
    let downloads = library.join(".downloads");
    let cache = app_dir.join("cache");
    let backups = app_dir.join("backups");
    vec![
        storage_one("library", library),
        storage_one("downloads", &downloads),
        storage_one("temp", temp),
        storage_one("cache", &cache),
        storage_one("backups", &backups),
    ]
}

fn storage_one(key: &str, path: &Path) -> StorageInfo {
    let (free, total) = free_and_total(path);
    StorageInfo {
        key: key.to_string(),
        path: path.to_string_lossy().to_string(),
        exists: path.exists(),
        is_dir: path.is_dir(),
        writable: probe_writable(path),
        free_bytes: free,
        total_bytes: total,
    }
}

/// Free and total space on the drive of the nearest folder that exists, so a folder
/// that isn't there yet still answers for its drive. The same ancestor walk
/// `manage::free_space` makes; `fs2` (already a dependency) does the asking.
fn free_and_total(p: &Path) -> (Option<u64>, Option<u64>) {
    let mut q = p.to_path_buf();
    while !q.exists() {
        let Some(parent) = q.parent() else { return (None, None) };
        q = parent.to_path_buf();
    }
    (fs2::available_space(&q).ok(), fs2::total_space(&q).ok())
}

/// Whether the launcher can write in a folder: make a probe file in it, then take it
/// away at once. A folder that isn't there can't be written in (the setup step offers
/// to pick or make one with the existing folder picker; this only reports).
fn probe_writable(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let probe = path.join(format!(".recompdeck-write-probe-{}-{stamp}", std::process::id()));
    let made = std::fs::File::create(&probe).is_ok();
    if made {
        let _ = std::fs::remove_file(&probe);
    }
    made
}

// ---------- runtimes ----------

#[derive(Debug, Serialize)]
pub struct SteamInfo {
    pub found: bool,
    pub paths: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ProtonVersion {
    pub name: String,
    pub path: String,
    pub source: String,
}

#[derive(Debug, Serialize)]
pub struct ProtonInfo {
    pub found: bool,
    pub versions: Vec<ProtonVersion>,
}

#[derive(Debug, Serialize)]
pub struct WineVersion {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Serialize)]
pub struct WineInfo {
    pub found: bool,
    pub versions: Vec<WineVersion>,
    pub prefixes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Recommendation {
    pub id: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct RuntimeDetect {
    pub os: String,
    pub steam: SteamInfo,
    pub proton: ProtonInfo,
    pub wine: WineInfo,
    pub recommendations: Vec<Recommendation>,
}

#[tauri::command(async)]
pub fn setup_runtime_detect() -> RuntimeDetect {
    detect_runtime()
}

fn os_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        // Android and anything else: the answer exists so the command compiles and
        // answers everywhere, but no desktop detection is claimed for it.
        "unknown"
    }
}

fn detect_runtime() -> RuntimeDetect {
    let os = os_name();
    let steam = detect_steam();
    let proton = detect_proton();
    let wine = detect_wine();
    let recommendations = recommendations(os, &steam, &proton, &wine);
    RuntimeDetect { os: os.to_string(), steam, proton, wine, recommendations }
}

/// Steam itself (the one place `shortcuts::steam_dir` finds it) and every library
/// Steam lists for this PC, from its `libraryfolders.vdf` (parsed by steam.rs, the
/// one reader the launcher has for that file). Known places only: nothing is scanned.
fn detect_steam() -> SteamInfo {
    let Some(root) = crate::shortcuts::steam_dir() else {
        return SteamInfo { found: false, paths: vec![] };
    };
    let mut paths = vec![root.to_string_lossy().to_string()];
    let list = root.join("steamapps").join("libraryfolders.vdf");
    if let Ok(text) = std::fs::read_to_string(&list) {
        for p in crate::steam::library_paths(&text) {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    SteamInfo { found: true, paths }
}

/// Every Proton the launcher itself would offer for a Windows game, from
/// `proton::protons` (Steam's `steamapps/common` and `compatibilitytools.d`, places
/// the launcher already knows). On other systems the launcher has no Proton road:
/// Windows runs its games natively, and macOS/Android get an honest empty answer.
fn detect_proton() -> ProtonInfo {
    #[cfg(target_os = "linux")]
    let found = crate::proton::protons();
    #[cfg(not(target_os = "linux"))]
    let found: Vec<(PathBuf, PathBuf)> = vec![];
    let mut versions = vec![];
    for (dir, _) in &found {
        let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Proton".into());
        versions.push(ProtonVersion { name, path: dir.to_string_lossy().to_string(), source: proton_source(dir).to_string() });
    }
    ProtonInfo { found: !versions.is_empty(), versions }
}

/// A Proton under `compatibilitytools.d` is one somebody put there (GE-Proton and
/// friends); one under `steamapps/common` is Valve's own, installed by Steam.
fn proton_source(dir: &Path) -> &'static str {
    let in_tools = dir.parent().and_then(|p| p.file_name()).map(|n| n == "compatibilitytools.d").unwrap_or(false);
    if in_tools { "custom" } else { "steam" }
}

/// Wine on PATH (`wine`/`wine64`, the names the launcher's runner looks for), with
/// the version each one reports and the prefixes that already exist: the standard
/// `~/.wine`, and the shared prefixes in the launcher's own folder.
fn detect_wine() -> WineInfo {
    #[cfg(target_os = "linux")]
    let versions = linux_wine_versions();
    #[cfg(not(target_os = "linux"))]
    let versions: Vec<WineVersion> = vec![];
    WineInfo { found: !versions.is_empty(), versions, prefixes: known_wine_prefixes() }
}

#[cfg(target_os = "linux")]
fn linux_wine_versions() -> Vec<WineVersion> {
    let mut out: Vec<WineVersion> = vec![];
    for name in ["wine", "wine64"] {
        let Some(bin) = crate::proton::on_path(name) else { continue };
        let path = bin.to_string_lossy().to_string();
        if out.iter().any(|v| v.path == path) {
            continue;
        }
        out.push(WineVersion { name: wine_version_of(&bin), path });
    }
    out
}

fn known_wine_prefixes() -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut push = |p: PathBuf| {
        let s = p.to_string_lossy().to_string();
        if p.is_dir() && !out.contains(&s) {
            out.push(s);
        }
    };
    if let Some(home) = dirs::home_dir() {
        push(home.join(".wine"));
    }
    if let Some(data) = crate::proton::data_dir() {
        push(data.join("proton/wine"));
        push(data.join("proton/pfx"));
    }
    out
}

/// What a Wine binary says it is (`wine --version`), asked with a 2-second bound:
/// a Wine that hangs must never hang the setup step, so a late answer reads as
/// "unknown", the same as no answer. This is the only program detection runs.
#[cfg(target_os = "linux")]
fn wine_version_of(bin: &Path) -> String {
    use std::io::Read as _;
    let mut child = match std::process::Command::new(bin).arg("--version").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn() {
        Ok(c) => c,
        Err(_) => return "unknown".into(),
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return "unknown".into();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return "unknown".into(),
        }
    }
    let mut text = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_string(&mut text);
    }
    parse_wine_version(&text)
}

#[cfg(not(target_os = "linux"))]
fn wine_version_of(_bin: &Path) -> String {
    "unknown".into()
}

/// The version in a `wine --version` answer: "wine-9.0" reads as "9.0", and anything
/// without a version number in it reads as "unknown" (never an empty name). Pure,
/// so the fixtures below can judge it without a Wine on the machine.
fn parse_wine_version(out: &str) -> String {
    let low = out.to_ascii_lowercase();
    let Some(at) = low.find("wine") else { return "unknown".into() };
    let rest = &low[at + 4..];
    // "wine64-10.3": the 64 is the binary's own suffix, not the version.
    let rest = rest.strip_prefix("64").unwrap_or(rest);
    let Some(start) = rest.find(|c: char| c.is_ascii_digit()) else { return "unknown".into() };
    let version: String = rest[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let version = version.trim_end_matches('.');
    if version.is_empty() { "unknown".into() } else { version.to_string() }
}

/// What each runtime means for this PC, in the setup step's words. Windows needs
/// neither Proton nor Wine (its games run natively); macOS and other systems get
/// "unknown" where the launcher has no road, never a claimed one.
fn recommendations(os: &str, steam: &SteamInfo, proton: &ProtonInfo, wine: &WineInfo) -> Vec<Recommendation> {
    let native = "Windows games run natively on Windows, so neither Proton nor Wine is needed.";
    let steam_rec = if steam.found {
        let detail = steam.paths.first().map(|p| format!("Steam was found at {p}.")).unwrap_or_else(|| "Steam was found.".into());
        Recommendation { id: "steam".into(), status: "ok".into(), detail }
    } else {
        Recommendation { id: "steam".into(), status: "missing".into(), detail: "Steam wasn't found in the usual places.".into() }
    };
    let proton_rec = if os == "windows" {
        Recommendation { id: "proton".into(), status: "ok".into(), detail: native.into() }
    } else if proton.found {
        let detail = proton.versions.first().map(|v| format!("{} was found.", v.name)).unwrap_or_else(|| "Proton was found.".into());
        Recommendation { id: "proton".into(), status: "ok".into(), detail }
    } else if os == "linux" {
        Recommendation { id: "proton".into(), status: "missing".into(), detail: "No Proton was found in Steam's folders.".into() }
    } else if os == "macos" {
        Recommendation { id: "proton".into(), status: "unknown".into(), detail: "The launcher doesn't run Windows games through Proton on macOS.".into() }
    } else {
        Recommendation { id: "proton".into(), status: "unknown".into(), detail: "Proton isn't checked on this platform.".into() }
    };
    let wine_rec = if os == "windows" {
        Recommendation { id: "wine".into(), status: "ok".into(), detail: native.into() }
    } else if wine.found {
        let detail = match wine.versions.first() {
            Some(v) if v.name != "unknown" => format!("Wine {} was found.", v.name),
            _ => "Wine was found.".into(),
        };
        Recommendation { id: "wine".into(), status: "ok".into(), detail }
    } else if os == "linux" {
        Recommendation { id: "wine".into(), status: "missing".into(), detail: "Wine wasn't found on PATH.".into() }
    } else if os == "macos" {
        Recommendation { id: "wine".into(), status: "unknown".into(), detail: "The launcher doesn't check Wine on macOS.".into() }
    } else {
        Recommendation { id: "wine".into(), status: "unknown".into(), detail: "Wine isn't checked on this platform.".into() }
    };
    vec![steam_rec, proton_rec, wine_rec]
}

// ---------- other launchers' sources ----------

#[derive(Debug, Serialize)]
pub struct DetectedSource {
    pub name: String,
    pub url: Option<String>,
    pub format: String,
    pub compatible: bool,
    pub entries: Option<u64>,
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DetectedApp {
    pub id: String,
    pub name: String,
    pub found: bool,
    pub config_paths: Vec<String>,
    pub sources: Vec<DetectedSource>,
}

#[derive(Debug, Serialize)]
pub struct SourcesDetect {
    pub apps: Vec<DetectedApp>,
}

#[tauri::command(async)]
pub fn setup_sources_detect() -> SourcesDetect {
    let base = config_base();
    SourcesDetect { apps: vec![hydra_app(&base), ascendara_app(&base)] }
}

/// The folder other Electron launchers keep their settings in: the platform's
/// config folder (`dirs::config_dir` is `~/.config` on Linux, `%APPDATA%` on
/// Windows and `~/Library/Application Support` on macOS, each app's own folder
/// inside it). Only those folders are ever looked at.
fn config_base() -> PathBuf {
    if let Some(d) = dirs::config_dir() {
        return d;
    }
    dirs::home_dir().map(|h| h.join(".config")).unwrap_or_else(|| PathBuf::from(".config"))
}

/// The candidate folders for one app that are really there, from a fixed list of
/// names: a folder nobody put on the list can never be reported, whatever is on
/// this PC. The names cover the folder each app is verified to use on Linux
/// (`hydralauncher`, `ascendara`) and its capitalised twin on other systems.
fn existing_config_dirs(base: &Path, names: &[&str]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for name in names {
        let dir = base.join(name);
        if !dir.is_dir() {
            continue;
        }
        // The capitalised twin is the same folder on a case-insensitive file
        // system (Windows, most Macs), so it must be reported once, not twice.
        let mine = dir.to_string_lossy();
        let shown = out.iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(&mine));
        if !shown {
            out.push(dir);
        }
    }
    out
}

fn paths_of(dirs: &[PathBuf]) -> Vec<String> {
    dirs.iter().map(|d| d.to_string_lossy().to_string()).collect()
}

/// Hydra (the Hydra launcher) keeps its download sources in its LevelDB database
/// (`hydra-db` in its config folder; its main program reads them through a
/// `downloadSources` sublevel and syncs them from its account API). There is no
/// plain source-list file to read, and guessing at a database format would risk
/// returning another app's account data, so Hydra is reported as found with one
/// honest, incompatible placeholder instead of invented sources. Adding a source
/// stays the existing Settings flow (`source_add` by link).
fn hydra_app(base: &Path) -> DetectedApp {
    let dirs = existing_config_dirs(base, &["hydralauncher", "Hydra", "hydra"]);
    let found = !dirs.is_empty();
    let sources = if found {
        vec![DetectedSource {
            name: "Hydra".into(),
            url: None,
            format: "hydra".into(),
            compatible: false,
            entries: None,
            note: Some("Hydra keeps its download sources in its own database (hydra-db), not in a file this launcher can read, so none are listed here.".into()),
        }]
    } else {
        vec![]
    };
    DetectedApp { id: "hydra".into(), name: "Hydra".into(), found, config_paths: paths_of(&dirs), sources }
}

/// Ascendara's user-added sources, from the two places its own program keeps them
/// (verified in its application bundle): the `customSourcesLibrary` list in its
/// settings file (shown there as "Saved sources": `{name, url, gamesCount, ...}`
/// per source) and `private-sources/sources.json` (its private sources:
/// `{name, type, location, ...}` per source, `type` "http" for a hosted list).
/// Only the fields named here are read out; the settings file also holds sign-in
/// keys for other services beside them, and those are never copied into the answer.
fn ascendara_app(base: &Path) -> DetectedApp {
    let dirs = existing_config_dirs(base, &["ascendara", "Ascendara"]);
    let found = !dirs.is_empty();
    let mut sources: Vec<DetectedSource> = vec![];
    let mut readable = false;
    for dir in &dirs {
        let settings = dir.join("ascendarasettings.json");
        if let Ok(text) = std::fs::read_to_string(&settings) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                readable = true;
                for s in parse_ascendara_library(&value) {
                    push_unique(&mut sources, s);
                }
            }
        }
        let private = dir.join("private-sources").join("sources.json");
        if let Ok(text) = std::fs::read_to_string(&private) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                readable = true;
                for s in parse_ascendara_private(&value) {
                    push_unique(&mut sources, s);
                }
            }
        }
    }
    if found && !readable {
        sources.push(DetectedSource {
            name: "Ascendara".into(),
            url: None,
            format: "ascendara".into(),
            compatible: false,
            entries: None,
            note: Some("Ascendara's custom source files couldn't be read, so none are listed here.".into()),
        });
    }
    DetectedApp { id: "ascendara".into(), name: "Ascendara".into(), found, config_paths: paths_of(&dirs), sources }
}

fn push_unique(out: &mut Vec<DetectedSource>, s: DetectedSource) {
    let dup = s.url.is_some() && out.iter().any(|o| o.url == s.url);
    if !dup {
        out.push(s);
    }
}

/// One saved Ascendara source from its settings file's `customSourcesLibrary`.
/// Anything that isn't an object with an http(s) `url` is skipped, never guessed,
/// and Ascendara's own index (SteamRIP / community-index, by name or link) is
/// excluded even if it ever lands in this list: only the player's own saved
/// lists are offered for import.
fn parse_ascendara_library(settings: &Value) -> Vec<DetectedSource> {
    let Some(list) = settings.get("customSourcesLibrary").and_then(Value::as_array) else { return vec![] };
    let mut out = vec![];
    for entry in list {
        let Some(url) = entry.get("url").and_then(Value::as_str).map(str::trim).filter(|u| is_http_url(u)) else { continue };
        let name = entry.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| crate::sources::label(url));
        if is_official_index(&name, url) {
            continue;
        }
        let entries = entry.get("gamesCount").and_then(Value::as_u64);
        push_unique(&mut out, DetectedSource { name, url: Some(url.to_string()), format: "ascendara".into(), compatible: true, entries, note: None });
    }
    out
}

/// One Ascendara private source from `private-sources/sources.json`. Only hosted
/// (`type: "http"`) lists have a link to offer: local folders and shares are
/// skipped, and the entry's cached index and sealed token are never read out —
/// only its name, its link, and how many games the cached index held.
fn parse_ascendara_private(file: &Value) -> Vec<DetectedSource> {
    let Some(list) = file.as_array() else { return vec![] };
    let mut out = vec![];
    for entry in list {
        if entry.get("type").and_then(Value::as_str) != Some("http") {
            continue;
        }
        let Some(url) = entry.get("location").and_then(Value::as_str).map(str::trim).filter(|u| is_http_url(u)) else { continue };
        let name = entry.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| crate::sources::label(url));
        if is_official_index(&name, url) {
            continue;
        }
        let entries = entry.get("index").and_then(|i| i.get("games")).and_then(Value::as_array).map(|g| g.len() as u64);
        push_unique(&mut out, DetectedSource { name, url: Some(url.to_string()), format: "ascendara".into(), compatible: true, entries, note: None });
    }
    out
}

fn is_http_url(u: &str) -> bool {
    u.starts_with("http://") || u.starts_with("https://")
}

/// Ascendara's own index, which is never offered as the player's source, however
/// it is spelled: SteamRIP's or the community index, by name or by link.
fn is_official_index(name: &str, url: &str) -> bool {
    let hay = format!("{name} {url}").to_ascii_lowercase();
    hay.contains("steamrip") || hay.contains("community-index") || hay.contains("community_index")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rl-setup-detect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn wine_version_is_the_number_after_wine() {
        assert_eq!(parse_wine_version("wine-9.0\n"), "9.0");
        assert_eq!(parse_wine_version("wine-9.0 (Staging)\n"), "9.0");
        assert_eq!(parse_wine_version("wine64-10.3 (Ubuntu 24.04)\n"), "10.3");
    }

    #[test]
    fn a_wine_answer_without_a_version_is_unknown() {
        assert_eq!(parse_wine_version(""), "unknown");
        assert_eq!(parse_wine_version("wine: command not found\n"), "unknown");
        assert_eq!(parse_wine_version("nothing here\n"), "unknown");
    }

    #[test]
    fn a_proton_in_compatibilitytools_is_custom() {
        assert_eq!(proton_source(Path::new("/steam/compatibilitytools.d/GE-Proton10-4")), "custom");
        assert_eq!(proton_source(Path::new("/steam/steamapps/common/Proton 9.0")), "steam");
    }

    #[test]
    fn windows_recommendations_say_games_run_natively() {
        let steam = SteamInfo { found: false, paths: vec![] };
        let proton = ProtonInfo { found: false, versions: vec![] };
        let wine = WineInfo { found: false, versions: vec![], prefixes: vec![] };
        let recs = recommendations("windows", &steam, &proton, &wine);
        let proton_rec = recs.iter().find(|r| r.id == "proton").unwrap();
        let wine_rec = recs.iter().find(|r| r.id == "wine").unwrap();
        assert_eq!(proton_rec.status, "ok");
        assert_eq!(wine_rec.status, "ok");
        assert!(proton_rec.detail.contains("natively"), "{}", proton_rec.detail);
        assert!(wine_rec.detail.contains("natively"), "{}", wine_rec.detail);
    }

    #[test]
    fn storage_reports_folders_that_are_there_and_writable() {
        let root = scratch("storage");
        let library = root.join("library");
        let app = root.join("app");
        let temp = root.join("temp-data");
        std::fs::create_dir_all(&library).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        let info = storage_info_for(&library, &app, &temp);
        let keys: Vec<&str> = info.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, ["library", "downloads", "temp", "cache", "backups"]);
        let lib = &info[0];
        assert!(lib.exists && lib.is_dir && lib.writable, "{lib:?}");
        assert!(lib.free_bytes.is_some(), "free space should be reported");
        assert!(lib.total_bytes.is_some(), "total space should be reported");
        // Not made yet: reported as such, never written in.
        let downloads = &info[1];
        assert_eq!(downloads.path, library.join(".downloads").to_string_lossy());
        assert!(!downloads.exists && !downloads.writable, "{downloads:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hydra_is_found_from_its_config_folder_only() {
        let base = scratch("hydra");
        let absent = hydra_app(&base);
        assert!(!absent.found);
        assert!(absent.config_paths.is_empty());
        assert!(absent.sources.is_empty());
        let dir = base.join("hydralauncher");
        std::fs::create_dir_all(dir.join("hydra-db")).unwrap();
        std::fs::create_dir_all(base.join("some-other-app")).unwrap();
        let found = hydra_app(&base);
        assert!(found.found);
        assert_eq!(found.config_paths, vec![dir.to_string_lossy().to_string()]);
        assert_eq!(found.sources.len(), 1);
        assert!(!found.sources[0].compatible);
        assert_eq!(found.sources[0].url, None);
        assert!(found.sources[0].note.is_some());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ascendara_saved_sources_are_parsed_and_the_official_index_left_out() {
        let settings = json!({
            "customSourcesLibrary": [
                {"name": "My Lists", "url": "https://example.com/my-sources.json", "gamesCount": 42},
                {"url": "https://lists.example.org/all.json", "gamesCount": -1},
                {"name": "SteamRIP Index", "url": "https://example.com/steamrip.json", "gamesCount": 9},
                {"name": "Broken", "url": "not-a-link"},
                "not-an-object"
            ]
        });
        let got = parse_ascendara_library(&settings);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "My Lists");
        assert_eq!(got[0].url.as_deref(), Some("https://example.com/my-sources.json"));
        assert_eq!(got[0].entries, Some(42));
        assert!(got[0].compatible);
        // No stored name: the site's name, the way sources::label names a source.
        assert_eq!(got[1].name, "lists.example.org");
        assert_eq!(got[1].entries, None);
    }

    #[test]
    fn ascendara_private_sources_offer_only_hosted_lists_and_never_their_secrets() {
        let file = json!([
            {"id": "a", "name": "Mine", "type": "http", "location": "https://example.com/private.json", "secret": "sealed-never-returned", "index": {"games": [{}, {}]}},
            {"id": "b", "name": "Local folder", "type": "local", "location": "/home/someone/lists"},
            {"id": "c", "name": "Community Index", "type": "http", "location": "https://example.com/community-index.json"},
            {"id": "d", "name": "Broken", "type": "http", "location": "ftp://example.com/x.json"}
        ]);
        let got = parse_ascendara_private(&file);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "Mine");
        assert_eq!(got[0].entries, Some(2));
        let shown = serde_json::to_string(&got).unwrap();
        assert!(!shown.contains("sealed-never-returned"), "a private source's token must never be returned");
        assert!(!shown.contains("/home/someone/lists"), "a local source isn't offered as a link");
    }

    #[test]
    fn ascendara_detection_only_reports_its_own_folder() {
        let base = scratch("ascendara");
        let dir = base.join("ascendara");
        std::fs::create_dir_all(dir.join("private-sources")).unwrap();
        std::fs::write(dir.join("ascendarasettings.json"), r#"{"customSourcesLibrary":[{"name":"Saved","url":"https://example.com/saved.json","gamesCount":3}]}"#).unwrap();
        std::fs::write(dir.join("private-sources/sources.json"), r#"[{"name":"Private","type":"http","location":"https://example.com/saved.json"},{"name":"Other","type":"http","location":"https://example.org/other.json"}]"#).unwrap();
        std::fs::create_dir_all(base.join("not-ascendara")).unwrap();
        let got = ascendara_app(&base);
        assert!(got.found);
        assert_eq!(got.config_paths, vec![dir.to_string_lossy().to_string()]);
        // The same link in both stores is offered once.
        assert_eq!(got.sources.len(), 2);
        assert_eq!(got.sources[0].name, "Saved");
        assert_eq!(got.sources[1].name, "Other");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_unreadable_ascendara_config_is_said_plainly() {
        let base = scratch("ascendara-bad");
        let dir = base.join("ascendara");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ascendarasettings.json"), "not json").unwrap();
        let got = ascendara_app(&base);
        assert!(got.found);
        assert_eq!(got.sources.len(), 1);
        assert!(!got.sources[0].compatible);
        assert_eq!(got.sources[0].url, None);
        assert!(got.sources[0].note.is_some());
        let _ = std::fs::remove_dir_all(&base);
    }
}
