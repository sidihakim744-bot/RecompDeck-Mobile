//! The list of recomps and each one's GitHub releases, read from recomplauncher.com.
//!
//! Both are kept on disk, so the launcher opens with the last copy when it's offline and the
//! Library always works. Releases come through recomplauncher.com/api/gh.php, which asks GitHub
//! once for everyone and keeps working past GitHub's rate limit.

use crate::assets::Asset;
use crate::Error;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The server everything is read from (see net.rs, where its address lives).
pub fn base() -> String {
    crate::net::base()
}

/// How long the PC Discovery list is used before asking again: an hour, so a recomp the store just
/// added shows soon after. The main catalog's freshness is the player's own setting
/// (`catalog_ttl_hours` in `settings.ui`, read by `catalog_fresh_seconds`) since the catalog moved
/// to a static file the player can point at another address.
pub const LIST_FRESH: u64 = 3600;
/// The catalog asked for by default: a static JSON file in the `projects` shape
/// `normalize_catalog` reads. `settings.ui.catalog_url` replaces it when set (see
/// `list_url_for`); empty there means this address. No credential is ever sent with it.
pub const DEFAULT_CATALOG_URL: &str = "https://sidihakim744-bot.github.io/RecompDeck-Catalog/data/catalog.json";
/// Hours a downloaded main catalog stays fresh when the player hasn't set
/// `catalog_ttl_hours` (1..=168): six, so a recomp the store just added shows soon after.
pub const DEFAULT_CATALOG_TTL_HOURS: u64 = 6;
/// How long each recomp's release info is used before asking again.
pub const RELEASES_FRESH: u64 = 6 * 3600;
/// How long what players say about each recomp is used before asking again.
pub const COUNTS_FRESH: u64 = 3600;
/// The longest a launch with nothing on disk waits for the list, every try of the logical ask
/// together. The list is about 12 MB, and on a slow link the transfer alone takes longer than
/// the 15 s this used to be: the download was thrown away unfinished every time, no copy ever
/// reached the disk, and every launch started cold and failed the same way -- an empty Catalog
/// in front of a player whose connection worked. 60 s lets a slow but working link finish,
/// while a site that can't be reached still ends here, never waiting without limit (the window
/// then retries in the background; see CATALOG_RETRY_MS in ui/app.js).
pub const COLD_CATALOG_BUDGET: Duration = Duration::from_secs(60);

/// The total budget for asking for the list when there's nothing on disk to show meanwhile: None
/// when the player pressed Refresh (their own ask, waited on as before) or a copy is on disk
/// (served at once, refreshed in the background).
pub fn cold_budget(force: bool, on_disk: bool) -> Option<Duration> {
    if force || on_disk {
        None
    } else {
        Some(COLD_CATALOG_BUDGET)
    }
}

/// How long one ask for the list may take. With a copy on disk the usual 20 s is plenty: the
/// copy is shown meanwhile, and an ask that runs out only leaves it stale. With nothing saved,
/// the ask has to outlast the whole transfer of the list -- a per-ask timeout shorter than
/// the download kills it every time, so nothing is ever saved and every launch starts cold
/// again (the total is still bounded by COLD_CATALOG_BUDGET where the window waits on it).
/// Game downloads keep their own timeouts; this is the list only.
fn list_wait(on_disk: bool) -> Duration {
    if on_disk {
        crate::net::LONGER
    } else {
        COLD_CATALOG_BUDGET
    }
}

/// The list has been asked for once since the launcher opened: after that it comes from disk,
/// whatever its age, until the player presses Refresh, a push or the half-hourly look asks again.
static LIST_ASKED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
    /// A GitLab project's number (gl.php gives it): its uploaded files live under
    /// gitlab.com/-/project/<number>/uploads/.
    #[serde(default)]
    pub project_id: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Fetched {
    pub data: Value,
    /// True when this is the copy on disk because the site couldn't be reached.
    pub offline: bool,
    /// Seconds since the copy on disk was saved (0 when fresh).
    pub age: u64,
    /// Best-effort GitHub repository status, separate from the release array.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

fn age_of(p: &Path) -> Option<u64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(SystemTime::now().duration_since(m).unwrap_or_default().as_secs())
}

pub(crate) fn save(p: &Path, v: &Value) {
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_vec(v).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

pub(crate) fn load(p: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// What the site said last time about a file kept on disk (its ETag and Last-Modified), so the
/// next ask can be "only if it changed" and an unchanged file comes back as a tiny 304.
fn tag_file(file: &Path) -> PathBuf {
    let mut n = file.as_os_str().to_owned();
    n.push(".tag");
    PathBuf::from(n)
}

fn load_tag(file: &Path) -> (Option<String>, Option<String>) {
    let v: Value = std::fs::read(tag_file(file)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() < 300).map(String::from);
    (s("etag"), s("modified"))
}

/// The copy on disk is current again (the site said it hasn't changed): its age starts over.
fn touch(file: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().append(true).open(file) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Asks the site for a JSON file. With `file` (the copy on disk), only if it changed: None means
/// it didn't (304), and the copy on disk is still right.
/// `token`: the player's sign-in, for a list only some accounts may see.
async fn get_json(http: &reqwest::Client, url: &str, wait: Duration, player: bool, file: Option<&Path>, token: Option<&str>) -> Result<Option<(Value, reqwest::header::HeaderMap)>, Error> {
    let mut rb = http.get(url).timeout(wait);
    if let Some(t) = token {
        rb = rb.bearer_auth(t).header("X-RL-Token", t);
    }
    if let Some(f) = file.filter(|f| f.is_file()) {
        let (etag, modified) = load_tag(f);
        if let Some(e) = etag {
            rb = rb.header(reqwest::header::IF_NONE_MATCH, e);
        }
        if let Some(m) = modified {
            rb = rb.header(reqwest::header::IF_MODIFIED_SINCE, m);
        }
    }
    let normal: &[u16] = if url.contains(ANDROID_LIST) { &[403] } else { &[] };
    let r = crate::net::send_allowing(rb, url, player, normal).await?;
    if r.status() == reqwest::StatusCode::NOT_MODIFIED && file.map(|f| f.is_file()).unwrap_or(false) {
        return Ok(None);
    }
    // The Android list while Android is hidden on the website: only testers get it.
    if r.status() == reqwest::StatusCode::FORBIDDEN && url.contains(ANDROID_LIST) {
        return Err(Error::Msg(if token.is_some() { NOT_TESTER } else { SIGN_IN_TESTER }.into()));
    }
    if !r.status().is_success() {
        return Err(Error::Net(format!("{} answered {}", host_of(url), r.status().as_u16())));
    }
    let headers = r.headers().clone();
    match r.json::<Value>().await {
        Ok(v) => Ok(Some((v, headers))),
        Err(e) => {
            crate::net::bad_answer(url);
            Err(e.into())
        }
    }
}

/// Who a request went to, for what the player reads: the site, or a Forgejo project's own server.
fn host_of(url: &str) -> String {
    reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| "recomplauncher.com".into())
}

fn save_tag_from(file: &Path, h: &reqwest::header::HeaderMap) {
    let g = |k: reqwest::header::HeaderName| h.get(k).and_then(|v| v.to_str().ok()).map(String::from);
    let (etag, modified) = (g(reqwest::header::ETAG), g(reqwest::header::LAST_MODIFIED));
    if etag.is_none() && modified.is_none() {
        let _ = std::fs::remove_file(tag_file(file));
    } else {
        let _ = std::fs::write(tag_file(file), serde_json::to_vec(&serde_json::json!({ "etag": etag, "modified": modified })).unwrap_or_default());
    }
}

/// The copy on disk, if there's one that looks right, with how old it is.
fn on_disk(file: &Path, check: fn(&Value) -> bool) -> Option<Fetched> {
    let v = load(file).filter(check)?;
    Some(Fetched { archived: None, data: v, offline: crate::net::offline(), age: age_of(file).unwrap_or(0) })
}

/// The copy on disk when it's younger than `fresh` seconds; otherwise the site is asked, and the
/// copy on disk (any age) is used when it can't be reached. A site that's resting isn't asked.
async fn cached(http: &reqwest::Client, url: &str, file: PathBuf, fresh: u64, wait: Duration, player: bool, check: fn(&Value) -> bool) -> Result<Fetched, Error> {
    cached_as(http, url, file, fresh, wait, player, check, None).await
}

/// `cached`, signed in as the player (`token`).
#[allow(clippy::too_many_arguments)]
async fn cached_as(http: &reqwest::Client, url: &str, file: PathBuf, fresh: u64, wait: Duration, player: bool, check: fn(&Value) -> bool, token: Option<&str>) -> Result<Fetched, Error> {
    let have = on_disk(&file, check);
    if let Some(h) = &have {
        if h.age < fresh || crate::net::resting(url, player) {
            return Ok(Fetched { archived: h.archived, data: h.data.clone(), offline: h.age >= fresh, age: h.age });
        }
    }
    match get_json(http, url, wait, player, have.as_ref().map(|_| file.as_path()), token).await {
        // Unchanged since the copy on disk: a 304 of a few bytes instead of the whole file.
        Ok(None) => {
            touch(&file);
            match have {
                Some(h) => Ok(Fetched { offline: false, age: 0, ..h }),
                None => Err(Error::Net(format!("{} sent something unexpected", host_of(url)))),
            }
        }
        Ok(Some((v, headers))) if check(&v) => {
            let v = if url.contains(ANDROID_LIST) { android_view(v) } else { v };
            save(&file, &v);
            save_tag_from(&file, &headers);
            Ok(Fetched { archived: None, data: v, offline: false, age: 0 })
        }
        Ok(Some(_)) => {
            crate::net::bad_answer(url);
            have.map(|h| Fetched { offline: true, ..h }).ok_or_else(|| Error::Net(format!("{} sent something unexpected", host_of(url))))
        }
        Err(e) => match have {
            Some(h) => Ok(Fetched { offline: true, ..h }),
            None => Err(e),
        },
    }
}

/// The website's Android list: the same shape as the old PC list, with each game's Android
/// download (`assets.android`, `android_tag` and the rest; see the site's docs/backend/18-android.md).
const ANDROID_LIST: &str = "/api/pc.php?a=android";
const SIGN_IN_TESTER: &str = "Android games are only open to testers for now. Sign in with your tester account.";
const NOT_TESTER: &str = "Android games are only open to testers for now, and this account isn't one.";

/// Where the list comes from: the player's own address (`settings.ui.catalog_url`) when it is an
/// http(s) address, else the default static catalog. No sign-in is sent to the default (or to any
/// address that is not the tester list: `list_token_for`). `RL_API` keeps its old meaning
/// (net::base: a local copy of the site to test against): set and with no address of one's own,
/// the list comes from there, as it did before the catalog moved to the static file.
pub fn list_url_for(custom: &str) -> String {
    let custom = custom.trim();
    let lower = custom.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return custom.to_string();
    }
    if std::env::var("RL_API").is_ok_and(|v| !v.trim().is_empty()) {
        legacy_catalog_url()
    } else {
        DEFAULT_CATALOG_URL.into()
    }
}

/// The address the list on disk (`cache/pc-catalog.json`) was fetched from before the catalog
/// became configurable: the site's PC list (recomplauncher.com/pc-catalog.json, built from
/// `base()` in net.rs). Kept only so a cache saved from it is still read once (see
/// `list_file_for_read` and `migrate_legacy_cache`) and then written under its new key.
fn legacy_catalog_url() -> String {
    format!("{}/pc-catalog.json", base())
}

/// Whether `url` is an address the legacy cache file could have been fetched from: the old
/// site PC list, the Android tester list, or the new default that replaces the old one. A
/// player's other address never reads that file: it belongs to a different catalog.
fn is_legacy_catalog_url(url: &str) -> bool {
    url == DEFAULT_CATALOG_URL || url == legacy_catalog_url() || (cfg!(target_os = "android") && url == format!("{}{ANDROID_LIST}", base()))
}

/// A stable short key for an address, the patron of the source lists' cache (sources.rs
/// `cache_file`): FNV-1a over the address, so two catalogs never share a cache file.
fn url_key(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The file a catalog address is cached in, keyed on the address (see `url_key`).
pub fn list_file_for(dir: &Path, url: &str) -> PathBuf {
    dir.join(format!("cache/pc-catalog-{}.json", url_key(url)))
}

/// The list file as it was kept before it was keyed on its address.
fn legacy_list_file(dir: &Path) -> PathBuf {
    dir.join("cache/pc-catalog.json")
}

/// The cache file to read for `url`: its own keyed file, or - while that does not exist yet and
/// `url` is one the legacy file was fetched from - the legacy file, read once as a fallback.
/// Writes always go to the keyed file (`migrate_legacy_cache` copies the fallback there first,
/// so a fetch that fails keeps serving it).
pub fn list_file_for_read(dir: &Path, url: &str) -> PathBuf {
    let keyed = list_file_for(dir, url);
    if keyed.is_file() || !is_legacy_catalog_url(url) {
        return keyed;
    }
    let legacy = legacy_list_file(dir);
    if legacy.is_file() { legacy } else { keyed }
}

/// Copies the legacy cache into `url`'s keyed file when the keyed file does not exist yet, keeping
/// the legacy file's time: the copy is then exactly as old as the copy it replaces, so the stale
/// decision and the offline fallback behave as they did on the legacy file alone.
fn migrate_legacy_cache(dir: &Path, url: &str) {
    let keyed = list_file_for(dir, url);
    if keyed.is_file() || !is_legacy_catalog_url(url) {
        return;
    }
    let legacy = legacy_list_file(dir);
    let Some(v) = load(&legacy).filter(list_ok) else { return };
    save(&keyed, &v);
    if let Ok(m) = std::fs::metadata(&legacy).and_then(|m| m.modified()) {
        if let Ok(f) = std::fs::OpenOptions::new().append(true).open(&keyed) {
            let _ = f.set_modified(m);
        }
    }
}

/// The player's catalog address from `settings.ui` (`catalog_url`): the effective address for
/// every catalog path, through `list_url_for`.
pub fn catalog_url_for(ui: &Value) -> String {
    list_url_for(ui.get("catalog_url").and_then(Value::as_str).unwrap_or(""))
}

/// How many hours a downloaded catalog stays fresh (`catalog_ttl_hours` in `settings.ui`):
/// the player's hours bounded to 1..=168, six when unset or unreadable.
pub fn catalog_ttl_hours(ui: &Value) -> u64 {
    let raw = ui.get("catalog_ttl_hours").and_then(Value::as_f64).unwrap_or(f64::NAN);
    if !raw.is_finite() {
        return DEFAULT_CATALOG_TTL_HOURS;
    }
    let hours = raw.round();
    if hours < 1.0 {
        1
    } else if hours > 168.0 {
        168
    } else {
        hours as u64
    }
}

/// The catalog's fresh time in seconds for the stale decisions (`catalog_ttl_hours`).
pub fn catalog_fresh_seconds(ui: &Value) -> u64 {
    catalog_ttl_hours(ui) * 3600
}

/// `settings.ui` as last saved in `library.json`: what a caller that only has the app's folder
/// (the older callers of `catalog`) reads the catalog address and fresh time from. The window's
/// own paths pass the in-memory settings instead (`catalog_url_for` on `st.lib` settings).
fn settings_ui_on_disk(dir: &Path) -> Value {
    load(&dir.join("library.json")).and_then(|v| v.get("settings")?.get("ui").cloned()).unwrap_or(Value::Null)
}

fn http_url(s: &str) -> bool {
    let s = s.trim().to_ascii_lowercase();
    s.starts_with("http://") || s.starts_with("https://")
}

/// One project of the static catalog (`projects[]`) as an internal catalog entry, or None when
/// the project has no id or no name: one such project is skipped, it does not fail the catalog.
/// A byte count as the display strings the catalogs carry ("850 MB", "1.2 GB"): binary units,
/// one decimal when it helps, no trailing ".0". Only for showing, never for deciding.
fn display_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut unit = "B";
    for u in UNITS {
        unit = u;
        if v < 1024.0 || u == "GB" {
            break;
        }
        v /= 1024.0;
    }
    if unit == "B" {
        return bytes.to_string() + " B";
    }
    let s = format!("{v:.1}");
    format!("{} {unit}", s.strip_suffix(".0").unwrap_or(&s))
}

fn catalog_entry_from_project(p: &Value) -> Option<Value> {
    let text = |k: &str| p.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("");
    let (id, name) = (text("id"), text("name"));
    if id.is_empty() || name.is_empty() {
        return None;
    }
    let original = text("original_game");
    let console = text("console");
    // Only a GitHub project can be installed from here today: its address as `owner/repo`.
    // Another provider's project is listed as coming soon, with no repo to ask for releases.
    let provider = text("provider").to_ascii_lowercase();
    let repo = if provider == "github" {
        repo_from_link(text("repository")).filter(|r| repo_ok(r) && !r.contains(':')).unwrap_or_default()
    } else {
        String::new()
    };
    let status = text("status");
    let soon = repo.is_empty() || matches!(status, "soon" | "coming_soon" | "coming-soon" | "unavailable");
    let tag = p.get("release").and_then(|r| r.get("tag_name")).and_then(Value::as_str).map(str::trim).unwrap_or("");
    let version = if (tag.starts_with('v') || tag.starts_with('V')) && tag[1..].chars().next().is_some_and(|c| c.is_ascii_digit()) {
        &tag[1..]
    } else {
        tag
    };
    let allowed = ["windows", "linux", "macos", "android"];
    let mut systems: Vec<Value> = vec![];
    if let Some(list) = p.get("platforms").and_then(Value::as_array) {
        for x in list {
            let plat = x.as_str().unwrap_or("").trim().to_ascii_lowercase();
            if allowed.contains(&plat.as_str()) && !systems.iter().any(|s| s.as_str() == Some(plat.as_str())) {
                systems.push(Value::String(plat));
            }
        }
    }
    // The file for a system: the exact asset the release names for it when there is one, else
    // the first pattern the project declares for it (`release_policy.match`).
    let release_assets = p.get("release").and_then(|r| r.get("assets")).and_then(Value::as_array);
    let matcher = p.get("release_policy").and_then(|r| r.get("match"));
    let mut assets = serde_json::Map::new();
    for plat in allowed {
        let mut chosen = String::new();
        if let Some(list) = release_assets {
            for a in list {
                let named = a.get("platform").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
                if named != plat {
                    continue;
                }
                chosen = a.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
                if !chosen.is_empty() {
                    break;
                }
            }
        }
        if chosen.is_empty() {
            if let Some(m) = matcher.and_then(|m| m.get(plat)) {
                chosen = match m {
                    Value::String(s) => s.trim().to_string(),
                    Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::trim).find(|s| !s.is_empty()).unwrap_or("").to_string(),
                    _ => String::new(),
                };
            }
        }
        if !chosen.is_empty() {
            assets.insert(plat.into(), Value::String(chosen));
        }
    }
    let cover = text("cover");
    let mut e = serde_json::json!({
        "id": id,
        "name": name,
        "game": original,
        "repo": repo,
        "tag": tag,
        "version": version,
        "systems": systems,
        "assets": assets,
        "author": text("developer"),
        "blurb": text("description"),
        "cover": if http_url(cover) { cover.to_string() } else { String::new() },
        "hero": if http_url(text("hero")) { text("hero").to_string() } else { String::new() },
        "origin": console,
        "about": { "name": original, "platforms": if console.is_empty() { vec![] } else { vec![console] } },
        "custom": false,
    });
    let o = e.as_object_mut()?;
    if soon {
        o.insert("soon".into(), Value::Bool(true));
    }
    if let Some(l) = p.get("launcher").filter(|l| !l.is_null()) {
        o.insert("launcher".into(), l.clone());
    }
    // The resolved release whole, as the store sent it: the conversion above keeps only each
    // system's file name, so without this the download addresses and digests the store already
    // resolved would be lost and every read would have to ask GitHub for them again.
    if let Some(r) = p.get("release").filter(|r| r.is_object()) {
        o.insert("release".into(), r.clone());
    }
    // Display sizes from the resolved release, so the window shows this build's size (the
    // Android one on Android, never another system's) without asking the network.
    if let Some(rel_assets) = p.get("release").and_then(|r| r.get("assets")).and_then(Value::as_array) {
        let sized = |plat: &str| {
            rel_assets
                .iter()
                .find(|a| a.get("platform").and_then(Value::as_str).map(str::trim).unwrap_or("") == plat)
                .and_then(|a| a.get("size").and_then(Value::as_u64))
                .filter(|n| *n > 0)
                .map(display_size)
        };
        if let Some(s) = sized("android") {
            o.insert("android_size".into(), Value::String(s));
        }
        if let Some(s) = sized("windows").or_else(|| sized("linux")) {
            o.insert("size".into(), Value::String(s));
        }
    }
    if let Some(a) = p.get("aliases").and_then(Value::as_array) {
        let aliases: Vec<Value> = a.iter().filter_map(Value::as_str).map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| Value::String(s.to_string())).collect();
        o.insert("aliases".into(), Value::Array(aliases));
    }
    // The first genre only: the window's genre filter holds one genre per game.
    if let Some(g) = p.get("genres").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        o.insert("genre".into(), Value::String(g.into()));
    }
    if let Some(n) = p.get("players").and_then(Value::as_u64) {
        o.insert("players".into(), Value::from(n));
    } else if let Some(n) = p.get("players").and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0) {
        o.insert("players".into(), serde_json::json!(n));
    }
    if !text("license").is_empty() {
        o.insert("license".into(), Value::String(text("license").into()));
    }
    if http_url(text("homepage")) {
        o.insert("homepage".into(), Value::String(text("homepage").into()));
    }
    if let Some(b) = p.get("requires_original_game").and_then(Value::as_bool) {
        o.insert("requires_original_game".into(), Value::Bool(b));
    }
    // The statuses the window already reads (complete, ended, abandoned, paused); the static
    // catalog's own words for them are its to choose, and an unknown one claims nothing here.
    if ["complete", "ended", "abandoned", "paused"].contains(&status) {
        o.insert("status".into(), Value::String(status.into()));
    }
    Some(e)
}

/// A catalog as fetched or as kept on disk, in the shape the launcher reads everywhere else:
/// the old list (`apps[]`) unchanged, or a static catalog (`projects[]` with
/// `schema_version` 1) converted project by project. A newer schema is an error the caller
/// answers with the copy on disk, never a panic and never an empty list passed off as the
/// catalog. The cache keeps the raw JSON; this conversion is at the reading boundary.
pub fn normalize_catalog(v: &Value) -> Result<Value, Error> {
    if v.get("apps").map(Value::is_array).unwrap_or(false) {
        return Ok(v.clone());
    }
    let Some(projects) = v.get("projects").and_then(Value::as_array) else {
        return Err(Error::Net(format!("{} sent something unexpected", host_of(DEFAULT_CATALOG_URL))));
    };
    let schema = v.get("schema_version");
    let is_one = schema.is_some_and(|s| s.as_u64() == Some(1) || s.as_f64() == Some(1.0));
    if !is_one {
        let newer = schema.is_some_and(|s| s.as_u64().is_some_and(|n| n > 1) || s.as_f64().is_some_and(|n| n > 1.0));
        let msg = if newer { "The catalog is newer than this launcher understands." } else { "The catalog sent something unexpected." };
        return Err(Error::Net(msg.into()));
    }
    let apps: Vec<Value> = projects.iter().filter_map(catalog_entry_from_project).collect();
    Ok(serde_json::json!({ "apps": apps }))
}

/// Whether this failure is the Android list being for testers only (signed out, or not one).
fn is_tester_gate(e: &Error) -> bool {
    matches!(e, Error::Msg(m) if m == SIGN_IN_TESTER || m == NOT_TESTER)
}

/// Whether the public list may answer for a failed ask at `primary` (see `catalog_list_from`):
/// the tester gate at any address, or any failure at the default catalog address. An address
/// of one's own that simply fails is asked as chosen, and the fallback is never the primary.
fn public_fallback_worth(primary: &str, fallback: &str, e: &Error) -> bool {
    primary != fallback && (is_tester_gate(e) || primary == DEFAULT_CATALOG_URL)
}

/// The Android list as the launcher reads it: each game's release and version are its Android
/// app's (`android_tag`, `android_version`), which can differ from its PC release. Installed games
/// are then up to date or not by the same rules as on PC.
fn android_view(mut v: Value) -> Value {
    for key in ["apps", "apps_min"] {
        let Some(list) = v.get_mut(key).and_then(Value::as_array_mut) else { continue };
        for e in list.iter_mut().filter_map(Value::as_object_mut) {
            for (from, to) in [("android_tag", "tag"), ("android_version", "version")] {
                if let Some(x) = e.get(from).and_then(Value::as_str).filter(|x| !x.is_empty()).map(String::from) {
                    e.insert(to.into(), Value::String(x));
                }
            }
        }
    }
    v
}

/// The game's APK in its release: the file the list's pattern names.
pub fn android_asset<'a>(list: &'a [Asset], pattern: &str) -> Option<&'a Asset> {
    let apk = |a: &&Asset| a.name.to_ascii_lowercase().ends_with(".apk");
    list.iter().filter(apk).find(|a| crate::assets::wild(pattern, &a.name))
}

/// Why a downloaded APK isn't the one the list checked (`read`: what Android says is in it), or
/// None when it is: the same package name, and the same signing certificate (SHA-256, lower-case
/// hex). What the list doesn't say isn't checked.
pub fn apk_mismatch(read: &Value, pkg: &str, sig: &str) -> Option<String> {
    let got_pkg = read.get("pkg").and_then(Value::as_str).unwrap_or("");
    if !pkg.is_empty() && got_pkg != pkg {
        return Some(format!("the file is {got_pkg}, the list says {pkg}"));
    }
    let sigs: Vec<String> = read.get("sigs").and_then(Value::as_str).unwrap_or("").split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect();
    if !sig.is_empty() && !sigs.iter().any(|x| x == &sig.to_ascii_lowercase()) {
        return Some(format!("signed by {}, the list says {sig}", sigs.join(",")));
    }
    None
}

/// The sign-in sent with the list: only Android's tester list needs it, so it is sent only to
/// that address - never to a catalog address the player (or the default) points at elsewhere.
fn list_token_for(dir: &Path, url: &str) -> Option<String> {
    if cfg!(target_os = "android") && url.contains(ANDROID_LIST) {
        crate::cloud::token(dir)
    } else {
        None
    }
}

/// A raw catalog as kept on disk or as fetched: the old list, or a static catalog of schema 1.
/// Anything else (a newer schema included) is not kept, so it never replaces a good copy.
fn list_ok(v: &Value) -> bool {
    if v.get("apps").map(Value::is_array).unwrap_or(false) {
        return true;
    }
    v.get("projects").map(Value::is_array).unwrap_or(false) && v.get("schema_version").is_some_and(|s| s.as_u64() == Some(1) || s.as_f64() == Some(1.0))
}

/// The list from `primary`, or, on Android, from the public `fallback` instead when the
/// primary ask fails with nothing usable on disk and the primary is the tester list keeping
/// itself for testers or the default catalog address (`list_url_for` with no address of one's
/// own) — read as the Android list either way, but NEVER kept in `primary`'s own keyed cache
/// file: the fallback is a different catalog (the website's PC list), and writing it under the
/// primary's key poisoned that cache — served as "the catalog" for a whole TTL, every entry
/// only the real catalog carries stayed invisible on the phone. The fallback keeps its own
/// keyed cache (via `cached_as` on `fallback`), so a bad network still leaves a usable list on
/// disk; the primary is simply asked again next launch. Signed out must never mean an empty
/// catalog in this fork: the window filters the public list down to the Android versions itself
/// (hasAndroid in app.js). An address of one's own is asked as chosen: its failure is the
/// caller's to retry, not ours to answer with another catalog. `cached_as` only errors when no
/// copy on disk could be served, so an error here is exactly "failed without a cache".
async fn catalog_list_from(http: &reqwest::Client, dir: &Path, fresh: u64, wait: Duration, player: bool, primary: &str, fallback: &str, token: Option<&str>) -> Result<Fetched, Error> {
    let file = list_file_for(dir, primary);
    match cached_as(http, primary, file.clone(), fresh, wait, player, list_ok, token).await {
        Err(e) if public_fallback_worth(primary, fallback, &e) => {
            migrate_legacy_cache(dir, fallback);
            let mut f = cached_as(http, fallback, list_file_for(dir, fallback), fresh, wait, player, list_ok, None).await?;
            f.data = android_view(f.data);
            Ok(f)
        }
        other => other,
    }
}

/// One ask for the list at `url` (its cache file keyed on the address): on Android through
/// `catalog_list_from` with the public list as the fallback, elsewhere exactly as the PC reads
/// it. The one place both builds go through to fetch.
async fn catalog_fetch(http: &reqwest::Client, dir: &Path, url: &str, fresh: u64, wait: Duration, player: bool) -> Result<Fetched, Error> {
    let token = list_token_for(dir, url);
    if cfg!(target_os = "android") {
        catalog_list_from(http, dir, fresh, wait, player, url, &legacy_catalog_url(), token.as_deref()).await
    } else {
        cached_as(http, url, list_file_for(dir, url), fresh, wait, player, list_ok, token.as_deref()).await
    }
}

/// `Fetched.data` in the shape the launcher reads (`normalize_catalog`), the player's own
/// recomps added (`with_mine`). A copy that cannot be read is an error, never an empty list.
fn as_catalog(dir: &Path, f: Fetched) -> Result<Fetched, Error> {
    let data = normalize_catalog(&f.data)?;
    Ok(Fetched { data: with_mine(dir, data), ..f })
}

/// The list from `url`, fresh for `fresh_seconds` (`force`: the player pressed Refresh).
/// Asked for at most once per launch otherwise, and only when the copy on disk is older than
/// that; everything after reads the disk. The cache file is keyed on `url`; a stale copy still
/// serves when the address cannot be reached, as before.
pub async fn catalog_at(http: &reqwest::Client, dir: &Path, force: bool, url: &str, fresh_seconds: u64) -> Result<Fetched, Error> {
    let file = list_file_for(dir, url);
    if !force && LIST_ASKED.load(Ordering::Relaxed) {
        if let Some(f) = on_disk(&list_file_for_read(dir, url), list_ok) {
            if let Ok(f) = as_catalog(dir, f) {
                return Ok(f);
            }
        }
    }
    LIST_ASKED.store(true, Ordering::Relaxed);
    migrate_legacy_cache(dir, url);
    let fresh = if force { 0 } else { fresh_seconds };
    let wait = list_wait(file.is_file());
    let f = catalog_fetch(http, dir, url, fresh, wait, force).await?;
    as_catalog(dir, f)
}

/// The list, at the player's saved address and fresh time (`settings_ui_on_disk`): the older
/// callers that only have the app's folder go through here, so they ask the same catalog the
/// window does.
pub async fn catalog(http: &reqwest::Client, dir: &Path, force: bool) -> Result<Fetched, Error> {
    let ui = settings_ui_on_disk(dir);
    catalog_at(http, dir, force, &catalog_url_for(&ui), catalog_fresh_seconds(&ui)).await
}

/// For the window as it opens: the copy on disk straight away (None when there isn't one), and
/// whether it's old enough to be asked for again in the background. `fresh_seconds` is the
/// player's fresh time; the raw copy on disk is converted here (`normalize_catalog`).
pub fn catalog_now(dir: &Path, url: &str, fresh_seconds: u64) -> Option<(Fetched, bool)> {
    let f = on_disk(&list_file_for_read(dir, url), list_ok)?;
    let f = as_catalog(dir, f).ok()?;
    let stale = catalog_stale(dir, url, fresh_seconds);
    Some((f, stale))
}

/// The stale decision, pure: a copy exists, is at least `fresh_seconds` old, and this launch
/// has not decided it is stale before (`first_ask`, from `LIST_ASKED`).
pub fn stale_for(age: Option<u64>, fresh_seconds: u64, first_ask: bool) -> bool {
    age.map(|age| age >= fresh_seconds && first_ask).unwrap_or(false)
}

/// Whether the copy on disk is old enough to be asked for again in the background, decided
/// once per launch: after this, the list is only asked for again by Refresh, a push or the
/// half-hourly look while the launcher stays open. False when there is no copy on disk.
pub fn catalog_stale(dir: &Path, url: &str, fresh_seconds: u64) -> bool {
    let age = age_of(&list_file_for_read(dir, url));
    stale_for(age, fresh_seconds, !LIST_ASKED.swap(true, Ordering::Relaxed))
}

/// The list on disk for `url`, in the shape the launcher reads (nothing asked, nothing marked).
pub fn list_on_disk_at(dir: &Path, url: &str) -> Option<Value> {
    let f = on_disk(&list_file_for_read(dir, url), list_ok)?;
    normalize_catalog(&f.data).ok()
}

/// The list on disk, at the player's saved address: see `catalog`.
pub fn list_on_disk(dir: &Path) -> Option<Value> {
    let ui = settings_ui_on_disk(dir);
    list_on_disk_at(dir, &catalog_url_for(&ui))
}

/// The list asked for again in the background (not the player's doing), from `url`.
pub async fn catalog_refresh_at(http: &reqwest::Client, dir: &Path, url: &str) -> Result<Fetched, Error> {
    LIST_ASKED.store(true, Ordering::Relaxed);
    migrate_legacy_cache(dir, url);
    let file = list_file_for(dir, url);
    let wait = list_wait(file.is_file());
    let f = catalog_fetch(http, dir, url, 0, wait, false).await?;
    as_catalog(dir, f)
}

/// The list asked for again in the background, at the player's saved address: see `catalog`.
pub async fn catalog_refresh(http: &reqwest::Client, dir: &Path) -> Result<Fetched, Error> {
    let ui = settings_ui_on_disk(dir);
    catalog_refresh_at(http, dir, &catalog_url_for(&ui)).await
}

// ---------- PC Discovery (Android) ----------

/// The PC list on a phone, for PC Discovery (a switch in the phone's Settings): the recomps that
/// play on a computer, to look through and save. Kept in its own file, never mixed into the
/// phone's own list (what it installs and updates by), and asked for at most once an hour.
fn pc_list_file(dir: &Path) -> PathBuf {
    dir.join("cache/pc-discovery.json")
}

pub async fn pc_list(http: &reqwest::Client, dir: &Path, force: bool) -> Result<Fetched, Error> {
    let fresh = if force { 0 } else { LIST_FRESH };
    let f = cached(http, &format!("{}/pc-catalog.json", base()), pc_list_file(dir), fresh, crate::net::LONGER, force, list_ok).await?;
    Ok(Fetched { data: normalize_catalog(&f.data)?, ..f })
}

// ---------- recomps the player added by their GitHub link ----------

fn mine_file(dir: &Path) -> PathBuf {
    dir.join("my-recomps.json")
}

/// Held while the list of games added by link is read, changed and written back, so two changes
/// at once never undo each other.
pub static MINE_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The recomps the player added themselves, as catalog entries.
pub fn mine(dir: &Path) -> Vec<Value> {
    std::fs::read(mine_file(dir)).ok().and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).ok()).unwrap_or_default()
}

/// That list's file as (time, size), or None when the player added none: the stamp a caller
/// that merged the list into a catalog notices a change by, without reading the list back.
pub(crate) fn mine_stamp(dir: &Path) -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(mine_file(dir)).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Written to a new file that then takes the old one's place, so a launcher closed (or updated)
/// halfway through never leaves the list cut short.
pub fn save_mine(dir: &Path, list: &[Value]) -> std::io::Result<()> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let f = mine_file(dir);
    let tmp = f.with_extension(format!("json.{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&tmp, serde_json::to_vec_pretty(list).unwrap_or_default())?;
    std::fs::rename(&tmp, &f)
}

/// The catalog with the player's own recomps added after it. One the catalog lists under the same
/// id is the catalog's; one whose repo it lists under another id stays too, so a copy the player
/// has keeps its page and updates until it moves over to the catalog's (merge_mine in lib.rs).
pub fn with_mine(dir: &Path, mut cat: Value) -> Value {
    take_newer(&mut cat, env!("CARGO_PKG_VERSION"));
    mark_hosts(&mut cat);
    crate::boot::from_catalog(&mut cat);
    let list = mine(dir);
    if list.is_empty() {
        return with_known_project_status(dir, cat);
    }
    if !cat.is_object() {
        cat = serde_json::json!({ "apps": [] });
    }
    if !cat.get("apps").map(Value::is_array).unwrap_or(false) {
        cat["apps"] = Value::Array(vec![]);
    }
    let apps = cat["apps"].as_array_mut().unwrap();
    // The ids already there, held once: looking each of the player's entries up in the whole
    // list made this as slow as the list is long, times the player's entries.
    let mut seen: std::collections::HashSet<String> = apps.iter().filter_map(|a| a.get("id").and_then(Value::as_str).map(str::to_string)).collect();
    for e in list {
        let id = e.get("id").and_then(Value::as_str).unwrap_or("");
        if !seen.contains(id) {
            // An entry with no id of its own reads as no id in the list too, so it is never
            // held as seen: the same answer as looking it up there each time.
            if e.get("id").and_then(Value::as_str).is_some() {
                seen.insert(id.to_string());
            }
            apps.push(e);
        }
    }
    with_known_project_status(dir, cat)
}

/// owner/repo from a GitHub link (or "owner/repo" itself), or gitlab:group/project from a GitLab
/// one (with or without /-/releases, a trailing .git, subgroups too).
pub fn repo_from_link(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('/');
    let s = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let s = s.strip_prefix("www.").unwrap_or(s);
    // sourceforge.net/projects/<name>/... or sourceforge.net/p/<name>/...
    if let Some(rest) = s.strip_prefix("sourceforge.net/projects/").or_else(|| s.strip_prefix("sourceforge.net/p/")) {
        let name = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
        let repo = format!("sourceforge:{name}");
        return repo_ok(&repo).then_some(repo);
    }
    if let Some(n) = s.strip_prefix("sourceforge:") {
        let repo = format!("sourceforge:{n}");
        return repo_ok(&repo).then_some(repo);
    }
    if let Some(rest) = s.strip_prefix("gitlab.com/") {
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let rest = rest.split("/-/").next().unwrap_or("").trim_end_matches('/');
        let rest = rest.strip_suffix(".git").unwrap_or(rest);
        let repo = format!("gitlab:{rest}");
        return repo_ok(&repo).then_some(repo);
    }
    // Only GitHub: another site's link (its host has a dot) isn't one.
    let rest = match s.strip_prefix("github.com/") {
        Some(r) => r,
        None if s.split('/').next().map(|h| h.contains('.')).unwrap_or(false) => return None,
        None => s,
    };
    let mut parts = rest.split(['/', '?', '#']).filter(|p| !p.is_empty());
    let (o, r) = (parts.next()?, parts.next()?);
    let r = r.strip_suffix(".git").unwrap_or(r);
    let repo = format!("{o}/{r}");
    repo_ok(&repo).then_some(repo)
}

/// A link to a project on some other server, as host, owner and name: https://<host>/<owner>/<name>
/// and anything after it (/releases, /src/branch/main). Whether that server is a Forgejo or Gitea
/// one only the server can say (forgejo_server).
pub fn forgejo_from_link(s: &str) -> Option<(String, String, String)> {
    let s = s.trim().trim_end_matches('/');
    let s = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://"))?;
    let mut parts = s.split(['/', '?', '#']);
    let host = parts.next()?.to_ascii_lowercase();
    let owner = parts.next()?.to_string();
    let name = parts.next()?;
    let name = name.strip_suffix(".git").unwrap_or(name).to_string();
    let known = ["github.com", "www.github.com", "gitlab.com", "www.gitlab.com", "sourceforge.net", "www.sourceforge.net"];
    if known.contains(&host.as_str()) || !server_ok(&host) || !part_ok(&owner) || !part_ok(&name) {
        return None;
    }
    Some((host, owner, name))
}

/// Servers that answered as Forgejo or Gitea since the launcher opened: a second link to one is
/// taken at once.
static FORGEJO_SERVERS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Whether `host` is a Forgejo or Gitea server: both answer /api/v1/version with {"version": ...}.
/// Only a public host name is asked, briefly, with nothing of the player's.
pub async fn forgejo_server(http: &reqwest::Client, host: &str) -> bool {
    if !server_ok(host) {
        return false;
    }
    if FORGEJO_SERVERS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|h| h == host) {
        return true;
    }
    if !forgejo_version(http, &format!("https://{host}/api/v1/version")).await {
        return false;
    }
    FORGEJO_SERVERS.lock().unwrap_or_else(|e| e.into_inner()).push(host.to_string());
    true
}

async fn forgejo_version(http: &reqwest::Client, url: &str) -> bool {
    let Ok(r) = http.get(url).timeout(Duration::from_secs(6)).send().await else { return false };
    if !r.status().is_success() {
        return false;
    }
    let v: Value = r.json().await.unwrap_or(Value::Null);
    v.get("version").and_then(Value::as_str).is_some_and(|x| !x.trim().is_empty())
}

/// A project's page: GitHub's, GitLab's, SourceForge's, or its Forgejo server's.
pub fn repo_home(repo: &str) -> String {
    if let Some((server, owner, name)) = forgejo_parts(repo) {
        return format!("https://{server}/{owner}/{name}");
    }
    if let Some(p) = gitlab_path(repo) {
        return format!("https://gitlab.com/{p}");
    }
    if let Some(n) = sourceforge_name(repo) {
        return format!("https://sourceforge.net/projects/{n}");
    }
    format!("https://github.com/{repo}")
}

/// A Forgejo project's README, straight from its server (the default branch's README.md): Some("")
/// when it has none, None when the server couldn't be asked. No token is sent.
pub async fn forgejo_readme(http: &reqwest::Client, repo: &str) -> Option<String> {
    let (server, owner, name) = forgejo_parts(repo).filter(|_| repo_ok(repo))?;
    let url = format!("https://{server}/api/v1/repos/{owner}/{name}/raw/README.md");
    let r = http.get(&url).timeout(Duration::from_secs(20)).send().await.ok()?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Some(String::new());
    }
    if !r.status().is_success() {
        return None;
    }
    r.text().await.ok()
}

/// What a Forgejo project says about itself (its description, stars and topics) and its README,
/// for recognizing the game when the player adds it. Either can be missing.
pub async fn forgejo_info(http: &reqwest::Client, repo: &str) -> (Value, String) {
    let Some((server, owner, name)) = forgejo_parts(repo).filter(|_| repo_ok(repo)) else { return (Value::Null, String::new()) };
    let api = format!("https://{server}/api/v1/repos/{owner}/{name}");
    let wait = std::time::Duration::from_secs(10);
    let (info, readme) = tokio::join!(http.get(&api).timeout(wait).send(), http.get(format!("{api}/raw/README.md")).timeout(wait).send());
    let info: Value = match info {
        Ok(r) if r.status().is_success() => r.json().await.unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let readme = match readme {
        Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
        _ => String::new(),
    };
    (info, readme)
}

/// A repo's name as a game's: "burnout3-pc" -> "Burnout3 PC".
pub fn name_from_repo(repo: &str) -> String {
    let r = repo.rsplit(['/', ':']).next().unwrap_or(repo);
    r.split(['-', '_', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let lw = w.to_lowercase();
            if matches!(lw.as_str(), "pc" | "hd" | "ps2" | "ps3" | "n64" | "gc" | "wii" | "xbox" | "x360") {
                lw.to_uppercase()
            } else {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What players say about each recomp, in counts: { id: { runs, issues, broken } }.
pub async fn report_counts(http: &reqwest::Client, dir: &Path, force: bool) -> Result<Fetched, Error> {
    let fresh = if force { 0 } else { COUNTS_FRESH };
    cached(http, &format!("{}/api/pc.php?a=counts", base()), dir.join("cache/pc-counts.json"), fresh, crate::net::QUICK, force, |v| v.get("counts").map(Value::is_object).unwrap_or(false)).await
}

/// How each recomp plays, by where it was played (the site's scores): Steam Deck players' score
/// and how many of them said, for "Great on Deck". Kept an hour, like the counts.
pub async fn play_scores(http: &reqwest::Client, dir: &Path, force: bool) -> Result<Fetched, Error> {
    let fresh = if force { 0 } else { COUNTS_FRESH };
    cached(http, &format!("{}/api/play.php?a=scores", base()), dir.join("cache/play-scores.json"), fresh, crate::net::QUICK, force, |v| v.get("pc").is_some_and(|p| p.is_object() || p.as_array().is_some_and(Vec::is_empty))).await
}

/// Of the scores, the release out now: id -> {version, runs, issues, broken}, for "This version".
pub fn latest_counts(scores: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for (id, v) in scores.get("pc").and_then(Value::as_object).into_iter().flatten() {
        if let Some(c) = v.get("cur").filter(|c| c.is_object()) {
            let n = |k: &str| c.get("verdicts").and_then(|x| x.get(k)).and_then(Value::as_u64).unwrap_or(0);
            let version = c.get("version").and_then(Value::as_str).unwrap_or("");
            out.insert(id.clone(), serde_json::json!({ "version": version, "runs": n("runs"), "issues": n("issues"), "broken": n("broken") }));
        }
    }
    Value::Object(out)
}

/// Of the scores, the Steam Deck ones: id -> {score, n}.
pub fn deck_scores(scores: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for (id, v) in scores.get("pc").and_then(Value::as_object).into_iter().flatten() {
        if let Some(d) = v.get("sys").and_then(|s| s.get("deck")).filter(|d| d.is_object()) {
            let score = d.get("score").and_then(Value::as_f64).unwrap_or(0.0);
            let n = d.get("n").and_then(Value::as_u64).unwrap_or(0);
            out.insert(id.clone(), serde_json::json!({ "score": score, "n": n }));
        }
    }
    Value::Object(out)
}

/// The list says this recomp's releases come from the RecompDeck backup (its project is down).
pub fn backup_on(entry: &Value) -> bool {
    entry.get("backup").and_then(Value::as_bool).unwrap_or(false)
}

/// The backup's answer as a release: its version and the files for this system (each with the
/// SHA-256 it must match, so a file without a proper one is left out).
pub fn backup_release_from(v: &Value, os: &str) -> Option<Release> {
    let version = v.get("version").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())?.to_string();
    let files = v.get("files").and_then(Value::as_array)?;
    let mut assets = Vec::new();
    for f in files {
        let s = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let (name, url, sha, fos) = (s("name"), s("url"), s("sha256").to_ascii_lowercase(), s("os"));
        let sha_ok = sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit());
        if name.is_empty() || name.contains('/') || name.contains('\\') || !url.starts_with("https://") || !sha_ok {
            continue;
        }
        // A file named for another system is left out; one that doesn't say goes by its name.
        if !fos.is_empty() && fos != os {
            continue;
        }
        assets.push(Asset { name, size: f.get("size").and_then(Value::as_u64).unwrap_or(0), digest: Some(format!("sha256:{sha}")), browser_download_url: url, url: None });
    }
    (!assets.is_empty()).then(|| Release { tag_name: version, name: None, published_at: None, prerelease: false, draft: false, body: None, html_url: None, assets, project_id: None })
}

/// The recomp's release from the RecompDeck backup.
pub async fn backup_release(http: &reqwest::Client, id: &str, os: &str) -> Result<Release, Error> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.') {
        return Err(Error::Msg("That recomp isn't in the backup.".into()));
    }
    let url = format!("{}/api/backup.php?id={id}", base());
    let r = crate::net::send(http.get(&url).timeout(crate::net::QUICK), &url, true).await?;
    if !r.status().is_success() {
        return Err(Error::Net(format!("The RecompDeck backup answered {}", r.status().as_u16())));
    }
    let v: Value = r.json().await?;
    backup_release_from(&v, os).ok_or_else(|| Error::Msg("The RecompDeck backup has no checked file for this PC.".into()))
}

/// Today's date in Phoenix (the site's weekly chart turns over at midnight there), as YYYY-MM-DD.
pub fn phoenix_today(now_secs: u64) -> String {
    let days = (now_secs.saturating_sub(7 * 3600) / 86_400) as i64;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn trend_ok(v: &Value) -> bool {
    v.get("ok").and_then(Value::as_bool).unwrap_or(false) && v.get("entries").is_some_and(Value::is_array)
}

/// How long the chart on disk stays right: until the day the next one comes out (the site dates
/// it), and never more than a day, so a chart that's late is asked for again.
pub fn trend_fresh(chart: Option<&Value>, today: &str) -> u64 {
    match chart.and_then(|c| c.get("next")).and_then(Value::as_str) {
        Some(next) if today < next => 86_400,
        _ => 0,
    }
}

/// This week's chart of the most played recomps (the site's trending.json), kept on disk.
pub async fn trending(http: &reqwest::Client, dir: &Path) -> Result<Fetched, Error> {
    let file = dir.join("cache/trending.json");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let fresh = trend_fresh(load(&file).filter(trend_ok).as_ref(), &phoenix_today(now));
    cached(http, &format!("{}/trending.json", base()), file, fresh, crate::net::QUICK, false, trend_ok).await
}

/// The partner card's data for this launch (prices are for the player's country, so it isn't kept
/// on disk). None when the site can't be reached.
static IG: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);
pub async fn ig_info(http: &reqwest::Client) -> Option<Value> {
    if let Some(v) = IG.lock().ok().and_then(|g| g.clone()) {
        return Some(v);
    }
    let url = format!("{}/api/ig.php", base());
    let r = crate::net::send(http.get(&url).timeout(crate::net::QUICK), &url, false).await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    let v: Value = r.json().await.ok()?;
    if !v.is_object() {
        return None;
    }
    if let Ok(mut g) = IG.lock() {
        *g = Some(v.clone());
    }
    Some(v)
}

/// The card was seen: one view, sent and forgotten.
pub async fn ig_view(http: &reqwest::Client, id: &str, variant: &str, round: u64) {
    let url = format!("{}/api/ig.php?e=view&id={id}&v={variant}&r={round}", base());
    let _ = crate::net::send(http.post(&url).timeout(crate::net::QUICK), &url, false).await;
}

/// The RecompStore team's notes for the top of Discover: each with its id, text, a link (https
/// only, else none) and its color (cyan, gold or violet). Nothing when the site can't be reached.
pub async fn team_notes(http: &reqwest::Client) -> Vec<Value> {
    let url = format!("{}/api/notes.php", base());
    let Ok(r) = crate::net::send(http.get(&url).timeout(crate::net::QUICK), &url, false).await else { return vec![] };
    if !r.status().is_success() {
        return vec![];
    }
    let v: Value = r.json().await.unwrap_or(Value::Null);
    notes_from(&v)
}

pub fn notes_from(v: &Value) -> Vec<Value> {
    if !v.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        return vec![];
    }
    let text = |n: &Value, k: &str, max: usize| n.get(k).and_then(Value::as_str).map(|s| s.trim().chars().take(max).collect::<String>()).unwrap_or_default();
    v.get("notes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|n| {
            let id = match n.get("id") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(x)) => x.to_string(),
                _ => return None,
            };
            let body = text(n, "body", 400);
            if id.is_empty() || body.is_empty() {
                return None;
            }
            let link = text(n, "link", 500);
            let link = if link.starts_with("https://") && !link.contains(char::is_whitespace) { link } else { String::new() };
            let tone = text(n, "tone", 12);
            let tone = if ["cyan", "gold", "violet"].contains(&tone.as_str()) { tone } else { "cyan".into() };
            Some(serde_json::json!({ "id": id, "body": body, "link": link, "linkText": if link.is_empty() { String::new() } else { text(n, "linkText", 60) }, "tone": tone }))
        })
        .take(5)
        .collect()
}

/// One recomp's player reports: the counts and the newest reports, with the PC each was played on.
pub async fn reports(http: &reqwest::Client, dir: &Path, id: &str, force: bool) -> Result<Fetched, Error> {
    if id.is_empty() || id.len() > 120 || !id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(Error::Msg("That isn't a recomp.".into()));
    }
    let fresh = if force { 0 } else { COUNTS_FRESH };
    cached(http, &format!("{}/api/pc.php?a=feedback&id={id}", base()), dir.join("cache/reports").join(format!("{id}.json")), fresh, crate::net::QUICK, true, |v| v.get("counts").map(Value::is_object).unwrap_or(false)).await
}

/// How many people want a recomp: everyone who saved it (Add to Library, signed in) or is waiting for
/// its Notify Me email, each account once. The website's own number for the Save button on its page,
/// shown on the launcher's game page beside Notify Me and Add to Library. Kept 10 minutes: the site
/// keeps it 2 (5 at Cloudflare), and a count this size doesn't need to be newer.
pub async fn interest(http: &reqwest::Client, dir: &Path, id: &str) -> Result<Fetched, Error> {
    if id.is_empty() || id.len() > 120 || !id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(Error::Msg("That isn't a recomp.".into()));
    }
    let url = format!("{}/api/pc.php?a=interest&id={id}", base());
    cached(http, &url, dir.join("cache/interest").join(format!("{id}.json")), INTEREST_FRESH, crate::net::QUICK, true, interest_ok).await
}

/// How long one recomp's count of who wants it is kept before it's asked for again (seconds).
pub const INTEREST_FRESH: u64 = 600;

/// An answer that carries the count, a whole number. Anything else isn't kept, so a bad answer never
/// replaces a good one on disk. (A website from before the count answers 400, Unknown request.)
fn interest_ok(v: &Value) -> bool {
    v.get("n").map(Value::is_u64).unwrap_or(false)
}

/// The count in an answer `interest_ok` took (0 for anything else).
pub fn interest_n(v: &Value) -> u64 {
    v.get("n").and_then(Value::as_u64).unwrap_or(0)
}

/// How a release's files were checked before the store offered them (ClamAV on the website's server,
/// or VirusTotal): for Downloads, beside each finished download. Kept an hour.
/// `force`: asked again (a release still being checked, which turns Verified once the team okays it).
pub async fn scan(http: &reqwest::Client, dir: &Path, id: &str, tag: &str, force: bool) -> Result<Fetched, Error> {
    let ok_id = !id.is_empty() && id.len() <= 120 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let ok_tag = !tag.is_empty() && tag.len() <= 120 && tag.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
    if !ok_id || !ok_tag {
        return Err(Error::Msg("Nothing to look up.".into()));
    }
    let url = format!("{}/api/pc.php?a=scan&id={id}&tag={}", base(), tag.replace('+', "%2B"));
    let file = dir.join("cache/scans").join(format!("{id}@{}.json", tag.replace('+', "_")));
    cached(http, &url, file, if force { 0 } else { 3600 }, crate::net::QUICK, true, |v| v.get("files").map(Value::is_array).unwrap_or(false)).await
}

/// A project on GitLab, as the launcher keeps it: `gitlab:group/project` (subgroups too:
/// `gitlab:group/subgroup/project`). Its path on gitlab.com.
pub fn gitlab_path(repo: &str) -> Option<&str> {
    repo.strip_prefix("gitlab:")
}

pub fn is_gitlab(repo: &str) -> bool {
    gitlab_path(repo).is_some()
}

/// A project on SourceForge, as the launcher keeps it: `sourceforge:<name>`, the project's short
/// name (sourceforge.net/projects/<name>/). Its name.
pub fn sourceforge_name(repo: &str) -> Option<&str> {
    repo.strip_prefix("sourceforge:")
}

pub fn is_sourceforge(repo: &str) -> bool {
    sourceforge_name(repo).is_some()
}

/// A project on a Forgejo server, as the launcher keeps it: `forgejo:<server>/<owner>/<name>`
/// (the catalog sends "host": "forgejo" with "repo": "<server>/<owner>/<name>"). Its server,
/// owner and name.
pub fn forgejo_parts(repo: &str) -> Option<(&str, &str, &str)> {
    let rest = repo.strip_prefix("forgejo:")?;
    let mut it = rest.split('/');
    let server = it.next()?;
    let owner = it.next()?;
    let name = it.next()?;
    if it.next().is_some() {
        return None;
    }
    Some((server, owner, name))
}

pub fn is_forgejo(repo: &str) -> bool {
    forgejo_parts(repo).is_some()
}

/// Not on GitHub (GitLab, SourceForge, a Forgejo server): GitHub's API is never asked about it.
pub fn site_only(repo: &str) -> bool {
    is_gitlab(repo) || is_sourceforge(repo) || is_forgejo(repo)
}

/// The project's own path: GitLab's group/project, SourceForge's name, a Forgejo project's
/// owner/name, GitHub's owner/repo.
pub fn host_path(repo: &str) -> &str {
    if let Some((server, _, _)) = forgejo_parts(repo) {
        return &repo["forgejo:".len() + server.len() + 1..];
    }
    gitlab_path(repo).or_else(|| sourceforge_name(repo)).unwrap_or(repo)
}

/// A Forgejo server's name: a public host name with a dot in it, in lowercase, with no port, user
/// or path. Never an IP address, so a catalog entry can't point the launcher at a machine on the
/// player's own network.
fn server_ok(s: &str) -> bool {
    if !(4..=253).contains(&s.len()) || !s.contains('.') {
        return false;
    }
    let labels: Vec<&str> = s.split('.').collect();
    let label_ok = |l: &&str| (1..=63).contains(&l.len()) && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !labels.iter().all(label_ok) {
        return false;
    }
    // A top-level domain is never all digits: that's an IP address.
    let last = labels.last().copied().unwrap_or("");
    !last.chars().all(|c| c.is_ascii_digit())
}

/// A SourceForge project name: lowercase letters, digits and dashes, 2 to 63 of them.
fn sf_name_ok(n: &str) -> bool {
    (2..=63).contains(&n.len()) && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn part_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && s != "." && s != ".."
}

pub fn repo_ok(repo: &str) -> bool {
    if let Some(n) = sourceforge_name(repo) {
        return sf_name_ok(n);
    }
    if let Some((server, owner, name)) = forgejo_parts(repo) {
        return server_ok(server) && part_ok(owner) && part_ok(name);
    }
    if repo.starts_with("forgejo:") {
        return false;
    }
    if let Some(p) = gitlab_path(repo) {
        let parts: Vec<&str> = p.split('/').collect();
        return (2..=20).contains(&parts.len()) && parts.iter().all(|s| part_ok(s));
    }
    let mut it = repo.split('/');
    let ok = |s: Option<&str>| s.map(part_ok).unwrap_or(false);
    ok(it.next()) && ok(it.next()) && it.next().is_none()
}

fn releases_file(dir: &Path, repo: &str) -> PathBuf {
    dir.join("cache/releases").join(format!("{}.json", repo.replace(':', "_").replace('/', "__")))
}

/// Where a project's releases are read: GitHub's through gh.php, GitLab's through gl.php, which
/// gives them in the same shape. A Forgejo project's straight from its own server, whose release
/// list is already in GitHub's shape.
pub(crate) fn releases_url(repo: &str) -> String {
    if let Some(n) = sourceforge_name(repo) {
        return format!("{}/api/sf.php?repo={}", base(), n);
    }
    if let Some((server, owner, name)) = forgejo_parts(repo) {
        return forgejo_releases_url(&format!("https://{server}"), owner, name);
    }
    match gitlab_path(repo) {
        Some(p) => format!("{}/api/gl.php?repo={}", base(), p.replace('/', "%2F")),
        None => format!("{}/api/gh.php?repo={}", base(), repo),
    }
}

/// A Forgejo server's release list for one project (its newest 30, drafts and pre-releases too).
fn forgejo_releases_url(origin: &str, owner: &str, name: &str) -> String {
    format!("{origin}/api/v1/repos/{owner}/{name}/releases?limit=30")
}

/// Many GitLab projects put their downloads in the release notes (files uploaded to the project,
/// linked as `/uploads/<secret>/<file>`) rather than as release assets. For a release with no
/// assets, those links become its assets, each with the SHA-256 the notes give for it, if any.
/// GitLab serves those files only by the project's number (`/-/project/<number>/uploads/...`), so
/// this needs the `project_id` gl.php gives with each release.
pub fn gitlab_assets(repo: &str, data: &mut Value) {
    let Some(path) = gitlab_path(repo) else { return };
    let Some(list) = data.as_array_mut() else { return };
    let link = regex_lite::Regex::new(r#"(https://gitlab\.com/([A-Za-z0-9_./-]+?))?/(?:-/project/\d+/)?uploads/([0-9a-fA-F]{16,64})/([^\s)\]"'<>]+)"#).unwrap();
    let hash = regex_lite::Regex::new(r"\b([0-9a-fA-F]{64})\b").unwrap();
    let norm = |n: &str| n.trim().to_lowercase().replace(' ', "_");
    for r in list.iter_mut() {
        if r.get("assets").and_then(Value::as_array).map(|a| !a.is_empty()).unwrap_or(false) {
            continue;
        }
        let Some(project) = r.get("project_id").and_then(Value::as_u64) else { continue };
        let body = r.get("body").and_then(Value::as_str).unwrap_or("").to_string();
        // "<sha256> <file>" (or "<file> <sha256>") lines.
        let mut sums: Vec<(String, String)> = vec![];
        for line in body.lines() {
            if let Some(m) = hash.find(line) {
                let rest = format!("{} {}", &line[..m.start()], &line[m.end()..]);
                let name = rest.trim_matches(|c: char| c.is_whitespace() || "-*`:|".contains(c)).to_string();
                if !name.is_empty() {
                    sums.push((norm(&name), m.as_str().to_lowercase()));
                }
            }
        }
        let mut assets: Vec<Value> = vec![];
        for c in link.captures_iter(&body) {
            // Another project's file isn't this one's.
            if c.get(2).map(|p| !p.as_str().eq_ignore_ascii_case(path) && p.as_str() != format!("-/project/{project}")).unwrap_or(false) {
                continue;
            }
            let file = c[4].trim_end_matches(['.', ',']).to_string();
            let name = percent_decode(&file);
            if name.contains('/') || name.contains('\\') || crate::assets::kind(&name).is_none() {
                continue;
            }
            let url = format!("https://gitlab.com/-/project/{project}/uploads/{}/{file}", &c[3]);
            if assets.iter().any(|a| a["browser_download_url"] == url.as_str()) {
                continue;
            }
            let digest = sums.iter().find(|(n, _)| *n == norm(&name)).map(|(_, h)| format!("sha256:{h}"));
            assets.push(serde_json::json!({ "name": name, "size": 0, "browser_download_url": url, "digest": digest }));
        }
        if !assets.is_empty() {
            r["assets"] = Value::Array(assets);
        }
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// A release list with files only in its notes and no project number from the site: the number
/// is needed to download them.
fn needs_project_id(data: &Value) -> bool {
    data.as_array()
        .map(|l| l.iter().any(|r| r.get("assets").and_then(Value::as_array).map(|a| a.is_empty()).unwrap_or(true) && r.get("project_id").and_then(Value::as_u64).is_none()))
        .unwrap_or(false)
}

fn put_project_id(data: &mut Value, id: u64) {
    for r in data.as_array_mut().into_iter().flatten() {
        if r.get("project_id").and_then(Value::as_u64).is_none() {
            r["project_id"] = Value::from(id);
        }
    }
}

fn project_ids_file(dir: &Path) -> PathBuf {
    dir.join("cache/gitlab-projects.json")
}

/// A GitLab project's number as kept on disk (it never changes).
fn project_id_on_disk(dir: &Path, path: &str) -> Option<u64> {
    load(&project_ids_file(dir))?.get(path.to_lowercase())?.as_u64()
}

/// A GitLab project's number when the site doesn't give it: asked of GitLab once, then kept.
async fn project_id(http: &reqwest::Client, dir: &Path, path: &str) -> Option<u64> {
    if let Some(id) = project_id_on_disk(dir, path) {
        return Some(id);
    }
    let url = format!("https://gitlab.com/api/v4/projects/{}", path.replace('/', "%2F"));
    let r = http.get(&url).timeout(crate::net::QUICK).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    let v: Value = r.json().await.ok()?;
    // Only the project asked about.
    if !v.get("path_with_namespace").and_then(Value::as_str).map(|p| p.eq_ignore_ascii_case(path)).unwrap_or(false) {
        return None;
    }
    let id = v.get("id").and_then(Value::as_u64)?;
    let file = project_ids_file(dir);
    let mut all = load(&file).filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}));
    all[path.to_lowercase()] = Value::from(id);
    save(&file, &all);
    crate::trail::note(&format!("GitLab project {path} is number {id}"));
    Some(id)
}

/// A Forgejo release list as the launcher uses it: each file's download link only. GitHub's lists
/// carry a second, API address for a file, which the downloader falls back to; a file on a Forgejo
/// server is only ever downloaded from that server.
pub fn forgejo_assets(repo: &str, data: &mut Value) {
    if !is_forgejo(repo) {
        return;
    }
    for r in data.as_array_mut().into_iter().flatten() {
        for a in r.get_mut("assets").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(o) = a.as_object_mut() {
                o.remove("url");
            }
        }
    }
}

/// A GitLab release list made ready to use: its project's number where the site left it out
/// (asked of GitLab once when `http` is given, else only from disk), and the files its notes link to.
async fn with_gitlab(http: Option<&reqwest::Client>, dir: &Path, repo: &str, mut f: Fetched) -> Fetched {
    f.archived = f.archived.or_else(|| github_archived_on_disk(dir, repo));
    forgejo_assets(repo, &mut f.data);
    let Some(path) = gitlab_path(repo) else { return f };
    if needs_project_id(&f.data) {
        let id = match http {
            Some(h) => project_id(h, dir, path).await,
            None => project_id_on_disk(dir, path),
        };
        if let Some(id) = id {
            put_project_id(&mut f.data, id);
        }
    }
    gitlab_assets(repo, &mut f.data);
    f
}

fn with_gitlab_assets(dir: &Path, repo: &str, mut f: Fetched) -> Fetched {
    f.archived = f.archived.or_else(|| github_archived_on_disk(dir, repo));
    forgejo_assets(repo, &mut f.data);
    if let Some(id) = gitlab_path(repo).filter(|_| needs_project_id(&f.data)).and_then(|p| project_id_on_disk(dir, p)) {
        put_project_id(&mut f.data, id);
    }
    gitlab_assets(repo, &mut f.data);
    f
}

/// A GitLab project's files come only from that project on gitlab.com: under its path (release
/// links, package files, job artifacts), or under its number (files uploaded to it, which GitLab
/// serves at /-/project/<number>/uploads/). GitHub's are as before.
pub fn own_download(repo: &str, url: &str, project_id: Option<u64>) -> bool {
    // A Forgejo project's files: over https from the server the project is on, and nowhere else
    // (where that server then sends the download is its own choice, as with SourceForge's mirrors).
    if let Some((server, owner, name)) = forgejo_parts(repo) {
        let Ok(u) = reqwest::Url::parse(url) else { return false };
        let raw_ok = !url.contains("/../") && !url.contains("/./") && !url.to_ascii_lowercase().contains("%2f");
        let path = u.path().to_ascii_lowercase();
        let project = format!("/{}/{}/", owner.to_ascii_lowercase(), name.to_ascii_lowercase());
        let mine = path.starts_with(&project) || path.starts_with("/attachments/");
        return raw_ok && u.scheme() == "https" && u.host_str() == Some(server) && u.port().is_none() && u.username().is_empty() && u.password().is_none() && mine;
    }
    // A SourceForge project's files: https://sourceforge.net/projects/<name>/files/... only (the
    // mirror it redirects to after that is SourceForge's choice).
    if let Some(n) = sourceforge_name(repo) {
        let Ok(u) = reqwest::Url::parse(url) else { return false };
        let raw_ok = !url.contains("/../") && !url.contains("/./") && !url.to_ascii_lowercase().contains("%2f");
        return raw_ok && u.scheme() == "https" && u.host_str() == Some("sourceforge.net") && u.port().is_none() && u.username().is_empty() && u.password().is_none() && u.path().starts_with(&format!("/projects/{n}/files/"));
    }
    let Some(p) = gitlab_path(repo) else { return true };
    let Ok(u) = reqwest::Url::parse(url) else { return false };
    let path = u.path().to_ascii_lowercase();
    let mine = path.starts_with(&format!("/{}/", p.to_ascii_lowercase())) || project_id.map(|n| path.starts_with(&format!("/-/project/{n}/uploads/"))).unwrap_or(false);
    u.scheme() == "https" && u.host_str() == Some("gitlab.com") && u.port().is_none() && u.username().is_empty() && u.password().is_none() && mine
}

/// Catalog entries for GitLab projects ("host": "gitlab") get their repo the launcher's way
/// (gitlab:group/project), so everything after tells the two apart by the repo alone.
/// Entries only newer launchers can use come in a list of their own, which older launchers never
/// read: `"apps_min": [{"min": "0.90.0-beta.27", "apps": [...]}]`. A group this launcher is new
/// enough for joins the catalog; a newer one is left out. An id the catalog already lists stays
/// the catalog's.
pub fn take_newer(cat: &mut Value, version: &str) {
    let Some(o) = cat.as_object_mut() else { return };
    let Some(groups) = o.remove("apps_min") else { return };
    let mine = crate::boot::ver_key(version);
    let mut add: Vec<Value> = vec![];
    for g in groups.as_array().into_iter().flatten() {
        let Some(min) = g.get("min").and_then(Value::as_str) else { continue };
        if crate::boot::ver_key(min) > mine {
            continue;
        }
        add.extend(g.get("apps").and_then(Value::as_array).into_iter().flatten().filter(|a| a.get("id").and_then(Value::as_str).is_some()).cloned());
    }
    if add.is_empty() {
        return;
    }
    if !o.get("apps").map(Value::is_array).unwrap_or(false) {
        o.insert("apps".into(), Value::Array(vec![]));
    }
    let Some(apps) = o.get_mut("apps").and_then(Value::as_array_mut) else { return };
    // The ids already there, held once, for the same reason as in with_mine.
    let mut seen: std::collections::HashSet<String> = apps.iter().filter_map(|a| a.get("id").and_then(Value::as_str).map(str::to_string)).collect();
    for a in add {
        let id = a.get("id").and_then(Value::as_str).unwrap_or("");
        if seen.insert(id.to_string()) {
            apps.push(a);
        }
    }
}

pub fn mark_hosts(cat: &mut Value) {
    let Some(apps) = cat.get_mut("apps").and_then(Value::as_array_mut) else { return };
    for a in apps {
        let host = a.get("host").and_then(Value::as_str).map(|h| h.trim().to_ascii_lowercase()).unwrap_or_default();
        let lab = host == "gitlab";
        let Some(r) = a.get("repo").and_then(Value::as_str).map(str::to_string) else { continue };
        if host == "sourceforge" && !is_sourceforge(&r) {
            // The project's short name, or a link to it (any page of the project).
            let repo = repo_from_link(&r).filter(|x| is_sourceforge(x)).unwrap_or_else(|| format!("sourceforge:{}", r.trim().trim_end_matches('/').to_ascii_lowercase()));
            a["repo"] = Value::String(repo);
            continue;
        }
        if host == "forgejo" && !is_forgejo(&r) {
            // "<server>/<owner>/<name>", or a link to the project. The server's name in lowercase,
            // as it's compared with every download's host.
            let r = r.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
            let r = r.strip_suffix(".git").unwrap_or(r);
            let (server, rest) = r.split_once('/').unwrap_or((r, ""));
            a["repo"] = Value::String(format!("forgejo:{}/{rest}", server.to_ascii_lowercase()));
            continue;
        }
        if lab && !is_gitlab(&r) {
            let r = r.trim().trim_start_matches("https://").trim_start_matches("gitlab.com/").trim_end_matches('/');
            let r = r.strip_suffix(".git").unwrap_or(r);
            a["repo"] = Value::String(format!("gitlab:{r}"));
        }
    }
}

fn github_status_file(dir: &Path, repo: &str) -> PathBuf {
    dir.join("cache/github-repositories").join(format!("{}.json", repo.to_ascii_lowercase().replace('/', "__")))
}

/// What each project's file on disk said, read once per launch: the catalog is put together
/// several times as the window opens, and a file per game each time added up. Written here too
/// when a new answer is saved.
static ARCHIVED_SEEN: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, Option<bool>>>> = std::sync::LazyLock::new(Default::default);

fn github_archived_on_disk(dir: &Path, repo: &str) -> Option<bool> {
    if !repo_ok(repo) || site_only(repo) {
        return None;
    }
    let file = github_status_file(dir, repo);
    if let Some(seen) = ARCHIVED_SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(&file) {
        return *seen;
    }
    let read = load(&file).and_then(|v| v.get("archived")?.as_bool());
    ARCHIVED_SEEN.lock().unwrap_or_else(|e| e.into_inner()).insert(file, read);
    read
}

fn with_known_project_status(dir: &Path, mut cat: Value) -> Value {
    for a in cat.get_mut("apps").and_then(Value::as_array_mut).into_iter().flatten() {
        // Keep fallback provenance: a later release response can supersede this cached flag,
        // while an explicit catalog boolean remains authoritative.
        if a.get("archived").and_then(Value::as_bool).is_none() {
            if let Some(archived) = a.get("repo").and_then(Value::as_str).and_then(|repo| github_archived_on_disk(dir, repo)) {
                a["github_archived"] = Value::Bool(archived);
            }
        }
    }
    cat
}

async fn github_archived(http: &reqwest::Client, dir: &Path, repo: &str, api: &str) -> Option<bool> {
    let read = async {
        let r = http.get(format!("{api}/repos/{repo}")).header("Accept", "application/vnd.github+json").timeout(crate::net::QUICK).send().await.ok()?;
        if !r.status().is_success() {
            return None;
        }
        let v: Value = r.json().await.ok()?;
        if !v.get("full_name").and_then(Value::as_str).map(|name| name.eq_ignore_ascii_case(repo)).unwrap_or(false) {
            return None;
        }
        let archived = v.get("archived")?.as_bool()?;
        let file = github_status_file(dir, repo);
        save(&file, &serde_json::json!({"archived": archived}));
        ARCHIVED_SEEN.lock().unwrap_or_else(|e| e.into_inner()).insert(file, Some(archived));
        Some(archived)
    };
    read.await.or_else(|| github_archived_on_disk(dir, repo))
}

/// Release info straight from GitHub, for when the site can't be reached: GitHub's own list (what
/// gh.php passes on), so installing and updating still work while the site is down. Downloads
/// always come from GitHub anyway.
pub(crate) async fn from_github(http: &reqwest::Client, dir: &Path, repo: &str) -> Result<Fetched, Error> {
    from_github_at(http, dir, repo, "https://api.github.com").await
}

async fn from_github_at(http: &reqwest::Client, dir: &Path, repo: &str, api: &str) -> Result<Fetched, Error> {
    // A GitLab or SourceForge project's releases only come through the site.
    if site_only(repo) {
        return Err(Error::Net("The site couldn't be reached".into()));
    }
    let url = format!("{api}/repos/{repo}/releases?per_page=30");
    // Ask alongside releases so status never adds a second network timeout. A missing/rate-
    // limited metadata answer must not stop the player installing the available release.
    let (release, archived) = tokio::join!(
        crate::net::send(http.get(&url).header("Accept", "application/vnd.github+json").timeout(crate::net::QUICK), &url, true),
        github_archived(http, dir, repo, api)
    );
    let r = release?;
    if !r.status().is_success() {
        return Err(Error::Net(format!("GitHub answered {}", r.status().as_u16())));
    }
    let v: Value = r.json().await?;
    if !v.is_array() {
        return Err(Error::Net("GitHub sent something unexpected".into()));
    }
    let file = releases_file(dir, repo);
    save(&file, &v);
    // Not the site's copy: its tag no longer goes with it.
    let _ = std::fs::remove_file(tag_file(&file));
    // Said once each time the launcher runs, so it doesn't crowd a report's newest lines (and the
    // site doesn't take it for the reason a game closed).
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        crate::trail::note(&format!("note: release info comes from GitHub this time (the site was slow or busy), first for {repo}"));
    }
    Ok(Fetched { archived, data: v, offline: false, age: 0 })
}

/// The site's answer, or GitHub's when the site couldn't give one (`fresh`: an old copy on disk
/// isn't good enough, as for an install).
async fn or_github(http: &reqwest::Client, dir: &Path, repo: &str, got: Result<Fetched, Error>, fresh: bool) -> Result<Fetched, Error> {
    match got {
        Ok(f) if !(f.offline && fresh) => Ok(f),
        Ok(f) => Ok(from_github(http, dir, repo).await.unwrap_or(f)),
        // Neither could answer: the copy on disk, however old, rather than nothing (its files are
        // usually still there).
        Err(e) => match from_github(http, dir, repo).await {
            Ok(f) => Ok(f),
            Err(_) => on_disk(&releases_file(dir, repo), Value::is_array).map(|h| Fetched { offline: true, ..h }).ok_or(e),
        },
    }
}

/// A digest the downloader can check, or None: `sha256:` followed by 64 hex digits, the same
/// form `checked` in lib.rs accepts. A malformed one is dropped here, because a wrong-shaped
/// digest kept whole would only break that check later; with none, the download is checked
/// by size (and by the backup's own digest where there is one), as for a release with none.
fn clean_digest(v: Option<&Value>) -> Option<String> {
    let hex = v?.as_str()?.trim().strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("sha256:{}", hex.to_ascii_lowercase()))
}

/// Whether an embedded asset's address is one GitHub serves release files from, over https:
/// github.com itself, or the hosts it sends those downloads to. Anything else in a catalog
/// file must not become a download address just because the file says so.
fn github_asset_url(s: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(s.trim()) else { return false };
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return false;
    }
    let host = u.host_str().map(str::to_ascii_lowercase).unwrap_or_default();
    host == "github.com" || host == "objects.githubusercontent.com" || host.ends_with(".githubusercontent.com")
}

/// The release the raw catalog (`projects[]`) already resolved for `repo`, as a one-release
/// GitHub list: the shape gh.php and GitHub's API send, so nothing downstream changes. Only a
/// GitHub project has one (another provider's releases never come from this catalog), matched
/// by owner/repo without regard to case. Assets without a usable https download address are
/// left out, and a release with none left is no release at all here.
fn embedded_release_from_catalog(cat: &Value, repo: &str) -> Option<Value> {
    if site_only(repo) || !repo_ok(repo) {
        return None;
    }
    let projects = cat.get("projects")?.as_array()?;
    let project = projects.iter().find(|p| {
        let provider = p.get("provider").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
        if !provider.is_empty() && provider != "github" {
            return false;
        }
        let link = p.get("repository").and_then(Value::as_str).unwrap_or("");
        repo_from_link(link).is_some_and(|r| !site_only(&r) && r.eq_ignore_ascii_case(repo))
    })?;
    let release = project.get("release").filter(|r| r.is_object())?;
    let tag = release.get("tag_name").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty())?;
    let mut assets: Vec<Value> = vec![];
    for a in release.get("assets")?.as_array()? {
        let name = a.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
        let url = a.get("browser_download_url").and_then(Value::as_str).map(str::trim).unwrap_or("");
        if name.is_empty() || !github_asset_url(url) {
            continue;
        }
        assets.push(serde_json::json!({
            "name": name,
            "size": a.get("size").and_then(Value::as_u64).unwrap_or(0),
            "digest": clean_digest(a.get("digest")),
            "browser_download_url": url,
        }));
    }
    if assets.is_empty() {
        return None;
    }
    let text = |k: &str| release.get(k).and_then(Value::as_str).map(|s| Value::String(s.trim().to_string())).unwrap_or(Value::Null);
    let mut out = serde_json::json!({ "tag_name": tag, "name": text("name"), "published_at": text("published_at"), "assets": assets });
    // Kept when the store sent them, so a pre-release isn't read as a stable one downstream.
    if let Some(o) = out.as_object_mut() {
        for k in ["prerelease", "draft"] {
            if let Some(b) = release.get(k).and_then(Value::as_bool) {
                o.insert(k.into(), Value::Bool(b));
            }
        }
    }
    Some(Value::Array(vec![out]))
}

/// The embedded release for `repo` from the raw catalog copy on disk, at the player's effective
/// catalog address (the same one `catalog()` reads for a caller holding only the app folder):
/// never the network, so it costs no ask and works while the site is down.
fn embedded_release(dir: &Path, repo: &str) -> Option<Value> {
    if site_only(repo) {
        return None;
    }
    let url = catalog_url_for(&settings_ui_on_disk(dir));
    let raw = load(&list_file_for_read(dir, &url))?;
    embedded_release_from_catalog(&raw, repo)
}

/// Whether the embedded release goes before the network, as a pure decision: only when nobody
/// explicitly asked (`asked`: installing, updating, adding a repo), only when there is one,
/// and never over a per-project copy still younger than `fresh` seconds.
fn embedded_goes_first(asked: bool, cache_age: Option<u64>, fresh: u64, has_embedded: bool) -> bool {
    !asked && has_embedded && cache_age.is_none_or(|age| age >= fresh)
}

/// The embedded release as this project's release copy: saved exactly as `cached` and
/// `from_github` save a fetched list (the bare array in the per-project file), so
/// `releases_on_disk` and the next reads see it as any other copy. Its stored tag goes too,
/// as in `from_github`: this isn't the site's copy, and a stale tag would let a 304 answer
/// for a file the site never sent.
fn store_embedded(dir: &Path, repo: &str, data: Value) -> Fetched {
    let file = releases_file(dir, repo);
    save(&file, &data);
    let _ = std::fs::remove_file(tag_file(&file));
    Fetched { archived: None, data, offline: false, age: 0 }
}

/// A recomp's releases, one road for every caller. `fresh` is how long the per-project copy is
/// used before asking again; `asked` is the player's own act (installing, updating: `releases`
/// with force, and `releases_within` wherever its window has run out).
///
/// Why the embedded catalog release sits where it does: the store re-resolves each project's
/// release into the catalog every few hours, so that copy is already as fresh as the site's
/// proxy would be, without spending GitHub's rate-limited quota or the site's ask. A read
/// nobody asked for therefore takes it (after a still-fresh per-project copy, which is newer
/// still or the same) and refreshes the per-project copy from it. An asked read goes to the
/// network first, as before: the player may be picking an older version or the release
/// published minutes ago, neither of which the one embedded release can answer. There the
/// embedded release is only the last resort before giving up, for when the site and GitHub
/// both fail but the catalog on disk is recent anyway.
///
/// On Android this road coexists with `catalog_fetch`, it does not replace it: the catalog
/// itself is still asked at the player's effective address first (`catalog_list_from`: that
/// address, then the public list only when `public_fallback_worth` says so — the tester gate,
/// or a failure with nothing served at the default Pages address; a custom address that is
/// down is never silently replaced). The exact order on Android is therefore: fresh
/// per-project copy, then the embedded release from that effective catalog on disk (the
/// public fallback, when it answered, is saved under the effective address, so it is the copy
/// read here), then the site's proxy (`cached` on `releases_url`), then GitHub (`or_github`),
/// then GitLab (`with_gitlab` in the callers). On every other OS this is exactly the PC order
/// above, with the catalog asked at the effective address alone.
async fn releases_fetch(http: &reqwest::Client, dir: &Path, repo: &str, fresh: u64, asked: bool) -> Result<Fetched, Error> {
    let file = releases_file(dir, repo);
    if !asked {
        let have = on_disk(&file, Value::is_array);
        let cache_age = have.as_ref().map(|h| h.age);
        if let Some(h) = have.filter(|h| h.age < fresh) {
            return Ok(Fetched { offline: false, ..h });
        }
        let embedded = embedded_release(dir, repo);
        let goes_first = embedded_goes_first(asked, cache_age, fresh, embedded.is_some());
        if goes_first {
            if let Some(data) = embedded {
                return Ok(store_embedded(dir, repo, data));
            }
        }
    }
    let got = cached(http, &releases_url(repo), file, fresh, crate::net::QUICK, asked, Value::is_array).await;
    match or_github(http, dir, repo, got, asked).await {
        Ok(f) => Ok(f),
        Err(e) if asked => embedded_release(dir, repo).map(|data| store_embedded(dir, repo, data)).ok_or(e),
        Err(e) => Err(e),
    }
}

/// A recomp's releases. Used from disk while younger than six hours. `force`: the player asked
/// for it now (installing, updating, adding a repo).
pub async fn releases(http: &reqwest::Client, dir: &Path, repo: &str, force: bool) -> Result<Fetched, Error> {
    if !repo_ok(repo) {
        return Err(Error::Msg("That isn't a GitHub repo".into()));
    }
    let f = releases_fetch(http, dir, repo, if force { 0 } else { RELEASES_FRESH }, force).await?;
    Ok(with_gitlab(Some(http), dir, repo, f).await)
}

/// For installing or updating: the player's doing, but a copy from the last `secs` seconds (an
/// update that was just found) is used rather than asking again.
pub async fn releases_within(http: &reqwest::Client, dir: &Path, repo: &str, secs: u64) -> Result<Fetched, Error> {
    if !repo_ok(repo) {
        return Err(Error::Msg("That isn't a GitHub repo".into()));
    }
    let f = releases_fetch(http, dir, repo, secs, true).await?;
    Ok(with_gitlab(Some(http), dir, repo, f).await)
}

/// A recomp's releases as kept on disk (any age), without asking anyone.
pub fn releases_on_disk(dir: &Path, repo: &str) -> Option<Fetched> {
    if !repo_ok(repo) {
        return None;
    }
    on_disk(&releases_file(dir, repo), Value::is_array).map(|f| with_gitlab_assets(dir, repo, f))
}

/// Asked again in the background (not the player's doing): a push about a new release.
pub async fn releases_refresh(http: &reqwest::Client, dir: &Path, repo: &str) -> Result<Fetched, Error> {
    if !repo_ok(repo) {
        return Err(Error::Msg("That isn't a GitHub repo".into()));
    }
    let f = cached(http, &releases_url(repo), releases_file(dir, repo), 0, crate::net::QUICK, false, Value::is_array).await?;
    Ok(with_gitlab(Some(http), dir, repo, f).await)
}

/// The newest release to install: not a draft, and not a pre-release unless that's all there is.
pub fn latest(rels: &[Release]) -> Option<&Release> {
    rels.iter().find(|r| !r.draft && !r.prerelease).or_else(|| rels.iter().find(|r| !r.draft))
}

/// The release to update an installed one to: the newest stable one, or for a player on a
/// pre-release, the newest of all. Never one older than what they have (a beta of the next
/// version is newer than the last stable one).
pub fn latest_for<'a>(rels: &'a [Release], installed: &str) -> Option<&'a Release> {
    // An imported game's tag can lack the release's "v": it's still the release it's on.
    let cur = rels.iter().find(|r| crate::same_tag(&r.tag_name, installed));
    let pick = if cur.map(|r| r.prerelease).unwrap_or(false) { rels.iter().find(|r| !r.draft) } else { latest(rels) }?;
    if let (Some(c), Some(new), Some(old)) = (cur, pick.published_at.as_deref(), cur.and_then(|r| r.published_at.as_deref())) {
        if new < old {
            return Some(c);
        }
    }
    Some(pick)
}

/// `newest`, or when it has no build for this PC (a pre-release of only the tools the game builds
/// with), the newest release after it that has one: a stable one unless `newest` is a pre-release.
/// Install and the update check both take this one.
pub fn with_build<'a>(rels: &'a [Release], newest: &'a Release, builds: impl Fn(&Release) -> bool) -> Option<&'a Release> {
    if builds(newest) {
        return Some(newest);
    }
    rels.iter().filter(|r| !r.draft && (!r.prerelease || newest.prerelease)).find(|r| builds(r))
}

/// The release to update an installed one to (`latest_for`) that has a build for this PC. The
/// newest with a build can be older than the installed one: then none.
pub fn update_for<'a>(rels: &'a [Release], installed: &str, builds: impl Fn(&Release) -> bool) -> Option<&'a Release> {
    let r = with_build(rels, latest_for(rels, installed)?, builds)?;
    let cur = rels.iter().position(|x| crate::same_tag(&x.tag_name, installed));
    let at = rels.iter().position(|x| std::ptr::eq(x, r));
    let older = matches!((cur, at), (Some(c), Some(i)) if i > c);
    (!older).then_some(r)
}

/// This launcher's own repo, where its releases are published: besides version.json, the
/// place a newer RecompDeck can be found. Keep in step with SELF_REPO in ui/app.js, which
/// reads the same repo for the changelog: the two naming different repos would let the
/// changelog and the update check disagree about what our own releases are.
pub(crate) const SELF_REPO: &str = "sidihakim744-bot/RecompDeck-Mobile";

/// Our newest GitHub release as the flat entry the launcher's self-update reads
/// (`version`/`url`/`sha256`/`size`/`min`, the keys a version.json platform entry carries):
/// the release `latest_for` picks for `current`, and its asset for `os`/`arch`. None when
/// that release has no usable file for this platform.
///
/// `sha256` is the bare hex digest, not the `sha256:` form an Asset carries: version.json
/// entries hold the bare hex, and the checks that consume them (the AppImage update's
/// 64-hex test, the Windows and Mac download checks) compare against that bare form. A
/// digest `clean_digest` rejects is left out entirely, as on a platform entry with none.
pub fn self_update_entry(rels: &[Release], current: &str, os: &str, arch: &str) -> Option<Value> {
    let rel = latest_for(rels, current)?;
    let version = rel.tag_name.trim().trim_start_matches(['v', 'V']);
    if version.is_empty() {
        return None;
    }
    let files: Vec<&Asset> = rel.assets.iter().filter(|a| github_asset_url(&a.browser_download_url)).collect();
    let find = |pred: &dyn Fn(&Asset) -> bool| files.iter().copied().find(|a| pred(a));
    let lower = |a: &Asset| a.name.to_ascii_lowercase();
    let ends = |a: &Asset, suffix: &str| lower(a).ends_with(suffix);
    let has = |a: &Asset, word: &str| lower(a).contains(word);
    let x64_pc = matches!(arch, "x64" | "x86_64" | "amd64");
    let arm_pc = matches!(arch, "arm64" | "aarch64");
    let x64_file = |a: &Asset| has(a, "x64") || has(a, "x86_64") || has(a, "amd64");
    let arm_file = |a: &Asset| has(a, "aarch64") || has(a, "arm64");
    let asset = match os {
        "windows" => {
            let setup = |a: &Asset| ends(a, "-setup.exe");
            if x64_pc {
                find(&|a| setup(a) && x64_file(a)).or_else(|| find(&setup))
            } else {
                find(&setup)
            }
        }
        "linux" => find(&|a| ends(a, ".appimage")).or_else(|| find(&|a| ends(a, ".deb"))),
        "macos" => {
            let dmg = |a: &Asset| ends(a, ".dmg");
            let universal = |a: &Asset| dmg(a) && has(a, "universal");
            if arm_pc {
                find(&|a| dmg(a) && arm_file(a)).or_else(|| find(&universal))
            } else if x64_pc {
                find(&|a| dmg(a) && x64_file(a)).or_else(|| find(&universal))
            } else {
                find(&universal)
            }
        }
        "android" => {
            let apk = |a: &Asset| ends(a, ".apk");
            find(&|a| apk(a) && arm_file(a)).or_else(|| find(&apk))
        }
        _ => None,
    }?;
    let digest = asset.digest.as_deref().map(|d| Value::String(d.to_string()));
    let sha256 = clean_digest(digest.as_ref()).map(|d| d.strip_prefix("sha256:").unwrap_or(&d).to_string());
    let mut entry = serde_json::Map::new();
    entry.insert("version".into(), Value::String(version.to_string()));
    entry.insert("url".into(), Value::String(asset.browser_download_url.clone()));
    if let Some(sha) = sha256 {
        entry.insert("sha256".into(), Value::String(sha));
    }
    entry.insert("size".into(), Value::from(asset.size));
    entry.insert("min".into(), Value::String(String::new()));
    Some(Value::Object(entry))
}

/// One app's entry in the catalog, by id.
pub fn app<'a>(cat: &'a Value, id: &str) -> Option<&'a Value> {
    cat.get("apps")?.as_array()?.iter().find(|a| a.get("id").and_then(Value::as_str) == Some(id))
}

/// The picture of a kind (cover, hero, logo, icon) a recomp shows from its catalog entry, the same
/// pick as ui/app.js pickArt: the project's own (project_<kind>, the look its developer gave it on
/// their website page) first, else the game's. `game_only` (Show Game Names): the game's only, to
/// match the names. A picture at the same address as developer_avatar is left out: a safety net
/// only, the catalog itself takes old avatar icons out.
pub fn art_url<'a>(entry: &'a Value, kind: &str, game_only: bool) -> &'a str {
    let field = |k: &str| -> &'a str { entry.get(k).and_then(Value::as_str).unwrap_or("") };
    let avatar = field("developer_avatar");
    let not_avatar = |u: &'a str| if u == avatar { "" } else { u };
    let game = not_avatar(field(kind));
    if game_only {
        return game;
    }
    let project = not_avatar(field(&format!("project_{kind}")));
    if project.is_empty() {
        game
    } else {
        project
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_cold_launch_bounds_the_list_ask() {
        // Nothing on disk and no Refresh pressed: one bounded try, whatever the request retries.
        // 60 s, not 15: the list is about 12 MB, and a slow link needs longer than that just to
        // deliver it -- a bound shorter than the transfer threw every cold download away.
        assert_eq!(
            super::cold_budget(false, false),
            Some(std::time::Duration::from_secs(60))
        );
    }

    #[test]
    fn a_first_ask_gets_the_whole_cold_budget() {
        // Nothing saved: one ask may use the whole cold budget, or its own timeout kills the
        // transfer first and nothing is ever saved. With a copy on disk, the usual ask length.
        assert_eq!(super::list_wait(false), std::time::Duration::from_secs(60));
        assert_eq!(super::list_wait(true), crate::net::LONGER);
    }

    #[test]
    fn the_list_shape_the_site_sends_is_accepted() {
        // The old list as served: an object whose "apps" is the array of games. The static
        // catalog as written: "projects" with schema_version 1. Anything else - a newer
        // schema included - is not kept as the copy on disk.
        assert!(super::list_ok(&serde_json::json!({ "catalogVersion": 1, "platform": "pc", "apps": [{ "id": "a" }] })));
        assert!(super::list_ok(&serde_json::json!({ "schema_version": 1, "projects": [{ "id": "a" }] })));
        assert!(!super::list_ok(&serde_json::json!({ "schema_version": 2, "projects": [{ "id": "a" }] })));
        assert!(!super::list_ok(&serde_json::json!({ "apps": {} })));
        assert!(!super::list_ok(&serde_json::json!([])));
    }

    /// A static catalog (schema 1) with one complete GitHub project.
    fn static_catalog() -> Value {
        serde_json::json!({
            "schema_version": 1,
            "generated_at": "2026-12-10T00:00:00Z",
            "projects": [{
                "id": "hopper", "name": "Hopper", "original_game": "Super Hopper 64",
                "aliases": ["Hopper 64"], "console": "n64", "developer": "Studio Hopper",
                "description": "A recompilation of Super Hopper 64.", "provider": "github",
                "repository": "https://github.com/Studio/Hopper", "homepage": "https://hopper.example/",
                "license": "GPL-3.0", "status": "available", "requires_original_game": true,
                "cover": "https://example.com/hopper.jpg",
                "platforms": ["windows", "linux", "plan9"],
                "release_policy": { "match": { "windows": ["Hopper-*-windows.zip"], "linux": ["Hopper-*-linux.zip"] } },
                "launcher": { "format": 1, "start": { "program": ["hopper"] } },
                "release": { "tag_name": "v1.2.3", "assets": [
                    { "name": "Hopper-1.2.3-windows.zip", "size": 10, "digest": "sha256:aa", "browser_download_url": "https://github.com/Studio/Hopper/releases/download/v1.2.3/Hopper-1.2.3-windows.zip", "platform": "windows" },
                    { "name": "Hopper-1.2.3-linux.tar.gz", "size": 11, "digest": "sha256:bb", "browser_download_url": "https://github.com/Studio/Hopper/releases/download/v1.2.3/Hopper-1.2.3-linux.tar.gz", "platform": "linux" }
                ] },
                "source_refs": [], "last_checked_at": "2026-12-10T00:00:00Z"
            }]
        })
    }

    #[test]
    fn a_static_catalog_project_becomes_a_catalog_entry() {
        let got = super::normalize_catalog(&static_catalog()).unwrap();
        let apps = got["apps"].as_array().unwrap();
        assert_eq!(apps.len(), 1);
        let a = &apps[0];
        assert_eq!(a["id"], "hopper");
        assert_eq!(a["name"], "Hopper");
        assert_eq!(a["game"], "Super Hopper 64");
        assert_eq!(a["repo"], "Studio/Hopper");
        assert_eq!(a["tag"], "v1.2.3");
        assert_eq!(a["version"], "1.2.3");
        assert_eq!(a["systems"], serde_json::json!(["windows", "linux"]));
        // The release's own files, named exactly, not the patterns.
        assert_eq!(a["assets"], serde_json::json!({ "windows": "Hopper-1.2.3-windows.zip", "linux": "Hopper-1.2.3-linux.tar.gz" }));
        assert_eq!(a["author"], "Studio Hopper");
        assert_eq!(a["blurb"], "A recompilation of Super Hopper 64.");
        assert_eq!(a["cover"], "https://example.com/hopper.jpg");
        assert_eq!(a["origin"], "n64");
        assert_eq!(a["about"], serde_json::json!({ "name": "Super Hopper 64", "platforms": ["n64"] }));
        assert_eq!(a["launcher"], serde_json::json!({ "format": 1, "start": { "program": ["hopper"] } }));
        assert_eq!(a["custom"], false);
        assert_eq!(a["soon"].as_bool().unwrap_or(false), false);
        assert_eq!(a["aliases"], serde_json::json!(["Hopper 64"]));
        assert_eq!(a["license"], "GPL-3.0");
        assert_eq!(a["homepage"], "https://hopper.example/");
        assert_eq!(a["requires_original_game"], true);
    }

    #[test]
    fn a_non_github_project_is_coming_soon_without_a_repo() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [{
            "id": "elsewhere", "name": "Elsewhere", "original_game": "", "console": "ps2",
            "developer": "Someone", "description": "", "provider": "gitlab",
            "repository": "group/elsewhere", "cover": "ftp://example.com/x.jpg",
            "platforms": ["windows"],
            "release_policy": { "match": { "windows": ["Elsewhere-*.zip"] } }
        }] });
        let got = super::normalize_catalog(&v).unwrap();
        let a = &got["apps"][0];
        assert_eq!(a["repo"], "");
        assert_eq!(a["soon"], true);
        // No release: the declared pattern, first of its list.
        assert_eq!(a["assets"], serde_json::json!({ "windows": "Elsewhere-*.zip" }));
        // A cover that is not an http(s) address is not shown.
        assert_eq!(a["cover"], "");
    }

    #[test]
    fn a_project_without_a_release_uses_its_first_declared_pattern() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [{
            "id": "p", "name": "P", "provider": "github", "repository": "owner/p",
            "platforms": ["linux", "macos"],
            "release_policy": { "match": { "linux": ["P-*-linux.zip", "P-*-other.zip"], "macos": "P-*.dmg" } }
        }] });
        let a = &super::normalize_catalog(&v).unwrap()["apps"][0];
        assert_eq!(a["repo"], "owner/p");
        assert_eq!(a["assets"], serde_json::json!({ "linux": "P-*-linux.zip", "macos": "P-*.dmg" }));
        assert_eq!(a["tag"], "");
        assert_eq!(a["version"], "");
    }

    #[test]
    fn a_newer_catalog_schema_is_an_error_not_an_empty_list() {
        let v = serde_json::json!({ "schema_version": 2, "projects": [{ "id": "a", "name": "A" }] });
        match super::normalize_catalog(&v) {
            Err(crate::Error::Net(m)) => assert!(m.contains("newer"), "{m}"),
            other => panic!("expected the newer-schema error, got {other:?}"),
        }
    }

    #[test]
    fn the_old_apps_list_passes_normalization_unchanged() {
        let v = serde_json::json!({ "apps": [{ "id": "a", "name": "A", "assets": { "windows": "A-*.zip" } }], "catalogVersion": 1 });
        assert_eq!(super::normalize_catalog(&v).unwrap(), v);
    }

    #[test]
    fn static_projects_without_id_or_name_are_skipped() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [
            { "name": "No Id" },
            { "id": "noname" },
            { "id": "ok", "name": "Okay", "provider": "github", "repository": "owner/ok" }
        ] });
        let got = super::normalize_catalog(&v).unwrap();
        let apps = got["apps"].as_array().unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0]["id"], "ok");
    }

    #[test]
    fn catalog_addresses_fall_back_to_the_default() {
        assert_eq!(super::list_url_for("  https://example.com/cat.json  "), "https://example.com/cat.json");
        assert_eq!(super::list_url_for("https://example.com/cat.json"), "https://example.com/cat.json");
        // Empty or not an http(s) address: the fallback address, whatever this process's
        // RL_API says (the default itself is checked in an isolated process below, because
        // other tests set RL_API process-wide).
        assert_eq!(super::list_url_for(""), super::list_url_for("ftp://example.com/cat.json"));
        assert_eq!(super::list_url_for("  "), super::list_url_for("javascript:alert(1)"));
        assert_eq!(super::catalog_url_for(&serde_json::json!({ "catalog_url": "https://example.com/c.json" })), "https://example.com/c.json");
        assert_eq!(super::catalog_url_for(&serde_json::json!({})), super::list_url_for(""));
    }

    #[test]
    fn the_default_catalog_address_is_the_static_catalog() {
        // In a child process without RL_API: other tests set it process-wide (see
        // update_check_tests::isolated), and the default must be checked without it.
        if std::env::var("RL_TEST_DEFAULT_CATALOG").as_deref() == Ok("1") {
            std::env::remove_var("RL_API");
            assert_eq!(super::list_url_for(""), super::DEFAULT_CATALOG_URL);
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "catalog::tests::the_default_catalog_address_is_the_static_catalog", "--nocapture"])
            .env("RL_TEST_DEFAULT_CATALOG", "1")
            .env_remove("RL_API")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn cache_files_are_keyed_on_the_catalog_address() {
        let dir = std::path::Path::new("d");
        let a = super::list_file_for(dir, "https://example.com/a.json");
        let b = super::list_file_for(dir, "https://example.com/b.json");
        assert_ne!(a, b);
        assert!(a.file_name().unwrap().to_str().unwrap().starts_with("pc-catalog-"));
        assert!(b.to_string_lossy().ends_with(".json"));
    }

    #[test]
    fn the_legacy_cache_is_read_for_the_default_address_and_migrated() {
        let dir = std::env::temp_dir().join(format!("rl-catalog-legacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("cache")).unwrap();
        let legacy = dir.join("cache/pc-catalog.json");
        std::fs::write(&legacy, br#"{"apps":[{"id":"old","name":"Old"}]}"#).unwrap();
        // Read as a fallback for the default address, but never for another catalog's.
        assert_eq!(super::list_file_for_read(&dir, super::DEFAULT_CATALOG_URL), legacy);
        let custom = "https://example.com/other.json";
        assert_eq!(super::list_file_for_read(&dir, custom), super::list_file_for(&dir, custom));
        assert!(super::catalog_now(&dir, custom, 6 * 3600).is_none());
        let (f, _) = super::catalog_now(&dir, super::DEFAULT_CATALOG_URL, 6 * 3600).expect("the legacy copy, read");
        assert_eq!(f.data["apps"][0]["id"], "old");
        // Migrating copies it to the keyed file, which is then the one read.
        super::migrate_legacy_cache(&dir, super::DEFAULT_CATALOG_URL);
        let keyed = super::list_file_for(&dir, super::DEFAULT_CATALOG_URL);
        assert!(keyed.is_file());
        assert_eq!(super::list_file_for_read(&dir, super::DEFAULT_CATALOG_URL), keyed);
        assert_eq!(super::load(&keyed).unwrap()["apps"][0]["id"], "old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_catalog_fresh_time_is_the_players_hours_bounded() {
        assert_eq!(super::catalog_ttl_hours(&serde_json::json!({})), 6);
        assert_eq!(super::catalog_ttl_hours(&serde_json::json!({ "catalog_ttl_hours": 2 })), 2);
        assert_eq!(super::catalog_ttl_hours(&serde_json::json!({ "catalog_ttl_hours": 0 })), 1);
        assert_eq!(super::catalog_ttl_hours(&serde_json::json!({ "catalog_ttl_hours": 999 })), 168);
        assert_eq!(super::catalog_fresh_seconds(&serde_json::json!({ "catalog_ttl_hours": 2 })), 7200);
    }

    #[test]
    fn the_stale_decision_uses_the_given_fresh_time() {
        // Six hours fresh: five is not stale, six is; asked once per launch; nothing on
        // disk is never stale.
        assert!(!super::stale_for(Some(5 * 3600), 6 * 3600, true));
        assert!(super::stale_for(Some(6 * 3600), 6 * 3600, true));
        assert!(!super::stale_for(Some(600 * 3600), 6 * 3600, false));
        assert!(!super::stale_for(None, 6 * 3600, true));
        // And the player's own window: an hour old is stale at one hour, fresh at six.
        assert!(super::stale_for(Some(3600), 3600, true));
        assert!(!super::stale_for(Some(3600), 6 * 3600, true));
    }

    #[test]
    fn a_copy_on_disk_or_refresh_is_not_bounded() {
        assert_eq!(super::cold_budget(false, true), None);
        assert_eq!(super::cold_budget(true, false), None);
        assert_eq!(super::cold_budget(true, true), None);
    }

    #[test]
    fn a_backup_release_keeps_only_checked_files_for_this_pc() {
        let sha = "a".repeat(64);
        let v = serde_json::json!({ "version": "v1.2", "files": [
            { "name": "Game-Windows.zip", "os": "windows", "size": 10, "sha256": sha, "url": "https://recomplauncher.com/api/backup.php?id=x&f=1" },
            { "name": "Game-Linux.tar.gz", "os": "linux", "size": 11, "sha256": sha, "url": "https://recomplauncher.com/api/backup.php?id=x&f=2" },
            { "name": "NoHash.zip", "os": "windows", "size": 1, "sha256": "", "url": "https://recomplauncher.com/x" },
            { "name": "Plain.zip", "os": "windows", "size": 1, "sha256": sha, "url": "http://recomplauncher.com/x" },
            { "name": "Game-Any.zip", "size": 12, "sha256": sha, "url": "https://recomplauncher.com/api/backup.php?id=x&f=3" }
        ] });
        let r = super::backup_release_from(&v, "windows").unwrap();
        assert_eq!(r.tag_name, "v1.2");
        assert_eq!(r.assets.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Game-Windows.zip", "Game-Any.zip"]);
        assert_eq!(r.assets[0].digest.as_deref(), Some(format!("sha256:{sha}").as_str()));
        assert!(super::backup_release_from(&serde_json::json!({ "version": "v1", "files": [] }), "windows").is_none());
        assert!(super::backup_on(&serde_json::json!({ "backup": true })));
        assert!(!super::backup_on(&serde_json::json!({})));
    }

    #[test]
    fn the_weekly_chart_is_kept_until_the_next_one_comes_out() {
        // 2026-11-14 07:00 UTC is midnight in Phoenix; a minute before is still the 13th there.
        assert_eq!(super::phoenix_today(1_794_639_600), "2026-11-14");
        assert_eq!(super::phoenix_today(1_794_639_540), "2026-11-13");
        assert_eq!(super::phoenix_today(0), "1970-01-01");
        let chart = serde_json::json!({ "ok": true, "entries": [], "next": "2026-11-20" });
        assert_eq!(super::trend_fresh(Some(&chart), "2026-11-14"), 86_400);
        assert_eq!(super::trend_fresh(Some(&chart), "2026-11-20"), 0);
        assert_eq!(super::trend_fresh(Some(&chart), "2026-11-21"), 0);
        assert_eq!(super::trend_fresh(None, "2026-11-14"), 0);
        assert!(super::trend_ok(&chart));
        assert!(!super::trend_ok(&serde_json::json!({ "ok": false, "entries": [] })));
    }

    #[test]
    fn interest_answer_is_a_whole_number() {
        assert!(super::interest_ok(&serde_json::json!({ "ok": true, "n": 3412 })));
        assert!(super::interest_ok(&serde_json::json!({ "ok": true, "n": 0 })));
        assert!(!super::interest_ok(&serde_json::json!({ "ok": false, "error": "Unknown request." })));
        assert!(!super::interest_ok(&serde_json::json!({ "ok": true, "n": "12" })));
        assert!(!super::interest_ok(&serde_json::json!({ "ok": true, "n": -3 })));
    }

    #[test]
    fn interest_count_is_zero_without_one() {
        assert_eq!(super::interest_n(&serde_json::json!({ "ok": true, "n": 3412 })), 3412);
        assert_eq!(super::interest_n(&serde_json::json!({ "ok": true })), 0);
        assert_eq!(super::interest_n(&serde_json::Value::Null), 0);
    }

    #[test]
    fn gitlab_projects() {
        assert_eq!(super::repo_from_link("https://gitlab.com/a/b").as_deref(), Some("gitlab:a/b"));
        assert_eq!(super::repo_from_link("https://gitlab.com/a/b/c.git").as_deref(), Some("gitlab:a/b/c"));
        assert_eq!(super::repo_from_link("gitlab.com/a/b/-/releases").as_deref(), Some("gitlab:a/b"));
        assert_eq!(super::repo_from_link("https://gitlab.com/a/b/-/releases/v1?x=1").as_deref(), Some("gitlab:a/b"));
        assert_eq!(super::repo_from_link("https://gitlab.com/a"), None);
        assert_eq!(super::repo_from_link("https://gitlab.com/a/../b"), None);
        // Releases through the site's gl.php, cached apart from GitHub's.
        assert!(super::releases_url("gitlab:a/b/c").ends_with("/api/gl.php?repo=a%2Fb%2Fc"));
        assert!(super::releases_url("a/b").ends_with("/api/gh.php?repo=a/b"));
        assert!(super::releases_file(std::path::Path::new("d"), "gitlab:a/b").ends_with("gitlab_a__b.json"));
        // Downloads only from the project itself.
        assert!(super::own_download("gitlab:a/b", "https://gitlab.com/a/b/-/releases/v1/downloads/game.zip", None));
        assert!(super::own_download("gitlab:a/b", "https://gitlab.com/a/b/-/package_files/12/download", None));
        assert!(super::own_download("gitlab:a/b", "https://gitlab.com/a/b/uploads/abc/game.zip", None));
        assert!(!super::own_download("gitlab:a/b", "https://gitlab.com/a/other/-/releases/v1/downloads/game.zip", None));
        assert!(!super::own_download("gitlab:a/b", "https://gitlab.com/a/bb/-/releases/v1/downloads/game.zip", None));
        assert!(!super::own_download("gitlab:a/b", "https://gitlab.com/a/b/../c/game.zip", None));
        assert!(!super::own_download("gitlab:a/b", "https://evil.example/a/b/game.zip", None));
        assert!(!super::own_download("gitlab:a/b", "http://gitlab.com/a/b/game.zip", None));
        // GitHub as before.
        assert!(super::own_download("a/b", "https://github.com/a/b/releases/download/v1/x.zip", None));
        // SourceForge: only the project's own files on sourceforge.net, over https.
        assert!(super::own_download("sourceforge:cogbox", "https://sourceforge.net/projects/cogbox/files/0.4.8/COGBox.7z/download", None));
        assert!(!super::own_download("sourceforge:cogbox", "https://sourceforge.net/projects/athelas/files/1.0/A.7z/download", None));
        assert!(!super::own_download("sourceforge:cogbox", "https://sourceforge.net/projects/cogboxx/files/1.0/A.7z/download", None));
        assert!(!super::own_download("sourceforge:cogbox", "http://sourceforge.net/projects/cogbox/files/0.4.8/COGBox.7z/download", None));
        assert!(!super::own_download("sourceforge:cogbox", "https://sourceforge.net:8443/projects/cogbox/files/x.7z/download", None));
        assert!(!super::own_download("sourceforge:cogbox", "https://user@sourceforge.net/projects/cogbox/files/x.7z/download", None));
        assert!(!super::own_download("sourceforge:cogbox", "https://evil.example/projects/cogbox/files/x.7z", None));
        assert!(!super::own_download("sourceforge:cogbox", "https://sourceforge.net/projects/cogbox/files/../../athelas/files/x.7z", None));
        assert!(!super::own_download("sourceforge:cogbox", "https://cogbox.dl.sourceforge.net/project/cogbox/x.7z", None));
        assert_eq!(super::repo_from_link("https://sourceforge.net/projects/cogbox/").as_deref(), Some("sourceforge:cogbox"));
        assert_eq!(super::repo_from_link("sourceforge.net/projects/cogbox/files/0.4.8/").as_deref(), Some("sourceforge:cogbox"));
        assert_eq!(super::repo_from_link("https://sourceforge.net/p/athelas/wiki/Home/").as_deref(), Some("sourceforge:athelas"));
        assert_eq!(super::repo_from_link("https://sourceforge.net/projects/x/"), None);
        assert!(super::releases_url("sourceforge:cogbox").ends_with("/api/sf.php?repo=cogbox"));
        assert!(super::releases_file(std::path::Path::new("d"), "sourceforge:cogbox").ends_with("sourceforge_cogbox.json"));
        assert!(super::repo_ok("sourceforge:co-gbox2") && !super::repo_ok("sourceforge:CogBox") && !super::repo_ok("sourceforge:a/b") && !super::repo_ok("sourceforge:a"));
        let mut cat = serde_json::json!({"apps": [{"id": "cogbox", "host": "sourceforge", "repo": "cogbox"}, {"id": "y", "host": "SourceForge", "repo": "https://sourceforge.net/projects/athelas/"}, {"id": "z", "host": "sourceforge", "repo": "http://www.sourceforge.net/projects/athelas/files/"}, {"id": "w", "host": "sourceforge", "repo": "https://sourceforge.net/p/cogbox/wiki/"}]});
        super::mark_hosts(&mut cat);
        assert_eq!(cat["apps"][0]["repo"], "sourceforge:cogbox");
        assert_eq!(cat["apps"][1]["repo"], "sourceforge:athelas");
        assert_eq!(cat["apps"][2]["repo"], "sourceforge:athelas");
        assert_eq!(cat["apps"][3]["repo"], "sourceforge:cogbox");
        // Entries for newer launchers join only when this one is new enough.
        let mut cat = serde_json::json!({"apps": [{"id": "a"}], "apps_min": [{"min": "0.90.0-beta.27", "apps": [{"id": "cogbox", "host": "sourceforge", "repo": "cogbox"}, {"id": "a", "name": "dup"}]}, {"min": "0.90.0-beta.30", "apps": [{"id": "later"}]}, {"min": 5, "apps": [{"id": "odd"}]}, "junk"]});
        super::take_newer(&mut cat, "0.90.0-beta.27");
        let ids: Vec<&str> = cat["apps"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["a", "cogbox"]);
        assert!(cat.get("apps_min").is_none() && cat["apps"][0].get("name").is_none());
        let mut old = serde_json::json!({"apps": [], "apps_min": [{"min": "0.90.0-beta.27", "apps": [{"id": "cogbox"}]}]});
        super::take_newer(&mut old, "0.90.0-beta.26");
        assert!(old["apps"].as_array().unwrap().is_empty());
        let mut rel = serde_json::json!({"apps_min": [{"min": "0.90.0-beta.27", "apps": [{"id": "cogbox"}]}]});
        super::take_newer(&mut rel, "0.90.0");
        assert_eq!(rel["apps"][0]["id"], "cogbox");
        // A catalog entry with "host": "gitlab" gets the launcher's kind of repo; GitHub's don't change.
        let mut cat = serde_json::json!({"apps": [{"id": "x", "host": "gitlab", "repo": "g/s/p"}, {"id": "y", "repo": "o/r"}]});
        super::mark_hosts(&mut cat);
        assert_eq!(cat["apps"][0]["repo"], "gitlab:g/s/p");
        assert_eq!(cat["apps"][1]["repo"], "o/r");
        super::mark_hosts(&mut cat);
        assert_eq!(cat["apps"][0]["repo"], "gitlab:g/s/p");
    }

    #[test]
    fn gitlab_downloads_in_the_release_notes() {
        let body = "**Downloads**\n\n- Windows:\n\n [Power Moon Recomp-0.2.1-windows.zip](/uploads/c2943d662cc803b10ca028c02907c8c5/Power_Moon_Recomp-0.2.1-windows.zip)\n- Linux:\n\n [Power Moon Recomp-0.2.1-linux-x86_64.AppImage](/uploads/de58d1e7804bf4126901bf9dcbd42b78/Power_Moon_Recomp-0.2.1-linux-x86_64.AppImage)\n![shot](/uploads/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/shot.png)\n[other](https://gitlab.com/someone/else/uploads/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/x-windows.zip)\n\nSHA-256\n\n```\nb14f6b7acdfa06915f383a9edaabd041e336e8a89f5e1a367615a3fae4837f44 Power Moon Recomp-0.2.1-windows.zip\n```";
        let mut v = serde_json::json!([{"tag_name": "v0.2.1", "body": body, "assets": [], "project_id": 88379810}, {"tag_name": "v0.2.0", "body": body, "project_id": 88379810, "assets": [{"name": "kept.zip", "size": 1, "browser_download_url": "https://gitlab.com/g/p/-/releases/v0.2.0/downloads/kept.zip"}]}]);
        super::gitlab_assets("gitlab:g/p", &mut v);
        let a = v[0]["assets"].as_array().unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[0]["name"], "Power_Moon_Recomp-0.2.1-windows.zip");
        assert_eq!(a[0]["browser_download_url"], "https://gitlab.com/-/project/88379810/uploads/c2943d662cc803b10ca028c02907c8c5/Power_Moon_Recomp-0.2.1-windows.zip");
        assert_eq!(a[0]["digest"], "sha256:b14f6b7acdfa06915f383a9edaabd041e336e8a89f5e1a367615a3fae4837f44");
        assert_eq!(a[1]["name"], "Power_Moon_Recomp-0.2.1-linux-x86_64.AppImage");
        assert!(a[1]["digest"].is_null());
        assert!(a.iter().all(|x| super::own_download("gitlab:g/p", x["browser_download_url"].as_str().unwrap(), Some(88379810))));
        // Only this project's number.
        assert!(!super::own_download("gitlab:g/p", "https://gitlab.com/-/project/1/uploads/c2943d662cc803b10ca028c02907c8c5/x.zip", Some(88379810)));
        assert!(!super::own_download("gitlab:g/p", "https://gitlab.com/-/project/88379810/uploads/c2943d662cc803b10ca028c02907c8c5/x.zip", None));
        // A release with its own assets keeps them.
        assert_eq!(v[1]["assets"].as_array().unwrap().len(), 1);
        // The picker finds the Windows build.
        let rels: Vec<super::Release> = serde_json::from_value(v).unwrap();
        assert_eq!(crate::assets::pick(&rels[0].assets, "windows", "x64", None).map(|a| a.name.as_str()), Some("Power_Moon_Recomp-0.2.1-windows.zip"));
        assert_eq!(super::percent_decode("Game%20One%2B.zip"), "Game One+.zip");
        // The number kept on disk fills a list the site sent without one.
        let d = std::env::temp_dir().join(format!("rl-glid-{}", std::process::id()));
        let _ = std::fs::create_dir_all(d.join("cache"));
        super::save(&super::project_ids_file(&d), &serde_json::json!({"g/p": 88379810}));
        let f = super::Fetched { archived: None, data: serde_json::json!([{"tag_name": "v1", "body": body, "assets": []}]), offline: false, age: 0 };
        let f = super::with_gitlab_assets(&d, "gitlab:g/p", f);
        assert_eq!(f.data[0]["project_id"], 88379810);
        assert_eq!(f.data[0]["assets"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&d);
        // Without the project's number there's no address that works: left as it is.
        let mut n = serde_json::json!([{"tag_name": "v1", "body": body, "assets": []}]);
        super::gitlab_assets("gitlab:g/p", &mut n);
        assert!(n[0]["assets"].as_array().unwrap().is_empty());
        assert_eq!(super::percent_decode("50%"), "50%");
        // GitHub's lists aren't touched.
        let mut g = serde_json::json!([{"tag_name": "v1", "body": body, "assets": []}]);
        super::gitlab_assets("o/r", &mut g);
        assert!(g[0]["assets"].as_array().unwrap().is_empty());
    }

    #[test]
    fn github_links() {
        assert_eq!(super::repo_from_link("https://github.com/danielgomesvieira2000/burnout3-pc").as_deref(), Some("danielgomesvieira2000/burnout3-pc"));
        assert_eq!(super::repo_from_link("github.com/a/b.git").as_deref(), Some("a/b"));
        assert_eq!(super::repo_from_link("https://github.com/a/b/releases/tag/v1").as_deref(), Some("a/b"));
        assert_eq!(super::repo_from_link("a/b").as_deref(), Some("a/b"));
        assert_eq!(super::repo_from_link("https://gitlab.com/a/b").as_deref(), Some("gitlab:a/b"));
        assert_eq!(super::repo_from_link("https://codeberg.org/a/b"), None);
        assert_eq!(super::name_from_repo("x/burnout3-pc"), "Burnout3 PC");
        assert_eq!(super::name_from_repo("x/gt3_revisited"), "Gt3 Revisited");
    }

    use super::*;

    #[test]
    fn a_recomp_shows_its_project_art_first() {
        let a = serde_json::json!({ "icon": "/game.png", "project_icon": "/project.png" });
        assert_eq!(art_url(&a, "icon", false), "/project.png");
    }

    #[test]
    fn missing_project_art_falls_back_to_the_games() {
        let a = serde_json::json!({ "cover": "/game.jpg", "project_cover": "", "hero": "/hero.jpg" });
        assert_eq!(art_url(&a, "cover", false), "/game.jpg");
        assert_eq!(art_url(&a, "hero", false), "/hero.jpg");
        assert_eq!(art_url(&a, "logo", false), "");
    }

    #[test]
    fn show_game_names_shows_the_games_art_only() {
        let a = serde_json::json!({ "cover": "/game.jpg", "project_cover": "/project.jpg" });
        assert_eq!(art_url(&a, "cover", true), "/game.jpg");
    }

    #[test]
    fn the_developers_picture_is_never_a_recomps_icon() {
        let a = serde_json::json!({ "icon": "https://avatars.example/dev.png", "project_icon": "https://avatars.example/dev.png", "developer_avatar": "https://avatars.example/dev.png" });
        assert_eq!(art_url(&a, "icon", false), "");
        assert_eq!(art_url(&a, "icon", true), "");
    }

    #[test]
    fn a_forgejo_entry_gets_its_repo_the_launchers_way() {
        let mut cat = serde_json::json!({"apps": [
            {"id": "a", "host": "forgejo", "repo": "Git.Example.dev/Studio/Hopper"},
            {"id": "b", "host": "Forgejo", "repo": "https://git.example.dev/Studio/Hopper.git/"},
            {"id": "c", "host": "forgejo", "repo": "forgejo:git.example.dev/Studio/Hopper"},
        ]});
        mark_hosts(&mut cat);
        for i in 0..3 {
            assert_eq!(cat["apps"][i]["repo"], "forgejo:git.example.dev/Studio/Hopper");
        }
    }

    #[test]
    fn a_forgejo_repo_names_one_project_on_a_public_server() {
        assert!(repo_ok("forgejo:git.example.dev/Studio/Hopper"));
        assert!(repo_ok("forgejo:code.my-site.org/a-b/c.d_e"));
        assert!(!repo_ok("forgejo:192.168.1.20/Studio/Hopper"));
        assert!(!repo_ok("forgejo:localhost/Studio/Hopper"));
        assert!(!repo_ok("forgejo:git.example.dev:3000/Studio/Hopper"));
        assert!(!repo_ok("forgejo:Git.Example.dev/Studio/Hopper"));
        assert!(!repo_ok("forgejo:git.example.dev/Studio"));
        assert!(!repo_ok("forgejo:git.example.dev/Studio/Hopper/extra"));
        assert!(!repo_ok("forgejo:git.example.dev/../Hopper"));
        assert!(!repo_ok("forgejo:user@git.example.dev/Studio/Hopper"));
        assert!(!repo_ok("forgejo:-git.example.dev/Studio/Hopper"));
    }

    #[test]
    fn a_forgejo_projects_releases_come_from_its_own_server() {
        let repo = "forgejo:git.example.dev/Studio/Hopper";
        assert_eq!(releases_url(repo), "https://git.example.dev/api/v1/repos/Studio/Hopper/releases?limit=30");
        assert_eq!(forgejo_parts(repo), Some(("git.example.dev", "Studio", "Hopper")));
        assert_eq!(host_path(repo), "Studio/Hopper");
        assert!(site_only(repo) && is_forgejo(repo) && !is_gitlab(repo) && !is_sourceforge(repo));
        assert!(releases_file(Path::new("d"), repo).ends_with("forgejo_git.example.dev__Studio__Hopper.json"));
        // GitHub's, GitLab's and SourceForge's stay as they were.
        assert!(releases_url("owner/game").ends_with("/api/gh.php?repo=owner/game"));
        assert!(releases_url("gitlab:group/game").ends_with("/api/gl.php?repo=group%2Fgame"));
        assert!(!site_only("owner/game") && !is_forgejo("owner/game") && !is_forgejo("gitlab:group/game"));
    }

    #[test]
    fn a_forgejo_projects_files_come_only_from_its_server() {
        let repo = "forgejo:git.example.dev/Studio/Hopper";
        let ok = |u: &str| own_download(repo, u, None);
        assert!(ok("https://git.example.dev/Studio/Hopper/releases/download/nightly-2/Hopper-x86_64.AppImage"));
        assert!(ok("https://git.example.dev/studio/hopper/releases/download/nightly-2/Hopper-x86_64.AppImage"));
        assert!(ok("https://git.example.dev/attachments/0b5c2c3e-1d2f-4a51-9d7e-2d6b1c1f0a11"));
        assert!(!ok("https://github.com/Studio/Hopper/releases/download/nightly-2/Hopper-x86_64.AppImage"));
        assert!(!ok("https://other.example.dev/Studio/Hopper/releases/download/nightly-2/x.zip"));
        assert!(!ok("https://git.example.dev.evil.example/Studio/Hopper/releases/download/nightly-2/x.zip"));
        assert!(!ok("http://git.example.dev/Studio/Hopper/releases/download/nightly-2/x.zip"));
        assert!(!ok("https://git.example.dev:8443/Studio/Hopper/releases/download/nightly-2/x.zip"));
        assert!(!ok("https://user@git.example.dev/Studio/Hopper/releases/download/nightly-2/x.zip"));
        assert!(!ok("https://git.example.dev/Other/Project/releases/download/v1/x.zip"));
        assert!(!ok("https://git.example.dev/Studio/Hopper/../../Other/Project/x.zip"));
    }

    /// Two nightlies and a release candidate, as a Forgejo server lists them.
    const FORGEJO_RELEASES: &str = r#"[
        {"id": 3, "tag_name": "nightly-2-bbb", "name": "Hopper nightly-2-bbb", "body": "Nightly build", "draft": false, "prerelease": true,
         "published_at": "2026-11-13T17:13:35Z", "html_url": "https://git.example.dev/Studio/Hopper/releases/tag/nightly-2-bbb",
         "url": "https://git.example.dev/api/v1/repos/Studio/Hopper/releases/3",
         "assets": [
            {"id": 31, "name": "Hopper-nightly-2-bbb-x86_64.AppImage", "size": 98662904, "download_count": 426, "uuid": "u31", "type": "attachment",
             "browser_download_url": "https://git.example.dev/Studio/Hopper/releases/download/nightly-2-bbb/Hopper-nightly-2-bbb-x86_64.AppImage"},
            {"id": 32, "name": "HopperBuilder-nightly-2-bbb-windows-x64.zip", "size": 42018777, "download_count": 1217, "uuid": "u32", "type": "attachment",
             "browser_download_url": "https://git.example.dev/Studio/Hopper/releases/download/nightly-2-bbb/HopperBuilder-nightly-2-bbb-windows-x64.zip",
             "url": "https://api.github.com/repos/Studio/Hopper/releases/assets/32"},
            {"id": 33, "name": "SHA256SUMS", "size": 300, "download_count": 4, "uuid": "u33", "type": "attachment",
             "browser_download_url": "https://git.example.dev/Studio/Hopper/releases/download/nightly-2-bbb/SHA256SUMS"}
         ]},
        {"id": 2, "tag_name": "nightly-1-aaa", "name": "Hopper nightly-1-aaa", "body": "", "draft": false, "prerelease": true,
         "published_at": "2026-11-12T10:00:00Z",
         "assets": [
            {"id": 21, "name": "HopperBuilder-nightly-1-aaa-windows-x64.zip", "size": 42000000, "download_count": 9, "uuid": "u21", "type": "attachment",
             "browser_download_url": "https://git.example.dev/Studio/Hopper/releases/download/nightly-1-aaa/HopperBuilder-nightly-1-aaa-windows-x64.zip"}
         ]},
        {"id": 1, "tag_name": "v3.0.0-rc.1", "name": "Hopper v3.0.0-rc.1", "body": "", "draft": false, "prerelease": true,
         "published_at": "2026-11-01T10:00:00Z", "assets": []}
    ]"#;

    #[test]
    fn a_forgejo_release_list_reads_like_githubs() {
        let repo = "forgejo:git.example.dev/Studio/Hopper";
        let mut v: Value = serde_json::from_str(FORGEJO_RELEASES).unwrap();
        forgejo_assets(repo, &mut v);
        let rels: Vec<Release> = serde_json::from_value(v).unwrap();
        assert_eq!(rels.len(), 3);
        assert_eq!(rels[0].assets.len(), 3);
        assert_eq!(rels[0].assets[1].size, 42018777);
        // Only pre-releases: the newest of them, as for a GitHub project with no full release.
        assert_eq!(latest(&rels).unwrap().tag_name, "nightly-2-bbb");
        assert_eq!(latest_for(&rels, "nightly-1-aaa").unwrap().tag_name, "nightly-2-bbb");
        let win = crate::assets::pick(&rels[0].assets, "windows", "x64", Some("HopperBuilder-*-windows-x64.zip")).unwrap();
        assert_eq!(win.name, "HopperBuilder-nightly-2-bbb-windows-x64.zip");
        let linux = crate::assets::pick(&rels[0].assets, "linux", "x64", Some("Hopper-*-x86_64.AppImage")).unwrap();
        assert_eq!(linux.name, "Hopper-nightly-2-bbb-x86_64.AppImage");
        assert!(crate::assets::pick(&rels[0].assets, "macos", "arm64", None).is_none());
        assert!(own_download(repo, &win.browser_download_url, None) && own_download(repo, &linux.browser_download_url, None));
    }

    #[test]
    fn a_forgejo_file_has_no_second_address_to_download_from() {
        let mut v: Value = serde_json::from_str(FORGEJO_RELEASES).unwrap();
        forgejo_assets("forgejo:git.example.dev/Studio/Hopper", &mut v);
        let rels: Vec<Release> = serde_json::from_value(v).unwrap();
        assert!(rels.iter().flat_map(|r| &r.assets).all(|a| a.url.is_none()));
        // A GitHub list keeps its API addresses (the downloader's second way in).
        let mut gh: Value = serde_json::from_str(FORGEJO_RELEASES).unwrap();
        forgejo_assets("owner/game", &mut gh);
        assert!(gh[0]["assets"][1]["url"].is_string());
    }

    #[test]
    fn a_forgejo_entry_waits_for_the_launcher_version_the_catalog_names() {
        let entry = serde_json::json!({"id": "hopper", "host": "forgejo", "repo": "git.example.dev/Studio/Hopper"});
        let mut cat = serde_json::json!({"apps": [], "apps_min": [{"min": "99.0.0", "apps": [entry]}]});
        take_newer(&mut cat, "0.90.0-beta.43");
        assert!(cat["apps"].as_array().unwrap().is_empty());
        let mut lowered = serde_json::json!({"apps": [], "apps_min": [{"min": "0.90.0-beta.43", "apps": [entry]}]});
        take_newer(&mut lowered, "0.90.0-beta.43");
        mark_hosts(&mut lowered);
        assert_eq!(lowered["apps"][0]["repo"], "forgejo:git.example.dev/Studio/Hopper");
    }

    /// A one-answer server on this PC: the request it got, and the answer it gave.
    fn answer_once(status: &str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", l.local_addr().unwrap());
        let status = status.to_string();
        let seen = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap_or(0);
            let resp = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = c.write_all(resp.as_bytes());
            String::from_utf8_lossy(&buf[..n]).to_lowercase()
        });
        (origin, seen)
    }

    #[test]
    fn a_link_to_another_server_is_read_as_host_owner_and_name() {
        let got = |s: &str| forgejo_from_link(s).map(|(h, o, n)| format!("{h} {o} {n}"));
        assert_eq!(got("https://Git.Example.dev/Studio/Hopper").as_deref(), Some("git.example.dev Studio Hopper"));
        assert_eq!(got("https://git.example.dev/Studio/Hopper/releases").as_deref(), Some("git.example.dev Studio Hopper"));
        assert_eq!(got("https://git.example.dev/Studio/Hopper.git/").as_deref(), Some("git.example.dev Studio Hopper"));
        assert_eq!(got("http://git.example.dev/Studio/Hopper?tab=readme").as_deref(), Some("git.example.dev Studio Hopper"));
        // Not one: no project in it, GitHub's or GitLab's, a machine on the local network, no scheme.
        assert_eq!(got("https://www.example.com"), None);
        assert_eq!(got("https://example.com/news"), None);
        assert_eq!(got("https://github.com/Studio/Hopper"), None);
        assert_eq!(got("https://gitlab.com/Studio/Hopper"), None);
        assert_eq!(got("https://192.168.1.20/Studio/Hopper"), None);
        assert_eq!(got("https://localhost/Studio/Hopper"), None);
        assert_eq!(got("git.example.dev/Studio/Hopper"), None);
    }

    #[test]
    fn every_kind_of_project_has_its_own_page() {
        assert_eq!(repo_home("forgejo:git.example.dev/Studio/Hopper"), "https://git.example.dev/Studio/Hopper");
        assert_eq!(repo_home("gitlab:group/sub/game"), "https://gitlab.com/group/sub/game");
        assert_eq!(repo_home("sourceforge:gamebox"), "https://sourceforge.net/projects/gamebox");
        assert_eq!(repo_home("owner/game"), "https://github.com/owner/game");
    }

    #[test]
    fn a_server_that_answered_is_known_for_the_rest_of_the_session() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        FORGEJO_SERVERS.lock().unwrap().push("code.known-test.dev".into());
        // Answered from memory: nothing is asked (there's no such server).
        assert!(rt.block_on(forgejo_server(&reqwest::Client::new(), "code.known-test.dev")));
        // Never a machine on the player's network, known or not.
        FORGEJO_SERVERS.lock().unwrap().push("10.0.0.5".into());
        assert!(!rt.block_on(forgejo_server(&reqwest::Client::new(), "10.0.0.5")));
    }

    #[test]
    fn a_forgejo_server_says_its_version() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = reqwest::Client::new();
        let (origin, seen) = answer_once("200 OK", r#"{"version":"11.0.1+gitea-1.22.0"}"#);
        assert!(rt.block_on(forgejo_version(&http, &format!("{origin}/api/v1/version"))));
        let req = seen.join().unwrap();
        assert!(!req.contains("authorization") && !req.contains("cookie"), "{req}");
        let (origin, seen) = answer_once("200 OK", r#"<html>A shop</html>"#);
        assert!(!rt.block_on(forgejo_version(&http, &format!("{origin}/api/v1/version"))));
        seen.join().unwrap();
        let (origin, seen) = answer_once("404 Not Found", r#"{"message":"not found"}"#);
        assert!(!rt.block_on(forgejo_version(&http, &format!("{origin}/api/v1/version"))));
        seen.join().unwrap();
    }

    #[test]
    fn a_forgejo_release_list_is_asked_for_with_no_token() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", l.local_addr().unwrap());
        let seen = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap_or(0);
            let body = FORGEJO_RELEASES;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = c.write_all(resp.as_bytes());
            String::from_utf8_lossy(&buf[..n]).to_lowercase()
        });
        let dir = std::env::temp_dir().join(format!("rl-forgejo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url = forgejo_releases_url(&origin, "Studio", "Hopper");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let f = rt.block_on(cached(&reqwest::Client::new(), &url, dir.join("r.json"), 0, Duration::from_secs(5), true, Value::is_array)).unwrap();
        let req = seen.join().unwrap();
        assert!(req.starts_with("get /api/v1/repos/studio/hopper/releases?limit=30 http/1.1"), "{req}");
        assert!(!req.contains("authorization") && !req.contains("token") && !req.contains("cookie"), "{req}");
        assert_eq!(f.data[0]["tag_name"], "nightly-2-bbb");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn repos() {
        assert!(repo_ok("Zelda64Recomp/Zelda64Recomp"));
        assert!(repo_ok("a-b/c.d_e"));
        assert!(!repo_ok("a/b/c"));
        assert!(!repo_ok("../etc"));
        assert!(!repo_ok("a/.."));
        assert!(!repo_ok("a/b?x=1"));
    }

    /// A tiny site: the list with an ETag, and a 304 when asked with that ETag.
    fn tiny_site() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let full = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let f2 = full.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten().take(4) {
                let mut c = c;
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let resp = if req.contains("if-none-match: w/\"v1\"") {
                    "HTTP/1.1 304 Not Modified\r\nETag: W/\"v1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                } else {
                    f2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let body = r#"{"apps":[{"id":"a"}]}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: W/\"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                };
                let _ = c.write_all(resp.as_bytes());
            }
        });
        (addr, full)
    }

    #[test]
    fn unchanged_list_comes_back_as_304() {
        let (site, full) = tiny_site();
        let dir = std::env::temp_dir().join(format!("rl-etag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("list.json");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = reqwest::Client::new();
        let url = format!("{site}/pc-catalog.json");
        let first = rt.block_on(cached(&http, &url, file.clone(), 0, Duration::from_secs(5), true, list_ok)).unwrap();
        assert_eq!(first.data["apps"][0]["id"], "a");
        assert!(tag_file(&file).is_file());
        // Asked again: only if it changed. It didn't, so the copy on disk is used and is fresh.
        let again = rt.block_on(cached(&http, &url, file.clone(), 0, Duration::from_secs(5), true, list_ok)).unwrap();
        assert_eq!(again.data["apps"][0]["id"], "a");
        assert!(!again.offline);
        assert_eq!(full.load(std::sync::atomic::Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn android_list_for_testers_only() {
        use std::io::{Read, Write};
        // A site that keeps the Android list from anyone without a tester's sign-in.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in l.incoming().flatten().take(3) {
                let mut c = c;
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let resp = if req.contains("x-rl-token: tester") {
                    let body = r#"{"apps":[{"id":"a","assets":{"android":"a.apk"}}],"platform":"android"}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                } else {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = c.write_all(resp.as_bytes());
            }
        });
        let dir = std::env::temp_dir().join(format!("rl-android-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = reqwest::Client::new();
        let url = format!("{site}{ANDROID_LIST}");
        let ask = |token: Option<&str>| rt.block_on(cached_as(&http, &url, dir.join("list.json"), 0, Duration::from_secs(5), true, list_ok, token));
        let msg = |r: Result<Fetched, Error>| match r { Err(Error::Msg(m)) => m, other => panic!("expected a message, got {:?}", other.map(|f| f.data)) };
        assert_eq!(msg(ask(None)), SIGN_IN_TESTER);
        assert_eq!(msg(ask(Some("someone"))), NOT_TESTER);
        let ok = ask(Some("tester")).unwrap();
        assert_eq!(ok.data["apps"][0]["assets"]["android"], "a.apk");
        // The PC launcher reads the static catalog, with no sign-in sent to it: the sign-in
        // goes only to the Android tester list's own address.
        assert!(list_token_for(&dir, DEFAULT_CATALOG_URL).is_none());
        assert!(list_token_for(&dir, "https://example.com/catalog.json").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn signed_out_android_list_falls_back_to_the_public_list() {
        use std::io::{Read, Write};
        // A site keeping its Android list for testers, and serving the public list to anyone.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in l.incoming().flatten().take(2) {
                let mut c = c;
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let resp = if req.contains("pc-catalog.json") {
                    let body = r#"{"apps":[{"id":"a","tag":"v2.0","version":"2.0","android_tag":"v1.9-android","android_version":"1.9","assets":{"android":"a.apk"}}]}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                } else {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = c.write_all(resp.as_bytes());
            }
        });
        let dir = std::env::temp_dir().join(format!("rl-android-public-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = reqwest::Client::new();
        let primary = format!("{site}{ANDROID_LIST}");
        let fallback = format!("{site}/pc-catalog.json");
        // Nobody signed in: the list still comes back, read as the Android list, not emptied.
        let got = rt.block_on(catalog_list_from(&http, &dir, 0, Duration::from_secs(5), true, &primary, &fallback, None)).unwrap();
        assert_eq!(got.data["apps"][0]["assets"]["android"], "a.apk");
        assert_eq!(got.data["apps"][0]["tag"], "v1.9-android");
        // The fallback is served, but never written under the primary's key:
        // it is a different catalog, and poisoning the primary's cache with it
        // hid every entry only the real catalog carries, for a whole TTL.
        // The fallback's own keyed file keeps the raw public list instead, so
        // the next launch still has a usable list on a bad network — and asks
        // the primary again.
        assert!(load(&list_file_for(&dir, &primary)).is_none());
        let fallback_on_disk = load(&list_file_for(&dir, &fallback)).unwrap();
        assert_eq!(fallback_on_disk["apps"][0]["tag"], "v2.0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_public_list_answers_only_for_the_tester_gate_or_the_default_address() {
        let fallback = "https://recomplauncher.com/pc-catalog.json";
        let down = Error::Net("down".into());
        // The default address failing (nothing on disk could be served) falls back.
        assert!(super::public_fallback_worth(super::DEFAULT_CATALOG_URL, fallback, &down));
        // The tester gate at the testers' own address falls back, signed out or not a tester.
        let tester = format!("https://recomplauncher.com{ANDROID_LIST}");
        assert!(super::public_fallback_worth(&tester, fallback, &Error::Msg(SIGN_IN_TESTER.into())));
        assert!(super::public_fallback_worth(&tester, fallback, &Error::Msg(NOT_TESTER.into())));
        // An address of one's own that merely cannot be reached is asked as chosen.
        assert!(!super::public_fallback_worth("https://example.com/my-catalog.json", fallback, &down));
        // And the fallback never answers for itself.
        assert!(!super::public_fallback_worth(fallback, fallback, &down));
    }

    #[test]
    fn a_custom_catalog_address_down_is_not_silently_replaced_by_the_public_list() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
        // Two local sites that count their asks: the player's own address answers 404 (down,
        // for this test), the public list would answer fine if it were ever asked.
        let hits = |listener: std::net::TcpListener, body: Option<&'static str>| {
            let hits = std::sync::Arc::new(AtomicUsize::new(0));
            let seen = hits.clone();
            std::thread::spawn(move || {
                for c in listener.incoming().flatten().take(3) {
                    seen.fetch_add(1, AtomicOrdering::SeqCst);
                    let mut c = c;
                    let mut buf = [0u8; 4096];
                    let _ = c.read(&mut buf);
                    let resp = match body {
                        Some(body) => format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()),
                        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    };
                    let _ = c.write_all(resp.as_bytes());
                }
            });
            hits
        };
        let primary_site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let primary = format!("http://{}/my-catalog.json", primary_site.local_addr().unwrap());
        let primary_hits = hits(primary_site, None);
        let fallback_site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let fallback = format!("http://{}/pc-catalog.json", fallback_site.local_addr().unwrap());
        let fallback_hits = hits(fallback_site, Some(r#"{"apps":[{"id":"a"}]}"#));
        let dir = std::env::temp_dir().join(format!("rl-custom-down-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = reqwest::Client::new();
        // Asked as chosen: its failure is the caller's to retry, never answered from elsewhere.
        let got = rt.block_on(catalog_list_from(&http, &dir, 0, Duration::from_secs(5), true, &primary, &fallback, None));
        assert!(got.is_err(), "a custom address down must fail, got {:?}", got.map(|f| f.data));
        assert!(primary_hits.load(AtomicOrdering::SeqCst) >= 1, "the custom address was asked");
        assert_eq!(fallback_hits.load(AtomicOrdering::SeqCst), 0, "the public list was never asked in its place");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn android_games_read_as_their_android_app() {
        // Each game's release and version are its APK's.
        let v = android_view(serde_json::json!({ "apps": [
            { "id": "a", "tag": "v2.0", "version": "2.0", "android_tag": "v1.9-android", "android_version": "1.9" },
            { "id": "b", "tag": "v1", "version": "1" } ],
            "apps_min": [{ "id": "c", "tag": "", "android_tag": "c1" }] }));
        assert_eq!((v["apps"][0]["tag"].as_str(), v["apps"][0]["version"].as_str()), (Some("v1.9-android"), Some("1.9")));
        assert_eq!((v["apps"][1]["tag"].as_str(), v["apps"][1]["version"].as_str()), (Some("v1"), Some("1")));
        assert_eq!(v["apps_min"][0]["tag"], "c1");
        // The APK the pattern names, never another file.
        let a = |n: &str| Asset { name: n.into(), size: 1, digest: None, browser_download_url: format!("https://x/{n}"), url: None };
        let files = [a("Game-1.9-windows.zip"), a("Game-1.9-arm64.apk"), a("Game-1.9-x86.apk")];
        assert_eq!(android_asset(&files, "Game-*-arm64.apk").map(|x| x.name.as_str()), Some("Game-1.9-arm64.apk"));
        assert!(android_asset(&files, "Game-*-windows.zip").is_none());
        // The downloaded app against the list: package and signing certificate.
        let read = serde_json::json!({ "pkg": "com.dev.game", "sigs": "AB12,cd34" });
        assert_eq!(apk_mismatch(&read, "com.dev.game", "ab12"), None);
        assert_eq!(apk_mismatch(&read, "com.dev.game", "CD34"), None);
        assert_eq!(apk_mismatch(&read, "", ""), None);
        assert!(apk_mismatch(&read, "com.other", "ab12").is_some());
        assert!(apk_mismatch(&read, "com.dev.game", "ffff").is_some());
    }

    #[test]
    fn deck_scores_and_team_notes() {
        let scores = serde_json::json!({ "ok": true, "pc": {
            "a": { "score": 90, "n": 10, "sys": { "windows": { "score": 92, "n": 8 }, "deck": { "score": 85, "n": 3 } } },
            "b": { "score": 60, "n": 4, "sys": { "windows": { "score": 60, "n": 4 } } } } });
        let d = deck_scores(&scores);
        assert_eq!(d["a"], serde_json::json!({ "score": 85.0, "n": 3 }));
        assert!(d.get("b").is_none());
        let notes = notes_from(&serde_json::json!({ "ok": true, "notes": [
            { "id": 7, "body": "We just added Discord, join us", "link": "https://discord.gg/x", "linkText": "Join", "tone": "violet" },
            { "id": "n2", "body": "Maintenance tonight", "link": "http://example.com", "tone": "red" },
            { "id": "n3", "body": "" } ] }));
        assert_eq!(notes.len(), 2);
        assert_eq!((notes[0]["id"].as_str(), notes[0]["link"].as_str(), notes[0]["tone"].as_str()), (Some("7"), Some("https://discord.gg/x"), Some("violet")));
        // Only https links; an unknown color is cyan.
        assert_eq!((notes[1]["link"].as_str(), notes[1]["linkText"].as_str(), notes[1]["tone"].as_str()), (Some(""), Some(""), Some("cyan")));
        assert!(notes_from(&serde_json::json!({ "ok": true, "notes": [] })).is_empty());
        assert!(notes_from(&serde_json::json!({ "ok": false })).is_empty());
    }

    #[test]
    fn newest_stable_first() {
        let r = |t: &str, pre: bool, draft: bool| Release { tag_name: t.into(), name: None, published_at: None, prerelease: pre, draft, body: None, html_url: None, assets: vec![], project_id: None };
        assert_eq!(latest(&[r("v3", false, true), r("v2", true, false), r("v1", false, false)]).unwrap().tag_name, "v1");
        assert_eq!(latest(&[r("v2", true, false)]).unwrap().tag_name, "v2");
        assert!(latest(&[r("v2", false, true)]).is_none());
    }

    fn update_asset(name: &str, size: u64, digest: Option<String>) -> Asset {
        let url = format!("https://github.com/sidihakim744-bot/RecompDeck-Mobile/releases/download/v9.9.9/{name}");
        Asset { name: name.into(), size, digest, browser_download_url: url, url: None }
    }

    fn update_rels(assets: Vec<Asset>) -> Vec<Release> {
        vec![Release { tag_name: "v9.9.9".into(), name: None, published_at: None, prerelease: false, draft: false, body: None, html_url: None, assets, project_id: None }]
    }

    #[test]
    fn a_windows_self_update_prefers_the_x64_setup_exe() {
        let rels = update_rels(vec![
            update_asset("RecompDeck_9.9.9-setup.exe", 10, None),
            update_asset("RecompDeck_9.9.9_x64-setup.exe", 20, None),
        ]);
        for arch in ["x64", "x86_64"] {
            let entry = self_update_entry(&rels, "1.0.9", "windows", arch).unwrap();
            assert!(entry["url"].as_str().unwrap().ends_with("_x64-setup.exe"), "{arch}: {entry}");
            assert_eq!(entry["version"], "9.9.9");
            assert_eq!(entry["size"], 20);
            assert_eq!(entry["min"], "");
        }
    }

    #[test]
    fn a_linux_self_update_prefers_the_appimage_over_the_deb() {
        let rels = update_rels(vec![
            update_asset("RecompDeck_9.9.9_amd64.deb", 10, None),
            update_asset("RecompDeck_9.9.9_amd64.AppImage", 20, None),
        ]);
        let entry = self_update_entry(&rels, "1.0.9", "linux", "x64").unwrap();
        assert!(entry["url"].as_str().unwrap().ends_with(".AppImage"), "{entry}");
    }

    #[test]
    fn a_macos_self_update_takes_its_own_dmg_or_a_universal_one() {
        let rels = update_rels(vec![
            update_asset("RecompDeck_9.9.9_x64.dmg", 10, None),
            update_asset("RecompDeck_9.9.9_universal.dmg", 15, None),
            update_asset("RecompDeck_9.9.9_aarch64.dmg", 20, None),
        ]);
        let arm = self_update_entry(&rels, "1.0.9", "macos", "arm64").unwrap();
        assert!(arm["url"].as_str().unwrap().ends_with("_aarch64.dmg"), "{arm}");
        let uni = update_rels(vec![
            update_asset("RecompDeck_9.9.9_aarch64.dmg", 20, None),
            update_asset("RecompDeck_9.9.9_universal.dmg", 15, None),
        ]);
        let x64 = self_update_entry(&uni, "1.0.9", "macos", "x64").unwrap();
        assert!(x64["url"].as_str().unwrap().ends_with("_universal.dmg"), "{x64}");
    }

    #[test]
    fn an_android_self_update_prefers_the_arm64_apk() {
        let rels = update_rels(vec![
            update_asset("RecompDeck_9.9.9_x86.apk", 10, None),
            update_asset("RecompDeck_9.9.9_arm64.apk", 20, None),
        ]);
        let entry = self_update_entry(&rels, "1.0.9", "android", "arm64").unwrap();
        assert!(entry["url"].as_str().unwrap().ends_with("_arm64.apk"), "{entry}");
    }

    #[test]
    fn a_self_update_with_no_asset_for_this_platform_is_none() {
        let rels = update_rels(vec![
            update_asset("RecompDeck_9.9.9_x64-setup.exe", 10, None),
            update_asset("RecompDeck_9.9.9_aarch64.dmg", 10, None),
        ]);
        // No Linux file in the release, an x86_64 Mac has no dmg of its own, unknown OS.
        assert!(self_update_entry(&rels, "1.0.9", "linux", "x64").is_none());
        assert!(self_update_entry(&rels, "1.0.9", "macos", "x64").is_none());
        assert!(self_update_entry(&rels, "1.0.9", "plan9", "x64").is_none());
    }

    #[test]
    fn a_self_update_asset_over_plain_http_is_rejected() {
        let mut plain = update_asset("RecompDeck_9.9.9_x64-setup.exe", 10, None);
        plain.browser_download_url = "http://github.com/sidihakim744-bot/RecompDeck-Mobile/releases/download/v9.9.9/RecompDeck_9.9.9_x64-setup.exe".into();
        let rels = update_rels(vec![plain]);
        assert!(self_update_entry(&rels, "1.0.9", "windows", "x64").is_none());
    }

    #[test]
    fn a_malformed_digest_leaves_the_sha256_out_of_the_self_update_entry() {
        let rels = update_rels(vec![update_asset("RecompDeck_9.9.9_x64-setup.exe", 10, Some("sha256:not-a-digest".into()))]);
        let entry = self_update_entry(&rels, "1.0.9", "windows", "x64").unwrap();
        assert!(entry.get("sha256").is_none(), "{entry}");
    }

    #[test]
    fn a_valid_digest_enters_the_self_update_entry_as_bare_hex() {
        let rels = update_rels(vec![update_asset("RecompDeck_9.9.9_x64-setup.exe", 10, Some(format!("sha256:{}", "A".repeat(64))))]);
        let entry = self_update_entry(&rels, "1.0.9", "windows", "x64").unwrap();
        assert_eq!(entry["sha256"], "a".repeat(64));
    }

    #[test]
    fn a_project_release_is_carried_into_its_catalog_entry() {
        // The resolved release whole: download addresses and digests kept, not just file names.
        let raw = static_catalog();
        let a = &super::normalize_catalog(&raw).unwrap()["apps"][0];
        assert_eq!(a["release"], raw["projects"][0]["release"]);
        assert_eq!(a["release"]["assets"][0]["browser_download_url"], "https://github.com/Studio/Hopper/releases/download/v1.2.3/Hopper-1.2.3-windows.zip");
        assert_eq!(a["release"]["assets"][0]["digest"], "sha256:aa");
    }

    #[test]
    fn display_sizes_come_from_the_resolved_release_assets() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [{
            "id": "p", "name": "P", "provider": "github", "repository": "owner/p",
            "release": { "tag_name": "v1", "assets": [
                { "name": "p-windows.zip", "platform": "windows", "size": 1610612736 },
                { "name": "p.apk", "platform": "android", "size": 209715200 }
            ] }
        }] });
        let got = super::normalize_catalog(&v).unwrap();
        let a = &got["apps"][0];
        assert_eq!(a["android_size"], "200 MB");
        assert_eq!(a["size"], "1.5 GB");
    }

    #[test]
    fn hero_first_genre_and_players_carry_into_the_entry() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [{
            "id": "p", "name": "P", "provider": "github", "repository": "owner/p",
            "hero": "https://example.com/p-hero.jpg", "genres": ["action", "rpg"], "players": 1234
        }] });
        let a = &super::normalize_catalog(&v).unwrap()["apps"][0];
        assert_eq!(a["hero"], "https://example.com/p-hero.jpg");
        assert_eq!(a["genre"], "action");
        assert_eq!(a["players"], 1234);
    }

    #[test]
    fn a_non_http_hero_is_blank() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [{
            "id": "p", "name": "P", "provider": "github", "repository": "owner/p",
            "hero": "ftp://example.com/p-hero.jpg"
        }] });
        let a = &super::normalize_catalog(&v).unwrap()["apps"][0];
        assert_eq!(a["hero"], "");
    }

    #[test]
    fn absent_or_invalid_genre_and_players_leave_no_keys() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [
            { "id": "p", "name": "P", "provider": "github", "repository": "owner/p" },
            { "id": "q", "name": "Q", "provider": "github", "repository": "owner/q", "genres": ["", "action"], "players": -2 },
            { "id": "r", "name": "R", "provider": "github", "repository": "owner/r", "genres": [7], "players": "many" }
        ] });
        let apps = super::normalize_catalog(&v).unwrap()["apps"].as_array().unwrap().clone();
        assert_eq!(apps.len(), 3);
        for a in &apps {
            assert!(a.get("genre").is_none(), "{a}");
            assert!(a.get("players").is_none(), "{a}");
            assert_eq!(a["hero"], "");
        }
    }

    #[test]
    fn zero_players_is_kept() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [{
            "id": "p", "name": "P", "provider": "github", "repository": "owner/p", "players": 0
        }] });
        let a = &super::normalize_catalog(&v).unwrap()["apps"][0];
        assert_eq!(a["players"], 0);
    }

    #[test]
    fn a_project_without_a_release_object_has_no_release_in_its_entry() {
        let v = serde_json::json!({ "schema_version": 1, "projects": [
            { "id": "p", "name": "P", "provider": "github", "repository": "owner/p" },
            { "id": "q", "name": "Q", "provider": "github", "repository": "owner/q", "release": null }
        ] });
        let got = super::normalize_catalog(&v).unwrap();
        let apps = got["apps"].as_array().unwrap();
        assert_eq!(apps.len(), 2);
        assert!(apps.iter().all(|a| a.get("release").is_none()));
    }

    #[test]
    fn the_embedded_release_is_synthesized_as_a_github_release_list() {
        let sha = "a".repeat(64);
        let cat = serde_json::json!({ "schema_version": 1, "projects": [{
            "id": "hopper", "name": "Hopper", "provider": "github",
            "repository": "https://github.com/studio/hopper",
            "release": { "tag_name": "v1.2.3", "name": "Hopper 1.2.3", "published_at": "2026-12-10T00:00:00Z", "prerelease": true, "assets": [
                { "name": "win.zip", "size": 10, "digest": format!("sha256:{sha}"), "browser_download_url": "https://github.com/Studio/Hopper/releases/download/v1.2.3/win.zip", "platform": "windows" },
                { "name": "linux.tar.gz", "size": 11, "digest": "sha256:not-a-digest", "browser_download_url": "https://github.com/Studio/Hopper/releases/download/v1.2.3/linux.tar.gz" },
                { "name": "plain.zip", "size": 1, "digest": format!("sha256:{sha}"), "browser_download_url": "http://github.com/Studio/Hopper/releases/download/v1.2.3/plain.zip" },
                { "name": "evil.zip", "size": 1, "browser_download_url": "https://evil.example/win.zip" },
                { "name": "nolink.zip", "size": 1 },
                { "name": "objects.zip", "size": 12, "browser_download_url": "https://objects.githubusercontent.com/win.zip" }
            ] }
        }] });
        // Asked for with a different case than the catalog spells the repo: owner/repo match.
        let got = super::embedded_release_from_catalog(&cat, "Studio/Hopper").unwrap();
        assert_eq!(got.as_array().unwrap().len(), 1);
        assert_eq!(got[0]["tag_name"], "v1.2.3");
        assert_eq!(got[0]["name"], "Hopper 1.2.3");
        assert_eq!(got[0]["published_at"], "2026-12-10T00:00:00Z");
        assert_eq!(got[0]["prerelease"], true);
        let names: Vec<&str> = got[0]["assets"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["win.zip", "linux.tar.gz", "objects.zip"]);
        assert_eq!(got[0]["assets"][0]["digest"], format!("sha256:{sha}"));
        // A malformed digest is dropped, not kept to break the downstream check.
        assert!(got[0]["assets"][1]["digest"].is_null());
        assert!(got[0]["assets"][2]["digest"].is_null());
        // The shape downstream reads, unchanged.
        let rels: Vec<super::Release> = serde_json::from_value(got).unwrap();
        assert_eq!(rels[0].tag_name, "v1.2.3");
        assert!(rels[0].prerelease);
        assert_eq!(rels[0].assets.len(), 3);
        assert_eq!(rels[0].assets[0].digest.as_deref(), Some(format!("sha256:{sha}").as_str()));
        assert_eq!(rels[0].assets[1].digest, None);
    }

    #[test]
    fn the_embedded_release_lookup_misses_cleanly() {
        let sha = "a".repeat(64);
        let release = |assets: Value| serde_json::json!({ "tag_name": "v1", "assets": assets });
        let good = serde_json::json!({ "name": "win.zip", "size": 1, "digest": format!("sha256:{sha}"), "browser_download_url": "https://github.com/Studio/Hopper/releases/download/v1/win.zip" });
        let cat = |provider: &str, rel: Value| serde_json::json!({ "schema_version": 1, "projects": [{ "id": "h", "name": "H", "provider": provider, "repository": "https://github.com/Studio/Hopper", "release": rel }] });
        // No such project, and a non-GitHub repo is never answered from the catalog.
        assert!(super::embedded_release_from_catalog(&cat("github", release(serde_json::json!([good.clone()]))), "owner/other").is_none());
        assert!(super::embedded_release_from_catalog(&cat("github", release(serde_json::json!([good.clone()]))), "gitlab:Studio/Hopper").is_none());
        // Only a GitHub project: another provider's project with a release isn't one.
        assert!(super::embedded_release_from_catalog(&cat("gitlab", release(serde_json::json!([good.clone()]))), "Studio/Hopper").is_none());
        // No release, or none of its assets has a usable address: nothing to answer with.
        assert!(super::embedded_release_from_catalog(&cat("github", serde_json::json!(null)), "Studio/Hopper").is_none());
        let bad = serde_json::json!({ "name": "win.zip", "size": 1, "browser_download_url": "http://github.com/Studio/Hopper/win.zip" });
        assert!(super::embedded_release_from_catalog(&cat("github", release(serde_json::json!([bad]))), "Studio/Hopper").is_none());
    }

    #[test]
    fn the_freshness_decision_puts_a_fresh_copy_before_the_embedded_release() {
        // Nobody asked, one is embedded: a copy still fresh wins, a stale or absent one doesn't.
        assert!(!super::embedded_goes_first(false, Some(10), 6 * 3600, true));
        assert!(!super::embedded_goes_first(false, Some(599), 600, true));
        assert!(super::embedded_goes_first(false, Some(6 * 3600), 6 * 3600, true));
        assert!(super::embedded_goes_first(false, Some(600), 600, true));
        assert!(super::embedded_goes_first(false, None, 6 * 3600, true));
        // Nothing embedded, or the player asked: the network road, never the embedded one first.
        assert!(!super::embedded_goes_first(false, None, 6 * 3600, false));
        assert!(!super::embedded_goes_first(true, None, 0, true));
        assert!(!super::embedded_goes_first(true, Some(999_999), 600, true));
    }

    /// A raw catalog on disk at a player's own address, plus the settings naming that address.
    fn embedded_dir(name: &str, catalog: &Value) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rl-embedded-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url = "https://example.com/embedded-catalog.json";
        super::save(&super::list_file_for(&dir, url), catalog);
        super::save(&dir.join("library.json"), &serde_json::json!({ "settings": { "ui": { "catalog_url": url } } }));
        dir
    }

    fn embedded_catalog() -> Value {
        serde_json::json!({ "schema_version": 1, "projects": [{
            "id": "hopper", "name": "Hopper", "provider": "github", "repository": "https://github.com/studio/hopper",
            "release": { "tag_name": "v9.9", "name": "Hopper 9.9", "published_at": "2026-12-10T00:00:00Z", "assets": [
                { "name": "win.zip", "size": 10, "digest": format!("sha256:{}", "a".repeat(64)), "browser_download_url": "https://github.com/Studio/Hopper/releases/download/v9.9/win.zip", "platform": "windows" }
            ] }
        }] })
    }

    #[test]
    fn the_embedded_release_from_disk_feeds_the_per_project_cache() {
        let dir = embedded_dir("feeds", &embedded_catalog());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // No network is touched on this road: the embedded release comes first and is saved
        // as the per-project copy, in the bare-array shape `releases_on_disk` reads.
        let f = rt.block_on(super::releases(&reqwest::Client::new(), &dir, "Studio/Hopper", false)).unwrap();
        assert_eq!(f.data[0]["tag_name"], "v9.9");
        assert_eq!(f.data[0]["assets"][0]["browser_download_url"], "https://github.com/Studio/Hopper/releases/download/v9.9/win.zip");
        let on_disk = super::releases_on_disk(&dir, "Studio/Hopper").unwrap();
        assert_eq!(on_disk.data, f.data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_fresh_per_project_copy_wins_over_the_embedded_release() {
        let dir = embedded_dir("freshwins", &embedded_catalog());
        let file = super::releases_file(&dir, "Studio/Hopper");
        super::save(&file, &serde_json::json!([{ "tag_name": "v8.8", "assets": [{ "name": "win.zip", "size": 10, "browser_download_url": "https://github.com/Studio/Hopper/releases/download/v8.8/win.zip" }] }]));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let f = rt.block_on(super::releases(&reqwest::Client::new(), &dir, "Studio/Hopper", false)).unwrap();
        assert_eq!(f.data[0]["tag_name"], "v8.8");
        // The fresh copy is left as it was: the embedded release doesn't overwrite it.
        assert_eq!(super::load(&file).unwrap()[0]["tag_name"], "v8.8");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod project_status_tests {
    use super::*;
    use std::io::{Read, Write};

    // Real HTTP responses, without contacting GitHub or the launcher service.
    fn server(metadata: &'static str, status: u16) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let handle = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut requests = 0;
            while requests < 2 && std::time::Instant::now() < deadline {
                let Ok((mut stream, _)) = listener.accept() else { std::thread::sleep(Duration::from_millis(2)); continue };
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
                let mut bytes = [0; 4096];
                let n = stream.read(&mut bytes).unwrap();
                let request = String::from_utf8_lossy(&bytes[..n]);
                let (status, body) = if request.starts_with("GET /repos/owner/game/releases?") {
                    (200, r#"[{"tag_name":"v1","assets":[]}]"#)
                } else {
                    assert!(request.starts_with("GET /repos/owner/game HTTP/"), "{request}");
                    (status, metadata)
                };
                write!(stream, "HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                requests += 1;
            }
        });
        (url, handle)
    }

    fn dir() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("recomp-project-status-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn fallback_keeps_archived_status_with_releases_and_catalog() {
        let dir = dir();
        let (api, server) = server(r#"{"full_name":"OWNER/Game","archived":true}"#, 200);
        let f = from_github_at(&reqwest::Client::new(), &dir, "owner/game", &api).await.unwrap();
        server.join().unwrap();
        assert_eq!(f.data[0]["tag_name"], "v1");
        assert_eq!(serde_json::to_value(f).unwrap()["archived"], true);
        let cached = releases_on_disk(&dir, "owner/game").unwrap();
        assert_eq!(serde_json::to_value(cached).unwrap()["archived"], true);
        let cat = with_mine(&dir, serde_json::json!({"apps":[{"id":"game","repo":"owner/game"},{"id":"other","repo":"owner/other"}]}));
        assert_eq!(cat["apps"][0]["github_archived"], true);
        assert!(cat["apps"][0].get("archived").is_none());
        assert!(cat["apps"][1].get("archived").is_none());
        let explicit = with_mine(&dir, serde_json::json!({"apps":[{"id":"game","repo":"owner/game","archived":false}]}));
        assert_eq!(explicit["apps"][0]["archived"], false);
        save_mine(&dir, &[serde_json::json!({"id":"mine","repo":"Owner/Game"})]).unwrap();
        let mine = with_mine(&dir, serde_json::json!({"apps":[]}));
        assert_eq!(mine["apps"][0]["github_archived"], true);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn with_mine_adds_each_new_id_once_and_keeps_idless_entries() {
        let dir = dir();
        save_mine(&dir, &[
            serde_json::json!({"id":"game","repo":"me/game"}),
            serde_json::json!({"id":"mine1","repo":"me/one"}),
            serde_json::json!({"id":"mine1","repo":"me/one-again"}),
            serde_json::json!({"name":"No Id One"}),
            serde_json::json!({"name":"No Id Two"}),
        ]).unwrap();
        let cat = with_mine(&dir, serde_json::json!({"apps":[{"id":"game","repo":"owner/game"}]}));
        let apps = cat["apps"].as_array().unwrap();
        let ids: Vec<&str> = apps.iter().map(|a| a.get("id").and_then(Value::as_str).unwrap_or("")).collect();
        assert_eq!(ids, ["game", "mine1", "", ""]);
        assert_eq!(apps[2]["name"], "No Id One");
        assert_eq!(apps[3]["name"], "No Id Two");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn take_newer_adds_each_new_id_once() {
        let mut cat = serde_json::json!({
            "apps": [{"id":"a"}],
            "apps_min": [{"min": "0.90.0-beta.20", "apps": [{"id":"a"},{"id":"b"},{"id":"b"},{"id":"c"}]}]
        });
        take_newer(&mut cat, "0.90.0");
        let ids: Vec<&str> = cat["apps"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn optional_metadata_failures_preserve_releases_and_known_status() {
        let dir = dir();
        let http = reqwest::Client::new();
        for (body, status, want) in [
            (r#"{"message":"rate limited"}"#, 403, Value::Null),
            (r#"{"full_name":"owner/game","archived":true}"#, 200, serde_json::json!(true)),
            (r#"{"message":"rate limited"}"#, 403, serde_json::json!(true)),
            (r#"{"full_name":"other/game","archived":false}"#, 200, serde_json::json!(true)),
            (r#"{"full_name":"owner/game","archived":"false"}"#, 200, serde_json::json!(true)),
            (r#"{"full_name":"owner/game","archived":false}"#, 200, serde_json::json!(false)),
        ] {
            let (api, server) = server(body, status);
            let f = from_github_at(&http, &dir, "owner/game", &api).await.unwrap();
            server.join().unwrap();
            assert_eq!(f.data[0]["tag_name"], "v1");
            assert_eq!(serde_json::to_value(f).unwrap()["archived"], want);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
