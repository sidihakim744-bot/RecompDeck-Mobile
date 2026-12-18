//! Download sources: the player adds URLs of source lists (Hydra's format, a JSON array
//! of {"name", "downloads": [{"title", "fileSize", "uris", "uploadDate"}]}) and those games
//! join the catalogue. Installing one downloads its links, unpacks the archive and puts
//! it in the Library like any other game, so the usual setup reads its recomplauncher.json.
//!
//! Nothing of a source is written into the project: the lists live in the app's own data
//! folder, and the catalogue entries made from them are merged in memory only.

use crate::Error;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A source list older than this is fetched again when the launcher asks for its games.
pub const FRESH: u64 = 6 * 60 * 60;

/// The source's host only answers browsers, so the launcher cannot read the list.
pub const SOURCE_BLOCKED: &str = "The source's host only answers browsers, so the launcher can't read it. Open that source in your browser and add it from there, or pick another one.";

/// The list answered, but it has no game the launcher can use.
pub const SOURCE_NO_GAMES: &str = "That list has no game with a link the launcher reads.";

/// The largest pasted list the launcher will take: a source list is a few megabytes at
/// most, and a paste comes through the window, so anything past this is a mistake (the
/// whole game collection copied along with the list, say) rather than a list to save.
pub const SOURCE_INGEST_MAX_BYTES: usize = 64 * 1024 * 1024;

/// The pasted text is bigger than any list the launcher will take.
pub const SOURCE_INGEST_TOO_LARGE: &str = "That pasted list is more than 64 MB, so the launcher won't take it.";

/// The pasted text is not JSON the launcher can read at all (a challenge page copied
/// instead of the list, say). Kept distinct from "no games": the text itself was wrong,
/// not the list it holds.
pub const SOURCE_INGEST_NOT_JSON: &str = "That text isn't a list the launcher can read. Copy the JSON the page shows, exactly as it appears, and paste it again.";

/// One download option of a source's game: a title, and the links it can be got from.
#[derive(Debug, Clone)]
pub struct Download {
    pub title: String,
    pub file_size: String,
    pub uris: Vec<String>,
    pub upload_date: String,
}

#[derive(Debug, Clone)]
pub struct Game {
    pub id: String,
    pub name: String,
    /// The source's name as the player set it (or the site it comes from).
    pub source: String,
    /// Its colour, for the badge (empty: the theme's).
    pub color: String,
    pub source_url: String,
    pub downloads: Vec<Download>,
}

/// What the player made of one source (Settings' `ui.sources_meta`): its own name, colour,
/// whether it's shown, its place in the list, and whether the player pasted its list
/// themselves (`userProvided`, see `user_provided`). Every field is optional.
pub fn meta(ui: &Value, url: &str) -> Value {
    ui.get("sources_meta").and_then(|m| m.get(url)).cloned().unwrap_or_else(|| json!({}))
}

fn meta_str(ui: &Value, url: &str, key: &str) -> String {
    meta(ui, url).get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The name shown for a source: the player's, or the site's.
pub fn display_name(ui: &Value, url: &str) -> String {
    let own = meta_str(ui, url, "name");
    if own.is_empty() {
        label(url)
    } else {
        own
    }
}

pub fn display_color(ui: &Value, url: &str) -> String {
    meta_str(ui, url, "color")
}

/// A source is on unless the player turned it off.
pub fn is_enabled(ui: &Value, url: &str) -> bool {
    meta(ui, url).get("enabled").and_then(Value::as_bool).unwrap_or(true)
}

/// The kind a source effectively has: the kind the player chose (`kind`, one of
/// `SOURCE_KINDS`), else the kind its own list declares (`kindAuto`, written by
/// `set_detected_kind` in lib.rs), else none. A stored value that isn't one of the eight
/// kinds reads as none, so settings can never carry a kind the window doesn't know.
pub fn source_kind(ui: &Value, url: &str) -> Option<String> {
    let m = meta(ui, url);
    let manual = m.get("kind").and_then(Value::as_str).filter(|k| kind_known(k));
    if let Some(k) = manual {
        return Some(k.to_string());
    }
    m.get("kindAuto").and_then(Value::as_str).filter(|k| kind_known(k)).map(|k| k.to_string())
}

/// Where a source's effective kind comes from: "manual" when the player chose it, "auto"
/// when the source's own list declares it, null when neither says (see `source_kind`).
pub fn kind_source(ui: &Value, url: &str) -> Option<&'static str> {
    let m = meta(ui, url);
    if m.get("kind").and_then(Value::as_str).is_some_and(|k| kind_known(k)) {
        return Some("manual");
    }
    if m.get("kindAuto").and_then(Value::as_str).is_some_and(|k| kind_known(k)) {
        return Some("auto");
    }
    None
}

/// Whether the player pasted this source's list themselves (opened the address in their
/// browser, copied the JSON it showed, and pasted it in: `source_ingest_json`). Such a
/// list is the player's own copy: it is served from disk and never fetched again on its
/// own, only when the player asks for a refresh. Older settings have no such field, and
/// read as false — the source behaves exactly as it always did.
pub fn user_provided(ui: &Value, url: &str) -> bool {
    meta(ui, url).get("userProvided").and_then(Value::as_bool).unwrap_or(false)
}

/// Mark a source as pasted by the player, keeping everything else the player set for it
/// (its name, colour, place and on/off): renaming a pasted source must not unmark it.
pub fn mark_user_provided(ui: &mut Value, url: &str) {
    if !ui.is_object() {
        *ui = json!({});
    }
    let mut entry = meta(ui, url);
    if !entry.is_object() {
        entry = json!({});
    }
    entry["userProvided"] = json!(true);
    let mut all = ui.get("sources_meta").and_then(Value::as_object).cloned().unwrap_or_default();
    all.insert(url.to_string(), entry);
    ui["sources_meta"] = Value::Object(all);
}

/// Put a source in the player's list if it isn't there yet: the same addition
/// `source_add` makes, so pasting a list for a source the player already has changes
/// its copy and its mark, never its place or a second entry.
pub fn ensure_listed(ui: &mut Value, url: &str) {
    if !ui.is_object() {
        *ui = json!({});
    }
    let mut list = urls(ui);
    if !list.contains(&url.to_string()) {
        list.push(url.to_string());
    }
    ui["sources"] = json!(list);
}

/// The sources in the player's order (one without a place comes last, in the order it was added).
pub fn ordered(ui: &Value) -> Vec<String> {
    let mut list = urls(ui);
    list.sort_by_key(|u| (meta(ui, u).get("order").and_then(Value::as_u64).unwrap_or(u64::MAX), 0));
    list
}

/// Put the sources the core has saved into a settings copy that is about to replace
/// them: the list and its meta (names, colours, order, on/off, the player's pasted
/// marks) change only through the source commands, so a window holding an older copy
/// must not erase them by saving something else.
pub fn keep_sources_in(ui: &mut Value, saved_ui: &Value) {
    if !ui.is_object() {
        return;
    }
    for key in ["sources", "sources_meta"] {
        match saved_ui.get(key) {
            Some(v) => ui[key] = v.clone(),
            None => {
                if let Some(map) = ui.as_object_mut() {
                    map.remove(key);
                }
            }
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A stable short id for a source's game: the same URL and name always give the same one,
/// so an installed game keeps its id when the list is fetched again.
fn game_id(url: &str, name: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes().chain(b"|".iter().copied()).chain(name.bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("src-{h:016x}")
}

/// The source URLs the player added (Settings' `ui.sources`, a list of strings): a link, or a
/// file they imported (`file:///path/to/list.json`).
pub fn urls(ui: &Value) -> Vec<String> {
    ui.get("sources")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::trim).filter(|u| u.starts_with("http") || u.starts_with("file://")).map(str::to_string).collect())
        .unwrap_or_default()
}

/// The path of an imported list, if the source is one.
pub fn local_path(url: &str) -> Option<&str> {
    url.strip_prefix("file://")
}

pub fn dir(base: &Path) -> PathBuf {
    base.join("sources")
}

fn cache_file(base: &Path, url: &str) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    dir(base).join(format!("{h:016x}.json"))
}

/// The list as it was last saved: (data, age in seconds). None when it was never fetched.
pub fn on_disk(base: &Path, url: &str) -> Option<(Value, u64)> {
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(cache_file(base, url)).ok()?).ok()?;
    let saved = raw.get("saved").and_then(Value::as_u64).unwrap_or(0);
    Some((raw.get("data")?.clone(), now_secs().saturating_sub(saved)))
}

/// Delete a source's on-disk copy: the source is gone from the player's list, and a copy
/// left behind would be served to a re-add within the freshness window — the old games
/// would come back before the host is ever asked. A copy that was never there is not an
/// error.
pub fn forget(base: &Path, url: &str) {
    let _ = std::fs::remove_file(cache_file(base, url));
}

/// Whether a fetched list may replace the copy on disk: only when it still holds a game.
/// A source that emptied itself (or answered a shape the launcher reads as no games) must
/// not overwrite a good cache, or one bad fetch leaves the catalogue empty until the next
/// successful refresh. The fetched data is still the answer for the call that fetched it.
fn should_save_cache(url: &str, data: &Value) -> bool {
    !parse(url, data).is_empty()
}

/// A list's on-disk copy as (time, size), or None when it was never fetched: the stamp the
/// kept-apart copies are keyed by, read by anything else that must notice a refetch.
pub fn cache_stamp(base: &Path, url: &str) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(cache_file(base, url)).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

pub(crate) fn save(base: &Path, url: &str, data: &Value) -> std::io::Result<()> {
    if !should_save_cache(url, data) {
        return Ok(());
    }
    std::fs::create_dir_all(dir(base))?;
    let raw = json!({"url": url, "saved": now_secs(), "data": data});
    let bytes = serde_json::to_vec(&raw)?;
    // Written beside the cache then renamed over it: a crash or a full disk mid-write
    // leaves the old copy readable instead of a half-written file that parses as nothing.
    let dest = cache_file(base, url);
    let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, &dest)
}

/// Save a list the player pasted themselves as this source's copy on disk, and say how
/// many of its games the launcher can use. The text is taken exactly as pasted: too big
/// is refused before it is read, text that isn't JSON gets its own answer, and a list
/// with no usable game saves nothing — a bad paste must never replace a good copy, and
/// a failed one must leave no copy behind at all. Nothing here touches the player's
/// settings: marking the source and listing it are the caller's next step, once this
/// has succeeded (`mark_user_provided`, `ensure_listed`).
pub fn ingest_json(base: &Path, url: &str, text: &str) -> Result<usize, Error> {
    if text.len() > SOURCE_INGEST_MAX_BYTES {
        return Err(Error::Msg(SOURCE_INGEST_TOO_LARGE.into()));
    }
    let data: Value = serde_json::from_str(text).map_err(|_| Error::Msg(SOURCE_INGEST_NOT_JSON.into()))?;
    let games = parse(url, &data).len();
    if games == 0 {
        return Err(Error::Msg(SOURCE_NO_GAMES.into()));
    }
    save(base, url, &data)?;
    Ok(games)
}

/// The copy on disk `fetch` may answer from without asking the network, decided apart
/// from the request so it can be tested without one. A list the player pasted themselves
/// is answered from disk at any age when `force` is off: it was the player's copy, and
/// asking again on our own would only meet the browser challenge that made them paste
/// it. `force` is the player's own Refresh press, so it always asks again — and a
/// failed ask leaves the pasted copy standing (see `fetch`'s fallbacks). Any other list
/// keeps the usual rule: fresh enough answers from disk, stale asks again. No copy on
/// disk at all answers nothing either way, marker or not.
pub fn cached_answer(user_provided: bool, force: bool, on_disk: Option<&(Value, u64)>) -> Option<Value> {
    if force {
        return None;
    }
    let (data, age) = on_disk?;
    if user_provided || *age < FRESH {
        Some(data.clone())
    } else {
        None
    }
}

/// Fetch a source list (from disk when `cached_answer` allows it). An imported
/// file is read from its path, and read again on every refresh (the player may have edited it).
pub async fn fetch(http: &reqwest::Client, base: &Path, ui: &Value, url: &str, force: bool) -> Result<Value, Error> {
    if let Some(path) = local_path(url) {
        let text = std::fs::read_to_string(path).map_err(|e| Error::Msg(format!("Couldn't read {path}: {e}")))?;
        let data: Value = serde_json::from_str(&text).map_err(|e| Error::Msg(format!("That file isn't a list the launcher reads: {e}")))?;
        let _ = save(base, url, &data);
        return Ok(data);
    }
    // A pasted list (or a fresh one) answers from disk here; a pasted one whose copy is
    // gone or unreadable gets no answer and falls through to the network as usual — the
    // marker alone never turns into an error.
    if let Some(data) = cached_answer(user_provided(ui, url), force, on_disk(base, url).as_ref()) {
        return Ok(data);
    }
    let resp = match http.get(url).timeout(Duration::from_secs(30)).send().await {
        Ok(r) => r,
        Err(e) => {
            // Offline or unreachable: the copy on disk is better than no games at all,
            // whatever its age — the same fallback a non-2xx answer already gets below.
            if let Some((data, _)) = on_disk(base, url) {
                return Ok(data);
            }
            return Err(Error::Msg(format!("Couldn't reach the source: {e}")));
        }
    };
    if !resp.status().is_success() {
        // Offline: the copy on disk is better than nothing.
        if let Some((data, _)) = on_disk(base, url) {
            return Ok(data);
        }
        return Err(Error::Msg(format!("The source answered {}.", resp.status().as_u16())));
    }
    // The body is read whole before it is parsed: a 200 can still carry a browser
    // challenge page, and an HTML answer is the blocked answer, not a broken list.
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => return Err(Error::Msg(format!("The source isn't a list the launcher reads: {e}"))),
    };
    if is_html(&bytes) {
        return Err(Error::Msg(SOURCE_BLOCKED.into()));
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(|e| Error::Msg(format!("The source isn't a list the launcher reads: {e}")))?;
    let _ = save(base, url, &data);
    Ok(data)
}

/// Whether a response begins with an HTML page. Some hosts answer a successful request
/// with a browser challenge instead of the list, so the status alone cannot spot it.
fn is_html(body: &[u8]) -> bool {
    let start = body.iter().position(|byte| !byte.is_ascii_whitespace()).unwrap_or(body.len());
    let end = start.saturating_add(64).min(body.len());
    let head = String::from_utf8_lossy(&body[start..end]).to_ascii_lowercase();
    head.starts_with("<html") || head.starts_with("<!doctype html")
}

fn str_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// A Hydra `fileSize` as a byte count: "1.2 GB", "1200 MB", or a bare number of bytes.
/// Convention: binary units (KB = 1024, MB = 1024², GB = 1024³, TB = 1024⁴), matching how
/// such sizes read on screen. These are display sizes, so the parsed count is used to rank
/// copies and, for a one-link copy, to spot a truncated download — never as a checksum:
/// `None` (absent or unreadable) simply means "unknown", and nothing is refused for it.
pub fn parse_size(s: &str) -> Option<u64> {
    let text = s.trim().to_lowercase().replace(',', ".");
    if text.is_empty() {
        return None;
    }
    let (num, mult): (&str, f64) = [
        ("kib", 1024f64),
        ("mib", 1024f64.powi(2)),
        ("gib", 1024f64.powi(3)),
        ("tib", 1024f64.powi(4)),
        ("kb", 1024f64),
        ("mb", 1024f64.powi(2)),
        ("gb", 1024f64.powi(3)),
        ("tb", 1024f64.powi(4)),
        ("b", 1f64),
    ]
    .iter()
    .find_map(|(unit, m)| text.strip_suffix(unit).map(|n| (n.trim(), *m)))
    .unwrap_or((text.as_str(), 1f64));
    let value: f64 = num.trim().parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let bytes = value * mult;
    if bytes > u64::MAX as f64 {
        return None;
    }
    Some(bytes.round() as u64)
}

/// The parsed size of one download option, when the source gave a usable one. Zero reads
/// as unknown: a "0 GB" is a placeholder, not a copy that weighs nothing.
pub fn size_bytes_of(d: &Download) -> Option<u64> {
    parse_size(&d.file_size).filter(|n| *n > 0)
}

/// Whether a downloaded file's size matches the size a source lists for it. Source sizes are
/// display sizes, rounded differently by each site (decimal here, binary there, a few digits
/// kept), so exact equality would refuse healthy files: an expected size of 0 (unknown)
/// matches anything, and otherwise the download may differ by the larger of 2 MiB and 5% of
/// the expected size — enough for the rounding, still small enough to catch a truncated file.
pub fn size_matches(expected: u64, actual: u64) -> bool {
    if expected == 0 {
        return true;
    }
    let tolerance = (expected / 20).max(2 * 1024 * 1024);
    expected.abs_diff(actual) <= tolerance
}

/// One download entry, with only the links the launcher can try. None: no link.
fn download_of(d: &Value) -> Option<Download> {
    let uris: Vec<String> = d.get("uris").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).filter(|u| u.starts_with("http") || u.starts_with("magnet:")).collect();
    if uris.is_empty() {
        return None;
    }
    Some(Download {
        title: str_of(d, "title"),
        file_size: d.get("fileSize").map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_default(),
        uris,
        upload_date: str_of(d, "uploadDate"),
    })
}

/// The downloads of one game entry.
fn downloads_of(item: &Value) -> Vec<Download> {
    item.get("downloads").and_then(Value::as_array).into_iter().flatten().filter_map(download_of).collect()
}

fn game(url: &str, name: &str, downloads: Vec<Download>) -> Option<Game> {
    if name.trim().is_empty() || downloads.is_empty() {
        return None;
    }
    Some(Game { id: game_id(url, name), name: name.to_string(), source: String::new(), color: String::new(), source_url: url.to_string(), downloads })
}

/// The games of one source list. Reads Hydra's shapes: an array of games, {"games": [...]},
/// or one pack ({"name", "downloads"} where each download is a game, titled with its name -
/// what Hydra's own source files are). Entries with no name or no link are skipped.
pub fn parse(url: &str, data: &Value) -> Vec<Game> {
    let mut out = vec![];
    // A pack: one game per download, named by its title.
    if let Some(downloads) = data.get("downloads").and_then(Value::as_array) {
        for d in downloads {
            if let Some(dl) = download_of(d) {
                out.extend(game(url, &str_of(d, "title"), vec![dl]));
            }
        }
        return out;
    }
    let list = data.as_array().cloned().or_else(|| data.get("games").and_then(Value::as_array).cloned()).unwrap_or_default();
    for item in &list {
        out.extend(game(url, &str_of(item, "name"), downloads_of(item)));
    }
    out
}

/// The kinds a source can have, as the eight stable ids the window labels them (see
/// docs/DOWNLOAD-SOURCES.md): what a source's games are, so the launcher, the window and
/// the player mean the same thing by a kind. Closed set: a new kind is a product decision.
pub const SOURCE_KINDS: [&str; 8] = ["repack", "preinstalled", "scene", "drm-free", "rom", "mods", "catalog", "mixed"];

/// Whether a string is one of the eight kinds.
pub fn kind_known(kind: &str) -> bool {
    SOURCE_KINDS.contains(&kind)
}

/// The words a source list may declare a kind with, folded (see `fold_kind_word`), and
/// the kind each names. Closed vocabulary on purpose: the launcher never invents a kind a
/// list didn't declare, so anything outside these words stays unclassified.
const KIND_WORDS: [(&str, &str); 21] = [
    ("repack", "repack"),
    ("preinstall", "preinstalled"),
    ("preinstalled", "preinstalled"),
    ("scene", "scene"),
    ("drmfree", "drm-free"),
    ("nodrm", "drm-free"),
    ("rom", "rom"),
    ("roms", "rom"),
    ("emulation", "rom"),
    ("emulators", "rom"),
    ("mod", "mods"),
    ("mods", "mods"),
    ("update", "mods"),
    ("updates", "mods"),
    ("dlc", "mods"),
    ("dlcs", "mods"),
    ("catalog", "catalog"),
    ("metadata", "catalog"),
    ("info", "catalog"),
    ("infoonly", "catalog"),
    ("mixed", "mixed"),
];

/// A declared kind word folded for comparing: case, dashes, spaces and underscores away,
/// so "DRM-Free", "drm free" and "drmfree" are one word.
fn fold_kind_word(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '-' | '_' | ' ')).collect::<String>().to_lowercase()
}

/// The kind a declared word names, or none: outside the `KIND_WORDS` vocabulary nothing
/// names a kind, and an unknown word is left to the player rather than guessed at.
fn kind_word_to_kind(word: &str) -> Option<&'static str> {
    let folded = fold_kind_word(word);
    KIND_WORDS.iter().find(|(w, _)| *w == folded).map(|(_, kind)| *kind)
}

/// What one source list declares about itself, read from the list's own JSON: the
/// top-level fields a list may carry a kind in (`type`, `kind`, `category`, `format`,
/// `contentType`, the first one that declares wins), then plainly-named booleans
/// (`"repack": true`). Only explicit declarations map — the `KIND_WORDS` vocabulary,
/// case/dash/space-insensitive — and everything else is None: an unclassified source is
/// classified by the player, never guessed at. The address stays in the call shape shared
/// with `parse`, but a kind is read from the list itself, never from where it lives.
pub fn detect_kind(data: &Value, url: &str) -> Option<String> {
    let _ = url;
    let obj = data.as_object()?;
    for field in ["type", "kind", "category", "format", "contentType"] {
        let Some(kind) = obj.get(field).and_then(Value::as_str).and_then(kind_word_to_kind) else { continue };
        return Some(kind.to_string());
    }
    for (key, value) in obj {
        if value.as_bool() != Some(true) {
            continue;
        }
        if let Some(kind) = kind_word_to_kind(key) {
            return Some(kind.to_string());
        }
    }
    None
}

/// A game's name folded to its words: the same game in two sources has the same key ("The
/// Witcher 3: Wild Hunt" and "the witcher 3 wild hunt" too), and nothing else is compared
/// for finding the other copies of a download.
pub fn name_key(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

/// A short name for a source: the site it comes from, or an imported file's name.
pub fn label(url: &str) -> String {
    if let Some(path) = local_path(url) {
        let name = Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or(path);
        return name.to_string();
    }
    reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string())).unwrap_or_else(|| "source".into())
}

/// A source list read once: the catalog asks for its games at every look, and a list of a
/// hundred thousand games is not parsed again for nothing. Keyed by the file's time and size,
/// like the catalog's own cache (lib.rs, catalog_on_disk).
type Parsed = std::sync::Arc<Vec<Game>>;
static PARSED: std::sync::Mutex<Option<std::collections::HashMap<String, (SystemTime, u64, Parsed)>>> = std::sync::Mutex::new(None);

pub fn cached_games(base: &Path, url: &str) -> Parsed {
    let empty: Parsed = std::sync::Arc::new(vec![]);
    let Some((time, len)) = cache_stamp(base, url) else { return empty };
    let mut guard = PARSED.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(Default::default);
    if let Some((t, l, games)) = map.get(url) {
        if *t == time && *l == len {
            return games.clone();
        }
    }
    let Some((data, _)) = on_disk(base, url) else { return empty };
    let games: Parsed = std::sync::Arc::new(parse(url, &data));
    map.insert(url.to_string(), (time, len, games.clone()));
    games
}

/// Every game of every source the player added and kept on, from the copies on disk (fast, no
/// network).
pub fn all(base: &Path, ui: &Value) -> Vec<Game> {
    let mut out = vec![];
    for url in ordered(ui) {
        if !is_enabled(ui, &url) {
            continue;
        }
        let (name, color) = (display_name(ui, &url), display_color(ui, &url));
        for g in cached_games(base, &url).iter() {
            let mut g = g.clone();
            g.source = name.clone();
            g.color = color.clone();
            out.push(g);
        }
    }
    out
}

/// One source title taken apart once: its words, and the console it names, so looking sixty
/// thousand titles over for a recomp's names never takes a title apart again.
#[derive(Debug, Clone)]
pub struct IndexedTitle {
    pub name: crate::matching::Name,
    pub console: Option<&'static str>,
}

/// The titles of one source list, taken apart once and kept the way its games are: keyed by
/// the file's time and size, so a list fetched again is re-read and an unchanged one is not.
/// A title's place here is its game's place in `cached_games`, taken from the same fetch.
type Indexed = std::sync::Arc<Vec<IndexedTitle>>;
static INDEXED: std::sync::Mutex<Option<std::collections::HashMap<String, (SystemTime, u64, Indexed)>>> = std::sync::Mutex::new(None);

fn indexed_for(base: &Path, url: &str, games: &Parsed) -> Indexed {
    let build = || -> Indexed {
        std::sync::Arc::new(
            games
                .iter()
                .map(|g| IndexedTitle { name: crate::matching::Name::new(&g.name), console: crate::matching::title_console(&g.name) })
                .collect(),
        )
    };
    let Some((time, len)) = cache_stamp(base, url) else { return build() };
    let mut guard = INDEXED.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(Default::default);
    if let Some((t, l, titles)) = map.get(url) {
        if *t == time && *l == len && titles.len() == games.len() {
            return titles.clone();
        }
    }
    let titles = build();
    map.insert(url.to_string(), (time, len, titles.clone()));
    titles
}

/// Each game of each source the player added and kept on, borrowed, with its title taken
/// apart once (see `IndexedTitle`): suggesting source games for a recomp reads only names,
/// and reading the whole list it fetches again would take seconds.
pub fn each_indexed(base: &Path, ui: &Value, mut f: impl FnMut(&Game, &str, &IndexedTitle)) {
    for url in ordered(ui) {
        if !is_enabled(ui, &url) {
            continue;
        }
        let name = display_name(ui, &url);
        let games = cached_games(base, &url);
        let titles = indexed_for(base, &url, &games);
        for (g, t) in games.iter().zip(titles.iter()) {
            f(g, &name, t);
        }
    }
}

/// Each game of each source the player added and kept on, borrowed: a lookup that reads only
/// names doesn't clone every download of every source.
pub fn each(base: &Path, ui: &Value, mut f: impl FnMut(&Game, &str)) {
    for url in ordered(ui) {
        if !is_enabled(ui, &url) {
            continue;
        }
        let name = display_name(ui, &url);
        for g in cached_games(base, &url).iter() {
            f(g, &name);
        }
    }
}

/// One source's games as the browser lists them (even a source turned off: the player may want
/// to see what's in it before turning it back on).
pub fn games_of(base: &Path, ui: &Value, url: &str) -> Vec<Game> {
    let (name, color) = (display_name(ui, url), display_color(ui, url));
    cached_games(base, url)
        .iter()
        .map(|g| {
            let mut g = g.clone();
            g.source = name.clone();
            g.color = color.clone();
            g
        })
        .collect()
}

/// What an HTTP status says about a link: "ok" when the file is there, "dead" only
/// when the server says it is gone (404/410), and "unknown" for everything else — a
/// refusal, a rate limit, or a server error says nothing about the file itself, and
/// calling those dead sends the player away from copies that work tomorrow.
pub fn state_for_status(code: u16) -> &'static str {
    match code {
        200..=299 => "ok",
        404 | 410 => "dead",
        _ => "unknown",
    }
}

/// Whether an HTTP status is a passing trouble worth one more try: a rate limit or a
/// server error. Built on `state_for_status` so the two answers can never disagree
/// about what "dead" means — a gone file (404/410) and an answer that says nothing
/// against it in a refusing way (401/403) are never transient.
pub fn transient_status(code: u16) -> bool {
    state_for_status(code) == "unknown" && (code == 429 || (500..=599).contains(&code))
}

/// The status code an error message carries in "(error NNN)" — the shape the
/// downloaders here write (`install::answered`), so one place reads it for both
/// the link check and an install's retry.
fn error_code_in(msg: &str) -> Option<u16> {
    let rest = &msg[msg.find("(error ")? + 7..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Whether a failed download is worth exactly one more try after a short wait: the
/// server/connection side said "busy" or never answered (429/5xx, a timeout, a
/// connection that couldn't be made), never "gone" or "refused" — those say the
/// same thing on a retry, and a cancelled download is the player's own stop.
pub fn is_transient_download_error(msg: &str) -> bool {
    let low = msg.to_lowercase();
    if low.contains("cancel") {
        return false;
    }
    if let Some(code) = error_code_in(&low) {
        return transient_status(code);
    }
    ["took too long", "timed out", "timeout", "couldn't reach", "couldn't connect", "couldn't open a secure connection", "error sending request", "connection", "reset by peer"]
        .iter()
        .any(|t| low.contains(t))
}

/// Whether a failed resolution itself says the file is gone, in the words the resolvers
/// here produce for their gone answers (Gofile's not-found, Real-Debrid's code 9,
/// AllDebrid's down link, a debrid 404). Anything else — a timeout, a busy server, a
/// page that would not parse — is "unknown": the link may well work on the next try,
/// and sites only a debrid service can read say nothing against themselves at all.
fn resolution_failure_state(msg: &str) -> &'static str {
    let low = msg.to_lowercase();
    let gone = ["isn't there anymore", "doesn't have that link anymore", "link is gone", "seems down"];
    if gone.iter().any(|w| low.contains(w)) {
        "dead"
    } else {
        "unknown"
    }
}

/// What one link answers: "ok", "dead" (it says it's gone), or "unknown" (a page the launcher
/// can't read without a debrid service, or a server that doesn't say). Resolved the same
/// way an install resolves it — native reading or the configured debrid service, in
/// `resolve_order`'s order — so a link the installer could use is never shown dead here.
/// `debrid` and its host list are loaded once by the caller for every link of a game.
pub async fn check_link(http: &reqwest::Client, uri: &str, debrid: Option<&Debrid>, hosters: &[String]) -> (&'static str, String) {
    // A magnet is never started from this screen, even with a debrid service set up:
    // resolving one means handing it to the service and waiting for it to download,
    // which a per-link check (one of many, just to show a colour) must never trigger.
    if is_magnet(uri) {
        return ("unknown", "torrent link: a debrid service downloads it at install time".into());
    }
    // A .torrent file is a magnet waiting to be read, then handed to the service:
    // starting that wait from a colour check is the same never-do-it as the magnet
    // above, so it answers the same way.
    if is_torrent_url(uri) {
        return ("unknown", "torrent file: a debrid service downloads it at install time".into());
    }
    let links = match resolve_with_debrid(http, debrid, hosters, uri).await {
        Ok(d) => d,
        Err(e) => {
            let msg = e.to_string();
            return (resolution_failure_state(&msg), msg);
        }
    };
    // One link is checked: a folder's first file says whether the folder can be had at all,
    // and checking every file of a big folder would be hundreds of requests for one answer.
    let direct = match links.first() {
        Some(d) => d.as_str(),
        None => return ("unknown", "gave no file".into()),
    };
    let count = links.len();
    let why_for = |code: u16| {
        let state = state_for_status(code);
        let why = if state == "ok" {
            if count > 1 { format!("{count} files") } else { String::new() }
        } else {
            format!("error {code}")
        };
        (state, why)
    };
    let head = match http.head(direct).timeout(Duration::from_secs(15)).send().await {
        Ok(r) => r,
        Err(e) => return ("unknown", format!("couldn't connect ({e})")),
    };
    let code = head.status().as_u16();
    if !matches!(code, 403 | 405) {
        return why_for(code);
    }
    // HEAD refused: some servers refuse HEAD but answer a one-byte GET. Bounded to a
    // single byte so checking a link never downloads the file it is checking.
    match http.get(direct).header(reqwest::header::RANGE, "bytes=0-0").timeout(Duration::from_secs(15)).send().await {
        Ok(r) => why_for(r.status().as_u16()),
        Err(e) => ("unknown", format!("couldn't connect ({e})")),
    }
}

/// One source game by its id, from the copies on disk.
pub fn find(base: &Path, ui: &Value, id: &str) -> Option<Game> {
    all(base, ui).into_iter().find(|g| g.id == id)
}

/// The catalogue entry of a source game: what the game list shows. Its download options
/// stay in the source list, read again when it's installed (source_options). `ui` is the
/// player's settings: a source's kind is what the player and its list made of it, not
/// something the list's games carry.
pub fn entry(g: &Game, ui: &Value) -> Value {
    json!({
        "id": g.id,
        "name": g.name,
        "repo": "",
        "author": g.source,
        "blurb": format!("From the source {}", g.source),
        // The archive isn't looked at until it's downloaded: it's offered everywhere, and
        // Play sorts out Windows games through Proton on Linux.
        "systems": ["windows", "linux", "macos"],
        "custom": true,
        "source": g.source,
        "source_color": g.color,
        "needsDebrid": game_needs_debrid(g),
        "source_kind": source_kind(ui, &g.source_url),
    })
}

/// What a downloaded file really is, from its first bytes: a source's link rarely says, and
/// the unpacker goes by the name. Empty when it isn't an archive the launcher installs.
pub fn kind_of(path: &Path) -> &'static str {
    use std::io::Read;
    let mut head = [0u8; 8];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let h = &head[..n];
    if h.starts_with(b"PK\x03\x04") || h.starts_with(b"PK\x05\x06") {
        "zip"
    } else if h.starts_with(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) {
        "7z"
    } else if h.starts_with(b"Rar!") {
        "rar"
    } else if h.starts_with(&[0x1f, 0x8b]) {
        "tar.gz"
    } else if h.starts_with(&[0xfd, 0x37, 0x7a, 0x58, 0x5a]) {
        "tar.xz"
    } else if h.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        "tar.zst"
    } else if h.starts_with(&[0x7f, b'E', b'L', b'F']) {
        "AppImage"
    } else {
        ""
    }
}

/// Whether this link is a magnet link.
pub fn is_magnet(uri: &str) -> bool {
    uri.to_lowercase().starts_with("magnet:")
}

/// The infohash of a magnet link as 40 lowercase hex characters: the `xt=urn:btih:`
/// value, in hex (40 characters) or in base32 (32 characters, decoded here). None when
/// the link carries no hash the launcher can name, so two spellings of one torrent
/// (hex vs base32, different trackers) still get one hash.
pub fn magnet_hash(uri: &str) -> Option<String> {
    let low = uri.to_lowercase();
    let start = low.find("xt=urn:btih:")? + "xt=urn:btih:".len();
    let rest = &low[start..];
    let end = rest.find(|c: char| c == '&' || c == '#' || c.is_whitespace()).unwrap_or(rest.len());
    let hash = &rest[..end];
    if hash.len() == 40 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(hash.to_string());
    }
    if hash.len() == 32 {
        if let Some(bytes) = base32_20(hash) {
            return Some(bytes.iter().map(|b| format!("{b:02x}")).collect());
        }
    }
    None
}

/// 32 base32 characters (A-Z2-7) as the 20 bytes they stand for.
fn base32_20(hash: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(20);
    let mut acc: u64 = 0;
    let mut bits = 0u32;
    for c in hash.chars() {
        let value = match c {
            'a'..='z' => c as u64 - 'a' as u64,
            '2'..='7' => c as u64 - '2' as u64 + 26,
            _ => return None,
        };
        acc = (acc << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1u64 << bits) - 1;
        }
    }
    if out.len() == 20 { Some(out) } else { None }
}

/// Whether this link points at a `.torrent` file (its path, ignoring any query).
pub fn is_torrent_url(uri: &str) -> bool {
    let path = uri.split(['?', '#']).next().unwrap_or(uri);
    path.to_lowercase().ends_with(".torrent")
}

/// Whether this link is a torrent the launcher downloads itself: a magnet, or a
/// `.torrent` file it reads for its magnet.
fn is_torrent_link(uri: &str) -> bool {
    is_magnet(uri) || is_torrent_url(uri)
}

/// What a `.torrent` file link answers when nobody can turn it into a magnet:
/// the launcher installs files, and a torrent file is not one — a magnet alone
/// is not a direct link either, so the native reading (`resolve_all`) answers
/// with this instead of returning one. With a debrid service the file is read
/// and converted at once (see `resolve_with_debrid_cancellable`).
fn torrent_file_error() -> Error {
    Error::Msg("A .torrent file needs its magnet link or a debrid service (Settings → Download sources): with a debrid service the launcher reads the .torrent file itself; otherwise open it, copy its magnet link, and use that instead.".into())
}

/// The end (exclusive) of the bencode value starting at `pos`: just enough of the
/// format to walk a torrent file's top-level dict — integers and strings are
/// measured, lists and dicts are walked past. None on anything malformed, so a
/// bad file is refused whole instead of half-read.
fn bencode_value_end(data: &[u8], pos: usize, depth: usize) -> Option<usize> {
    if depth > 32 || pos >= data.len() {
        return None;
    }
    match data[pos] {
        b'i' => {
            let close = data[pos..].iter().position(|&b| b == b'e')? + pos;
            let inner = &data[pos + 1..close];
            let digits = if inner.first() == Some(&b'-') { &inner[1..] } else { inner };
            if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(close + 1)
        }
        b'l' | b'd' => {
            let dict = data[pos] == b'd';
            let mut p = pos + 1;
            while p < data.len() && data[p] != b'e' {
                if dict {
                    // Keys are strings: a dict whose key isn't one is malformed here,
                    // and walking it as another value would lose the key's meaning.
                    if !data[p].is_ascii_digit() {
                        return None;
                    }
                    p = bencode_value_end(data, p, depth + 1)?;
                }
                p = bencode_value_end(data, p, depth + 1)?;
            }
            if p >= data.len() {
                return None;
            }
            Some(p + 1)
        }
        b'0'..=b'9' => {
            let colon = data[pos..].iter().position(|&b| b == b':').map(|i| i + pos)?;
            let len: usize = std::str::from_utf8(&data[pos..colon]).ok()?.parse().ok()?;
            let start = colon + 1;
            if len > data.len().saturating_sub(start) {
                return None;
            }
            Some(start + len)
        }
        _ => None,
    }
}

/// The bytes a bencode string node stands for, between its `len:` prefix and its
/// end — the slice a key or a tracker address is read from.
fn bencode_string(data: &[u8], start: usize, end: usize) -> Option<&[u8]> {
    let node = &data[start..end];
    let colon = node.iter().position(|&b| b == b':')?;
    Some(&node[colon + 1..])
}

/// The raw `info` dict of a torrent file and its `announce` tracker, when it has
/// one: the infohash is taken over the dict's exact bytes as written, which is
/// why the slice is kept raw instead of re-encoded.
fn torrent_info_and_announce(data: &[u8]) -> Option<(Vec<u8>, Option<String>)> {
    if data.first() != Some(&b'd') {
        return None;
    }
    let mut p = 1;
    let mut info: Option<Vec<u8>> = None;
    let mut announce: Option<String> = None;
    while p < data.len() && data[p] != b'e' {
        if !data[p].is_ascii_digit() {
            return None;
        }
        let kend = bencode_value_end(data, p, 0)?;
        let key = std::str::from_utf8(bencode_string(data, p, kend)?).ok()?;
        let vend = bencode_value_end(data, kend, 0)?;
        match key {
            "info" => info = Some(data[kend..vend].to_vec()),
            "announce" => announce = bencode_string(data, kend, vend).and_then(|b| std::str::from_utf8(b).ok()).map(str::to_string),
            _ => {}
        }
        p = vend;
    }
    Some((info?, announce))
}

/// Percent-encode everything but the unreserved characters: a tracker address
/// inside a magnet's `tr=` may carry any of `:/?&=+` and must arrive whole.
fn magnet_param_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A `.torrent` file's bytes as the magnet link for the same torrent: the SHA-1
/// of its `info` dict exactly as written, plus its announce tracker when it has
/// one. None when the bytes aren't a torrent file the launcher can read.
pub fn torrent_to_magnet(data: &[u8]) -> Option<String> {
    use sha1::{Digest, Sha1};
    let (info, announce) = torrent_info_and_announce(data)?;
    let mut magnet = format!("magnet:?xt=urn:btih:{}", hex::encode(Sha1::digest(&info)));
    if let Some(tracker) = announce.filter(|a| !a.is_empty()) {
        magnet.push_str("&tr=");
        magnet.push_str(&magnet_param_encode(&tracker));
    }
    Some(magnet)
}

/// A `.torrent` file's bytes, bounded to 1 MiB: a torrent file is a few kilobytes of
/// metadata, and a link answering with a whole game must not be read into memory to learn
/// that.
pub(crate) async fn torrent_bytes_from_url(http: &reqwest::Client, uri: &str) -> Result<Vec<u8>, Error> {
    let mut resp = http
        .get(uri)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| Error::Msg(format!("Couldn't download the .torrent file ({e})")))?;
    if !resp.status().is_success() {
        return Err(Error::Msg(format!("Couldn't download the .torrent file ({}).", resp.status().as_u16())));
    }
    let mut data: Vec<u8> = vec![];
    while let Some(chunk) = resp.chunk().await.map_err(|e| Error::Msg(format!("Couldn't download the .torrent file ({e})")))? {
        data.extend_from_slice(&chunk);
        if data.len() > 1024 * 1024 {
            return Err(Error::Msg("That .torrent file is too large to read.".into()));
        }
    }
    Ok(data)
}

/// Download a `.torrent` file and read its magnet link out of it.
async fn torrent_magnet_from_url(http: &reqwest::Client, uri: &str) -> Result<String, Error> {
    let data = torrent_bytes_from_url(http, uri).await?;
    torrent_to_magnet(&data).ok_or_else(|| Error::Msg("Couldn't read that .torrent file: no magnet link could be found in it.".into()))
}

/// Links grouped by site, in the order they were given: one group is one copy of the game
/// (several parts of it on one site), and each group is a fallback for the others.
/// Magnets are grouped by infohash instead of by site: the same torrent linked twice
/// (different trackers, hex or base32) is one copy, and different torrents are
/// different fallbacks. A magnet with no readable hash is its own group, keyed by
/// its whole link.
pub fn groups(d: &Download) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = vec![];
    for u in &d.uris {
        let host = if is_magnet(u) {
            magnet_hash(u).map(|h| format!("torrent:{h}")).unwrap_or_else(|| u.clone())
        } else {
            reqwest::Url::parse(u).ok().and_then(|p| p.host_str().map(str::to_string)).unwrap_or_default()
        };
        match out.iter_mut().find(|(h, _)| *h == host) {
            Some((_, list)) => list.push(u.clone()),
            None => out.push((host, vec![u.clone()])),
        }
    }
    out
}

/// The groups of one option in install order, with the group the player chose (by its
/// `groups` label) first and every other group keeping its usual relative order behind it,
/// as the fallbacks. No choice, or a label no group carries, leaves the order untouched:
/// asking for a host that isn't there is never a new way to fail an install.
pub fn order_groups(mut groups: Vec<(String, Vec<String>)>, chosen: Option<&str>) -> Vec<(String, Vec<String>)> {
    let Some(chosen) = chosen else {
        return groups;
    };
    let Some(pos) = groups.iter().position(|(host, _)| host == chosen) else {
        return groups;
    };
    let group = groups.remove(pos);
    groups.insert(0, group);
    groups
}

/// The groups of one option in install order, graded first: proven (`Valid`)
/// groups, then the unproven-but-usable (`Unknown`, `Torrent`), then debrid-only
/// ones, then confirmed-dead ones last — each class keeping its usual relative
/// order — with the group the player chose moved to the front of its own accord.
/// The one exception: a chosen group that has since been confirmed dead is not
/// promoted. What the player picked when it looked alive must not jump the queue
/// ahead of groups that answer, now that the record says it is gone; it stays
/// where its class puts it, as the last fallback. No choice, or a label no group
/// carries, leaves the graded order as the answer.
pub fn order_groups_with_probes(groups: Vec<(String, Vec<String>)>, chosen: Option<&str>, debrid_active: bool, probes: &LinkProbes) -> Vec<(String, Vec<String>)> {
    let mut graded: Vec<(u8, usize, (String, Vec<String>))> = groups
        .into_iter()
        .enumerate()
        .map(|(i, g)| {
            let rank = classify_group(&g.1, debrid_active, probes).state.rank();
            (rank, i, g)
        })
        .collect();
    graded.sort_by_key(|(rank, i, _)| (*rank, *i));
    let mut out: Vec<(String, Vec<String>)> = graded.into_iter().map(|(_, _, g)| g).collect();
    let Some(chosen) = chosen else { return out };
    let Some(pos) = out.iter().position(|(host, _)| host == chosen) else { return out };
    let rank = classify_group(&out[pos].1, debrid_active, probes).state.rank();
    if rank == LinkState::Dead.rank() {
        return out;
    }
    let group = out.remove(pos);
    out.insert(0, group);
    out
}

/// The sites one download option is on: its distinct link hosts. A copy on 3 sites can
/// lose one site and still install; a copy in 10 parts on 1 site cannot.
pub fn download_sites(d: &Download) -> usize {
    let groups = groups(d);
    let mut hosts: Vec<&str> = groups.iter().map(|(h, _)| h.as_str()).filter(|h| !h.is_empty()).collect();
    hosts.sort();
    hosts.dedup();
    if hosts.is_empty() {
        groups.len()
    } else {
        hosts.len()
    }
}

/// Whether every group of this option needs a debrid service to be read at all: no link
/// is one the launcher reads itself. The known native hosts (PixelDrain, MediaFire,
/// Gofile) are never `needs_debrid`, so they always make this false — decided from the
/// links alone, never from the network.
pub fn download_needs_debrid(d: &Download) -> bool {
    !d.uris.is_empty() && d.uris.iter().all(|u| needs_debrid(u))
}

/// Whether every download option of this game needs a debrid service — the same
/// answer `source_options` gives per option (`download_needs_debrid`), lifted to
/// the game: true when each option's every link needs one, which also means no
/// link anywhere is native or direct. Decided from the links alone, no network.
pub fn game_needs_debrid(g: &Game) -> bool {
    !g.downloads.is_empty() && g.downloads.iter().all(download_needs_debrid)
}

/// The `source_options` answer for one game's downloads, unprobed: each option with its
/// title, size and sites, and each host group with whether it needs a debrid service,
/// whether it can be used now, and whether it is the recommended one. A host is
/// recommended only when its option is the recommended one and it is that option's first
/// usable group in graded order: an unavailable group is never the recommended host, and
/// an option with no usable group recommends no host at all.
pub fn options_json(downloads: &[Download], debrid_active: bool, recommended: Option<usize>) -> Value {
    options_json_with_probes(downloads, debrid_active, "", recommended, &LinkProbes::new())
}

/// `options_json` graded by the probed verdicts in `probes`: each option's hosts
/// come back sorted `Valid` first, then the selectable unproven (`Unknown`,
/// `Torrent`), then debrid-only, then confirmed-dead last — stable within a
/// class — and each host says its verdict (`state`, and for a dead one the
/// confirming `stateCode`/`stateReason`), whether it can be used now, whether
/// it is a torrent group (`torrent`: the one kind with two roads when a debrid
/// service is configured — through it, or the launcher's own torrent engine),
/// and whether it is the recommended one (the first usable host of the recommended
/// option, in this graded order: a dead host is never it). Each option also
/// carries `debridService`: the configured service's display name, or "" when
/// none is.
pub fn options_json_with_probes(downloads: &[Download], debrid_active: bool, debrid_service: &str, recommended: Option<usize>, probes: &LinkProbes) -> Value {
    Value::Array(
        downloads
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let host_groups = groups(d);
                let mut graded: Vec<(u8, usize, String, usize, GroupLink)> = host_groups
                    .iter()
                    .enumerate()
                    .map(|(j, (h, uris))| {
                        let g = classify_group(uris, debrid_active, probes);
                        (g.state.rank(), j, h.clone(), uris.len(), g)
                    })
                    .collect();
                graded.sort_by_key(|(rank, j, _, _, _)| (*rank, *j));
                let recommended_host = if Some(i) == recommended {
                    graded.iter().position(|(_, _, _, _, g)| g.available)
                } else {
                    None
                };
                json!({
                    "index": i,
                    "title": d.title,
                    "fileSize": d.file_size,
                    "uploadDate": d.upload_date,
                    "hosts": graded.iter().enumerate().map(|(j, (_, _, h, links, g))| json!({
                        "host": h,
                        "links": links,
                        "needsDebrid": g.needs_debrid,
                        "torrent": g.state == LinkState::Torrent,
                        "available": g.available,
                        "recommended": Some(j) == recommended_host,
                        "state": g.state.as_str(),
                        "stateCode": g.code,
                        "stateReason": g.reason,
                    })).collect::<Vec<_>>(),
                    "sites": download_sites(d),
                    "sizeBytes": size_bytes_of(d),
                    "needsDebrid": download_needs_debrid(d),
                    "debridService": debrid_service,
                    "recommended": Some(i) == recommended,
                })
            })
            .collect(),
    )
}

/// One site's recent record, kept to demote (never exclude) copies on sites that
/// keep failing: when its current failure streak started and last struck, when it
/// last answered well, and how many failures the streak holds. A success breaks
/// the streak (the counter and its dates go back to nothing).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostHealth {
    pub first_failure: u64,
    pub last_failure: u64,
    pub last_success: u64,
    pub failures: usize,
}

/// Every site's record, by the host its copy grouped under (`groups`' key).
pub type HealthMap = std::collections::HashMap<String, HostHealth>;

/// How long a failure streak still counts against a site.
const HEALTH_SICK_WINDOW: u64 = 7 * 24 * 60 * 60;

/// Whether one site's record reads sick at `now`: at least two failures, the last
/// of them inside the window and after the last success. Pure, so ranking tests
/// can hand it any dates. No record at all is healthy — the absence of a health
/// file must behave exactly as ranking always has.
pub fn host_is_sick(h: Option<&HostHealth>, now: u64) -> bool {
    let Some(h) = h else { return false };
    h.failures >= 2 && h.last_failure > 0 && h.last_failure > h.last_success && now.saturating_sub(h.last_failure) < HEALTH_SICK_WINDOW
}

/// Note one confirmed success of a site: its last success is now, and its failure
/// streak is over.
pub fn record_health_success(health: &mut HealthMap, host: &str, now: u64) {
    if host.is_empty() {
        return;
    }
    let h = health.entry(host.to_string()).or_default();
    h.last_success = now;
    h.first_failure = 0;
    h.last_failure = 0;
    h.failures = 0;
}

/// Note one confirmed failure of a site (a link the server itself said is gone, or
/// a group whose download was tried and failed): the streak grows, starting now
/// when it was broken.
pub fn record_health_failure(health: &mut HealthMap, host: &str, now: u64) {
    if host.is_empty() {
        return;
    }
    let h = health.entry(host.to_string()).or_default();
    if h.failures == 0 {
        h.first_failure = now;
    }
    h.last_failure = now;
    h.failures += 1;
}

fn health_file(base: &Path) -> PathBuf {
    dir(base).join("health.json")
}

/// Every site's record as last saved. The file is a cache of answers, not data
/// anybody owns: absent or unreadable reads as no record (healthy everywhere),
/// and a single malformed entry is skipped instead of losing the rest.
pub fn load_health(base: &Path) -> HealthMap {
    let mut out: HealthMap = Default::default();
    let Ok(raw) = serde_json::from_str::<Value>(&std::fs::read_to_string(health_file(base)).unwrap_or_default()) else {
        return out;
    };
    let Some(map) = raw.as_object() else { return out };
    for (host, h) in map {
        let Some(h) = h.as_object() else { continue };
        let num = |k: &str| h.get(k).and_then(Value::as_u64).unwrap_or(0);
        out.insert(
            host.clone(),
            HostHealth {
                first_failure: num("first_failure"),
                last_failure: num("last_failure"),
                last_success: num("last_success"),
                failures: num("failures") as usize,
            },
        );
    }
    out
}

/// Save every site's record, in the same owner-only way as the debrid credentials
/// beside it. The file stays small (one line per site that ever answered), so it
/// is rewritten whole; a failed save loses nothing but the record.
pub fn save_health(base: &Path, health: &HealthMap) -> std::io::Result<()> {
    std::fs::create_dir_all(dir(base))?;
    let mut hosts: Vec<&String> = health.keys().collect();
    hosts.sort();
    let mut map = serde_json::Map::new();
    for host in hosts {
        let h = &health[host];
        map.insert(
            host.clone(),
            json!({
                "first_failure": h.first_failure,
                "last_failure": h.last_failure,
                "last_success": h.last_success,
                "failures": h.failures,
            }),
        );
    }
    let bytes = serde_json::to_vec(&Value::Object(map)).map_err(std::io::Error::other)?;
    crate::secret::write_private(&health_file(base), &bytes)
}

/// One link's last probe verdict, kept beside the per-host health record above:
/// what answered, the status that said it (when it was a status), and when. The
/// map is keyed by the exact link — a dead verdict condemns that link only, never
/// its host: another copy on the same site keeps answering for itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkProbe {
    pub state: LinkState,
    pub code: u16,
    pub reason: String,
    pub at: u64,
}

/// Every probed link's verdict, by its exact URL.
pub type LinkProbes = std::collections::HashMap<String, LinkProbe>;

/// How long a verdict is trusted before the link is probed again. A dead link's
/// 24 h is the long one: it is not re-probed at every chooser opening, but a site
/// that revives a file is not condemned forever either. A later success (a probe
/// or a finished download) replaces the verdict at once, window or not.
const PROBE_VALID_SECS: u64 = 15 * 60;
const PROBE_UNKNOWN_SECS: u64 = 5 * 60;
const PROBE_DEAD_SECS: u64 = 24 * 60 * 60;
/// Nothing older than this stays in the file: the cache is answers, not history.
const PROBE_KEEP_SECS: u64 = 30 * 24 * 60 * 60;
/// One probe's allowance — a HEAD (and, when refused, its one-byte Range GET)
/// against this, and a resolution against the longer bound in `probe_link`.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_RESOLVE_TIMEOUT: Duration = Duration::from_secs(8);
/// Probes run a few at a time, never a burst: opening the chooser must not be
/// what gets the player rate-limited by the very hosts it is checking.
const PROBE_CONCURRENCY: usize = 4;

fn probe_fresh(p: &LinkProbe, now: u64) -> bool {
    let window = match p.state {
        LinkState::Valid => PROBE_VALID_SECS,
        LinkState::Dead => PROBE_DEAD_SECS,
        LinkState::NeedsDebrid | LinkState::Torrent => u64::MAX,
        LinkState::Unknown => PROBE_UNKNOWN_SECS,
    };
    now.saturating_sub(p.at) < window
}

/// Whether this link needs a (fresh) probe before its options are built: never
/// for a magnet or `.torrent` file (nothing to probe), never for a debrid-only
/// site with no service (nothing allowed to ask), and not while a cached verdict
/// is still inside its window — a known-dead link in particular is not re-probed
/// at every opening.
pub fn link_probe_needs(uri: &str, debrid_active: bool, probes: &LinkProbes, now: u64) -> bool {
    if is_torrent_link(uri) {
        return false;
    }
    if needs_debrid(uri) && !debrid_active {
        return false;
    }
    match probes.get(uri) {
        Some(p) => !probe_fresh(p, now),
        None => true,
    }
}

/// Note one probe verdict for a link. The rules that keep silence from condemning
/// anything: an `Unknown` never overwrites a still-fresh `Dead` (a 403 from the
/// same host right after its 404 says nothing new), and a magnet or `.torrent`
/// file is never recorded (its verdict is `Torrent` by kind, not by probe).
/// Anything conclusive — a fresh `Valid`, a confirmed `Dead` — replaces what was
/// kept, so a later success always clears an earlier dead marking.
pub fn record_link_probe(probes: &mut LinkProbes, uri: &str, probe: LinkProbe) {
    if is_torrent_link(uri) {
        return;
    }
    if probe.state == LinkState::Unknown {
        if let Some(old) = probes.get(uri) {
            if old.state == LinkState::Dead && probe_fresh(old, probe.at) {
                return;
            }
        }
    }
    probes.insert(uri.to_string(), probe);
}

/// Note a link that downloaded (or resolved and answered) well: its verdict is
/// `Valid` now, whatever it said before — this is what clears a dead marking a
/// successful install or probe earned back.
pub fn record_link_success(probes: &mut LinkProbes, uri: &str, now: u64) {
    record_link_probe(probes, uri, LinkProbe { state: LinkState::Valid, code: 0, reason: String::new(), at: now });
}

/// Note what one finished check of a link said, in `check_link`'s words ("ok",
/// "dead", or "unknown", with its "error NNN" reason when it carries one). An
/// "unknown" outcome is recorded as `Unknown` — never as dead, however often it
/// repeats.
pub fn record_check_outcome(probes: &mut LinkProbes, uri: &str, state: &str, why: &str, now: u64) {
    let probe = LinkProbe {
        state: match state {
            "ok" => LinkState::Valid,
            "dead" => LinkState::Dead,
            _ => LinkState::Unknown,
        },
        // `check_link`'s reason is a bare "error NNN"; an install error carries
        // the same code as "(error NNN)" — read both shapes, the one place.
        code: error_code_in(why).or_else(|| why.trim().strip_prefix("error ").and_then(|r| r.trim().parse().ok())).unwrap_or(0),
        reason: why.to_string(),
        at: now,
    };
    record_link_probe(probes, uri, probe);
}

/// What a failed install attempt says about its link, as a verdict: `Dead` only
/// when the failure itself says the file is gone — a 404/410 in "(error NNN)", or
/// a resolver's explicit gone answer (`resolution_failure_state`). A busy,
/// refusing, or silent server answers `Unknown` here and is recorded as such:
/// one failed download of a transient kind must never condemn a link.
pub fn error_link_outcome(msg: &str) -> Option<(LinkState, u16)> {
    if let Some(code) = error_code_in(msg) {
        return Some((link_state_for_status(code), code));
    }
    if resolution_failure_state(msg) == "dead" {
        return Some((LinkState::Dead, 0));
    }
    None
}

fn link_health_file(base: &Path) -> PathBuf {
    dir(base).join("link-health.json")
}

fn link_state_from_name(name: &str) -> Option<LinkState> {
    match name {
        "valid" => Some(LinkState::Valid),
        "dead" => Some(LinkState::Dead),
        "unknown" => Some(LinkState::Unknown),
        "needs_debrid" => Some(LinkState::NeedsDebrid),
        "torrent" => Some(LinkState::Torrent),
        _ => None,
    }
}

/// Every probed link's verdict as last saved. Like `load_health`, the file is a
/// cache of answers: absent, unreadable, or partly malformed reads as what it
/// can, and entries past the keep window are dropped instead of trusted forever.
pub fn load_link_probes(base: &Path) -> LinkProbes {
    let mut out: LinkProbes = Default::default();
    let Ok(raw) = serde_json::from_str::<Value>(&std::fs::read_to_string(link_health_file(base)).unwrap_or_default()) else {
        return out;
    };
    let Some(map) = raw.as_object() else { return out };
    let now = now_secs();
    for (uri, p) in map {
        let Some(p) = p.as_object() else { continue };
        let Some(state) = p.get("state").and_then(Value::as_str).and_then(link_state_from_name) else { continue };
        let at = p.get("at").and_then(Value::as_u64).unwrap_or(0);
        if now.saturating_sub(at) >= PROBE_KEEP_SECS {
            continue;
        }
        out.insert(
            uri.clone(),
            LinkProbe { state, code: p.get("code").and_then(Value::as_u64).unwrap_or(0) as u16, reason: p.get("reason").and_then(Value::as_str).unwrap_or("").to_string(), at },
        );
    }
    out
}

/// Save every link's verdict, owner-only like the health record beside it. Aged
/// entries are pruned on the way out, so the cache of a long-lived install does
/// not grow without bound; a failed save loses nothing but the record.
pub fn save_link_probes(base: &Path, probes: &LinkProbes) -> std::io::Result<()> {
    std::fs::create_dir_all(dir(base))?;
    let now = now_secs();
    let mut uris: Vec<&String> = probes.keys().collect();
    uris.sort();
    let mut map = serde_json::Map::new();
    for uri in uris {
        let p = &probes[uri];
        if now.saturating_sub(p.at) >= PROBE_KEEP_SECS {
            continue;
        }
        map.insert(uri.clone(), json!({"state": p.state.as_str(), "code": p.code, "reason": p.reason, "at": p.at}));
    }
    let bytes = serde_json::to_vec(&Value::Object(map)).map_err(std::io::Error::other)?;
    crate::secret::write_private(&link_health_file(base), &bytes)
}

/// What one header-only request to a URL answers, as a verdict: a HEAD, and only
/// when the server refuses HEAD (403/405) its one-byte ranged GET — the same
/// bounded exchange `check_link` makes, so a probe never downloads the file it
/// is checking. No answer at all (timeout, DNS, refused connection) is
/// `Unknown`, with no code: silence condemns nothing.
async fn probe_status(http: &reqwest::Client, url: &str, now: u64) -> LinkProbe {
    let unknown = |reason: String| LinkProbe { state: LinkState::Unknown, code: 0, reason, at: now };
    let head = match http.head(url).timeout(PROBE_TIMEOUT).send().await {
        Ok(r) => r,
        Err(e) => return unknown(format!("couldn't connect ({e})")),
    };
    let code = head.status().as_u16();
    if !matches!(code, 403 | 405) {
        let state = link_state_for_status(code);
        let reason = if state == LinkState::Valid { String::new() } else { format!("error {code}") };
        return LinkProbe { state, code, reason, at: now };
    }
    match http.get(url).header(reqwest::header::RANGE, "bytes=0-0").timeout(PROBE_TIMEOUT).send().await {
        Ok(r) => {
            let code = r.status().as_u16();
            let state = link_state_for_status(code);
            let reason = if state == LinkState::Valid { String::new() } else { format!("error {code}") };
            LinkProbe { state, code, reason, at: now }
        }
        Err(e) => unknown(format!("couldn't connect ({e})")),
    }
}

/// Probe one link without downloading it, the way an install would judge it:
/// a native host (PixelDrain, MediaFire, Gofile) is resolved through its own
/// API/page and that answer — plus a header check of the direct link it gives —
/// is the verdict; a debrid-only link with a service configured is resolved
/// through the service (an unlock, not a download) and header-checked the same
/// way; any other link is header-checked as it is. Resolution runs under its
/// own bound, because a resolver may make several requests of its own. A
/// resolution that fails answers `Dead` only when it says the file is gone
/// (`resolution_failure_state`); everything else is `Unknown`.
async fn probe_link(http: &reqwest::Client, uri: &str, debrid: Option<&Debrid>, hosters: &[String], now: u64) -> LinkProbe {
    // A plain direct link needs no resolution at all (resolving one returns it
    // as-is): the header request is the whole probe. `is_native_host` here is
    // the mobile resolvers' own substring reading, kept as it is — the probe
    // must judge the link the way the installer would resolve it.
    if !is_torrent_link(uri) && !is_native_host(uri) && !needs_debrid(uri) {
        return probe_status(http, uri, now).await;
    }
    let resolved = tokio::time::timeout(PROBE_RESOLVE_TIMEOUT, resolve_with_debrid(http, debrid, hosters, uri)).await;
    let links = match resolved {
        Ok(Ok(links)) => links,
        Ok(Err(e)) => {
            let msg = e.to_string();
            let state = match resolution_failure_state(&msg) {
                "dead" => LinkState::Dead,
                _ => LinkState::Unknown,
            };
            return LinkProbe { state, code: error_code_in(&msg).unwrap_or(0), reason: msg, at: now };
        }
        Err(_) => return LinkProbe { state: LinkState::Unknown, code: 0, reason: "timed out".into(), at: now },
    };
    match links.first() {
        // One link is probed: a folder's first file says whether the folder can
        // be had at all, as in `check_link`.
        Some(direct) => probe_status(http, direct, now).await,
        None => LinkProbe { state: LinkState::Unknown, code: 0, reason: "gave no file".into(), at: now },
    }
}

/// Probe every link of `uris` that needs it, a few at a time, and fold the
/// verdicts into `probes`. Links with a still-fresh verdict — a known-dead one
/// above all — are not asked again, and magnets and debrid-only links with no
/// service are never asked at all: the caller decides the rest from the cache.
pub async fn probe_links(http: &reqwest::Client, uris: &[String], debrid: Option<&Debrid>, hosters: &[String], probes: &mut LinkProbes) {
    let now = now_secs();
    let debrid_active = debrid.is_some();
    let mut todo: Vec<String> = vec![];
    for u in uris {
        if link_probe_needs(u, debrid_active, probes, now) && !todo.contains(u) {
            todo.push(u.clone());
        }
    }
    for chunk in todo.chunks(PROBE_CONCURRENCY) {
        let answers = futures_util::future::join_all(chunk.iter().map(|u| probe_link(http, u, debrid, hosters, now))).await;
        for (u, probe) in chunk.iter().zip(answers) {
            record_link_probe(probes, u, probe);
        }
    }
}

/// Whether every site of one download option is sick: a copy with one healthy
/// site left can still be had there, so only a copy with nowhere healthy to go
/// is demoted.
fn download_all_sick(d: &Download, health: &HealthMap, now: u64) -> bool {
    let groups = groups(d);
    !groups.is_empty() && groups.iter().all(|(h, _)| host_is_sick(health.get(h), now))
}

/// How usable one option is before sites or size are weighed: 0 has a group the launcher
/// reads without a debrid key, 1 is downloadable without that key being the thing that
/// makes it possible — a configured service takes it (the same "takes" test the installer
/// uses), or the launcher downloads it itself as a torrent — 2 is debrid-only with no
/// service to unlock it.
fn download_tier(d: &Download, debrid_active: bool, hosters: &[String]) -> u8 {
    let groups = groups(d);
    // Readable alone is exactly "not needs_debrid" and not a torrent: neither a magnet or
    // `.torrent` file (the launcher's own torrent download reads those) nor a site only a
    // debrid service reads. Spelled from the link helpers here so this ranking and
    // needs_debrid cannot drift apart on what those words mean.
    let readable = groups.iter().any(|(_, uris)| uris.iter().any(|u| !is_torrent_link(u) && !debrid_only_host(u)));
    if readable {
        return 0;
    }
    // A torrent is tier 1 with or without a service: the native torrent download needs no
    // key, the same level as a copy a configured service can unlock.
    if d.uris.iter().any(|u| is_torrent_link(u)) {
        return 1;
    }
    let takes = |u: &str| hosters.is_empty() || hoster_in(hosters, u) || debrid_only_host(u);
    if debrid_active && d.uris.iter().any(|u| takes(u)) {
        1
    } else {
        2
    }
}

/// The order to try one game's download options in, best first, as indices into
/// `downloads`. The core ranks; the window shows this order (and the first entry is the
/// recommended one). Criteria, in order: usable without a key (or unlockable by the
/// configured service) before debrid-only with no key; a copy with a healthy site
/// before one whose every site is sick (`health`, when given — demoted inside its
/// class only, never out of the list); more distinct sites first; a known size
/// before an unknown one; a newer upload date as a minor tiebreak; the source's
/// own order last, so equal copies keep the order they arrived in.
pub fn rank_downloads_with_health(downloads: &[Download], debrid_active: bool, hosters: &[String], health: Option<&HealthMap>) -> Vec<usize> {
    let now = now_secs();
    let mut order: Vec<usize> = (0..downloads.len()).collect();
    order.sort_by(|&a, &b| {
        let (x, y) = (&downloads[a], &downloads[b]);
        let tier = download_tier(x, debrid_active, hosters).cmp(&download_tier(y, debrid_active, hosters));
        if tier != std::cmp::Ordering::Equal {
            return tier;
        }
        let sick = |d: &Download| health.is_some_and(|h| download_all_sick(d, h, now));
        let healthy = sick(x).cmp(&sick(y));
        if healthy != std::cmp::Ordering::Equal {
            return healthy;
        }
        let sites = download_sites(y).cmp(&download_sites(x));
        if sites != std::cmp::Ordering::Equal {
            return sites;
        }
        let known = size_bytes_of(y).is_some().cmp(&size_bytes_of(x).is_some());
        if known != std::cmp::Ordering::Equal {
            return known;
        }
        let date = y.upload_date.cmp(&x.upload_date);
        if date != std::cmp::Ordering::Equal {
            return date;
        }
        a.cmp(&b)
    });
    order
}

/// A debrid service the player signed up to (optional): it turns a page link into a fast
/// direct one, for the sites the launcher can't read itself (1fichier, Mega, torrents).
#[derive(Debug, Clone)]
pub struct Debrid {
    pub service: String,
    pub key: String,
    /// Real-Debrid's refresh token from the device sign-in, when it gave one. Files
    /// saved before it was kept read as empty here, like a missing field's default.
    pub refresh_token: String,
    /// The app's client id and secret the sign-in carried (the id the player gave
    /// at the device start, the secret when the token answer carried one): with
    /// the refresh token, all three are what a renewal grant needs. Empty on
    /// files saved before they were kept, and on a pasted API key.
    pub client_id: String,
    pub client_secret: String,
    /// The data folder these credentials were read from, so a token renewed deep
    /// inside `unlock` can be saved back by the same path that saved it first.
    /// None for a service built by hand (tests).
    pub dir: Option<PathBuf>,
}

fn debrid_file(base: &Path) -> PathBuf {
    dir(base).join("debrid.json")
}

/// What the player saved: (service, key). Kept in the app's data folder, not in the settings
/// file, and readable by its owner only.
pub fn debrid(base: &Path) -> Option<Debrid> {
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(debrid_file(base)).ok()?).ok()?;
    let service = raw.get("service").and_then(Value::as_str).unwrap_or("").to_string();
    let kept = raw.get("key").and_then(Value::as_str).unwrap_or("").to_string();
    // Windows keeps the key in its Credential Manager (the "debrid" slot, its own from the
    // sign-in token's); elsewhere it's the private file's own text.
    let key = crate::secret::open_in("debrid", &kept).unwrap_or(kept);
    if service.is_empty() || key.is_empty() {
        return None;
    }
    // Kept in the same owner-only file, not sealed apart.
    let refresh_token = raw.get("refresh_token").and_then(Value::as_str).unwrap_or("").to_string();
    let client_id = raw.get("client_id").and_then(Value::as_str).unwrap_or("").to_string();
    let client_secret = raw.get("client_secret").and_then(Value::as_str).unwrap_or("").to_string();
    Some(Debrid { service, key, refresh_token, client_id, client_secret, dir: Some(base.to_path_buf()) })
}

pub fn set_debrid(base: &Path, service: &str, key: &str) -> std::io::Result<()> {
    set_debrid_with_refresh(base, service, key, "")
}

/// Save the service, its key, and the refresh token the sign-in gave ("" when it gave
/// none), with no client credentials kept.
pub fn set_debrid_with_refresh(base: &Path, service: &str, key: &str, refresh_token: &str) -> std::io::Result<()> {
    set_debrid_full(base, service, key, refresh_token, "", "")
}

/// Save the service, its key, the refresh token the sign-in gave ("" when it gave
/// none), and the client id/secret a renewal will need ("" when the sign-in
/// carried none). Clearing it (no service or no key) also forgets the sealed
/// secret itself, so removing the file is not the only thing standing between
/// the key and whoever reads the credential store next.
pub fn set_debrid_full(base: &Path, service: &str, key: &str, refresh_token: &str, client_id: &str, client_secret: &str) -> std::io::Result<()> {
    if service.is_empty() || key.is_empty() {
        crate::secret::forget_in("debrid");
        let _ = std::fs::remove_file(debrid_file(base));
        return Ok(());
    }
    std::fs::create_dir_all(dir(base))?;
    // The key goes where the project keeps its other secrets: the OS credential store when
    // there is one, else a file only its owner can read. It's never in the settings file.
    let kept = crate::secret::seal_in("debrid", key).unwrap_or_else(|| key.to_string());
    let bytes = serde_json::to_vec(&json!({"service": service, "key": kept, "refresh_token": refresh_token, "client_id": client_id, "client_secret": client_secret})).map_err(std::io::Error::other)?;
    crate::secret::write_private(&debrid_file(base), &bytes)
}

/// The name a service is called on screen.
pub fn debrid_name(service: &str) -> &'static str {
    match service {
        "realdebrid" => "Real-Debrid",
        "alldebrid" => "AllDebrid",
        _ => "The debrid service",
    }
}

/// What a service's answer means, in the player's words. Never the key, never the request.
pub fn debrid_reason(service: &str, code: u16, status: &str, message: &str) -> String {
    let name = debrid_name(service);
    match code {
        401 => format!("{name} refused the API key. Check it in Settings → Download sources."),
        403 => format!("{name} won't do this with this account{}", if message.is_empty() { ".".into() } else { format!(" ({message}).") }),
        404 => format!("{name} doesn't have that link anymore."),
        429 => format!("{name} is limiting requests right now. Try again in a few minutes."),
        503 => format!("{name} is busy or under maintenance. Try again later."),
        _ if !message.is_empty() => format!("{name}: {message}"),
        _ if !status.is_empty() => format!("{name}: {status}"),
        _ => format!("{name} gave no link."),
    }
}

/// A message with every trace of an API key taken out: AllDebrid puts its key in the
/// request URL's query (`apikey=…`), and a transport error repeats that URL, so showing
/// the error raw would hand the player's key to the screen (and to bug reports). The key
/// itself is replaced wherever it appears, then any remaining `apikey=` value is cut.
pub fn redact_apikey(text: &str, key: &str) -> String {
    let text = if key.is_empty() { text.to_string() } else { text.replace(key, "…") };
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    loop {
        match rest.find("apikey=") {
            Some(i) => {
                out.push_str(&rest[..i + 7]);
                out.push('…');
                rest = &rest[i + 7..];
                match rest.find(|c: char| c == '&' || c.is_whitespace() || "\"'<)]".contains(c)) {
                    Some(end) => rest = &rest[end..],
                    None => break,
                }
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }
    out
}

/// What Real-Debrid's error answer means, in the player's words.
fn rd_error(v: &Value) -> Error {
    let code = v.get("error_code").and_then(Value::as_i64).unwrap_or(0);
    let why = match code {
        7 => "that site isn't supported by Real-Debrid".to_string(),
        9 => "the file isn't there anymore".to_string(),
        11 => "you already downloaded that file too many times".to_string(),
        23 => "the traffic of your account is used up".to_string(),
        34 => "the site is down right now".to_string(),
        _ => v.get("error").and_then(Value::as_str).unwrap_or("no link given").to_string(),
    };
    Error::Msg(format!("Real-Debrid: {why}."))
}

/// Real-Debrid's answer to a link: its direct URL, or what its error code means.
pub fn rd_link(v: &Value) -> Result<String, Error> {
    if let Some(link) = v.get("download").and_then(Value::as_str) {
        return Ok(link.to_string());
    }
    Err(rd_error(v))
}

/// What AllDebrid's error answer means, in the player's words.
fn ad_error(v: &Value) -> Error {
    let message = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("no link given");
    let code = v.pointer("/error/code").and_then(Value::as_str).unwrap_or("");
    Error::Msg(format!("AllDebrid: {message}{}.", if code.is_empty() { String::new() } else { format!(" ({code})") }))
}

/// AllDebrid's answer to a link: its direct URL, or what its error says.
pub fn ad_link(v: &Value) -> Result<String, Error> {
    if let Some(link) = v.pointer("/data/link").and_then(Value::as_str) {
        return Ok(link.to_string());
    }
    Err(ad_error(v))
}

/// The sites a service takes, from the service itself (never a list of ours that goes stale).
/// Real-Debrid: a plain list of domains. AllDebrid: its hosts, as an object or a list.
pub fn hosters_of(service: &str, v: &Value) -> Vec<String> {
    let mut out = vec![];
    match service {
        "realdebrid" => {
            for d in v.as_array().into_iter().flatten() {
                if let Some(s) = d.as_str() {
                    out.push(s.trim_start_matches("www.").to_lowercase());
                }
            }
        }
        _ => {
            let hosts = v.pointer("/data/hosts").cloned().unwrap_or(Value::Null);
            if let Some(obj) = hosts.as_object() {
                for (name, h) in obj {
                    out.push(name.to_lowercase());
                    for d in h.get("domains").and_then(Value::as_array).into_iter().flatten() {
                        if let Some(s) = d.as_str() {
                            out.push(s.trim_start_matches("www.").to_lowercase());
                        }
                    }
                }
            }
            for h in hosts.as_array().into_iter().flatten() {
                if let Some(s) = h.get("domain").or_else(|| h.get("name")).and_then(Value::as_str) {
                    out.push(s.trim_start_matches("www.").to_lowercase());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Whether a service takes this link's site (by its hosters list).
pub fn hoster_in(hosters: &[String], uri: &str) -> bool {
    let host = reqwest::Url::parse(uri).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_lowercase())).unwrap_or_default();
    if host.is_empty() {
        return false;
    }
    hosters.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")) || h.ends_with(&format!(".{host}")))
}

/// Real-Debrid's OAuth2 device flow, step one: the code the player enters on its site.
pub fn rd_device_code(v: &Value) -> Result<(String, String, String, u64), Error> {
    let device = v.get("device_code").and_then(Value::as_str).unwrap_or("");
    let user = v.get("user_code").and_then(Value::as_str).unwrap_or("");
    let url = v.get("verification_url").or_else(|| v.get("direct_verification_url")).and_then(Value::as_str).unwrap_or("https://real-debrid.com/device");
    let interval = v.get("interval").and_then(Value::as_u64).unwrap_or(5);
    if device.is_empty() || user.is_empty() {
        let msg = v.get("error").and_then(Value::as_str).unwrap_or("no code given");
        return Err(Error::Msg(format!("Real-Debrid: {msg}.")));
    }
    Ok((device.to_string(), user.to_string(), url.to_string(), interval))
}

/// Step two: the token once the player allowed it. None while it's still waiting.
pub fn rd_token(v: &Value) -> Result<Option<(String, String)>, Error> {
    if let Some(tok) = v.get("access_token").and_then(Value::as_str) {
        let refresh = v.get("refresh_token").and_then(Value::as_str).unwrap_or("");
        return Ok(Some((tok.to_string(), refresh.to_string())));
    }
    match v.get("error").and_then(Value::as_str).unwrap_or("") {
        "authorization_pending" | "slow_down" => Ok(None),
        "access_denied" => Err(Error::Msg("Real-Debrid: the sign-in was refused.".into())),
        "expired_token" => Err(Error::Msg("Real-Debrid: the sign-in code expired. Start again.".into())),
        other => Err(Error::Msg(format!("Real-Debrid: {other}."))),
    }
}

/// The client credentials a token answer also carries, when it carries any ("", "" when
/// it doesn't). The device flow's answers are the only place the launcher ever sees the
/// secret; the sign-in keeps what it carried beside the refresh token (see
/// `set_debrid_full`), which is what `can_refresh` and a renewal in `unlock` use.
pub fn rd_client_credentials(v: &Value) -> (String, String) {
    let id = v.get("client_id").and_then(Value::as_str).unwrap_or("");
    let secret = v.get("client_secret").and_then(Value::as_str).unwrap_or("");
    (id.to_string(), secret.to_string())
}

/// Whether a stored refresh token could be renewed at all: the refresh token alone is
/// not enough, the grant also needs the app's client id and secret. Without all three
/// the token is only kept (and reported as kept), never presented anywhere.
pub fn can_refresh(refresh_token: &str, client_id: &str, client_secret: &str) -> bool {
    !refresh_token.is_empty() && !client_id.is_empty() && !client_secret.is_empty()
}

/// A renewal's answer as the new pair to keep: the access token it gave, and the
/// refresh token it carried — or the old one, when it carried none (a service is
/// free not to rotate it, and losing the only refresh token over that would
/// strand the sign-in). Read through `rd_token`, so both answers mean the same.
pub fn rd_refreshed_token(v: &Value, old_refresh: &str) -> Result<(String, String), Error> {
    match rd_token(v)? {
        Some((access, refresh)) => Ok((access, if refresh.is_empty() { old_refresh.to_string() } else { refresh })),
        None => Err(Error::Msg("Real-Debrid: no new token given.".into())),
    }
}

/// The sites a service takes right now, from the service itself. An empty list when it can't
/// say (the caller then tries it for any link): never a list of ours that goes stale.
pub async fn hosters(http: &reqwest::Client, d: &Debrid) -> Result<Vec<String>, Error> {
    let (url, auth) = match d.service.as_str() {
        "realdebrid" => ("https://api.real-debrid.com/rest/1.0/hosts/domains".to_string(), Some(d.key.as_str())),
        "alldebrid" => (format!("https://api.alldebrid.com/v4/hosts?agent=recompdeck&apikey={}", d.key), None),
        other => return Err(Error::Msg(format!("{other} isn't a debrid service the launcher knows."))),
    };
    let mut req = http.get(url).timeout(Duration::from_secs(20));
    if let Some(k) = auth {
        req = req.bearer_auth(k);
    }
    let resp = req.send().await.map_err(|e| Error::Msg(debrid_reason(&d.service, 0, "", &redact_apikey(&format!("couldn't connect ({e})"), &d.key))))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        let msg = v.get("error").or_else(|| v.pointer("/error/message")).and_then(Value::as_str).unwrap_or("");
        return Err(Error::Msg(debrid_reason(&d.service, code, "", msg)));
    }
    Ok(hosters_of(&d.service, &v))
}

/// One Real-Debrid unrestrict call with `key`: the direct link, or the HTTP code
/// with the error said in the player's words — the code travels with it because
/// a 401 is the one answer a renewal may fix, and the caller decides that once.
async fn rd_unrestrict(http: &reqwest::Client, service: &str, key: &str, uri: &str) -> Result<String, (u16, Error)> {
    let resp = http
        .post("https://api.real-debrid.com/rest/1.0/unrestrict/link")
        .bearer_auth(key)
        .form(&[("link", uri)])
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| (0, Error::Msg(debrid_reason(service, 0, "", &redact_apikey(&format!("couldn't connect ({e})"), key)))))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        let msg = v.get("error").and_then(Value::as_str).unwrap_or("");
        return Err((code, Error::Msg(debrid_reason(service, code, "", msg))));
    }
    rd_link(&v).map_err(|e| (code, e))
}

/// Renew Real-Debrid's access token once, with the stored refresh token and
/// client credentials: the new pair to keep (see `rd_refreshed_token`).
async fn rd_renew(http: &reqwest::Client, d: &Debrid) -> Result<(String, String), Error> {
    let resp = http
        .post("https://api.real-debrid.com/oauth/v2/token")
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", d.refresh_token.as_str()),
            ("client_id", d.client_id.as_str()),
            ("client_secret", d.client_secret.as_str()),
        ])
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| Error::Msg(debrid_reason(&d.service, 0, "", &redact_apikey(&format!("couldn't connect ({e})"), &d.key))))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        let msg = v.get("error").and_then(Value::as_str).unwrap_or("");
        return Err(Error::Msg(debrid_reason(&d.service, code, "", msg)));
    }
    rd_refreshed_token(&v, &d.refresh_token)
}

/// The direct link a debrid service gives for one, or why it didn't.
pub async fn unlock(http: &reqwest::Client, d: &Debrid, uri: &str) -> Result<String, Error> {
    match d.service.as_str() {
        "realdebrid" => {
            match rd_unrestrict(http, &d.service, &d.key, uri).await {
                Ok(link) => Ok(link),
                Err((code, e)) => {
                    // A refused key may only be an expired access token: when the
                    // sign-in kept everything a renewal needs, try exactly one
                    // (never a loop — a second refusal is the player's key to fix
                    // in Settings, as the error already says), save the new pair
                    // where the old one came from, and play the call once more.
                    // Without all three pieces — or when the renewal itself fails
                    // — the refusal stands as it always answered.
                    if code == 401 && can_refresh(&d.refresh_token, &d.client_id, &d.client_secret) {
                        if let Ok((new_key, new_refresh)) = rd_renew(http, d).await {
                            if let Some(base) = &d.dir {
                                let _ = set_debrid_full(base, &d.service, &new_key, &new_refresh, &d.client_id, &d.client_secret);
                            }
                            return rd_unrestrict(http, &d.service, &new_key, uri).await.map_err(|(_, e)| e);
                        }
                    }
                    Err(e)
                }
            }
        }
        "alldebrid" => {
            let resp = http
                .get("https://api.alldebrid.com/v4/link/unlock")
                .query(&[("agent", "recompdeck"), ("apikey", d.key.as_str()), ("link", uri)])
                .timeout(Duration::from_secs(30))
                .send()
                .await
                .map_err(|e| Error::Msg(debrid_reason(&d.service, 0, "", &redact_apikey(&format!("couldn't connect ({e})"), &d.key))))?;
            let code = resp.status().as_u16();
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            if !(200..300).contains(&code) {
                let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("");
                return Err(Error::Msg(debrid_reason(&d.service, code, "", msg)));
            }
            ad_link(&v)
        }
        other => Err(Error::Msg(format!("{other} isn't a debrid service the launcher knows."))),
    }
}

/// How often a handed-over torrent is looked at, how long the wait may last, and how
/// many answers in a row may fail before the wait is given up: a torrent the service
/// is still fetching is minutes of work, but a check that never ends is a hung install.
const MAGNET_POLL: Duration = Duration::from_secs(5);
const MAGNET_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const MAGNET_MAX_FAILURES: usize = 10;

fn magnet_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

fn magnet_timeout_error(service: &str) -> Error {
    Error::Msg(format!("{} is still downloading that torrent after 20 minutes. Try the install again later.", debrid_name(service)))
}

/// The id of a torrent handed to Real-Debrid: its `id`, as a number or as text.
pub fn rd_magnet_id(v: &Value) -> Result<String, Error> {
    match v.get("id") {
        Some(Value::Number(n)) => Ok(n.to_string()),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        _ => Err(rd_error(v)),
    }
}

/// One look at a Real-Debrid torrent, read defensively: every field may be missing.
#[derive(Debug, Clone, PartialEq)]
pub struct RdTorrentInfo {
    pub status: String,
    pub file_links: Vec<String>,
    pub links: Vec<String>,
    pub error: String,
}

pub fn rd_torrent_info(v: &Value) -> RdTorrentInfo {
    let file_links = v
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.get("link").and_then(Value::as_str))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    let links = v
        .get("links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str().or_else(|| l.get("link").and_then(Value::as_str)))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    RdTorrentInfo {
        status: v.get("status").and_then(Value::as_str).unwrap_or("").to_string(),
        file_links,
        links,
        error: v.get("error").and_then(Value::as_str).unwrap_or("").to_string(),
    }
}

/// What to do with one look at a Real-Debrid torrent.
#[derive(Debug, Clone, PartialEq)]
pub enum RdPoll {
    Wait,
    SelectFiles,
    Done,
    Failed(String),
}

pub fn rd_poll_decision(info: &RdTorrentInfo) -> RdPoll {
    match info.status.as_str() {
        "waiting_files_selection" => RdPoll::SelectFiles,
        "downloaded" => RdPoll::Done,
        "error" => RdPoll::Failed(if info.error.is_empty() { "that torrent failed".to_string() } else { info.error.clone() }),
        _ => RdPoll::Wait,
    }
}

/// The id of a torrent handed to AllDebrid (`data.magnet.id`, or `data.id`), as a
/// number or as text.
pub fn ad_magnet_id(v: &Value) -> Result<String, Error> {
    let id = v.pointer("/data/magnet/id").or_else(|| v.pointer("/data/id"));
    match id {
        Some(Value::Number(n)) => Ok(n.to_string()),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        _ => Err(ad_error(v)),
    }
}

/// What to do with one look at an AllDebrid torrent. An answer with no status but an
/// error in it is a failure; anything else unrecognised waits (the wait is bounded).
#[derive(Debug, Clone, PartialEq)]
pub enum AdPoll {
    Wait,
    Done,
    Failed(String),
}

pub fn ad_magnet_poll(v: &Value) -> AdPoll {
    let status = v
        .pointer("/data/magnet/status")
        .or_else(|| v.pointer("/data/status"))
        .and_then(Value::as_str)
        .unwrap_or("");
    match status {
        "downloaded" => AdPoll::Done,
        "error" => AdPoll::Failed(ad_error_message(v)),
        "" => match v.pointer("/error/message").and_then(Value::as_str) {
            Some(m) if !m.is_empty() => AdPoll::Failed(m.to_string()),
            _ => AdPoll::Wait,
        },
        _ => AdPoll::Wait,
    }
}

fn ad_error_message(v: &Value) -> String {
    let message = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("");
    if message.is_empty() {
        "that torrent failed".to_string()
    } else {
        message.to_string()
    }
}

/// The direct links of an AllDebrid torrent's files, in the order it lists them.
pub fn ad_magnet_files(v: &Value) -> Vec<String> {
    let files = v
        .pointer("/data/files")
        .or_else(|| v.pointer("/data/magnet/files"))
        .or_else(|| v.get("files"));
    files
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().or_else(|| f.get("link").and_then(Value::as_str)))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether a failed look at a torrent is worth another: a busy or unreachable service
/// may answer on the next try, while a refusal (a bad key, a dead id) will not.
enum PollFail {
    Transient(Error),
    Fatal(Error),
}

fn poll_fail(service: &str, code: u16, v: &Value) -> PollFail {
    let message = v
        .get("error")
        .and_then(Value::as_str)
        .or_else(|| v.pointer("/error/message").and_then(Value::as_str))
        .unwrap_or("");
    let error = Error::Msg(debrid_reason(service, code, "", message));
    if code == 429 || code >= 500 {
        PollFail::Transient(error)
    } else {
        PollFail::Fatal(error)
    }
}

fn connect_error(service: &str, key: &str, e: &reqwest::Error) -> Error {
    Error::Msg(debrid_reason(service, 0, "", &redact_apikey(&format!("couldn't connect ({e})"), key)))
}

/// Hand a magnet to the player's debrid service, wait for it to fetch the torrent
/// there, and give back one direct link per file, like `resolve_all` does for a
/// folder. The wait is bounded (`MAGNET_TIMEOUT`), looked at every `MAGNET_POLL`,
/// abandoned when `cancel` is raised — the install job's own flag, checked between
/// the parts of a multi-file install and here between polls, so cancelling an
/// install during this wait stops it instead of leaving it running — and given up
/// after `MAGNET_MAX_FAILURES` looks in a row fail transiently.
pub async fn unlock_magnet(http: &reqwest::Client, d: &Debrid, magnet: &str, cancel: Option<&AtomicBool>) -> Result<Vec<String>, Error> {
    if magnet_cancelled(cancel) {
        return Err(Error::Cancelled);
    }
    match d.service.as_str() {
        "realdebrid" => rd_unlock_magnet(http, d, magnet, cancel).await,
        "alldebrid" => ad_unlock_magnet(http, d, magnet, cancel).await,
        other => Err(Error::Msg(format!("{other} isn't a debrid service the launcher knows."))),
    }
}

async fn rd_unlock_magnet(http: &reqwest::Client, d: &Debrid, magnet: &str, cancel: Option<&AtomicBool>) -> Result<Vec<String>, Error> {
    let resp = http
        .post("https://api.real-debrid.com/rest/1.0/torrents/addMagnet")
        .bearer_auth(&d.key)
        .form(&[("magnet", magnet)])
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| connect_error(&d.service, &d.key, &e))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(match poll_fail(&d.service, code, &v) {
            PollFail::Fatal(e) | PollFail::Transient(e) => e,
        });
    }
    let id = rd_magnet_id(&v)?;
    let mut selected = false;
    let mut failures = 0usize;
    let start = Instant::now();
    loop {
        if magnet_cancelled(cancel) {
            return Err(Error::Cancelled);
        }
        if start.elapsed() >= MAGNET_TIMEOUT {
            return Err(magnet_timeout_error(&d.service));
        }
        match rd_poll_once(http, d, &id).await {
            Ok(info) => {
                failures = 0;
                match rd_poll_decision(&info) {
                    RdPoll::Wait => {}
                    RdPoll::SelectFiles => {
                        if !selected {
                            selected = true;
                            rd_select_all(http, d, &id).await?;
                        }
                    }
                    RdPoll::Failed(why) => {
                        return Err(Error::Msg(format!("Real-Debrid couldn't download that torrent ({why}).")));
                    }
                    RdPoll::Done => return rd_magnet_links(http, d, &info).await,
                }
            }
            Err(PollFail::Fatal(e)) => return Err(e),
            Err(PollFail::Transient(e)) => {
                failures += 1;
                if failures >= MAGNET_MAX_FAILURES {
                    return Err(e);
                }
            }
        }
        tokio::time::sleep(MAGNET_POLL).await;
    }
}

async fn rd_poll_once(http: &reqwest::Client, d: &Debrid, id: &str) -> Result<RdTorrentInfo, PollFail> {
    let resp = http
        .get(format!("https://api.real-debrid.com/rest/1.0/torrents/info/{id}"))
        .bearer_auth(&d.key)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| PollFail::Transient(connect_error(&d.service, &d.key, &e)))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(poll_fail(&d.service, code, &v));
    }
    let info = rd_torrent_info(&v);
    if info.status.is_empty() {
        return Err(PollFail::Transient(Error::Msg("Real-Debrid gave no torrent status.".into())));
    }
    Ok(info)
}

/// Tell Real-Debrid to take every file of the torrent (once: asking again would only
/// repeat a choice the service already has).
async fn rd_select_all(http: &reqwest::Client, d: &Debrid, id: &str) -> Result<(), Error> {
    let resp = http
        .post(format!("https://api.real-debrid.com/rest/1.0/torrents/selectFiles/{id}"))
        .bearer_auth(&d.key)
        .form(&[("files", "all")])
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| connect_error(&d.service, &d.key, &e))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(match poll_fail(&d.service, code, &v) {
            PollFail::Fatal(e) | PollFail::Transient(e) => e,
        });
    }
    Ok(())
}

/// The direct links of a finished Real-Debrid torrent: each of its files
/// unresticted, or its ready links as they are when it listed no files with links.
async fn rd_magnet_links(http: &reqwest::Client, d: &Debrid, info: &RdTorrentInfo) -> Result<Vec<String>, Error> {
    if !info.file_links.is_empty() {
        let mut out = vec![];
        for link in &info.file_links {
            out.push(unlock(http, d, link).await?);
        }
        return Ok(out);
    }
    if !info.links.is_empty() {
        return Ok(info.links.clone());
    }
    Err(Error::Msg("Real-Debrid finished that torrent but gave no file.".into()))
}

async fn ad_unlock_magnet(http: &reqwest::Client, d: &Debrid, magnet: &str, cancel: Option<&AtomicBool>) -> Result<Vec<String>, Error> {
    let resp = http
        .get("https://api.alldebrid.com/v4/magnet/upload")
        .query(&[("agent", "recompdeck"), ("apikey", d.key.as_str()), ("magnet", magnet)])
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| connect_error(&d.service, &d.key, &e))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(match poll_fail(&d.service, code, &v) {
            PollFail::Fatal(e) | PollFail::Transient(e) => e,
        });
    }
    let id = ad_magnet_id(&v)?;
    let mut failures = 0usize;
    let start = Instant::now();
    loop {
        if magnet_cancelled(cancel) {
            return Err(Error::Cancelled);
        }
        if start.elapsed() >= MAGNET_TIMEOUT {
            return Err(magnet_timeout_error(&d.service));
        }
        match ad_poll_once(http, d, &id).await {
            Ok(AdPoll::Wait) => failures = 0,
            Ok(AdPoll::Done) => return ad_fetch_files(http, d, &id).await,
            Ok(AdPoll::Failed(why)) => {
                return Err(Error::Msg(format!("AllDebrid couldn't download that torrent ({why}).")));
            }
            Err(PollFail::Fatal(e)) => return Err(e),
            Err(PollFail::Transient(e)) => {
                failures += 1;
                if failures >= MAGNET_MAX_FAILURES {
                    return Err(e);
                }
            }
        }
        tokio::time::sleep(MAGNET_POLL).await;
    }
}

/// One look at an AllDebrid torrent's status.
async fn ad_poll_once(http: &reqwest::Client, d: &Debrid, id: &str) -> Result<AdPoll, PollFail> {
    let resp = http
        .get("https://api.alldebrid.com/v4/magnet/status")
        .query(&[("agent", "recompdeck"), ("apikey", d.key.as_str()), ("id", id)])
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| PollFail::Transient(connect_error(&d.service, &d.key, &e)))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(poll_fail(&d.service, code, &v));
    }
    // An answer in AllDebrid's own error shape is a failure, not a status to wait on.
    if v.pointer("/error/message").is_some() && v.pointer("/data/magnet/status").is_none() && v.pointer("/data/status").is_none() {
        return Err(PollFail::Fatal(ad_error(&v)));
    }
    Ok(ad_magnet_poll(&v))
}

/// The direct links of a finished AllDebrid torrent.
async fn ad_fetch_files(http: &reqwest::Client, d: &Debrid, id: &str) -> Result<Vec<String>, Error> {
    let resp = http
        .get("https://api.alldebrid.com/v4/magnet/files")
        .query(&[("agent", "recompdeck"), ("apikey", d.key.as_str()), ("id", id)])
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| connect_error(&d.service, &d.key, &e))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(match poll_fail(&d.service, code, &v) {
            PollFail::Fatal(e) | PollFail::Transient(e) => e,
        });
    }
    let links = ad_magnet_files(&v);
    if links.is_empty() {
        return Err(Error::Msg("AllDebrid finished that torrent but gave no file.".into()));
    }
    Ok(links)
}

/// Sites only a debrid service reads, named as substrings of the link as they always
/// were: these are not hosts the launcher resolves natively, so recognising them by
/// host alone would change answers players with saved links already get.
fn debrid_only_host(uri: &str) -> bool {
    let low = uri.to_lowercase();
    ["1fichier.com", "mega.nz", "mega.co.nz", "rapidgator.net", "nitroflare.com", "turbobit.net", "katfile.com", "ddownload.com"].iter().any(|h| low.contains(h))
}

/// Is this a site the launcher can't read by itself (so a debrid service is the only way)?
/// A magnet or `.torrent` file is not one anymore: the launcher downloads torrents itself,
/// so only the debrid-only hosts still need a service to be read at all.
pub fn needs_debrid(uri: &str) -> bool {
    debrid_only_host(uri)
}

/// Whether this link's page is one the launcher reads by itself (PixelDrain, MediaFire,
/// Gofile): the same pages `resolve` below handles natively, named once so the choice of
/// who goes first is made from this, not from a second copy of the site list.
pub fn is_native_host(uri: &str) -> bool {
    let low = uri.to_lowercase();
    low.contains("pixeldrain.com/u/") || low.contains("pixeldrain.com/l/") || low.contains("mediafire.com/") || low.contains("gofile.io/d/")
}

/// What one link (or the host group carrying it) is worth right now, decided
/// before anything is downloaded. Only a confirmed "gone" — a 404/410 or the
/// service's own gone answer, the same rule `state_for_status` has always used —
/// is `Dead`; a refusal, a rate limit, or silence is `Unknown` and stays
/// selectable, because it says nothing about the file itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
    /// A probe or resolution answered well: the file is there.
    Valid,
    /// The server itself said the file is gone (404/410, or a resolver's explicit
    /// gone answer). The only state that condemns a link.
    Dead,
    /// Nothing conclusive: 403/429/5xx/timeout/DNS, or not probed yet.
    Unknown,
    /// Only a debrid service reads this site, and none is configured.
    NeedsDebrid,
    /// A magnet or `.torrent` file: no HTTP probe exists for it, so it is graded
    /// by the torrent road instead (usable natively, or unlocked by a service).
    Torrent,
}

impl LinkState {
    /// The name `source_options` sends, so the window can show the reason itself.
    pub fn as_str(&self) -> &'static str {
        match self {
            LinkState::Valid => "valid",
            LinkState::Dead => "dead",
            LinkState::Unknown => "unknown",
            LinkState::NeedsDebrid => "needs_debrid",
            LinkState::Torrent => "torrent",
        }
    }

    /// Where the state sorts in a host list: proven links first, the unproven
    /// (unknown, and torrents that cannot be probed) next, debrid-only behind
    /// them, and confirmed-dead last.
    pub fn rank(&self) -> u8 {
        match self {
            LinkState::Valid => 0,
            LinkState::Torrent | LinkState::Unknown => 1,
            LinkState::NeedsDebrid => 2,
            LinkState::Dead => 3,
        }
    }
}

/// What an HTTP status says about one link, as a `LinkState`: the `state_for_status`
/// answer ("ok"/"dead"/"unknown") and nothing else — there is one definition of
/// "dead" in this file, so a probe here and a link check there can never disagree.
pub fn link_state_for_status(code: u16) -> LinkState {
    match state_for_status(code) {
        "ok" => LinkState::Valid,
        "dead" => LinkState::Dead,
        _ => LinkState::Unknown,
    }
}

/// Whether one host group can be used right now, and whether using it needs a debrid
/// service: the one answer `source_options` gives per host, so the window never has to
/// work out for itself which sites a configured service unlocks. `state` is the
/// group's link verdict (`classify_group`): a dead group is unavailable however it
/// became readable, and an unknown one is available — never condemned on silence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostAvailability {
    pub needs_debrid: bool,
    pub available: bool,
    pub state: LinkState,
}

/// Whether a link (or a `groups` label, such as a hostname or `torrent:<hash>`) can be
/// used now: a torrent is usable without a service because the launcher downloads torrents
/// itself, a native host or a direct link is readable alone, and a site only a service
/// reads (`needs_debrid`) is usable only while a service is configured. Availability is
/// not a promise the host answers — that stays the health record's job.
pub fn host_availability(uri: &str, debrid_active: bool) -> HostAvailability {
    // `groups` names a magnet group `torrent:<hash>`, so that label takes the torrent road.
    let torrent = uri.to_lowercase().starts_with("torrent:") || is_torrent_link(uri);
    if torrent {
        return HostAvailability { needs_debrid: false, available: true, state: LinkState::Torrent };
    }
    let needs = needs_debrid(uri);
    let state = if needs && !debrid_active { LinkState::NeedsDebrid } else { LinkState::Unknown };
    HostAvailability { needs_debrid: needs, available: !needs || debrid_active, state }
}

/// What one `groups` group as a whole is worth: its `HostAvailability` reading,
/// plus why — the confirmed-dead link's status code and short reason, when there
/// is one, so the chooser can say "Dead link · 404" instead of only grey­ing the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLink {
    pub state: LinkState,
    pub needs_debrid: bool,
    pub available: bool,
    /// The HTTP status that confirmed the link dead (404/410), or 0 when the
    /// service's gone answer carried no code a probe saw.
    pub code: u16,
    pub reason: String,
}

/// One link's verdict from what is already known — its cached probe, the kind of
/// link it is, and whether a debrid service is configured. No network: probing
/// (`probe_links`) is what fills the cache this reads. A cached dead verdict is
/// read even past its freshness window, until a probe replaces it; it is never
/// re-earned by silence.
pub fn classify_link(uri: &str, debrid_active: bool, probes: &LinkProbes) -> LinkState {
    if is_torrent_link(uri) {
        return LinkState::Torrent;
    }
    if let Some(p) = probes.get(uri) {
        if p.state == LinkState::Dead {
            return LinkState::Dead;
        }
    }
    if needs_debrid(uri) && !debrid_active {
        return LinkState::NeedsDebrid;
    }
    probes.get(uri).map(|p| p.state).unwrap_or(LinkState::Unknown)
}

/// A whole host group's verdict, from its links. The links of one group are the
/// parts of one copy, and an install needs every part, so one confirmed-dead part
/// makes the group dead — while a dead link says nothing about other links on the
/// same host in other groups, which keep their own verdicts. Mixed evidence the
/// group cannot be proven either way (`Unknown`) is still selectable.
pub fn classify_group(uris: &[String], debrid_active: bool, probes: &LinkProbes) -> GroupLink {
    let states: Vec<LinkState> = uris.iter().map(|u| classify_link(u, debrid_active, probes)).collect();
    let dead = uris.iter().zip(&states).find(|(_, s)| **s == LinkState::Dead).map(|(u, _)| u.clone());
    let state = if dead.is_some() {
        LinkState::Dead
    } else if !states.is_empty() && states.iter().all(|s| *s == LinkState::NeedsDebrid) {
        LinkState::NeedsDebrid
    } else if !states.is_empty() && states.iter().all(|s| *s == LinkState::Valid) {
        LinkState::Valid
    } else if !states.is_empty() && states.iter().all(|s| *s == LinkState::Torrent) {
        LinkState::Torrent
    } else {
        LinkState::Unknown
    };
    let (code, reason) = match (&dead, state) {
        (Some(u), LinkState::Dead) => probes.get(u).map(|p| (p.code, p.reason.clone())).unwrap_or_default(),
        _ => (0, String::new()),
    };
    GroupLink {
        state,
        // The site kind, whatever the verdict: a debrid-only site stays one
        // with a service configured (the flag the chooser has always shown).
        needs_debrid: !uris.is_empty() && uris.iter().all(|u| needs_debrid(u)),
        available: matches!(state, LinkState::Valid | LinkState::Unknown | LinkState::Torrent),
        code,
        reason,
    }
}

/// Who is asked first for a link's direct URL, and who is the fallback if it fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveFirst {
    Native,
    Debrid,
}

/// The order a link is resolved in, decided from the link and what is already known —
/// no network. Native first for the hosts the launcher reads itself, even when a debrid
/// service takes them too (its own reading is direct and spends none of the player's
/// debrid traffic); debrid first when only a service can read the site, or when the
/// service itself says it takes that site. The other method stays in the list as the
/// fallback when the first fails. `native_failed` drops the native attempt (a caller
/// that already tried it and failed), leaving the debrid fallback on its own.
pub fn resolve_order(uri: &str, debrid_active: bool, hosters: &[String], native_failed: bool) -> Vec<ResolveFirst> {
    // A torrent link is not resolved to direct URLs natively: the installer downloads it
    // itself (see `torrent.rs`) when no service answers, so the only resolver order a
    // torrent has here is the service first, or nothing.
    if is_torrent_link(uri) {
        return if debrid_active && !native_failed { vec![ResolveFirst::Debrid] } else { vec![] };
    }
    let needs = needs_debrid(uri);
    let listed = !hosters.is_empty() && hoster_in(hosters, uri);
    let debrid_takes = debrid_active && (hosters.is_empty() || listed || needs);
    let native_takes = !needs && !native_failed;
    let mut order = vec![];
    if debrid_takes && (needs || listed) && !is_native_host(uri) {
        order.push(ResolveFirst::Debrid);
    }
    if native_takes {
        order.push(ResolveFirst::Native);
    }
    if debrid_takes && !order.contains(&ResolveFirst::Debrid) {
        order.push(ResolveFirst::Debrid);
    }
    order
}

/// A link as its direct URLs (one per file, so a folder link gives several), by the order
/// `resolve_order` decides: the first method that
/// answers wins, the other is the fallback. When no method applies (a debrid-only site
/// with no service set up), the native reading answers, because its error is the one
/// that tells the player a debrid service is needed. A native failure is reported over
/// a debrid one for the sites the launcher reads itself: it is the more specific answer.
pub async fn resolve_with_debrid(http: &reqwest::Client, debrid: Option<&Debrid>, hosters: &[String], uri: &str) -> Result<Vec<String>, Error> {
    resolve_with_debrid_cancellable(http, debrid, hosters, uri, None).await
}

/// `resolve_with_debrid` with the install job's cancel flag, for the one caller that
/// has it: a magnet's wait checks it between polls, so cancelling that install stops
/// the wait too. A magnet goes to `unlock_magnet`, never to `unlock` (unrestrict/
/// link expects a hoster page, and would only fail on a magnet). Without a debrid
/// service a magnet keeps the error that says one is needed. A `.torrent` file
/// link is downloaded once (bounded) and read into its magnet first, then takes
/// that same road; without a service it keeps the error that says so.
pub async fn resolve_with_debrid_cancellable(http: &reqwest::Client, debrid: Option<&Debrid>, hosters: &[String], uri: &str, cancel: Option<&AtomicBool>) -> Result<Vec<String>, Error> {
    if is_magnet(uri) {
        return match debrid {
            Some(d) => unlock_magnet(http, d, uri, cancel).await,
            None => Err(Error::Msg("Torrent links need a debrid service (Settings → Download sources).".into())),
        };
    }
    if is_torrent_url(uri) {
        // A .torrent file becomes its magnet link first, then takes the magnet's
        // road to the service. Without a service there is no road: the error
        // says what is needed (its magnet link, or a debrid service).
        return match debrid {
            Some(d) => {
                let magnet = torrent_magnet_from_url(http, uri).await?;
                unlock_magnet(http, d, &magnet, cancel).await
            }
            None => Err(torrent_file_error()),
        };
    }
    let order = resolve_order(uri, debrid.is_some(), hosters, false);
    if order.is_empty() {
        return resolve_all(http, uri).await;
    }
    let mut native_err: Option<Error> = None;
    let mut debrid_err: Option<Error> = None;
    for step in order {
        match step {
            ResolveFirst::Native => match resolve_all(http, uri).await {
                Ok(links) => return Ok(links),
                Err(e) => native_err = Some(e),
            },
            ResolveFirst::Debrid => match unlock(http, debrid.expect("debrid step only when a service is configured"), uri).await {
                Ok(link) => return Ok(vec![link]),
                Err(e) => debrid_err = Some(e),
            },
        }
    }
    if needs_debrid(uri) {
        return Err(debrid_err.expect("debrid-only link was tried through the service"));
    }
    Err(native_err.or(debrid_err).expect("a tried method failed"))
}

/// How many files one MediaFire folder link may give: a folder shared by
/// somebody else must not turn one install into an unbounded crawl.
const MF_MAX_FILES: usize = 50;

/// MediaFire's download link on one file page: the `href="https://download…`
/// (or `http://download…`) the page offers. Pure, so a folder's every file page
/// is read the same way the single-file link always was.
fn mediafire_direct(page: &str) -> Option<String> {
    for prefix in ["https://download", "http://download"] {
        let needle = format!("href=\"{prefix}");
        if let Some(i) = page.find(&needle) {
            let rest = &page[i + 6..];
            let url = rest[..rest.find('"').unwrap_or(0)].to_string();
            if !url.is_empty() {
                return Some(url);
            }
        }
    }
    None
}

/// The individual file links of a MediaFire folder page, in page order and
/// deduplicated (a folder page names each file more than once), capped at
/// `MF_MAX_FILES`. Links arrive absolute (`https://www.mediafire.com/file/…`)
/// or site-relative (`/file/…`); both become absolute page links. Pure: the
/// caller fetches each page and keeps the ones that answer.
pub fn mediafire_folder_links(html: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut rest = html;
    while let Some(i) = rest.find("href=") {
        let after = &rest[i + 5..];
        let quote = after.chars().next().unwrap_or('"');
        if quote != '"' && quote != '\'' {
            rest = after;
            continue;
        }
        let Some(end) = after[1..].find(quote) else { break };
        let val = &after[1..1 + end];
        let link = if val.starts_with("//") && val.contains("mediafire.com/file/") {
            Some(format!("https:{val}"))
        } else if val.starts_with("/file/") {
            Some(format!("https://www.mediafire.com{val}"))
        } else if val.contains("mediafire.com/file/") {
            Some(if val.starts_with("http") { val.to_string() } else { format!("https://{val}") })
        } else {
            None
        };
        if let Some(link) = link.map(|l| l.replace("&amp;", "&")) {
            if !out.contains(&link) {
                out.push(link);
                if out.len() >= MF_MAX_FILES {
                    break;
                }
            }
        }
        rest = &after[1 + end + 1..];
    }
    out
}

/// PixelDrain's list answer as one direct link per file, in the order it lists them.
/// Files with no id are skipped: they have no link to give.
fn pixeldrain_links(list: &Value) -> Vec<String> {
    let files = list.get("files").and_then(Value::as_array).into_iter().flatten();
    files
        .filter_map(|f| f.get("id").and_then(Value::as_str))
        .filter(|id| !id.is_empty())
        .map(|id| format!("https://pixeldrain.com/api/file/{id}?download"))
        .collect()
}

/// The files a link gives, as direct URLs: every file of a PixelDrain list or a Gofile
/// folder, one for an ordinary page. A page of a site the launcher knows is read for its
/// files; anything else is tried as it is. Never an empty list when it answers.
pub async fn resolve_all(http: &reqwest::Client, uri: &str) -> Result<Vec<String>, Error> {
    let low = uri.to_lowercase();
    if low.starts_with("magnet:") {
        return Err(Error::Msg("Torrent links need a debrid service (Settings → Download sources).".into()));
    }
    if is_torrent_url(uri) {
        return Err(torrent_file_error());
    }
    if needs_debrid(uri) {
        return Err(Error::Msg("That site needs a debrid service (Settings → Download sources).".into()));
    }
    if low.contains("pixeldrain.com/u/") {
        let id = uri.rsplit('/').next().unwrap_or("");
        return Ok(vec![format!("https://pixeldrain.com/api/file/{id}?download")]);
    }
    if low.contains("pixeldrain.com/l/") {
        let id = uri.rsplit('/').next().unwrap_or("");
        let list: Value = http.get(format!("https://pixeldrain.com/api/list/{id}")).timeout(Duration::from_secs(20)).send().await.map_err(|e| Error::Msg(format!("PixelDrain: {e}")))?.json().await.unwrap_or(Value::Null);
        let links = pixeldrain_links(&list);
        if links.is_empty() {
            return Err(Error::Msg("That PixelDrain folder has no file.".into()));
        }
        return Ok(links);
    }
    if low.contains("mediafire.com/") {
        let page = http.get(uri).timeout(Duration::from_secs(20)).send().await.map_err(|e| Error::Msg(format!("MediaFire: {e}")))?.text().await.unwrap_or_default();
        if low.contains("/folder/") {
            // A folder page names its files but downloads none itself: read each
            // file's page for its own download link, as a single-file link does.
            // One file that won't answer loses only itself — the folder still
            // gives the files that did, unless none did.
            let files = mediafire_folder_links(&page);
            if files.is_empty() {
                return Err(Error::Msg("That MediaFire folder has no file the launcher can find.".into()));
            }
            let mut links = vec![];
            for f in &files {
                let Ok(fpage) = http.get(f).timeout(Duration::from_secs(20)).send().await else {
                    continue;
                };
                if !fpage.status().is_success() {
                    continue;
                }
                let text = fpage.text().await.unwrap_or_default();
                if let Some(direct) = mediafire_direct(&text) {
                    links.push(direct);
                }
            }
            if links.is_empty() {
                return Err(Error::Msg("MediaFire didn't give a download link for any file in that folder (the files may be gone).".into()));
            }
            return Ok(links);
        }
        let direct = mediafire_direct(&page).ok_or_else(|| Error::Msg("MediaFire didn't give a download link (the file may be gone).".into()))?;
        return Ok(vec![direct]);
    }
    if low.contains("gofile.io/d/") {
        let id = uri.rsplit('/').next().unwrap_or("");
        return gofile_all(http, id).await;
    }
    // Not a page the launcher knows: the link as it is (a direct file link, usually).
    Ok(vec![uri.to_string()])
}

/// What Gofile's answer means, in the player's words: its API gives only a code, and saying
/// which one it is (a paid account, a dead link, a rate limit) is what lets the player act.
pub fn gofile_reason(status: &str) -> String {
    match status {
        "error-notPremium" => "Gofile wants a paid account to read this folder. A debrid service in Settings → Download sources can unlock it, or try another site of the download.".into(),
        "error-token" => "Gofile refused the launcher's guest token. Try again in a moment.".into(),
        "error-notFound" => "The Gofile link is gone (deleted or expired).".into(),
        "error-rateLimit" => "Gofile is limiting downloads right now. Try again in a few minutes.".into(),
        "error-passwordRequired" | "error-passwordWrong" => "That Gofile folder has a password, which the launcher can't ask for. Open it in your browser instead.".into(),
        "error-folderNotPublic" => "That Gofile folder isn't shared publicly.".into(),
        "" => "Gofile gave no file.".into(),
        other => format!("Gofile: {other}."),
    }
}

/// How deep a Gofile folder tree is walked, and the most files one link may give: a folder
/// shared by somebody else must not turn one install into an unbounded crawl.
const GO_MAX_DEPTH: usize = 4;
const GO_MAX_FILES: usize = 500;

/// Walks one Gofile contents answer (or a tree inside it) collecting file links and the ids
/// of folders that carry no children of their own — those the caller must fetch itself to
/// read. A folder with children in the answer is walked here instead of queued, so its
/// files are never fetched twice. Depth and file count are bounded by the constants above.
fn gofile_walk(node: &Value, depth: usize, files: &mut Vec<String>, folders: &mut Vec<String>) {
    if depth > GO_MAX_DEPTH || files.len() >= GO_MAX_FILES {
        return;
    }
    match node {
        Value::Array(items) => {
            for item in items {
                gofile_walk(item, depth, files, folders);
                if files.len() >= GO_MAX_FILES {
                    return;
                }
            }
        }
        Value::Object(map) => {
            let kind = map.get("type").and_then(Value::as_str).unwrap_or("");
            let link = map.get("link").and_then(Value::as_str).unwrap_or("");
            if kind == "folder" {
                match map.get("children") {
                    Some(children) => gofile_walk(children, depth + 1, files, folders),
                    None => {
                        let id = map.get("id").and_then(Value::as_str).unwrap_or("");
                        if !id.is_empty() && !folders.iter().any(|f| f == id) {
                            folders.push(id.to_string());
                        }
                    }
                }
                return;
            }
            if kind == "file" || !link.is_empty() {
                if !link.is_empty() {
                    files.push(link.to_string());
                }
                return;
            }
            if let Some(children) = map.get("children") {
                gofile_walk(children, depth + 1, files, folders);
                return;
            }
            // A map of children: its values are the nodes (scalars such as a stray "name"
            // fall through the match above harmlessly at the next level down).
            for value in map.values() {
                gofile_walk(value, depth, files, folders);
                if files.len() >= GO_MAX_FILES {
                    return;
                }
            }
        }
        _ => {}
    }
}

fn gofile_collect(contents: &Value) -> (Vec<String>, Vec<String>) {
    let mut files = vec![];
    let mut folders = vec![];
    let root = contents.pointer("/data/children").unwrap_or(contents);
    gofile_walk(root, 0, &mut files, &mut folders);
    (files, folders)
}

/// Every file link in one Gofile contents answer, in the order the tree is walked.
fn gofile_links(contents: &Value) -> Vec<String> {
    gofile_collect(contents).0
}

/// The subfolder ids in one Gofile contents answer that still have to be fetched to be read.
fn gofile_folder_ids(contents: &Value) -> Vec<String> {
    gofile_collect(contents).1
}

/// Gofile: a guest token (taken once, for every folder), then the contents of the folder
/// and of each subfolder under it, then every file's direct link.
async fn gofile_all(http: &reqwest::Client, id: &str) -> Result<Vec<String>, Error> {
    let account: Value = http.post("https://api.gofile.io/accounts").timeout(Duration::from_secs(20)).send().await.map_err(|e| Error::Msg(format!("Gofile: {e}")))?.json().await.unwrap_or(Value::Null);
    let token = account.pointer("/data/token").and_then(Value::as_str).unwrap_or("");
    if token.is_empty() {
        let status = account.get("status").and_then(Value::as_str).unwrap_or("");
        return Err(Error::Msg(gofile_reason(if status.is_empty() { "error-token" } else { status })));
    }
    let mut files: Vec<String> = vec![];
    let mut seen_files: std::collections::HashSet<String> = Default::default();
    let mut seen_folders: std::collections::HashSet<String> = Default::default();
    let mut queue: std::collections::VecDeque<(String, usize)> = [(id.to_string(), 0)].into_iter().collect();
    let mut root_status = String::new();
    while let Some((folder, depth)) = queue.pop_front() {
        if !seen_folders.insert(folder.clone()) {
            continue;
        }
        let contents: Value = http
            .get(format!("https://api.gofile.io/contents/{folder}?wt=4fd6sg89d7s6"))
            .header("Authorization", format!("Bearer {token}"))
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| Error::Msg(format!("Gofile: {e}")))?
            .json()
            .await
            .unwrap_or(Value::Null);
        if depth == 0 {
            root_status = contents.get("status").and_then(Value::as_str).unwrap_or("").to_string();
        }
        for link in gofile_links(&contents) {
            if seen_files.insert(link.clone()) {
                files.push(link);
            }
            if files.len() >= GO_MAX_FILES {
                break;
            }
        }
        if files.len() >= GO_MAX_FILES {
            break;
        }
        if depth < GO_MAX_DEPTH {
            for sub in gofile_folder_ids(&contents) {
                if !seen_folders.contains(&sub) {
                    queue.push_back((sub, depth + 1));
                }
            }
        }
    }
    if files.is_empty() {
        // The status code is the whole answer here, said in the player's words by
        // gofile_reason (for the paid-account case it already names the debrid way in).
        return Err(Error::Msg(gofile_reason(&root_status)));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Value {
        json!([{
            "name": "Some Game",
            "downloads": [
                {"title": "Some Game (v1)", "fileSize": "1.2 GB", "uploadDate": "2026-01-02T03:04:05.000Z",
                 "uris": ["https://pixeldrain.com/u/abc", "https://gofile.io/d/x", "https://pixeldrain.com/u/def"]},
                {"title": "no links", "uris": []}
            ]
        }, {"name": "", "downloads": [{"uris": ["https://gofile.io/d/y"]}]}, {"name": "No links", "downloads": []}])
    }

    #[test]
    fn parse_keeps_games_with_a_link() {
        let games = parse("https://example.com/list.json", &list());
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Some Game");
        assert_eq!(games[0].downloads.len(), 1);
        assert_eq!(games[0].downloads[0].file_size, "1.2 GB");
    }

    #[test]
    fn parse_reads_a_games_object_too() {
        let games = parse("https://example.com/list.json", &json!({"games": list()}));
        assert_eq!(games.len(), 1);
    }

    #[test]
    fn parse_reads_a_hydra_pack() {
        // Hydra's own files: one object, a name, and one download per game.
        let pack = json!({"name": "Some Pack 01/03", "downloads": [
            {"title": "Game One", "fileSize": "2 GB", "uris": ["https://gofile.io/d/a", "https://mega.nz/file/b"]},
            {"title": "Game Two", "uris": ["https://pixeldrain.com/u/c"]},
            {"title": "No Links", "uris": []}
        ]});
        let games = parse("https://example.com/pack.json", &pack);
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].name, "Game One");
        assert_eq!(games[0].downloads[0].uris.len(), 2);
        assert_eq!(games[1].name, "Game Two");
    }

    #[test]
    fn the_same_list_gives_the_same_ids() {
        let a = parse("https://example.com/list.json", &list());
        let b = parse("https://example.com/list.json", &list());
        assert_eq!(a[0].id, b[0].id);
        assert!(a[0].id.starts_with("src-"));
        let other = parse("https://example.com/other.json", &list());
        assert_ne!(a[0].id, other[0].id);
    }

    #[test]
    fn links_are_grouped_by_site_in_order() {
        let g = parse("https://example.com/list.json", &list()).remove(0);
        let groups = groups(&g.downloads[0]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "pixeldrain.com");
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0, "gofile.io");
    }

    #[test]
    fn the_same_game_in_two_sources_has_the_same_key() {
        assert_eq!(name_key("The Witcher 3: Wild Hunt"), name_key("the witcher 3 wild hunt"));
        assert_ne!(name_key("Resident Evil 4"), name_key("Resident Evil 2"));
        assert_eq!(name_key("  Some   Game!! "), "some game");
    }

    #[test]
    fn urls_reads_only_http_strings() {
        let ui = json!({"sources": ["https://a/b.json", "ftp://x", 4, " https://c/d.json "]});
        assert_eq!(urls(&ui), vec!["https://a/b.json", "https://c/d.json"]);
    }

    #[test]
    fn a_settings_save_keeps_the_sources_the_core_saved() {
        let url = "https://example.com/a.json";
        // The kinds go with the rest of the meta: the whole blob is copied, so a window
        // saving settings never erases what the player (or detection) made of a source.
        let saved = json!({"sources": [url], "sources_meta": {url: {"name": "Mine", "userProvided": true, "kind": "mods", "kindAuto": "repack"}}});
        let mut ui = json!({"sources": [], "sources_meta": {}, "other": 1});
        keep_sources_in(&mut ui, &saved);
        assert_eq!(ui["sources"], saved["sources"]);
        assert_eq!(ui["sources_meta"], saved["sources_meta"]);
        assert_eq!(ui["other"], 1);
        // Nothing saved either: the window's copy of them goes with it, the rest stays.
        keep_sources_in(&mut ui, &json!({}));
        assert!(ui.get("sources").is_none());
        assert!(ui.get("sources_meta").is_none());
        assert_eq!(ui["other"], 1);
    }

    #[test]
    fn forgetting_a_source_removes_its_cached_copy() {
        let base = std::env::temp_dir().join(format!("recompdeck-forget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let url = "https://example.com/list.json";
        save(&base, url, &list()).unwrap();
        assert!(on_disk(&base, url).is_some());
        forget(&base, url);
        assert!(on_disk(&base, url).is_none());
        // A copy that was never there is not an error.
        forget(&base, url);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn debrid_is_saved_apart_and_cleared_with_no_service() {
        let base = std::env::temp_dir().join(format!("recompdeck-debrid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert!(debrid(&base).is_none());
        set_debrid(&base, "realdebrid", "a-key").unwrap();
        let d = debrid(&base).unwrap();
        assert_eq!((d.service.as_str(), d.key.as_str()), ("realdebrid", "a-key"));
        set_debrid(&base, "", "").unwrap();
        assert!(debrid(&base).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_magnet_no_longer_needs_a_debrid_service_but_debrid_only_sites_do() {
        // Intentional change since the launcher downloads torrents itself: a magnet (and a
        // `.torrent` file) is no longer "needs debrid", while a site only a service reads
        // still is.
        assert!(!needs_debrid("magnet:?xt=urn:btih:abc"));
        assert!(!needs_debrid("https://example.org/game.torrent"));
        assert!(needs_debrid("https://mega.nz/file/abc#k"));
        assert!(needs_debrid("https://1fichier.com/?abc"));
        assert!(!needs_debrid("https://pixeldrain.com/u/abc"));
        assert!(!needs_debrid("https://gofile.io/d/abc"));
    }

    #[test]
    fn host_availability_says_native_hosts_are_usable_without_a_debrid_service() {
        // Unprobed here, so the verdict is Unknown — usable, never condemned.
        let usable = HostAvailability { needs_debrid: false, available: true, state: LinkState::Unknown };
        for uri in ["https://gofile.io/d/abc", "https://pixeldrain.com/u/abc", "https://mediafire.com/file/abc"] {
            assert_eq!(host_availability(uri, false), usable, "{uri}");
            assert_eq!(host_availability(uri, true), usable, "{uri}");
        }
    }

    #[test]
    fn host_availability_says_debrid_only_hosts_wait_for_a_service() {
        let waiting = HostAvailability { needs_debrid: true, available: false, state: LinkState::NeedsDebrid };
        let unlocked = HostAvailability { needs_debrid: true, available: true, state: LinkState::Unknown };
        for uri in ["https://mega.nz/file/abc#k", "https://1fichier.com/?abc", "mega.nz"] {
            assert_eq!(host_availability(uri, false), waiting, "{uri}");
            assert_eq!(host_availability(uri, true), unlocked, "{uri}");
        }
    }

    #[test]
    fn host_availability_says_torrents_and_direct_links_are_usable_without_a_debrid_service() {
        let torrent = HostAvailability { needs_debrid: false, available: true, state: LinkState::Torrent };
        for uri in [
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
            "torrent:0123456789abcdef0123456789abcdef01234567",
            "https://example.org/game.torrent",
        ] {
            assert_eq!(host_availability(uri, false), torrent, "{uri}");
        }
        let direct = HostAvailability { needs_debrid: false, available: true, state: LinkState::Unknown };
        assert_eq!(host_availability("https://example.org/file.zip", false), direct);
    }

    #[test]
    fn an_options_hosts_carry_availability_and_only_the_first_usable_host_of_the_recommended_option_is_recommended() {
        let downloads = vec![
            dl("first", "1 GB", "2024-01-01", &["https://mega.nz/file/a", "https://gofile.io/d/a", "https://gofile.io/d/b", "https://pixeldrain.com/u/a"]),
            dl("second", "1 GB", "2024-01-01", &["https://pixeldrain.com/u/b"]),
        ];
        let out = options_json(&downloads, false, Some(0));
        let options = out.as_array().unwrap();
        // The existing option-level answers are unchanged.
        assert_eq!(options[0]["index"], 0);
        assert_eq!(options[0]["title"], "first");
        assert_eq!(options[0]["sites"], 3);
        assert_eq!(options[0]["needsDebrid"], false);
        assert_eq!(options[0]["recommended"], true);
        assert_eq!(options[1]["recommended"], false);
        // Mega needs a service and none is configured, so it is unavailable and cannot be
        // the recommended host: Gofile, the first usable group, is. Unprobed here, both
        // native hosts read Unknown (selectable) and sort ahead of the debrid-only one.
        let hosts = options[0]["hosts"].as_array().unwrap();
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[0]["host"], "gofile.io");
        assert_eq!(hosts[0]["links"], 2);
        assert_eq!(hosts[0]["needsDebrid"], false);
        assert_eq!(hosts[0]["available"], true);
        assert_eq!(hosts[0]["recommended"], true);
        assert_eq!(hosts[0]["state"], "unknown");
        assert_eq!(hosts[1]["host"], "pixeldrain.com");
        assert_eq!(hosts[1]["needsDebrid"], false);
        assert_eq!(hosts[1]["available"], true);
        assert_eq!(hosts[1]["recommended"], false);
        assert_eq!(hosts[2]["host"], "mega.nz");
        assert_eq!(hosts[2]["links"], 1);
        assert_eq!(hosts[2]["needsDebrid"], true);
        assert_eq!(hosts[2]["available"], false);
        assert_eq!(hosts[2]["recommended"], false);
        assert_eq!(hosts[2]["state"], "needs_debrid");
        // An option that is not the recommended one recommends no host at all.
        assert_eq!(options[1]["hosts"][0]["recommended"], false);
    }

    #[test]
    fn a_recommended_option_with_no_usable_host_recommends_no_host() {
        let downloads = vec![dl("only mega", "1 GB", "", &["https://mega.nz/file/a"])];
        let out = options_json(&downloads, false, Some(0));
        let options = out.as_array().unwrap();
        assert_eq!(options[0]["recommended"], true);
        assert_eq!(options[0]["hosts"][0]["available"], false);
        assert_eq!(options[0]["hosts"][0]["recommended"], false);
    }

    #[test]
    fn an_option_without_a_recommendation_recommends_no_host() {
        let downloads = vec![dl("native", "1 GB", "", &["https://pixeldrain.com/u/a"])];
        let out = options_json(&downloads, false, None);
        let options = out.as_array().unwrap();
        assert_eq!(options[0]["recommended"], false);
        assert_eq!(options[0]["hosts"][0]["available"], true);
        assert_eq!(options[0]["hosts"][0]["recommended"], false);
    }

    #[test]
    fn a_debrid_only_host_is_available_and_recommended_when_a_service_is_configured() {
        let downloads = vec![dl("first", "1 GB", "2024-01-01", &["https://mega.nz/file/a", "https://gofile.io/d/a"])];
        let out = options_json(&downloads, true, Some(0));
        let options = out.as_array().unwrap();
        let hosts = options[0]["hosts"].as_array().unwrap();
        // With a service configured Mega can be used, and as the first usable group of the
        // recommended option it is the recommended host.
        assert_eq!(hosts[0]["host"], "mega.nz");
        assert_eq!(hosts[0]["needsDebrid"], true);
        assert_eq!(hosts[0]["available"], true);
        assert_eq!(hosts[0]["recommended"], true);
        assert_eq!(hosts[1]["available"], true);
        assert_eq!(hosts[1]["recommended"], false);
    }

    #[test]
    fn an_options_magnet_host_is_available_without_a_debrid_service() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let magnet = format!("magnet:?xt=urn:btih:{hash}");
        let downloads = vec![dl("torrent", "1 GB", "2024-01-01", &[&magnet])];
        let out = options_json(&downloads, false, Some(0));
        let options = out.as_array().unwrap();
        // The existing option-level answers are unchanged for a magnet option.
        assert_eq!(options[0]["needsDebrid"], false);
        assert_eq!(options[0]["recommended"], true);
        let hosts = options[0]["hosts"].as_array().unwrap();
        assert_eq!(hosts[0]["host"], format!("torrent:{hash}"));
        assert_eq!(hosts[0]["needsDebrid"], false);
        assert_eq!(hosts[0]["available"], true);
        assert_eq!(hosts[0]["recommended"], true);
    }

    #[test]
    fn an_options_host_says_whether_it_is_a_torrent_and_the_option_names_the_debrid_service() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let magnet = format!("magnet:?xt=urn:btih:{hash}");
        let downloads = vec![dl("mixed", "1 GB", "2024-01-01", &[&magnet, "https://example.org/game.torrent", "https://pixeldrain.com/u/a"])];
        let out = options_json_with_probes(&downloads, true, "Real-Debrid", Some(0), &LinkProbes::new());
        let options = out.as_array().unwrap();
        assert_eq!(options[0]["debridService"], "Real-Debrid");
        let hosts = options[0]["hosts"].as_array().unwrap();
        let by_host = |name: &str| hosts.iter().find(|h| h["host"] == name).unwrap();
        assert_eq!(by_host(&format!("torrent:{hash}"))["torrent"], true);
        assert_eq!(by_host("example.org")["torrent"], true);
        assert_eq!(by_host("pixeldrain.com")["torrent"], false);
        // Without a service the option says so (""), which is how the chooser knows the
        // torrent has only the native road.
        let out = options_json(&downloads, false, Some(0));
        assert_eq!(out.as_array().unwrap()[0]["debridService"], "");
    }

    #[test]
    fn order_groups_puts_the_chosen_host_first_and_keeps_the_rest_in_order() {
        let groups: Vec<(String, Vec<String>)> = vec![
            ("mega.nz".into(), vec!["https://mega.nz/file/a".into()]),
            ("gofile.io".into(), vec!["https://gofile.io/d/a".into()]),
            ("pixeldrain.com".into(), vec!["https://pixeldrain.com/u/a".into()]),
        ];
        let ordered = order_groups(groups.clone(), Some("pixeldrain.com"));
        assert_eq!(
            ordered.iter().map(|(h, _)| h.as_str()).collect::<Vec<_>>(),
            vec!["pixeldrain.com", "mega.nz", "gofile.io"]
        );
        // The chosen group's links ride along with it.
        assert_eq!(ordered[0].1, vec!["https://pixeldrain.com/u/a".to_string()]);
        assert_eq!(order_groups(groups, Some("mega.nz")), vec![
            ("mega.nz".to_string(), vec!["https://mega.nz/file/a".to_string()]),
            ("gofile.io".to_string(), vec!["https://gofile.io/d/a".to_string()]),
            ("pixeldrain.com".to_string(), vec!["https://pixeldrain.com/u/a".to_string()]),
        ]);
    }

    #[test]
    fn order_groups_without_a_chosen_host_keeps_the_order() {
        let groups: Vec<(String, Vec<String>)> = vec![("a.example".into(), vec!["https://a.example/1".into()]), ("b.example".into(), vec!["https://b.example/1".into()])];
        assert_eq!(order_groups(groups.clone(), None), groups);
    }

    #[test]
    fn order_groups_with_an_unknown_host_keeps_the_order() {
        let groups: Vec<(String, Vec<String>)> = vec![("a.example".into(), vec!["https://a.example/1".into()]), ("b.example".into(), vec!["https://b.example/1".into()])];
        assert_eq!(order_groups(groups.clone(), Some("elsewhere.example")), groups);
    }

    #[test]
    fn groups_never_repeat_a_host_label() {
        // `order_groups` moves the one group carrying a label: `groups` cannot hand it two,
        // because links on one site (and spellings of one torrent) merge into one group.
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let magnet_a = format!("magnet:?xt=urn:btih:{hash}&tr=udp://one.example");
        let magnet_b = format!("magnet:?dn=x&xt=urn:btih:{}&tr=udp://two.example", hash.to_uppercase());
        let d = dl("t", "", "", &["https://pixeldrain.com/u/a", "https://pixeldrain.com/u/b", &magnet_a, &magnet_b, "https://gofile.io/d/a"]);
        let labels: Vec<String> = groups(&d).iter().map(|(h, _)| h.clone()).collect();
        assert_eq!(labels, vec!["pixeldrain.com".to_string(), format!("torrent:{hash}"), "gofile.io".to_string()]);
        let mut unique = labels.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), labels.len());
    }

    #[test]
    fn kind_of_reads_the_bytes_not_the_name() {
        let base = std::env::temp_dir().join(format!("recompdeck-kind-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let seven = base.join("game.bin");
        std::fs::write(&seven, [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c, 0, 0]).unwrap();
        assert_eq!(kind_of(&seven), "7z");
        let rar = base.join("other.bin");
        std::fs::write(&rar, b"Rar!\x1a\x07\x00").unwrap();
        assert_eq!(kind_of(&rar), "rar");
        let text = base.join("notes.txt");
        std::fs::write(&text, b"hello").unwrap();
        assert_eq!(kind_of(&text), "");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn gofile_codes_are_said_in_words() {
        assert!(gofile_reason("error-notPremium").contains("debrid"));
        assert!(gofile_reason("error-notFound").contains("gone"));
        assert!(gofile_reason("error-rateLimit").to_lowercase().contains("limiting"));
        assert!(gofile_reason("error-something-new").contains("error-something-new"));
    }

    #[test]
    fn pixeldrain_list_gives_one_link_per_file_in_order() {
        let list = json!({"files": [{"id": "a1"}, {"name": "no id"}, {"id": ""}, {"id": "b2"}]});
        assert_eq!(
            pixeldrain_links(&list),
            vec![
                "https://pixeldrain.com/api/file/a1?download".to_string(),
                "https://pixeldrain.com/api/file/b2?download".to_string(),
            ]
        );
    }

    #[test]
    fn pixeldrain_list_with_no_files_gives_no_links() {
        assert!(pixeldrain_links(&json!({})).is_empty());
        assert!(pixeldrain_links(&json!({"files": []})).is_empty());
    }

    #[test]
    fn gofile_links_are_collected_recursively_and_remote_folders_named() {
        let contents = json!({"data": {"children": {
            "f1": {"id": "f1", "type": "file", "name": "a.zip", "link": "https://x/a.zip"},
            "d1": {"id": "d1", "type": "folder", "name": "sub", "children": {
                "f2": {"id": "f2", "type": "file", "name": "b.zip", "link": "https://x/b.zip"},
                "d2": {"id": "d2", "type": "folder", "name": "deep", "children": {
                    "f3": {"id": "f3", "type": "file", "name": "c.zip", "link": "https://x/c.zip"}
                }}
            }},
            "d3": {"id": "d3", "type": "folder", "name": "remote"}
        }}});
        // A children map has no order of its own, so compare the files as a set.
        let mut links = gofile_links(&contents);
        links.sort();
        assert_eq!(links, vec!["https://x/a.zip", "https://x/b.zip", "https://x/c.zip"]);
        assert_eq!(gofile_folder_ids(&contents), vec!["d3".to_string()]);
    }

    #[test]
    fn gofile_links_stop_at_the_depth_cap() {
        let contents = json!({"data": {"children": {
            "a": {"id": "a", "type": "folder", "children": {
                "b": {"id": "b", "type": "folder", "children": {
                    "c": {"id": "c", "type": "folder", "children": {
                        "d": {"id": "d", "type": "folder", "children": {
                            "f4": {"id": "f4", "type": "file", "link": "https://x/at-depth-4"},
                            "e": {"id": "e", "type": "folder", "children": {
                                "f5": {"id": "f5", "type": "file", "link": "https://x/too-deep"}
                            }}
                        }}
                    }}
                }}
            }}
        }}});
        assert_eq!(gofile_links(&contents), vec!["https://x/at-depth-4".to_string()]);
        assert!(gofile_folder_ids(&contents).is_empty());
    }

    #[test]
    fn gofile_links_stop_at_the_file_cap() {
        let mut children = serde_json::Map::new();
        for i in 0..(GO_MAX_FILES + 1) {
            children.insert(format!("f{i}"), json!({"type": "file", "id": format!("f{i}"), "link": format!("https://x/{i}")}));
        }
        let contents = json!({"data": {"children": children}});
        assert_eq!(gofile_links(&contents).len(), GO_MAX_FILES);
    }

    #[test]
    fn debrid_errors_never_show_the_key() {
        let key = "SECRET-KEY-123";
        for (code, status, msg) in [(401u16, "", String::new()), (429, "", String::new()), (0, "", format!("bad key {key}"))] {
            let said = debrid_reason("realdebrid", code, status, &msg);
            assert!(!said.contains(key) || code == 0, "{said}");
            assert!(said.starts_with("Real-Debrid"));
        }
        assert!(debrid_reason("realdebrid", 401, "", "").contains("API key"));
        assert!(debrid_reason("alldebrid", 429, "", "").to_lowercase().contains("limiting"));
    }

    #[test]
    fn a_debrid_answer_is_read_or_explained() {
        assert_eq!(rd_link(&json!({"download": "https://x/file.zip"})).unwrap(), "https://x/file.zip");
        assert!(rd_link(&json!({"error": "bad", "error_code": 23})).unwrap_err().to_string().contains("traffic"));
        assert!(rd_link(&json!({"error": "something odd"})).unwrap_err().to_string().contains("something odd"));
        assert_eq!(ad_link(&json!({"data": {"link": "https://y/file.7z"}})).unwrap(), "https://y/file.7z");
        assert!(ad_link(&json!({"error": {"code": "LINK_DOWN", "message": "Link seems down"}})).unwrap_err().to_string().contains("Link seems down"));
    }

    #[test]
    fn hosters_come_from_the_service_itself() {
        let rd = json!(["1fichier.com", "Mega.nz", "www.mediafire.com"]);
        let list = hosters_of("realdebrid", &rd);
        assert_eq!(list, vec!["1fichier.com", "mediafire.com", "mega.nz"]);
        let ad = json!({"data": {"hosts": {"Mega": {"domains": ["mega.nz"]}, "Gofile": {"domains": ["gofile.io"]}}}});
        assert_eq!(hosters_of("alldebrid", &ad), vec!["gofile", "gofile.io", "mega", "mega.nz"]);
        let ad2 = json!({"data": {"hosts": [{"domain": "1fichier.com"}, {"name": "Uptobox"}]}});
        assert_eq!(hosters_of("alldebrid", &ad2), vec!["1fichier.com", "uptobox"]);
    }

    #[test]
    fn a_link_is_told_to_be_on_a_service_by_its_site() {
        let hosters = vec!["mega.nz".to_string(), "mediafire.com".to_string()];
        assert!(hoster_in(&hosters, "https://mega.nz/file/abc"));
        assert!(hoster_in(&hosters, "https://www.mediafire.com/file/x"));
        assert!(!hoster_in(&hosters, "https://example.org/file"));
    }

    #[test]
    fn the_sign_in_flow_reads_its_answers() {
        let code = json!({"device_code": "dev", "user_code": "ABCD", "verification_url": "https://real-debrid.com/device", "interval": 5});
        let (device, user, url, interval) = rd_device_code(&code).unwrap();
        assert_eq!((device.as_str(), user.as_str(), interval), ("dev", "ABCD", 5));
        assert!(url.starts_with("https://"));
        assert!(rd_device_code(&json!({"error": "invalid_client"})).is_err());
        assert_eq!(rd_token(&json!({"access_token": "tok", "refresh_token": "ref"})).unwrap(), Some(("tok".into(), "ref".into())));
        assert_eq!(rd_token(&json!({"error": "authorization_pending"})).unwrap(), None);
        assert!(rd_token(&json!({"error": "access_denied"})).is_err());
    }

    // Real-provider checks: they run only where the player put their own key in the environment.
    // Nothing is ever read from the chat or the repository.
    #[tokio::test]
    #[ignore = "needs RECOMPDECK_RD_KEY in the environment"]
    async fn real_realdebrid_says_which_sites_it_takes() {
        let Ok(key) = std::env::var("RECOMPDECK_RD_KEY") else { return };
        let http = reqwest::Client::new();
        let d = Debrid { service: "realdebrid".into(), key, refresh_token: String::new(), client_id: String::new(), client_secret: String::new(), dir: None };
        let list = hosters(&http, &d).await.unwrap();
        assert!(!list.is_empty());
    }

    #[tokio::test]
    #[ignore = "needs RECOMPDECK_AD_KEY in the environment"]
    async fn real_alldebrid_says_which_sites_it_takes() {
        let Ok(key) = std::env::var("RECOMPDECK_AD_KEY") else { return };
        let http = reqwest::Client::new();
        let d = Debrid { service: "alldebrid".into(), key, refresh_token: String::new(), client_id: String::new(), client_secret: String::new(), dir: None };
        let list = hosters(&http, &d).await.unwrap();
        assert!(!list.is_empty());
    }

    #[test]
    fn a_saved_list_is_read_back_with_its_age() {
        let base = std::env::temp_dir().join(format!("recompdeck-sources-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let url = "https://example.com/list.json";
        assert!(on_disk(&base, url).is_none());
        save(&base, url, &list()).unwrap();
        let (data, age) = on_disk(&base, url).unwrap();
        assert!(age < 5);
        assert_eq!(parse(url, &data).len(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn indexed_titles_line_up_with_the_games_they_came_from() {
        let base = std::env::temp_dir().join(format!("recompdeck-indexed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let url = "https://example.com/indexed.json";
        save(&base, url, &json!([{"name": "Some Game (PS2)", "downloads": [{"title": "Some Game", "uris": ["https://example.com/a"]}]}])).unwrap();
        let ui = json!({"sources": [url]});
        for _ in 0..2 {
            // Twice: the second look is served from the kept-apart titles, not rebuilt.
            let mut seen = vec![];
            each_indexed(&base, &ui, |g, label, t| {
                seen.push((g.name.clone(), label.to_string(), t.name.score(&crate::matching::Name::new(&g.name)), t.console));
            });
            assert_eq!(seen, vec![("Some Game (PS2)".to_string(), "example.com".to_string(), 100, Some("ps2"))]);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    fn dl(title: &str, size: &str, date: &str, uris: &[&str]) -> Download {
        Download { title: title.into(), file_size: size.into(), uris: uris.iter().map(|u| u.to_string()).collect(), upload_date: date.into() }
    }

    #[test]
    fn parse_size_reads_hydra_display_sizes() {
        // Binary units, by the convention documented on parse_size.
        let table = [
            ("1.2 GB", 1_288_490_189),
            ("2 GB", 2_147_483_648),
            ("1200 MB", 1_258_291_200),
            ("512 KB", 524_288),
            ("1 TB", 1_099_511_627_776),
            ("1.5GB", 1_610_612_736),
            ("1,5 GB", 1_610_612_736),
            ("900 B", 900),
            ("1234567", 1_234_567),
        ];
        for (text, want) in table {
            assert_eq!(parse_size(text), Some(want), "{text}");
        }
    }

    #[test]
    fn parse_size_is_none_when_there_is_no_size() {
        for text in ["", "  ", "abc", "GB", "-3 GB", "1.2 XB", "999999999999 TB"] {
            assert_eq!(parse_size(text), None, "{text}");
        }
        assert_eq!(size_bytes_of(&dl("x", "", "", &["https://pixeldrain.com/u/a"])), None);
        assert_eq!(size_bytes_of(&dl("x", "0 GB", "", &["https://pixeldrain.com/u/a"])), None);
        assert_eq!(size_bytes_of(&dl("x", "2 GB", "", &["https://pixeldrain.com/u/a"])), Some(2_147_483_648));
    }

    #[test]
    fn size_matches_accepts_the_exact_size() {
        assert!(size_matches(104_857_600, 104_857_600));
    }

    #[test]
    fn size_matches_accepts_a_few_percent_either_way() {
        // 100 MiB listed, 104 / 96 MiB arrived: within the 5% a display size may be off by.
        assert!(size_matches(104_857_600, 109_051_904));
        assert!(size_matches(104_857_600, 100_663_296));
    }

    #[test]
    fn size_matches_refuses_beyond_the_tolerance() {
        // 106 / 94 MiB against 100 MiB listed, and a half-size (truncated) download.
        assert!(!size_matches(104_857_600, 111_149_056));
        assert!(!size_matches(104_857_600, 98_566_144));
        assert!(!size_matches(104_857_600, 52_428_800));
    }

    #[test]
    fn size_matches_has_a_floor_for_small_files() {
        // Under the 2 MiB floor: 2,000,000 bytes off a 1,000,000 listed is within it,
        // 2,100,000 off is past it.
        assert!(size_matches(1_000_000, 3_000_000));
        assert!(!size_matches(1_000_000, 3_100_000));
    }

    #[test]
    fn size_matches_accepts_anything_when_the_size_is_unknown() {
        assert!(size_matches(0, 0));
        assert!(size_matches(0, 999_999_999));
    }

    #[test]
    fn ranking_puts_three_sites_before_ten_parts_on_one_site() {
        let ten_parts = dl("one site", "1 GB", "2026-01-01", &[
            "https://pixeldrain.com/u/0", "https://pixeldrain.com/u/1", "https://pixeldrain.com/u/2", "https://pixeldrain.com/u/3",
            "https://pixeldrain.com/u/4", "https://pixeldrain.com/u/5", "https://pixeldrain.com/u/6", "https://pixeldrain.com/u/7",
            "https://pixeldrain.com/u/8", "https://pixeldrain.com/u/9",
        ]);
        let three_sites = dl("three sites", "1 GB", "2026-01-01", &[
            "https://pixeldrain.com/u/a", "https://gofile.io/d/b", "https://www.mediafire.com/file/c",
        ]);
        assert_eq!(rank_downloads_with_health(&[ten_parts, three_sites], false, &[], None), vec![1, 0]);
    }

    #[test]
    fn ranking_puts_a_native_copy_before_a_magnet_with_no_key() {
        let magnet = dl("magnet", "1 GB", "2026-01-01", &["magnet:?xt=urn:btih:abc"]);
        let native = dl("native", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        assert_eq!(rank_downloads_with_health(&[magnet, native], false, &[], None), vec![1, 0]);
    }

    #[test]
    fn ranking_puts_a_native_copy_before_a_debrid_only_copy_even_with_a_key() {
        let debrid_only = dl("mega", "1 GB", "2026-01-01", &[
            "https://mega.nz/file/a", "https://1fichier.com/?b", "https://rapidgator.net/file/c",
        ]);
        let native = dl("native", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        let hosters = vec!["mega.nz".to_string(), "1fichier.com".to_string(), "rapidgator.net".to_string()];
        assert_eq!(rank_downloads_with_health(&[debrid_only, native], true, &hosters, None), vec![1, 0]);
    }

    #[test]
    fn ranking_keeps_the_first_copy_on_a_perfect_tie() {
        let first = dl("first", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        let second = dl("second", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        assert_eq!(rank_downloads_with_health(&[first, second], false, &[], None), vec![0, 1]);
    }

    #[test]
    fn ranking_puts_a_known_size_before_an_unknown_one() {
        let unknown = dl("unknown size", "", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        let known = dl("known size", "1.2 GB", "2026-01-01", &["https://pixeldrain.com/u/b"]);
        assert_eq!(rank_downloads_with_health(&[unknown, known], false, &[], None), vec![1, 0]);
    }

    #[test]
    fn ranking_uses_the_upload_date_only_as_a_tiebreak() {
        let older = dl("older", "1 GB", "2024-01-01", &["https://pixeldrain.com/u/a"]);
        let newer = dl("newer", "1 GB", "2026-06-01", &["https://pixeldrain.com/u/b"]);
        assert_eq!(rank_downloads_with_health(&[older, newer], false, &[], None), vec![1, 0]);
    }

    #[test]
    fn a_copy_needs_debrid_only_when_no_link_is_readable_alone() {
        // A magnet is readable alone now (native torrent download), so it carries a copy
        // past a debrid-only link; a copy with only debrid-only sites still needs one.
        assert!(!download_needs_debrid(&dl("mega", "", "", &["https://mega.nz/file/a", "magnet:?xt=urn:btih:x"])));
        assert!(download_needs_debrid(&dl("mega", "", "", &["https://mega.nz/file/a"])));
        assert!(!download_needs_debrid(&dl("native", "", "", &["https://pixeldrain.com/u/a"])));
        assert!(!download_needs_debrid(&dl("mixed", "", "", &["https://mega.nz/file/a", "https://gofile.io/d/b"])));
        let one_site = dl("parts", "", "", &["https://pixeldrain.com/u/a", "https://pixeldrain.com/u/b"]);
        assert_eq!(download_sites(&one_site), 1);
        let three = dl("sites", "", "", &["https://pixeldrain.com/u/a", "https://gofile.io/d/b", "https://pixeldrain.com/u/c"]);
        assert_eq!(download_sites(&three), 2);
    }

    #[test]
    fn download_tier_keeps_its_answers() {
        let native = dl("native", "", "", &["https://pixeldrain.com/u/a"]);
        assert_eq!(download_tier(&native, false, &[]), 0);
        let mixed = dl("mixed", "", "", &["https://mega.nz/file/a", "https://gofile.io/d/b"]);
        assert_eq!(download_tier(&mixed, false, &[]), 0);
        let mega = dl("mega", "", "", &["https://mega.nz/file/a"]);
        assert_eq!(download_tier(&mega, false, &[]), 2);
        assert_eq!(download_tier(&mega, true, &[]), 1);
        assert_eq!(download_tier(&mega, true, &["other.example".into()]), 1);
        let magnet = dl("magnet", "", "", &["magnet:?xt=urn:btih:abc"]);
        // Intentional change since the launcher downloads torrents itself: a magnet is
        // tier 1 (the debrid-eligible level) with or without a service, never tier 2.
        assert_eq!(download_tier(&magnet, false, &[]), 1);
        assert_eq!(download_tier(&magnet, true, &[]), 1);
        let torrent_file = dl("torrent file", "", "", &["https://example.org/game.torrent"]);
        assert_eq!(download_tier(&torrent_file, false, &[]), 1);
    }

    #[test]
    fn ranking_puts_a_magnet_before_a_debrid_only_copy_with_no_key() {
        let mega = dl("mega", "1 GB", "2026-01-01", &["https://mega.nz/file/a"]);
        let magnet = dl("magnet", "1 GB", "2026-01-01", &["magnet:?xt=urn:btih:abc"]);
        assert_eq!(rank_downloads_with_health(&[mega, magnet], false, &[], None), vec![1, 0]);
    }

    #[test]
    fn resolve_order_puts_native_first_for_a_native_host_the_service_takes() {
        let hosters = vec!["pixeldrain.com".to_string(), "gofile.io".to_string()];
        assert_eq!(resolve_order("https://pixeldrain.com/u/a", true, &hosters, false), vec![ResolveFirst::Native, ResolveFirst::Debrid]);
        assert_eq!(resolve_order("https://gofile.io/d/a", true, &hosters, false), vec![ResolveFirst::Native, ResolveFirst::Debrid]);
    }

    #[test]
    fn resolve_order_puts_native_first_when_the_service_host_list_is_empty() {
        assert_eq!(resolve_order("https://mediafire.com/file/a", true, &[], false), vec![ResolveFirst::Native, ResolveFirst::Debrid]);
    }

    #[test]
    fn resolve_order_puts_debrid_first_when_only_a_service_can_read_the_link() {
        assert_eq!(resolve_order("https://mega.nz/file/a", true, &["mega.nz".into()], false), vec![ResolveFirst::Debrid]);
        assert_eq!(resolve_order("magnet:?xt=urn:btih:abc", true, &[], false), vec![ResolveFirst::Debrid]);
    }

    #[test]
    fn resolve_order_gives_a_torrent_link_only_the_debrid_step() {
        // The native torrent download is the installer's own step, not a resolver: with a
        // service the order is debrid alone, without one it is empty.
        assert_eq!(resolve_order("magnet:?xt=urn:btih:abc", true, &[], false), vec![ResolveFirst::Debrid]);
        assert_eq!(resolve_order("magnet:?xt=urn:btih:abc", false, &[], false), Vec::<ResolveFirst>::new());
        assert_eq!(resolve_order("https://example.org/game.torrent", true, &[], false), vec![ResolveFirst::Debrid]);
        assert_eq!(resolve_order("https://example.org/game.torrent", false, &[], false), Vec::<ResolveFirst>::new());
    }

    #[test]
    fn resolve_order_puts_debrid_first_for_a_site_the_service_lists() {
        assert_eq!(
            resolve_order("https://example.org/file.zip", true, &["example.org".into()], false),
            vec![ResolveFirst::Debrid, ResolveFirst::Native]
        );
    }

    #[test]
    fn resolve_order_after_a_native_failure_leaves_only_the_debrid_fallback() {
        assert_eq!(resolve_order("https://pixeldrain.com/u/a", true, &[], true), vec![ResolveFirst::Debrid]);
    }

    #[test]
    fn resolve_order_with_no_service_is_native_or_nothing() {
        assert_eq!(resolve_order("https://www.mediafire.com/file/a", false, &[], false), vec![ResolveFirst::Native]);
        assert_eq!(resolve_order("https://mega.nz/file/a", false, &[], false), Vec::<ResolveFirst>::new());
        assert!(is_native_host("https://gofile.io/d/x"));
        assert!(!is_native_host("https://mega.nz/file/x"));
    }

    #[test]
    fn only_404_and_410_say_a_link_is_dead() {
        for code in [200u16, 204, 206, 301] {
            assert_ne!(state_for_status(code), "dead", "{code}");
        }
        assert_eq!(state_for_status(200), "ok");
        assert_eq!(state_for_status(206), "ok");
        assert_eq!(state_for_status(404), "dead");
        assert_eq!(state_for_status(410), "dead");
        for code in [400u16, 401, 403, 405, 429, 500, 502, 503] {
            assert_eq!(state_for_status(code), "unknown", "{code}");
        }
    }

    #[test]
    fn a_resolution_says_dead_only_when_it_says_gone() {
        assert_eq!(resolution_failure_state("Real-Debrid: the file isn't there anymore."), "dead");
        assert_eq!(resolution_failure_state("The Gofile link is gone (deleted or expired)."), "dead");
        assert_eq!(resolution_failure_state("AllDebrid: Link seems down (LINK_DOWN)."), "dead");
        assert_eq!(resolution_failure_state("couldn't connect (timed out)"), "unknown");
        assert_eq!(resolution_failure_state("That site needs a debrid service."), "unknown");
        assert_eq!(resolution_failure_state("error 503"), "unknown");
    }

    #[test]
    fn link_states_from_statuses_only_404_and_410_are_dead() {
        for code in [200u16, 206] {
            assert_eq!(link_state_for_status(code), LinkState::Valid, "{code}");
        }
        assert_eq!(link_state_for_status(404), LinkState::Dead);
        assert_eq!(link_state_for_status(410), LinkState::Dead);
        for code in [400u16, 401, 403, 405, 429, 500, 502, 503] {
            assert_eq!(link_state_for_status(code), LinkState::Unknown, "{code}");
        }
    }

    #[test]
    fn a_confirmed_dead_link_is_off_in_the_next_options_and_its_host_is_not_condemned() {
        // The Kid Icarus case: send.cm answered 404 only once the download
        // started. Recorded once, the next options build shows that link dead
        // and off — while another copy on the same host keeps its own verdict.
        let dead_uri = "https://send.cm/abc123";
        let alive_uri = "https://send.cm/xyz789";
        let mut probes: LinkProbes = Default::default();
        record_check_outcome(&mut probes, dead_uri, "dead", "error 404", 1000);
        record_link_success(&mut probes, alive_uri, 1000);
        record_link_success(&mut probes, "https://pixeldrain.com/u/ok", 1000);
        let downloads = vec![
            dl("kid", "1 GB", "", &[dead_uri, "https://pixeldrain.com/u/ok"]),
            dl("other copy", "1 GB", "", &[alive_uri]),
        ];
        let out = options_json_with_probes(&downloads, false, "", Some(0), &probes);
        let options = out.as_array().unwrap();
        let hosts = options[0]["hosts"].as_array().unwrap();
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0]["host"], "pixeldrain.com");
        assert_eq!(hosts[0]["state"], "valid");
        assert_eq!(hosts[0]["available"], true);
        assert_eq!(hosts[0]["recommended"], true);
        assert_eq!(hosts[1]["host"], "send.cm");
        assert_eq!(hosts[1]["state"], "dead");
        assert_eq!(hosts[1]["stateCode"], 404);
        assert_eq!(hosts[1]["stateReason"], "error 404");
        assert_eq!(hosts[1]["available"], false);
        assert_eq!(hosts[1]["recommended"], false);
        // The other copy on the same host is untouched by the dead marking.
        let other = options[1]["hosts"].as_array().unwrap();
        assert_eq!(other[0]["host"], "send.cm");
        assert_eq!(other[0]["state"], "valid");
        assert_eq!(other[0]["available"], true);
    }

    #[test]
    fn repeated_unknown_answers_never_condemn_a_link() {
        let uri = "https://send.cm/abc123";
        let mut probes: LinkProbes = Default::default();
        record_check_outcome(&mut probes, uri, "unknown", "error 403", 1000);
        record_check_outcome(&mut probes, uri, "unknown", "error 429", 1100);
        record_check_outcome(&mut probes, uri, "unknown", "error 500", 1200);
        assert_eq!(classify_link(uri, false, &probes), LinkState::Unknown);
        let downloads = vec![dl("x", "1 GB", "", &[uri])];
        let out = options_json_with_probes(&downloads, false, "", Some(0), &probes);
        let host = &out.as_array().unwrap()[0]["hosts"][0];
        assert_eq!(host["state"], "unknown");
        assert_eq!(host["available"], true);
        assert_eq!(host["recommended"], true);
    }

    #[test]
    fn a_later_success_clears_a_dead_marking_but_silence_after_it_does_not() {
        let uri = "https://send.cm/abc123";
        let mut probes: LinkProbes = Default::default();
        record_check_outcome(&mut probes, uri, "dead", "error 404", 1000);
        assert_eq!(classify_group(&[uri.to_string()], false, &probes).available, false);
        // A fresh unknown right after the 404 says nothing new: still dead.
        record_check_outcome(&mut probes, uri, "unknown", "error 403", 1100);
        assert_eq!(classify_link(uri, false, &probes), LinkState::Dead);
        // A success — probe or finished download — clears the marking at once.
        record_link_success(&mut probes, uri, 1200);
        assert_eq!(classify_link(uri, false, &probes), LinkState::Valid);
        assert_eq!(classify_group(&[uri.to_string()], false, &probes).available, true);
    }

    #[test]
    fn options_order_valid_then_unknown_then_dead_and_only_dead_is_off() {
        let mut probes: LinkProbes = Default::default();
        record_link_success(&mut probes, "https://pixeldrain.com/u/ok", 1000);
        record_check_outcome(&mut probes, "https://send.cm/gone", "dead", "error 410", 1000);
        let downloads = vec![dl("x", "1 GB", "", &["https://send.cm/gone", "https://www.mediafire.com/file/a", "https://pixeldrain.com/u/ok"])];
        let out = options_json_with_probes(&downloads, false, "", Some(0), &probes);
        let hosts = out.as_array().unwrap()[0]["hosts"].as_array().unwrap();
        let names: Vec<&str> = hosts.iter().map(|h| h["host"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["pixeldrain.com", "www.mediafire.com", "send.cm"]);
        let states: Vec<&str> = hosts.iter().map(|h| h["state"].as_str().unwrap()).collect();
        assert_eq!(states, vec!["valid", "unknown", "dead"]);
        let available: Vec<bool> = hosts.iter().map(|h| h["available"].as_bool().unwrap()).collect();
        assert_eq!(available, vec![true, true, false]);
        assert_eq!(hosts[2]["stateCode"], 410);
    }

    #[test]
    fn one_dead_part_makes_its_group_dead_but_not_the_hosts_other_copy() {
        // A group's links are the parts of one copy: one dead part, no copy
        // from that host. The same host's other copy is a different link.
        let mut probes: LinkProbes = Default::default();
        record_check_outcome(&mut probes, "https://send.cm/part1", "dead", "error 404", 1000);
        record_link_success(&mut probes, "https://send.cm/part2", 1000);
        record_link_success(&mut probes, "https://send.cm/whole", 1000);
        let group = classify_group(&["https://send.cm/part1".into(), "https://send.cm/part2".into()], false, &probes);
        assert_eq!(group.state, LinkState::Dead);
        assert_eq!(group.available, false);
        assert_eq!(group.code, 404);
        let other = classify_group(&["https://send.cm/whole".into()], false, &probes);
        assert_eq!(other.state, LinkState::Valid);
        assert_eq!(other.available, true);
    }

    #[test]
    fn order_groups_with_probes_puts_valid_first_and_never_promotes_a_dead_choice() {
        let mut probes: LinkProbes = Default::default();
        record_link_success(&mut probes, "https://pixeldrain.com/u/ok", 1000);
        record_check_outcome(&mut probes, "https://send.cm/gone", "dead", "error 404", 1000);
        let groups: Vec<(String, Vec<String>)> = vec![
            ("send.cm".into(), vec!["https://send.cm/gone".into()]),
            ("gofile.io".into(), vec!["https://gofile.io/d/a".into()]),
            ("pixeldrain.com".into(), vec!["https://pixeldrain.com/u/ok".into()]),
        ];
        let labels = |gs: &[(String, Vec<String>)]| gs.iter().map(|(h, _)| h.clone()).collect::<Vec<_>>();
        // Graded: valid, then unknown, then dead — even when dead was chosen.
        assert_eq!(
            labels(&order_groups_with_probes(groups.clone(), Some("send.cm"), false, &probes)),
            vec!["pixeldrain.com", "gofile.io", "send.cm"]
        );
        // A live choice still goes first; the rest keep the graded order.
        assert_eq!(
            labels(&order_groups_with_probes(groups.clone(), Some("gofile.io"), false, &probes)),
            vec!["gofile.io", "pixeldrain.com", "send.cm"]
        );
        assert_eq!(
            labels(&order_groups_with_probes(groups.clone(), None, false, &probes)),
            vec!["pixeldrain.com", "gofile.io", "send.cm"]
        );
    }

    #[test]
    fn a_link_known_dead_is_not_reprobed_within_its_window() {
        let now = now_secs();
        let dead_uri = "https://send.cm/gone";
        let mut probes: LinkProbes = Default::default();
        record_check_outcome(&mut probes, dead_uri, "dead", "error 404", now);
        assert!(!link_probe_needs(dead_uri, false, &probes, now + 3600));
        assert!(link_probe_needs(dead_uri, false, &probes, now + PROBE_DEAD_SECS + 1));
        // The next options construction reads that fresh verdict as-is: the link stays
        // off, and no second probe is needed to know it is gone.
        let downloads = vec![dl("dead", "1 GB", "", &[dead_uri])];
        let out = options_json_with_probes(&downloads, false, "", Some(0), &probes);
        let host = &out.as_array().unwrap()[0]["hosts"][0];
        assert_eq!(host["state"], "dead");
        assert_eq!(host["available"], false);
        // Magnets and debrid-only links with no service are never probed.
        assert!(!link_probe_needs("magnet:?xt=urn:btih:abc", false, &probes, now));
        assert!(!link_probe_needs("https://mega.nz/file/a", false, &probes, now));
        assert!(link_probe_needs("https://mega.nz/file/a", true, &probes, now));
        // A fresh valid verdict holds for its own shorter window only.
        record_link_success(&mut probes, "https://pixeldrain.com/u/ok", now);
        assert!(!link_probe_needs("https://pixeldrain.com/u/ok", false, &probes, now + 60));
        assert!(link_probe_needs("https://pixeldrain.com/u/ok", false, &probes, now + PROBE_VALID_SECS + 1));
    }

    #[test]
    fn link_probes_survive_a_save_and_read_and_a_bad_file_reads_as_none() {
        let base = std::env::temp_dir().join(format!("recompdeck-linkhealth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert!(load_link_probes(&base).is_empty());
        let now = now_secs();
        let mut probes: LinkProbes = Default::default();
        record_check_outcome(&mut probes, "https://send.cm/gone", "dead", "error 404", now);
        record_check_outcome(&mut probes, "https://example.org/f.zip", "unknown", "error 403", now);
        save_link_probes(&base, &probes).unwrap();
        let back = load_link_probes(&base);
        assert_eq!(back["https://send.cm/gone"].state, LinkState::Dead);
        assert_eq!(back["https://send.cm/gone"].code, 404);
        assert_eq!(back["https://example.org/f.zip"].state, LinkState::Unknown);
        std::fs::write(link_health_file(&base), b"not json at all").unwrap();
        assert!(load_link_probes(&base).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_install_failure_says_dead_only_when_it_says_gone() {
        assert_eq!(error_link_outcome("The site doesn't have Pack.zip anymore (error 404)."), Some((LinkState::Dead, 404)));
        assert_eq!(error_link_outcome("gone (error 410)"), Some((LinkState::Dead, 410)));
        assert_eq!(error_link_outcome("won't send (error 403)"), Some((LinkState::Unknown, 403)));
        assert_eq!(error_link_outcome("busy (error 503)"), Some((LinkState::Unknown, 503)));
        assert_eq!(error_link_outcome("The Gofile link is gone (deleted or expired)."), Some((LinkState::Dead, 0)));
        assert_eq!(error_link_outcome("example.com took too long to answer"), None);
    }

    #[test]
    fn an_apikey_is_taken_out_of_a_url_in_an_error() {
        let key = "SECRET-KEY-123";
        let url = format!("https://api.alldebrid.com/v4/link/unlock?agent=recompdeck&apikey={key}&link=https://example.org/f.zip");
        let said = redact_apikey(&url, key);
        assert!(!said.contains(key), "{said}");
        assert!(said.contains("apikey=…&link=https://example.org/f.zip"), "{said}");
        let bare = redact_apikey(&format!("bad key {key} here"), key);
        assert_eq!(bare, "bad key … here");
        assert_eq!(redact_apikey("nothing to hide", key), "nothing to hide");
    }

    #[test]
    fn a_refresh_token_cannot_be_used_without_the_client_credentials() {
        let both = json!({"access_token": "tok", "refresh_token": "ref", "client_id": "cid", "client_secret": "sec"});
        assert_eq!(rd_client_credentials(&both), ("cid".to_string(), "sec".to_string()));
        assert!(can_refresh("ref", "cid", "sec"));
        assert!(!can_refresh("ref", "cid", ""));
        assert!(!can_refresh("", "cid", "sec"));
        let plain = json!({"access_token": "tok", "refresh_token": "ref"});
        assert_eq!(rd_client_credentials(&plain), ("".to_string(), "".to_string()));
        assert!(!can_refresh("ref", &rd_client_credentials(&plain).0, &rd_client_credentials(&plain).1));
    }

    #[test]
    fn an_empty_fetched_list_is_not_saved_over_a_good_cache() {
        let url = "https://example.com/list.json";
        assert!(!should_save_cache(url, &json!([])));
        assert!(!should_save_cache(url, &json!({"games": []})));
        assert!(!should_save_cache(url, &json!([{"name": "No links", "downloads": []}])));
        assert!(should_save_cache(url, &list()));
    }

    #[test]
    fn ingesting_a_pasted_list_saves_it_and_lists_the_source_once() {
        let base = std::env::temp_dir().join(format!("recompdeck-ingest-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let url = "https://example.com/pasted.json";
        let pack = json!({"name": "Some Pack", "downloads": [
            {"title": "Game One", "fileSize": "1 GB", "uris": ["https://example.com/a"]},
            {"title": "Game Two", "uris": ["https://example.com/b"]},
        ]});
        let text = pack.to_string();
        let mut ui = json!({});
        for _ in 0..2 {
            // Twice: a second paste replaces the copy, never lists the source twice.
            assert_eq!(ingest_json(&base, url, &text).unwrap(), 2);
            mark_user_provided(&mut ui, url);
            ensure_listed(&mut ui, url);
        }
        assert_eq!(urls(&ui), vec![url]);
        assert!(user_provided(&ui, url));
        let (data, _) = on_disk(&base, url).unwrap();
        assert_eq!(data, pack);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ingesting_text_that_isnt_json_persists_nothing() {
        let base = std::env::temp_dir().join(format!("recompdeck-ingest-notjson-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let url = "https://example.com/pasted.json";
        let err = ingest_json(&base, url, "<html><head><title>Just a moment...</title></head></html>").unwrap_err();
        assert_eq!(err.to_string(), SOURCE_INGEST_NOT_JSON);
        assert!(on_disk(&base, url).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ingesting_a_list_without_a_game_persists_nothing() {
        let base = std::env::temp_dir().join(format!("recompdeck-ingest-nogames-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let url = "https://example.com/pasted.json";
        let text = json!({"name": "No Links", "downloads": [{"title": "No Links", "uris": []}]}).to_string();
        let err = ingest_json(&base, url, &text).unwrap_err();
        assert_eq!(err.to_string(), SOURCE_NO_GAMES);
        assert!(on_disk(&base, url).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ingesting_more_than_the_bound_is_refused_before_reading() {
        let base = std::env::temp_dir().join(format!("recompdeck-ingest-toolarge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let url = "https://example.com/pasted.json";
        let text = "x".repeat(SOURCE_INGEST_MAX_BYTES + 1);
        let err = ingest_json(&base, url, &text).unwrap_err();
        assert_eq!(err.to_string(), SOURCE_INGEST_TOO_LARGE);
        assert!(on_disk(&base, url).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_pasted_source_answers_from_disk_at_any_age_until_a_refresh() {
        let data = list();
        let stale = Some((data.clone(), FRESH + 1000));
        // Pasted by the player: its copy answers however old it is, with no network look.
        assert_eq!(cached_answer(true, false, stale.as_ref()), Some(data.clone()));
        // Refresh is the player's own press: it asks again, however the copy reads.
        assert_eq!(cached_answer(true, true, stale.as_ref()), None);
        // The marker alone, with nothing on disk, never answers: fetch falls through.
        assert_eq!(cached_answer(true, false, None), None);
    }

    #[test]
    fn a_source_never_marked_keeps_the_usual_freshness_rule() {
        let data = list();
        assert_eq!(cached_answer(false, false, Some(&(data.clone(), 0))), Some(data.clone()));
        assert_eq!(cached_answer(false, false, Some(&(data.clone(), FRESH))), None);
        assert_eq!(cached_answer(false, true, Some(&(data.clone(), 0))), None);
    }

    #[test]
    fn a_corrupt_pasted_copy_falls_back_to_the_normal_path() {
        let base = std::env::temp_dir().join(format!("recompdeck-ingest-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(dir(&base)).unwrap();
        let url = "https://example.com/pasted.json";
        std::fs::write(cache_file(&base, url), "not a saved list").unwrap();
        assert!(on_disk(&base, url).is_none());
        assert_eq!(cached_answer(true, false, on_disk(&base, url).as_ref()), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_pasted_mark_defaults_to_false_in_older_settings() {
        let url = "https://example.com/pasted.json";
        let older: Value = serde_json::from_str(&json!({"sources_meta": {url: {"name": "Mine"}}}).to_string()).unwrap();
        assert!(!user_provided(&older, url));
        assert!(!user_provided(&older, "https://example.com/never-marked.json"));
        let mut ui = older.clone();
        mark_user_provided(&mut ui, url);
        let round_tripped: Value = serde_json::from_str(&ui.to_string()).unwrap();
        assert!(user_provided(&round_tripped, url));
        // Marking keeps what the player had already set for the source.
        assert_eq!(meta(&round_tripped, url)["name"], "Mine");
    }

    #[test]
    fn a_refresh_token_is_kept_and_an_old_file_reads_as_none() {
        let base = std::env::temp_dir().join(format!("recompdeck-debrid-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        set_debrid_with_refresh(&base, "realdebrid", "a-key", "a-refresh").unwrap();
        let d = debrid(&base).unwrap();
        assert_eq!((d.key.as_str(), d.refresh_token.as_str()), ("a-key", "a-refresh"));
        // A file saved before refresh tokens were kept: no field, empty token, key intact.
        std::fs::write(debrid_file(&base), serde_json::to_vec(&json!({"service": "realdebrid", "key": "a-key"})).unwrap()).unwrap();
        let d = debrid(&base).unwrap();
        assert_eq!((d.key.as_str(), d.refresh_token.as_str()), ("a-key", ""));
        set_debrid(&base, "", "").unwrap();
        assert!(debrid(&base).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn magnet_hash_reads_a_hex_hash_in_lowercase() {
        assert_eq!(magnet_hash("magnet:?xt=urn:btih:DA39A3EE5E6B4B0D3255BFEF95601890AFD80709&dn=x").as_deref(), Some("da39a3ee5e6b4b0d3255bfef95601890afd80709"));
        assert_eq!(magnet_hash("magnet:?dn=x&xt=urn:btih:0123456789abcdef0123456789abcdef01234567").as_deref(), Some("0123456789abcdef0123456789abcdef01234567"));
    }

    #[test]
    fn magnet_hash_decodes_a_base32_hash() {
        assert_eq!(magnet_hash("magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").as_deref(), Some("0000000000000000000000000000000000000000"));
        assert_eq!(magnet_hash("magnet:?xt=urn:btih:77777777777777777777777777777777").as_deref(), Some("ffffffffffffffffffffffffffffffffffffffff"));
        assert_eq!(magnet_hash("magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").as_deref(), Some("0000000000000000000000000000000000000000"));
    }

    #[test]
    fn magnet_hash_is_none_without_a_readable_hash() {
        assert_eq!(magnet_hash("magnet:?dn=no-hash"), None);
        assert_eq!(magnet_hash("magnet:?xt=urn:btih:abc"), None);
        assert_eq!(magnet_hash("magnet:?xt=urn:btih:zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"), None);
        assert_eq!(magnet_hash("magnet:?xt=urn:btih:88888888888888888888888888888888"), None);
        assert_eq!(magnet_hash("https://example.org/file.zip"), None);
    }

    #[test]
    fn magnets_are_grouped_by_infohash_not_by_tracker() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let a = format!("magnet:?xt=urn:btih:{hash}&tr=udp://one.example");
        let b = format!("magnet:?dn=x&xt=urn:btih:{}&tr=udp://two.example", hash.to_uppercase());
        let other = "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let no_hash = "magnet:?dn=something";
        let d = dl("t", "", "", &[&a, &b, other, no_hash]);
        let groups = groups(&d);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].0, format!("torrent:{hash}"));
        assert_eq!(groups[0].1, vec![a.clone(), b]);
        assert_eq!(groups[1].0, "torrent:0000000000000000000000000000000000000000");
        assert_eq!(groups[2].0, no_hash);
        assert_eq!(groups[2].1, vec![no_hash.to_string()]);
    }

    #[test]
    fn a_torrent_file_link_is_noted_by_its_name() {
        assert!(is_torrent_url("https://example.org/game.torrent"));
        assert!(is_torrent_url("https://example.org/GAME.TORRENT?token=1"));
        assert!(!is_torrent_url("https://example.org/game.zip"));
        assert!(!is_torrent_url("magnet:?xt=urn:btih:abc"));
    }

    #[test]
    fn rd_magnet_id_reads_a_number_or_text() {
        assert_eq!(rd_magnet_id(&json!({"id": 12345})).unwrap(), "12345");
        assert_eq!(rd_magnet_id(&json!({"id": "12345"})).unwrap(), "12345");
        assert!(rd_magnet_id(&json!({"error": "bad magnet", "error_code": 1})).unwrap_err().to_string().contains("bad magnet"));
        assert!(rd_magnet_id(&json!({})).is_err());
    }

    #[test]
    fn rd_torrent_info_reads_files_and_links_defensively() {
        let info = rd_torrent_info(&json!({"status": "downloaded", "files": [{"path": "/a.zip", "size": 3, "link": "https://x/a.zip"}, {"path": "/b.zip"}], "links": ["https://x/a.zip"]}));
        assert_eq!(info.status, "downloaded");
        assert_eq!(info.file_links, vec!["https://x/a.zip".to_string()]);
        assert_eq!(info.links, vec!["https://x/a.zip".to_string()]);
        let empty = rd_torrent_info(&json!({}));
        assert_eq!((empty.status.as_str(), empty.file_links.is_empty(), empty.links.is_empty()), ("", true, true));
    }

    #[test]
    fn rd_poll_decision_follows_the_torrent_status() {
        let at = |status: &str, error: &str| RdTorrentInfo { status: status.into(), file_links: vec![], links: vec![], error: error.into() };
        assert_eq!(rd_poll_decision(&at("magnet_waiting", "")), RdPoll::Wait);
        assert_eq!(rd_poll_decision(&at("queued", "")), RdPoll::Wait);
        assert_eq!(rd_poll_decision(&at("downloading", "")), RdPoll::Wait);
        assert_eq!(rd_poll_decision(&at("waiting_files_selection", "")), RdPoll::SelectFiles);
        assert_eq!(rd_poll_decision(&at("downloaded", "")), RdPoll::Done);
        assert_eq!(rd_poll_decision(&at("error", "no seeds")), RdPoll::Failed("no seeds".into()));
        assert_eq!(rd_poll_decision(&at("error", "")), RdPoll::Failed("that torrent failed".into()));
    }

    #[test]
    fn ad_magnet_id_reads_nested_or_flat_number_or_text() {
        assert_eq!(ad_magnet_id(&json!({"data": {"magnet": {"id": 77}}})).unwrap(), "77");
        assert_eq!(ad_magnet_id(&json!({"data": {"id": "77"}})).unwrap(), "77");
        assert!(ad_magnet_id(&json!({"error": {"code": "BAD", "message": "nope"}})).unwrap_err().to_string().contains("nope"));
        assert!(ad_magnet_id(&json!({"data": {}})).is_err());
    }

    #[test]
    fn ad_magnet_poll_follows_the_torrent_status() {
        let at = |s: &str| json!({"data": {"magnet": {"status": s}}});
        assert_eq!(ad_magnet_poll(&at("uploading")), AdPoll::Wait);
        assert_eq!(ad_magnet_poll(&at("downloading")), AdPoll::Wait);
        assert_eq!(ad_magnet_poll(&at("queued")), AdPoll::Wait);
        assert_eq!(ad_magnet_poll(&at("downloaded")), AdPoll::Done);
        assert_eq!(ad_magnet_poll(&json!({"data": {"status": "downloaded"}})), AdPoll::Done);
        assert_eq!(ad_magnet_poll(&json!({"data": {"magnet": {"status": "error"}}, "error": {"message": "dead torrent"}})), AdPoll::Failed("dead torrent".into()));
        assert_eq!(ad_magnet_poll(&json!({"error": {"message": "bad id"}})), AdPoll::Failed("bad id".into()));
        assert_eq!(ad_magnet_poll(&json!({})), AdPoll::Wait);
    }

    #[test]
    fn ad_magnet_files_give_one_link_per_file() {
        let v = json!({"data": {"files": [{"filename": "a.zip", "link": "https://x/a.zip", "size": 3}, {"filename": "b.zip", "size": 1}]}});
        assert_eq!(ad_magnet_files(&v), vec!["https://x/a.zip".to_string()]);
        assert!(ad_magnet_files(&json!({"data": {}})).is_empty());
    }

    #[test]
    fn a_site_with_two_recent_failures_after_its_last_success_is_sick() {
        let h = HostHealth { first_failure: 900, last_failure: 1000, last_success: 800, failures: 2 };
        assert!(host_is_sick(Some(&h), 1000 + 3600));
    }

    #[test]
    fn one_failure_or_a_success_since_does_not_make_a_site_sick() {
        let one = HostHealth { first_failure: 1000, last_failure: 1000, last_success: 0, failures: 1 };
        assert!(!host_is_sick(Some(&one), 1000));
        let recovered = HostHealth { first_failure: 900, last_failure: 1000, last_success: 1100, failures: 2 };
        assert!(!host_is_sick(Some(&recovered), 1100));
        assert!(!host_is_sick(None, 1000));
    }

    #[test]
    fn failures_older_than_the_window_do_not_make_a_site_sick() {
        let h = HostHealth { first_failure: 900, last_failure: 1000, last_success: 0, failures: 5 };
        assert!(!host_is_sick(Some(&h), 1000 + 8 * 24 * 3600));
    }

    #[test]
    fn recording_a_success_breaks_a_failure_streak() {
        let mut health: HealthMap = Default::default();
        record_health_failure(&mut health, "pixeldrain.com", 100);
        record_health_failure(&mut health, "pixeldrain.com", 200);
        assert_eq!(health["pixeldrain.com"].failures, 2);
        assert_eq!(health["pixeldrain.com"].first_failure, 100);
        record_health_success(&mut health, "pixeldrain.com", 300);
        let h = &health["pixeldrain.com"];
        assert_eq!((h.failures, h.last_success, h.last_failure), (0, 300, 0));
        assert!(!host_is_sick(Some(h), 300));
    }

    #[test]
    fn health_records_survive_a_save_and_read_and_a_bad_file_reads_as_none() {
        let base = std::env::temp_dir().join(format!("recompdeck-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert!(load_health(&base).is_empty());
        let mut health: HealthMap = Default::default();
        record_health_failure(&mut health, "pixeldrain.com", 100);
        record_health_failure(&mut health, "pixeldrain.com", 200);
        record_health_success(&mut health, "gofile.io", 150);
        save_health(&base, &health).unwrap();
        let back = load_health(&base);
        assert_eq!(back["pixeldrain.com"].failures, 2);
        assert_eq!(back["pixeldrain.com"].last_failure, 200);
        assert_eq!(back["gofile.io"].last_success, 150);
        std::fs::write(health_file(&base), b"not json at all").unwrap();
        assert!(load_health(&base).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ranking_demotes_a_copy_whose_every_site_is_sick_inside_its_class() {
        let now = now_secs();
        let mut health: HealthMap = Default::default();
        record_health_failure(&mut health, "pixeldrain.com", now - 100);
        record_health_failure(&mut health, "pixeldrain.com", now - 50);
        let sick = dl("sick", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/abc"]);
        let healthy = dl("ok", "1 GB", "2026-01-01", &["https://gofile.io/d/x"]);
        // Same class, same sites, same size, same date: only the record differs.
        assert_eq!(rank_downloads_with_health(&[sick.clone(), healthy.clone()], false, &[], Some(&health)), vec![1, 0]);
        // No record given: the old order, untouched.
        assert_eq!(rank_downloads_with_health(&[sick.clone(), healthy.clone()], false, &[], None), vec![0, 1]);
    }

    #[test]
    fn ranking_keeps_a_sick_native_copy_before_a_debrid_only_one() {
        let now = now_secs();
        let mut health: HealthMap = Default::default();
        record_health_failure(&mut health, "pixeldrain.com", now - 100);
        record_health_failure(&mut health, "pixeldrain.com", now - 50);
        let sick_native = dl("sick", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/abc"]);
        let magnet = dl("magnet", "1 GB", "2026-01-01", &["magnet:?xt=urn:btih:da39a3ee5e6b4b0d3255bfef95601890afd80709"]);
        // Demotion never crosses class: sick-but-native still beats debrid-only.
        assert_eq!(rank_downloads_with_health(&[magnet, sick_native], false, &[], Some(&health)), vec![1, 0]);
    }

    #[test]
    fn a_copy_with_one_healthy_site_left_is_not_demoted() {
        let now = now_secs();
        let mut health: HealthMap = Default::default();
        record_health_failure(&mut health, "pixeldrain.com", now - 100);
        record_health_failure(&mut health, "pixeldrain.com", now - 50);
        let mixed = dl("mixed", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/abc", "https://gofile.io/d/x"]);
        let healthy = dl("ok", "1 GB", "2026-01-01", &["https://gofile.io/d/y"]);
        // Not every site is sick, so the two-site copy still wins on its sites.
        assert_eq!(rank_downloads_with_health(&[mixed, healthy], false, &[], Some(&health)), vec![0, 1]);
    }

    #[test]
    fn mediafire_folder_links_are_absolute_deduplicated_and_in_order() {
        let html = r#"<a href="https://www.mediafire.com/file/abc123/game.zip/file">a</a>
            <a href="/file/def456/part1.zip/file">b</a>
            <a href="https://www.mediafire.com/file/abc123/game.zip/file">again</a>
            <a href="https://www.mediafire.com/folder/xyz">the folder itself</a>
            <a href='https://www.mediafire.com/file/ghi789/part2.zip/file'>c</a>"#;
        assert_eq!(
            mediafire_folder_links(html),
            vec![
                "https://www.mediafire.com/file/abc123/game.zip/file",
                "https://www.mediafire.com/file/def456/part1.zip/file",
                "https://www.mediafire.com/file/ghi789/part2.zip/file",
            ]
        );
    }

    #[test]
    fn mediafire_folder_links_stop_at_the_cap() {
        let mut html = String::new();
        for i in 0..60 {
            html.push_str(&format!(r#"<a href="/file/f{i}/x.zip/file">x</a>"#));
        }
        assert_eq!(mediafire_folder_links(&html).len(), MF_MAX_FILES);
    }

    fn torrent_info_bytes() -> Vec<u8> {
        let mut info = b"d6:lengthi12345e4:name4:test12:piece lengthi16384e6:pieces20:".to_vec();
        info.extend(0u8..20);
        info.push(b'e');
        info
    }

    #[test]
    fn a_torrent_file_gives_its_magnet_with_the_tracker_encoded() {
        // The info dict above, hand-built: its SHA-1 is the frozen constant python
        // computed over those exact bytes (c5b82ced…e810739).
        let mut data = b"d8:announce36:https://tracker.example.com/announce4:info".to_vec();
        data.extend(torrent_info_bytes());
        data.extend(b"7:created29:RecompDeck fixture 2026-00100e");
        assert_eq!(
            torrent_to_magnet(&data).as_deref(),
            Some("magnet:?xt=urn:btih:c5b82ced7a225937d777e83161e6ad770e810739&tr=https%3A%2F%2Ftracker.example.com%2Fannounce")
        );
    }

    #[test]
    fn a_torrent_file_without_a_tracker_gives_a_plain_magnet() {
        let mut data = b"d4:info".to_vec();
        data.extend(torrent_info_bytes());
        data.push(b'e');
        assert_eq!(torrent_to_magnet(&data).as_deref(), Some("magnet:?xt=urn:btih:c5b82ced7a225937d777e83161e6ad770e810739"));
    }

    #[test]
    fn something_that_is_no_torrent_file_gives_no_magnet() {
        assert_eq!(torrent_to_magnet(b"not a torrent"), None);
        assert_eq!(torrent_to_magnet(b"d4:spam4:eggse"), None);
        assert_eq!(torrent_to_magnet(b"d8:announce3:foo"), None);
    }

    #[test]
    fn a_renewed_token_pair_keeps_the_old_refresh_when_none_is_given() {
        let rotated = json!({"access_token": "new", "refresh_token": "rotated"});
        assert_eq!(rd_refreshed_token(&rotated, "old").unwrap(), ("new".into(), "rotated".into()));
        let kept = json!({"access_token": "new"});
        assert_eq!(rd_refreshed_token(&kept, "old").unwrap(), ("new".into(), "old".into()));
        assert!(rd_refreshed_token(&json!({"error": "invalid_grant"}), "old").is_err());
        assert!(rd_refreshed_token(&json!({}), "old").is_err());
    }

    #[test]
    fn client_credentials_are_kept_and_an_old_file_reads_as_none() {
        let base = std::env::temp_dir().join(format!("recompdeck-debrid-creds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        set_debrid_full(&base, "realdebrid", "a-key", "a-refresh", "an-app-id", "an-app-secret").unwrap();
        let d = debrid(&base).unwrap();
        assert_eq!((d.client_id.as_str(), d.client_secret.as_str()), ("an-app-id", "an-app-secret"));
        assert!(can_refresh(&d.refresh_token, &d.client_id, &d.client_secret));
        // A file saved before credentials were kept: refresh intact, credentials empty.
        std::fs::write(debrid_file(&base), serde_json::to_vec(&json!({"service": "realdebrid", "key": "a-key", "refresh_token": "a-refresh"})).unwrap()).unwrap();
        let d = debrid(&base).unwrap();
        assert_eq!((d.refresh_token.as_str(), d.client_id.as_str(), d.client_secret.as_str()), ("a-refresh", "", ""));
        set_debrid(&base, "", "").unwrap();
        assert!(debrid(&base).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn entry_says_needs_debrid_only_when_every_copy_needs_one() {
        let game = |downloads: Vec<Download>| Game {
            id: "src-x".into(),
            name: "Some Game".into(),
            source: "Example".into(),
            color: String::new(),
            source_url: "https://example.com/list.json".into(),
            downloads,
        };
        let magnet = dl("m", "", "", &["magnet:?xt=urn:btih:da39a3ee5e6b4b0d3255bfef95601890afd80709"]);
        // A magnet-only game no longer says needsDebrid: the launcher downloads it itself.
        let none = json!({});
        assert_eq!(entry(&game(vec![magnet.clone()]), &none)["needsDebrid"], json!(false));
        let mega = dl("mega", "", "", &["https://mega.nz/file/a"]);
        assert_eq!(entry(&game(vec![mega]), &none)["needsDebrid"], json!(true));
        let native = dl("n", "", "", &["https://pixeldrain.com/u/abc"]);
        assert_eq!(entry(&game(vec![magnet, native]), &none)["needsDebrid"], json!(false));
        let mixed = dl("x", "", "", &["https://mega.nz/file/a", "https://pixeldrain.com/u/abc"]);
        assert_eq!(entry(&game(vec![mixed]), &none)["needsDebrid"], json!(false));
        assert_eq!(entry(&game(vec![]), &none)["needsDebrid"], json!(false));
    }

    #[test]
    fn an_entry_carries_its_source_kind() {
        let url = "https://example.com/list.json";
        let game = Game { id: "src-x".into(), name: "Some Game".into(), source: "Example".into(), color: String::new(), source_url: url.into(), downloads: vec![] };
        let ui = json!({"sources_meta": {url: {"kindAuto": "repack"}}});
        assert_eq!(entry(&game, &ui)["source_kind"], json!("repack"));
        // A source with no kind at all: unclassified, null.
        assert_eq!(entry(&game, &json!({}))["source_kind"], json!(null));
    }

    #[test]
    fn detect_kind_maps_the_words_a_list_declares() {
        let url = "https://example.com/list.json";
        // One declaration in any of the five fields names one kind, however it's spelled.
        assert_eq!(detect_kind(&json!({"type": "repack"}), url).as_deref(), Some("repack"));
        assert_eq!(detect_kind(&json!({"kind": "Pre-Installed"}), url).as_deref(), Some("preinstalled"));
        assert_eq!(detect_kind(&json!({"category": "scene"}), url).as_deref(), Some("scene"));
        assert_eq!(detect_kind(&json!({"format": "DRM Free"}), url).as_deref(), Some("drm-free"));
        assert_eq!(detect_kind(&json!({"contentType": "ROMs"}), url).as_deref(), Some("rom"));
        assert_eq!(detect_kind(&json!({"type": "mods"}), url).as_deref(), Some("mods"));
        assert_eq!(detect_kind(&json!({"type": "info-only"}), url).as_deref(), Some("catalog"));
        assert_eq!(detect_kind(&json!({"type": "Mixed"}), url).as_deref(), Some("mixed"));
    }

    #[test]
    fn detect_kind_leaves_an_unknown_or_absent_declaration_unclassified() {
        let url = "https://example.com/list.json";
        // Outside the vocabulary a word names no kind: guessing is the player's job.
        assert_eq!(detect_kind(&json!({"type": "whatever"}), url), None);
        assert_eq!(detect_kind(&json!({"type": "scene release"}), url), None);
        // A name that sounds like a kind is not a declaration: only the five fields say.
        assert_eq!(detect_kind(&json!({"name": "Repack Game", "downloads": []}), url), None);
        // No declaration at all.
        assert_eq!(detect_kind(&list(), url), None);
        assert_eq!(detect_kind(&json!({}), url), None);
        // A declaration that isn't a string says nothing.
        assert_eq!(detect_kind(&json!({"type": 42}), url), None);
    }

    #[test]
    fn detect_kind_reads_a_plainly_named_boolean_flag() {
        let url = "https://example.com/list.json";
        assert_eq!(detect_kind(&json!({"repack": true}), url).as_deref(), Some("repack"));
        assert_eq!(detect_kind(&json!({"preinstalled": true}), url).as_deref(), Some("preinstalled"));
        assert_eq!(detect_kind(&json!({"DRM-Free": true}), url).as_deref(), Some("drm-free"));
        // A flag set to false declares nothing, and an unknown flag says nothing.
        assert_eq!(detect_kind(&json!({"repack": false}), url), None);
        assert_eq!(detect_kind(&json!({"something": true}), url), None);
        // A declared field still comes first over a flag.
        assert_eq!(detect_kind(&json!({"type": "scene", "repack": true}), url).as_deref(), Some("scene"));
    }

    #[test]
    fn a_manual_kind_wins_over_the_detected_one() {
        let url = "https://example.com/list.json";
        let ui = json!({"sources_meta": {url: {"kind": "mods", "kindAuto": "repack"}}});
        assert_eq!(source_kind(&ui, url).as_deref(), Some("mods"));
        assert_eq!(kind_source(&ui, url), Some("manual"));
    }

    #[test]
    fn clearing_the_manual_kind_falls_back_to_the_detected_one() {
        let url = "https://example.com/list.json";
        let mut ui = json!({"sources_meta": {url: {"kind": "mods", "kindAuto": "repack"}}});
        // Clearing in source_meta_set removes the manual key, so the detected kind shows.
        ui["sources_meta"][url].as_object_mut().unwrap().remove("kind");
        assert_eq!(source_kind(&ui, url).as_deref(), Some("repack"));
        assert_eq!(kind_source(&ui, url), Some("auto"));
        // Nothing declared either: the source has no kind.
        ui["sources_meta"][url].as_object_mut().unwrap().remove("kindAuto");
        assert_eq!(source_kind(&ui, url), None);
        assert_eq!(kind_source(&ui, url), None);
    }

    #[test]
    fn a_kind_the_launcher_doesnt_know_reads_as_none() {
        let url = "https://example.com/list.json";
        // Settings from a newer version, or hand-edited: an unknown kind is not shown.
        let ui = json!({"sources_meta": {url: {"kind": "something-new", "kindAuto": "also-new"}}});
        assert_eq!(source_kind(&ui, url), None);
        assert_eq!(kind_source(&ui, url), None);
    }

    #[test]
    fn only_a_busy_or_silent_server_is_worth_one_retry() {
        assert!(is_transient_download_error("The site is getting too many downloads right now (error 429). Try again in a few minutes."));
        assert!(is_transient_download_error("The site had a problem sending Pack.zip (error 503). That's on their side; try again in a bit."));
        assert!(is_transient_download_error("example.com took too long to answer. Try again in a minute."));
        assert!(is_transient_download_error("Couldn't reach example.com. Check your connection, or try again in a minute."));
        assert!(!is_transient_download_error("The site doesn't have Pack.zip anymore (error 404)."));
        assert!(!is_transient_download_error("The site won't send Pack.zip (error 403). It may need you signed in, or it isn't shared."));
        assert!(!is_transient_download_error("Cancelled"));
    }

    #[tokio::test]
    async fn a_cancelled_magnet_wait_answers_cancelled_without_asking() {
        let http = reqwest::Client::new();
        let d = Debrid { service: "realdebrid".into(), key: "a-key".into(), refresh_token: String::new(), client_id: String::new(), client_secret: String::new(), dir: None };
        let cancel = AtomicBool::new(true);
        let err = unlock_magnet(&http, &d, "magnet:?xt=urn:btih:abc", Some(&cancel)).await.unwrap_err();
        assert!(matches!(err, Error::Cancelled));
    }
}
