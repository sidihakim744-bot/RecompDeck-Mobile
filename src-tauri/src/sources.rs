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
/// whether it's shown, and its place in the list. Every field is optional.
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

/// The sources in the player's order (one without a place comes last, in the order it was added).
pub fn ordered(ui: &Value) -> Vec<String> {
    let mut list = urls(ui);
    list.sort_by_key(|u| (meta(ui, u).get("order").and_then(Value::as_u64).unwrap_or(u64::MAX), 0));
    list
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

/// Whether a fetched list may replace the copy on disk: only when it still holds a game.
/// A source that emptied itself (or answered a shape the launcher reads as no games) must
/// not overwrite a good cache, or one bad fetch leaves the catalogue empty until the next
/// successful refresh. The fetched data is still the answer for the call that fetched it.
fn should_save_cache(url: &str, data: &Value) -> bool {
    !parse(url, data).is_empty()
}

fn save(base: &Path, url: &str, data: &Value) -> std::io::Result<()> {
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

/// Fetch a source list (from disk when it's fresh enough and `force` is off). An imported
/// file is read from its path, and read again on every refresh (the player may have edited it).
pub async fn fetch(http: &reqwest::Client, base: &Path, url: &str, force: bool) -> Result<Value, Error> {
    if let Some(path) = local_path(url) {
        let text = std::fs::read_to_string(path).map_err(|e| Error::Msg(format!("Couldn't read {path}: {e}")))?;
        let data: Value = serde_json::from_str(&text).map_err(|e| Error::Msg(format!("That file isn't a list the launcher reads: {e}")))?;
        let _ = save(base, url, &data);
        return Ok(data);
    }
    if !force {
        if let Some((data, age)) = on_disk(base, url) {
            if age < FRESH {
                return Ok(data);
            }
        }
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
    let data: Value = resp.json().await.map_err(|e| Error::Msg(format!("The source isn't a list the launcher reads: {e}")))?;
    let _ = save(base, url, &data);
    Ok(data)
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
    let Ok(meta) = std::fs::metadata(cache_file(base, url)) else { return empty };
    let (Ok(time), len) = (meta.modified(), meta.len()) else { return empty };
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
    let Ok(meta) = std::fs::metadata(cache_file(base, url)) else { return build() };
    let (Ok(time), len) = (meta.modified(), meta.len()) else { return build() };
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
/// stay in the source list, read again when it's installed (source_options).
pub fn entry(g: &Game) -> Value {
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

/// What a `.torrent` file link answers: the launcher installs files, and a torrent
/// file is not one — it has to become a magnet link first (see `unlock_magnet`).
fn torrent_file_error() -> Error {
    Error::Msg("A .torrent file needs its magnet link: open the .torrent file, copy its magnet link, and use that instead.".into())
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

/// How usable one option is before sites or size are weighed: 0 has a group the launcher
/// reads without a debrid key, 1 is debrid-only but a configured service takes it (the
/// same "takes" test the installer uses), 2 is debrid-only with no service to unlock it.
fn download_tier(d: &Download, debrid_active: bool, hosters: &[String]) -> u8 {
    let groups = groups(d);
    let readable = groups.iter().any(|(_, uris)| uris.iter().any(|u| !needs_debrid(u)));
    if readable {
        return 0;
    }
    let takes = |u: &str| hosters.is_empty() || hoster_in(hosters, u) || needs_debrid(u);
    if debrid_active && d.uris.iter().any(|u| takes(u)) {
        1
    } else {
        2
    }
}

/// The order to try one game's download options in, best first, as indices into
/// `downloads`. The core ranks; the window shows this order (and the first entry is the
/// recommended one). Criteria, in order: usable without a key (or unlockable by the
/// configured service) before debrid-only with no key; more distinct sites first; a
/// known size before an unknown one; a newer upload date as a minor tiebreak; the
/// source's own order last, so equal copies keep the order they arrived in.
pub fn rank_downloads(downloads: &[Download], debrid_active: bool, hosters: &[String]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..downloads.len()).collect();
    order.sort_by(|&a, &b| {
        let (x, y) = (&downloads[a], &downloads[b]);
        let tier = download_tier(x, debrid_active, hosters).cmp(&download_tier(y, debrid_active, hosters));
        if tier != std::cmp::Ordering::Equal {
            return tier;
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
    Some(Debrid { service, key, refresh_token })
}

pub fn set_debrid(base: &Path, service: &str, key: &str) -> std::io::Result<()> {
    set_debrid_with_refresh(base, service, key, "")
}

/// Save the service, its key, and the refresh token the sign-in gave ("" when it gave
/// none). Clearing it (no service or no key) also forgets the sealed secret itself, so
/// removing the file is not the only thing standing between the key and whoever reads
/// the credential store next.
pub fn set_debrid_with_refresh(base: &Path, service: &str, key: &str, refresh_token: &str) -> std::io::Result<()> {
    if service.is_empty() || key.is_empty() {
        crate::secret::forget_in("debrid");
        let _ = std::fs::remove_file(debrid_file(base));
        return Ok(());
    }
    std::fs::create_dir_all(dir(base))?;
    // The key goes where the project keeps its other secrets: the OS credential store when
    // there is one, else a file only its owner can read. It's never in the settings file.
    let kept = crate::secret::seal_in("debrid", key).unwrap_or_else(|| key.to_string());
    let bytes = serde_json::to_vec(&json!({"service": service, "key": kept, "refresh_token": refresh_token})).map_err(std::io::Error::other)?;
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
/// it doesn't). The device flow's answers are the only place the launcher ever sees them;
/// nothing here is stored or used to renew a token yet — see `can_refresh`.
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

/// The direct link a debrid service gives for one, or why it didn't.
pub async fn unlock(http: &reqwest::Client, d: &Debrid, uri: &str) -> Result<String, Error> {
    match d.service.as_str() {
        "realdebrid" => {
            let resp = http
                .post("https://api.real-debrid.com/rest/1.0/unrestrict/link")
                .bearer_auth(&d.key)
                .form(&[("link", uri)])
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
            rd_link(&v)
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

/// Is this a site the launcher can't read by itself (so a debrid service is the only way)?
pub fn needs_debrid(uri: &str) -> bool {
    let low = uri.to_lowercase();
    low.starts_with("magnet:") || ["1fichier.com", "mega.nz", "mega.co.nz", "rapidgator.net", "nitroflare.com", "turbobit.net", "katfile.com", "ddownload.com"].iter().any(|h| low.contains(h))
}

/// Whether this link's page is one the launcher reads by itself (PixelDrain, MediaFire,
/// Gofile): the same pages `resolve` below handles natively, named once so the choice of
/// who goes first is made from this, not from a second copy of the site list.
pub fn is_native_host(uri: &str) -> bool {
    let low = uri.to_lowercase();
    low.contains("pixeldrain.com/u/") || low.contains("pixeldrain.com/l/") || low.contains("mediafire.com/") || low.contains("gofile.io/d/")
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
/// service a magnet keeps the error that says one is needed.
pub async fn resolve_with_debrid_cancellable(http: &reqwest::Client, debrid: Option<&Debrid>, hosters: &[String], uri: &str, cancel: Option<&AtomicBool>) -> Result<Vec<String>, Error> {
    if is_magnet(uri) {
        return match debrid {
            Some(d) => unlock_magnet(http, d, uri, cancel).await,
            None => Err(Error::Msg("Torrent links need a debrid service (Settings → Download sources).".into())),
        };
    }
    if is_torrent_url(uri) {
        return Err(torrent_file_error());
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
        let direct = ["https://download", "http://download"].iter().find_map(|_| {
            page.find("href=\"https://download").map(|i| {
                let rest = &page[i + 6..];
                rest[..rest.find('"').unwrap_or(0)].to_string()
            })
        });
        let direct = direct.ok_or_else(|| Error::Msg("MediaFire didn't give a download link (the file may be gone).".into()))?;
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
    fn a_site_only_a_debrid_service_reads_is_known() {
        assert!(needs_debrid("magnet:?xt=urn:btih:abc"));
        assert!(needs_debrid("https://mega.nz/file/abc#k"));
        assert!(needs_debrid("https://1fichier.com/?abc"));
        assert!(!needs_debrid("https://pixeldrain.com/u/abc"));
        assert!(!needs_debrid("https://gofile.io/d/abc"));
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
        let d = Debrid { service: "realdebrid".into(), key, refresh_token: String::new() };
        let list = hosters(&http, &d).await.unwrap();
        assert!(!list.is_empty());
    }

    #[tokio::test]
    #[ignore = "needs RECOMPDECK_AD_KEY in the environment"]
    async fn real_alldebrid_says_which_sites_it_takes() {
        let Ok(key) = std::env::var("RECOMPDECK_AD_KEY") else { return };
        let http = reqwest::Client::new();
        let d = Debrid { service: "alldebrid".into(), key, refresh_token: String::new() };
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
        assert_eq!(rank_downloads(&[ten_parts, three_sites], false, &[]), vec![1, 0]);
    }

    #[test]
    fn ranking_puts_a_native_copy_before_a_magnet_with_no_key() {
        let magnet = dl("magnet", "1 GB", "2026-01-01", &["magnet:?xt=urn:btih:abc"]);
        let native = dl("native", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        assert_eq!(rank_downloads(&[magnet, native], false, &[]), vec![1, 0]);
    }

    #[test]
    fn ranking_puts_a_native_copy_before_a_debrid_only_copy_even_with_a_key() {
        let debrid_only = dl("mega", "1 GB", "2026-01-01", &[
            "https://mega.nz/file/a", "https://1fichier.com/?b", "https://rapidgator.net/file/c",
        ]);
        let native = dl("native", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        let hosters = vec!["mega.nz".to_string(), "1fichier.com".to_string(), "rapidgator.net".to_string()];
        assert_eq!(rank_downloads(&[debrid_only, native], true, &hosters), vec![1, 0]);
    }

    #[test]
    fn ranking_keeps_the_first_copy_on_a_perfect_tie() {
        let first = dl("first", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        let second = dl("second", "1 GB", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        assert_eq!(rank_downloads(&[first, second], false, &[]), vec![0, 1]);
    }

    #[test]
    fn ranking_puts_a_known_size_before_an_unknown_one() {
        let unknown = dl("unknown size", "", "2026-01-01", &["https://pixeldrain.com/u/a"]);
        let known = dl("known size", "1.2 GB", "2026-01-01", &["https://pixeldrain.com/u/b"]);
        assert_eq!(rank_downloads(&[unknown, known], false, &[]), vec![1, 0]);
    }

    #[test]
    fn ranking_uses_the_upload_date_only_as_a_tiebreak() {
        let older = dl("older", "1 GB", "2024-01-01", &["https://pixeldrain.com/u/a"]);
        let newer = dl("newer", "1 GB", "2026-06-01", &["https://pixeldrain.com/u/b"]);
        assert_eq!(rank_downloads(&[older, newer], false, &[]), vec![1, 0]);
    }

    #[test]
    fn a_copy_needs_debrid_only_when_no_link_is_readable_alone() {
        assert!(download_needs_debrid(&dl("mega", "", "", &["https://mega.nz/file/a", "magnet:?xt=urn:btih:x"])));
        assert!(!download_needs_debrid(&dl("native", "", "", &["https://pixeldrain.com/u/a"])));
        assert!(!download_needs_debrid(&dl("mixed", "", "", &["https://mega.nz/file/a", "https://gofile.io/d/b"])));
        let one_site = dl("parts", "", "", &["https://pixeldrain.com/u/a", "https://pixeldrain.com/u/b"]);
        assert_eq!(download_sites(&one_site), 1);
        let three = dl("sites", "", "", &["https://pixeldrain.com/u/a", "https://gofile.io/d/b", "https://pixeldrain.com/u/c"]);
        assert_eq!(download_sites(&three), 2);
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

    #[tokio::test]
    async fn a_cancelled_magnet_wait_answers_cancelled_without_asking() {
        let http = reqwest::Client::new();
        let d = Debrid { service: "realdebrid".into(), key: "a-key".into(), refresh_token: String::new() };
        let cancel = AtomicBool::new(true);
        let err = unlock_magnet(&http, &d, "magnet:?xt=urn:btih:abc", Some(&cancel)).await.unwrap_err();
        assert!(matches!(err, Error::Cancelled));
    }
}
