//! The player's own Steam library, through Steam's public Web API, with the player's own API
//! key. Optional and theirs alone: the key is sealed like the other secrets (secret.rs, the
//! "steam" slot) and this module never logs it, returns it, or puts it in an error — Steam puts
//! it in the request URL, so anything that could repeat that URL is cleaned first.
//!
//! Steam's public API exposes no cloud saves, so none are promised here: this only reads the
//! owned-games list, achievements and store pages. Epic is not here either; the window opens
//! its store itself and collects no identifier for it. GOG has its own module (gog.rs), which
//! reuses the name matching below but connects in a different, experimental way.

use crate::{App, Error};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tauri::State;

type Res<T> = Result<T, Error>;

const API: &str = "https://api.steampowered.com";
const STORE: &str = "https://store.steampowered.com/api/appdetails";

/// A SteamID64: 17 digits. Checked before anything is saved or asked of Steam.
pub fn valid_steam_id(id: &str) -> bool {
    id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit())
}

/// What a `steam_set` call means, decided before any sealing or saving, so the command below
/// can't disagree with itself about a half-filled form: both empty clears, both filled saves,
/// anything in between is refused (saving an id with no key, or a key with no id, would leave
/// a half-connected state the player didn't ask for).
#[derive(Debug, PartialEq)]
enum SetAction {
    Clear,
    Save,
}

fn set_action(key: &str, steam_id: &str) -> Result<SetAction, String> {
    if key.is_empty() && steam_id.is_empty() {
        return Ok(SetAction::Clear);
    }
    if !valid_steam_id(steam_id) {
        return Err("Your SteamID must be exactly 17 digits. It is the long number in your Steam profile URL.".into());
    }
    if key.is_empty() {
        return Err("Paste your Steam API key too — the two are saved together, or both cleared.".into());
    }
    Ok(SetAction::Save)
}

/// The sealed key for one settings object, opened again: the Credential Manager entry on
/// Windows, the stored text itself where there is no credential store (the debrid key's
/// fallback, secret.rs). A sealed value that can't be read back is no key at all, never the
/// sentinel handed to Steam as if it were one.
fn readable_key(ui: &Value) -> Option<String> {
    let stored = ui.get("steam_key").and_then(Value::as_str).unwrap_or("");
    if stored.is_empty() {
        return None;
    }
    if crate::secret::cred_target_for("steam", stored).is_some() {
        return crate::secret::open_in("steam", stored).filter(|k| !k.is_empty());
    }
    Some(stored.to_string())
}

fn steam_id_of(ui: &Value) -> String {
    ui.get("steam_id").and_then(Value::as_str).unwrap_or("").to_string()
}

/// What the window may know: whether Steam is connected, and to which id. Never the key.
fn status_value(ui: &Value) -> Value {
    let steam_id = steam_id_of(ui);
    let connected = readable_key(ui).is_some() && !steam_id.is_empty();
    json!({"connected": connected, "steam_id": steam_id})
}

/// An error text with every trace of the API key taken out (the sources' `redact_apikey` for
/// `apikey=`; Steam's query name is `key=`): the key itself wherever it appears, then any
/// remaining `key=` value cut. A transport error repeats the request URL, key included.
fn clean(text: &str, key: &str) -> String {
    let text = if key.is_empty() { text.to_string() } else { text.replace(key, "…") };
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    loop {
        match rest.find("key=") {
            Some(i) => {
                out.push_str(&rest[..i + 4]);
                out.push('…');
                rest = &rest[i + 4..];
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

/// What an HTTP answer from Steam means, in the player's words. Status only: never the
/// request, never the body (either could carry the key back).
fn http_reason(code: u16) -> String {
    match code {
        401 | 403 => "Steam refused the API key. Check your Steam API key and SteamID in Settings.".into(),
        404 => "Steam doesn't have that.".into(),
        429 => "Steam is limiting requests right now. Try again in a few minutes.".into(),
        500..=599 => "Steam is busy right now. Try again in a minute.".into(),
        _ => format!("Steam answered {code}."),
    }
}

/// One GET to Steam, through `net::send` like every other request, one try with the quick
/// timeout. The URL the gate sees carries no key; the query (with the key, when there is one)
/// rides on the request itself, and every error leaving here is cleaned of it.
async fn get_json(http: &reqwest::Client, url: &str, query: &[(&str, &str)], key: &str) -> Res<Value> {
    let asked = http.get(url).query(query).header("Accept", "application/json").timeout(crate::net::QUICK);
    let resp = crate::net::send(asked, url, true)
        .await
        .map_err(|e| Error::Msg(clean(&format!("Steam couldn't be reached ({e})"), key)))?;
    let code = resp.status().as_u16();
    if !resp.status().is_success() {
        return Err(Error::Msg(http_reason(code)));
    }
    resp.json().await.map_err(|_| Error::Msg("Steam sent something unexpected.".into()))
}

/// The saved key and id, ready to ask Steam with. Either missing (or an id that isn't 17
/// digits any more) is refused here, before any request: Steam would only say no anyway.
fn credentials(st: &State<'_, App>) -> Res<(String, String)> {
    let ui = st.lib.lock().unwrap().settings.ui.clone();
    let steam_id = steam_id_of(&ui);
    let key = readable_key(&ui);
    match (key, valid_steam_id(&steam_id)) {
        (Some(key), true) => Ok((key, steam_id)),
        _ => Err(Error::Msg("Add your Steam API key and SteamID in Settings first.".into())),
    }
}

/// Save (or clear, both fields empty) the player's Steam key and id. The key is sealed into
/// the "steam" slot and only the sentinel is kept in the settings (on a system with no
/// credential store, `seal_in` has nowhere to seal to and the key itself is kept instead,
/// the debrid key's fallback); the id is kept beside it. What comes back says only whether
/// Steam is connected now — never the key.
#[tauri::command(async)]
pub fn steam_set(st: State<'_, App>, key: String, steam_id: String) -> Res<Value> {
    let key = key.trim().to_string();
    let steam_id = steam_id.trim().to_string();
    let action = set_action(&key, &steam_id).map_err(Error::Msg)?;
    let mut l = st.lib.lock().unwrap();
    let mut ui = if l.settings.ui.is_object() { l.settings.ui.clone() } else { json!({}) };
    if action == SetAction::Clear {
        if let Some(obj) = ui.as_object_mut() {
            obj.remove("steam_key");
            obj.remove("steam_id");
        }
    } else {
        let kept = crate::secret::seal_in("steam", &key).unwrap_or_else(|| key.clone());
        ui["steam_key"] = Value::String(kept);
        ui["steam_id"] = Value::String(steam_id);
    }
    l.settings.ui = ui;
    l.save(&st.dir)?;
    if action == SetAction::Clear {
        crate::secret::forget_in("steam");
    }
    Ok(status_value(&l.settings.ui))
}

/// Whether Steam is connected (a readable key and an id are saved), and to which id.
#[tauri::command(async)]
pub fn steam_status(st: State<'_, App>) -> Res<Value> {
    let ui = st.lib.lock().unwrap().settings.ui.clone();
    Ok(status_value(&ui))
}

/// Steam's raw GetOwnedGames answer for the saved account, so `steam_owned` and
/// `steam_matches` ask the same question the same way (the key stays in this one place).
async fn owned_games_json(st: &State<'_, App>) -> Res<Value> {
    let (key, steam_id) = credentials(st)?;
    let url = format!("{API}/IPlayerService/GetOwnedGames/v1/");
    let query = [
        ("key", key.as_str()),
        ("steamid", steam_id.as_str()),
        ("include_appinfo", "true"),
        ("include_played_free_games", "true"),
    ];
    get_json(&st.http, &url, &query, &key).await
}

/// The games on the player's Steam account: hours played, most played first.
#[tauri::command]
pub async fn steam_owned(st: State<'_, App>) -> Res<Value> {
    let v = owned_games_json(&st).await?;
    Ok(parse_owned(&v))
}

/// Which catalog recomps each owned Steam game may belong to, by name alone: every
/// match at or above the suggestion bar, best first. Nothing is downloaded or set up
/// from this — a name, however strong, is only a suggestion the player confirms, and
/// Steam titles carry no console suffix, so no console filter is applied here.
#[tauri::command]
pub async fn steam_matches(st: State<'_, App>) -> Res<Value> {
    let v = owned_games_json(&st).await?;
    let owned = parse_owned(&v);
    let cat = crate::cached_catalog(&st);
    let installed: HashMap<String, String> = st
        .lib
        .lock()
        .unwrap()
        .installed
        .iter()
        .map(|(id, g)| (id.clone(), g.name.clone()))
        .collect();
    tokio::task::spawn_blocking(move || match_owned(&owned, &cat, &installed))
        .await
        .map_err(|e| Error::Msg(e.to_string()))
}

/// One owned game (keyed by whatever id its store gives it) and the recomp its name
/// may belong to. Steam keys these by appid and GOG by product id, but the naming
/// question is the same, so the matching itself lives in one place below.
pub(crate) struct NamedMatch {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) playtime: f64,
    pub(crate) recomp_id: String,
    pub(crate) recomp_name: String,
    pub(crate) score: u32,
    pub(crate) strong: bool,
    pub(crate) field: String,
    pub(crate) query: String,
}

/// Which catalog recomp each owned game may belong to, by name alone: every match at
/// or above the suggestion bar, best first. Pure over the catalog answer and the
/// owned (key, name, playtime) pairs, so it can be tested without asking any store.
/// Each catalog recomp's names are taken apart once, then every owned title is
/// compared with them; no console filter is applied, as store titles carry none.
pub(crate) fn match_named(
    owned: &[(String, String, f64)],
    catalog: &Value,
    installed: &HashMap<String, String>,
) -> Vec<NamedMatch> {
    let Some(apps) = catalog.get("apps").and_then(Value::as_array) else { return vec![] };
    let mut recomp_queries: Vec<(String, String, crate::matching::Queries)> = vec![];
    let mut seen: std::collections::HashSet<String> = Default::default();
    for entry in apps {
        let id = str_of(entry, "id").to_string();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let display = installed
            .get(&id)
            .filter(|n| !n.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| str_of(entry, "name").to_string());
        let queries = crate::matching::Queries::new(&crate::matching::recomp_name_queries(entry, &display));
        if queries.is_empty() {
            continue;
        }
        recomp_queries.push((id, display, queries));
    }
    if recomp_queries.is_empty() {
        return vec![];
    }
    let mut out: Vec<NamedMatch> = vec![];
    for (key, name, playtime) in owned {
        if key.trim().is_empty() || name.trim().is_empty() {
            continue;
        }
        let title = crate::matching::Name::new(name);
        for (recomp_id, recomp_name, queries) in &recomp_queries {
            let Some(hit) = queries.match_title(&title) else { continue };
            out.push(NamedMatch {
                key: key.clone(),
                name: name.clone(),
                playtime: *playtime,
                recomp_id: recomp_id.clone(),
                recomp_name: recomp_name.clone(),
                score: hit.points,
                strong: hit.points >= crate::matching::NAME_STRONG_MIN,
                field: hit.field,
                query: hit.query,
            });
        }
    }
    // Most alike first, then most played, then by recomp and key, so the order is
    // the same every time whatever the store's own list order was.
    out.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.playtime.partial_cmp(&a.playtime).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.recomp_name.cmp(&b.recomp_name))
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

/// `steam_matches`' work, apart from asking Steam and reading the catalog file: the
/// generic matching above, dressed back in Steam's shape (numeric appid, and the
/// numeric tie-break the window's tests and list order have always used).
fn match_owned(owned: &Value, catalog: &Value, installed: &HashMap<String, String>) -> Value {
    let pairs: Vec<(String, String, f64)> = owned
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let appid = u64_of(g, "appid")?;
            let playtime = g.get("playtime_hours").and_then(Value::as_f64).unwrap_or(0.0);
            Some((appid.to_string(), str_of(g, "name").to_string(), playtime))
        })
        .collect();
    let mut hits = match_named(&pairs, catalog, installed);
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.playtime.partial_cmp(&a.playtime).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.recomp_name.cmp(&b.recomp_name))
            .then_with(|| a.key.parse::<u64>().unwrap_or(0).cmp(&b.key.parse::<u64>().unwrap_or(0)))
    });
    Value::Array(
        hits.into_iter()
            .map(|h| {
                json!({
                    "appid": h.key.parse::<u64>().unwrap_or(0),
                    "name": h.name,
                    "recomp_id": h.recomp_id,
                    "recomp_name": h.recomp_name,
                    "score": h.score,
                    "strong": h.strong,
                    "field": h.field,
                    "query": h.query,
                })
            })
            .collect(),
    )
}

/// Where a Steam game is installed on this PC, if it is: the answer the recomp's setup
/// then confirms as its copy (the window only records it as the player's chosen copy).
/// Read-only: Steam's own library list and the game's manifest, nothing written.
#[tauri::command]
pub fn steam_install_dir(appid: u64) -> Res<Value> {
    let Some(steam) = crate::shortcuts::steam_dir() else {
        return Err(Error::Msg("Steam isn't installed on this PC.".into()));
    };
    match install_dir_under(&steam, appid) {
        Some(dir) => Ok(json!({"dir": dir.to_string_lossy()})),
        None => Err(Error::Msg(format!(
            "Steam game {appid} isn't installed here. Install it in Steam first, then try again."
        ))),
    }
}

/// The install folder of one game under a Steam root, from its manifest, if Steam has
/// one for it here: `steamapps/common/<installdir>`.
fn install_dir_in_library(root: &Path, appid: u64) -> Option<PathBuf> {
    let manifest = root.join("steamapps").join(format!("appmanifest_{appid}.acf"));
    let name = installdir_of(&std::fs::read_to_string(manifest).ok()?)?;
    // The manifest names a folder under common/, never a path: anything with a
    // separator in it (either kind, on every system) is not a folder Steam named.
    if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return None;
    }
    Some(root.join("steamapps").join("common").join(&name))
}

/// One Steam root's own folder first, then every library Steam lists for this PC
/// (`libraryfolders.vdf`), for the first whose manifest holds the game.
fn install_dir_under(steam: &Path, appid: u64) -> Option<PathBuf> {
    let mut roots = vec![steam.to_path_buf()];
    let list = steam.join("steamapps").join("libraryfolders.vdf");
    if let Ok(text) = std::fs::read_to_string(list) {
        for p in library_paths(&text) {
            let root = PathBuf::from(p);
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    roots.into_iter().find_map(|r| install_dir_in_library(&r, appid))
}

/// The strings a VDF file holds, in order, with its escapes folded (`\\` is one
/// backslash in a Windows path, `\"` a quote inside a name).
fn vdf_strings(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut s = String::new();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        s.push(next);
                    }
                }
                '"' => break,
                other => s.push(other),
            }
        }
        out.push(s);
    }
    out
}

/// The library folders a `libraryfolders.vdf` lists: each entry's `path` in the
/// current format, or — in the old one, with no `path` keys — the folder a numeric
/// key points at.
pub(crate) fn library_paths(text: &str) -> Vec<String> {
    let tokens = vdf_strings(text);
    let mut out: Vec<String> = vec![];
    fn push(out: &mut Vec<String>, p: &str) {
        let p = p.trim();
        if !p.is_empty() && !out.iter().any(|x| x == p) {
            out.push(p.to_string());
        }
    }
    for pair in tokens.windows(2) {
        if pair[0].eq_ignore_ascii_case("path") {
            push(&mut out, &pair[1]);
        }
    }
    if out.is_empty() {
        for pair in tokens.windows(2) {
            let key_is_number = !pair[0].is_empty() && pair[0].bytes().all(|b| b.is_ascii_digit());
            let looks_like_path = pair[1].contains('\\') || pair[1].starts_with('/');
            if key_is_number && looks_like_path {
                push(&mut out, &pair[1]);
            }
        }
    }
    out
}

/// A manifest's `installdir`: the folder under `steamapps/common` holding the game.
fn installdir_of(text: &str) -> Option<String> {
    let tokens = vdf_strings(text);
    tokens.windows(2).find(|p| p[0].eq_ignore_ascii_case("installdir")).and_then(|p| (!p[1].trim().is_empty()).then(|| p[1].clone()))
}

/// One game's achievements for the player: how many are unlocked, each with its readable
/// name and picture from the game's schema. A game with no achievements (or a private
/// profile) answers cleanly with none; a refused or unreachable Steam is an error.
#[tauri::command]
pub async fn steam_achievements(st: State<'_, App>, appid: u64) -> Res<Value> {
    let (key, steam_id) = credentials(&st)?;
    let app = appid.to_string();
    let player_url = format!("{API}/ISteamUserStats/GetPlayerAchievements/v1/");
    let player_query = [("key", key.as_str()), ("steamid", steam_id.as_str()), ("appid", app.as_str())];
    let player = get_json(&st.http, &player_url, &player_query, &key).await?;
    if player_entries(&player).is_empty() {
        return Ok(parse_achievements(&player, &Value::Null));
    }
    let schema_url = format!("{API}/ISteamUserStats/GetSchemaForGame/v2/");
    let schema_query = [("key", key.as_str()), ("appid", app.as_str())];
    let schema = get_json(&st.http, &schema_url, &schema_query, &key).await?;
    Ok(parse_achievements(&player, &schema))
}

/// One game's store page: its description, trailers and screenshots. No key is sent for
/// this (the store page is public); an unknown game id is a clear error.
#[tauri::command]
pub async fn steam_store(st: State<'_, App>, appid: u64) -> Res<Value> {
    let url = STORE.to_string();
    let app = appid.to_string();
    let query = [("appids", app.as_str())];
    let v = get_json(&st.http, &url, &query, "").await?;
    parse_appdetails(&v, appid).map_err(Error::Msg)
}

fn u64_of(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(|x| x.as_u64().or_else(|| x.as_i64().filter(|n| *n >= 0).map(|n| n as u64)))
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn http_url(s: &str) -> Option<String> {
    if s.starts_with("https://") || s.starts_with("http://") {
        Some(s.to_string())
    } else {
        None
    }
}

fn icon_url(appid: u64, hash: &str) -> Option<String> {
    if hash.is_empty() || hash.contains('/') || hash.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    Some(format!("https://media.steampowered.com/steamcommunity/public/images/apps/{appid}/{hash}.jpg"))
}

/// GetOwnedGames' answer to the window's list: playtime converted to hours (one decimal),
/// the full cover-icon URL built from the hash Steam gives, most played first, then by name.
/// Anything that isn't that shape — a private profile's empty answer, a field gone missing —
/// reads as no games or a plain entry, never a panic.
fn parse_owned(v: &Value) -> Value {
    let games = v.pointer("/response/games").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut owned: Vec<(u64, Value)> = vec![];
    for g in &games {
        let Some(appid) = u64_of(g, "appid") else { continue };
        let minutes = u64_of(g, "playtime_forever").unwrap_or(0);
        let hours = ((minutes as f64 / 60.0) * 10.0).round() / 10.0;
        let item = json!({
            "appid": appid,
            "name": str_of(g, "name"),
            "playtime_hours": hours,
            "icon": icon_url(appid, str_of(g, "img_icon_url")),
        });
        owned.push((minutes, item));
    }
    owned.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1["name"].as_str().cmp(&b.1["name"].as_str())));
    Value::Array(owned.into_iter().map(|(_, item)| item).collect())
}

/// The player's achievement entries, or none when Steam answered without them (a game with
/// no achievements, a private profile): the caller reads that as an empty list, not an error.
fn player_entries(player: &Value) -> Vec<Value> {
    player.pointer("/playerstats/achievements").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn achieved(v: &Value) -> bool {
    match v.get("achieved") {
        Some(x) => x.as_bool().unwrap_or_else(|| x.as_i64().is_some_and(|n| n != 0) || x.as_u64().is_some_and(|n| n != 0)),
        None => false,
    }
}

/// The game's schema by its api name: the readable name (the schema's display name, else its
/// own name field) and the picture, https only — a downgraded picture is no picture.
fn schema_names(schema: &Value) -> HashMap<String, (String, Option<String>)> {
    let mut names = HashMap::new();
    let list = schema.pointer("/game/achievements").and_then(Value::as_array);
    for a in list.iter().flat_map(|l| l.iter()) {
        let api = str_of(a, "name");
        if api.is_empty() {
            continue;
        }
        let display = str_of(a, "displayName");
        let readable = if !display.is_empty() { display } else { api }.to_string();
        let icon = str_of(a, "icon");
        let icon = if icon.starts_with("https://") { Some(icon.to_string()) } else { None };
        names.insert(api.to_string(), (readable, icon));
    }
    names
}

/// Player achievements dressed with the schema's names and pictures: counts from the player's
/// own list, so no player stats at all is an honest zero (the schema alone says nothing about
/// this player), and an achievement the schema doesn't know keeps its api name.
fn parse_achievements(player: &Value, schema: &Value) -> Value {
    let names = schema_names(schema);
    let mut items = vec![];
    let mut unlocked = 0;
    for a in player_entries(player) {
        let api = str_of(&a, "apiname").to_string();
        if api.is_empty() {
            continue;
        }
        let done = achieved(&a);
        if done {
            unlocked += 1;
        }
        let (name, icon) = match names.get(&api) {
            Some((readable, icon)) => (readable.clone(), icon.clone()),
            None => (api, None),
        };
        items.push(json!({"name": name, "unlocked": done, "icon": icon}));
    }
    json!({"unlocked": unlocked, "total": items.len(), "items": items})
}

/// appdetails' answer for one game to the window's page: the trailer's best ("max") video
/// with its poster, and the screenshots thumbnails-first. Fields Steam leaves out read as
/// empty; a game Steam doesn't know (no entry, or `success` false) is a clear error.
fn parse_appdetails(v: &Value, appid: u64) -> Result<Value, String> {
    let entry = v.get(&appid.to_string());
    let data = entry.filter(|e| e.get("success").and_then(Value::as_bool).unwrap_or(false)).and_then(|e| e.get("data"));
    let Some(data) = data.filter(|d| d.is_object()) else {
        return Err(format!("Steam doesn't have a game with id {appid}."));
    };
    let movies: Vec<Value> = data
        .get("movies")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(movie_item).collect())
        .unwrap_or_default();
    let screenshots: Vec<Value> = data
        .get("screenshots")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(screenshot_item).collect())
        .unwrap_or_default();
    Ok(json!({
        "name": str_of(data, "name"),
        "short_description": str_of(data, "short_description"),
        "movies": movies,
        "screenshots": screenshots,
    }))
}

fn movie_item(m: &Value) -> Option<Value> {
    let mp4 = m.get("mp4");
    let best = match mp4 {
        Some(x) if x.is_object() => str_of(x, "max"),
        Some(x) => x.as_str().unwrap_or(""),
        None => "",
    };
    let mp4 = http_url(best)?;
    Some(json!({"name": str_of(m, "name"), "mp4": mp4, "poster": http_url(str_of(m, "thumbnail"))}))
}

fn screenshot_item(s: &Value) -> Option<Value> {
    let thumb = http_url(str_of(s, "thumb"));
    let full = http_url(str_of(s, "path_full"));
    if thumb.is_none() && full.is_none() {
        return None;
    }
    Some(json!({"thumb": thumb, "full": full}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "76561198000000000";

    #[test]
    fn a_steam_id_is_17_digits() {
        assert!(valid_steam_id(ID));
        assert!(!valid_steam_id("7656119800000000"));
        assert!(!valid_steam_id("765611980000000000"));
        assert!(!valid_steam_id("7656119800000000a"));
        assert!(!valid_steam_id(""));
    }

    #[test]
    fn steam_set_clears_only_when_both_fields_are_empty() {
        assert_eq!(set_action("", ""), Ok(SetAction::Clear));
        assert_eq!(set_action("a-key", ID), Ok(SetAction::Save));
    }

    #[test]
    fn steam_set_refuses_a_bad_id_or_a_half_filled_form() {
        assert!(set_action("a-key", "123").unwrap_err().contains("17 digits"));
        assert!(set_action("a-key", "").unwrap_err().contains("17 digits"));
        assert!(set_action("", ID).unwrap_err().contains("API key"));
    }

    #[test]
    fn status_is_connected_only_with_a_key_and_an_id() {
        let both = json!({"steam_key": "a-plain-key", "steam_id": ID});
        assert_eq!(status_value(&both), json!({"connected": true, "steam_id": ID}));
        let key_only = json!({"steam_key": "a-plain-key"});
        assert_eq!(status_value(&key_only), json!({"connected": false, "steam_id": ""}));
        let id_only = json!({"steam_id": ID});
        assert_eq!(status_value(&id_only), json!({"connected": false, "steam_id": ID}));
    }

    #[test]
    fn status_never_hands_the_key_back() {
        let ui = json!({"steam_key": "SECRET-KEY-123", "steam_id": ID});
        let said = status_value(&ui).to_string();
        assert!(!said.contains("SECRET-KEY-123"), "{said}");
    }

    #[test]
    fn owned_games_sort_by_playtime_then_name_with_hours_and_icons() {
        let v = json!({"response": {"games": [
            {"appid": 20, "name": "Beta", "playtime_forever": 90, "img_icon_url": "bbb"},
            {"appid": 10, "name": "Alpha", "playtime_forever": 600, "img_icon_url": "aaa"},
            {"appid": 30, "name": "Aardvark", "playtime_forever": 90},
            {"name": "No id", "playtime_forever": 9999},
        ]}});
        let list = parse_owned(&v);
        let names: Vec<&str> = list.as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Alpha", "Aardvark", "Beta"]);
        assert_eq!(list[0]["playtime_hours"], json!(10.0));
        assert_eq!(list[1]["playtime_hours"], json!(1.5));
        assert_eq!(list[0]["icon"], json!("https://media.steampowered.com/steamcommunity/public/images/apps/10/aaa.jpg"));
        assert_eq!(list[1]["icon"], Value::Null);
    }

    #[test]
    fn steam_matches_finds_a_recomp_by_the_original_games_name() {
        // The Witcher fixture matching.rs already pins: an edition suffix folds out, so
        // "Game of the Year Edition" still scores 100 and reads as a strong suggestion.
        let catalog = json!({"apps": [
            {"id": "witcher3", "name": "A Witcher Recomp", "game": "Witcher 3 Wild Hunt - Game of the Year Edition"},
            {"id": "other", "name": "Unrelated", "game": "A Completely Different Game"},
        ]});
        let owned = json!([
            {"appid": 292030, "name": "The Witcher 3: Wild Hunt", "playtime_hours": 12.0},
            {"appid": 999, "name": "Nothing Like Either", "playtime_hours": 1.0},
        ]);
        let got = match_owned(&owned, &catalog, &HashMap::new());
        assert_eq!(got.as_array().unwrap().len(), 1);
        assert_eq!(got[0]["appid"], json!(292030));
        assert_eq!(got[0]["recomp_id"], json!("witcher3"));
        assert_eq!(got[0]["recomp_name"], json!("A Witcher Recomp"));
        assert_eq!(got[0]["score"], json!(100));
        assert_eq!(got[0]["strong"], json!(true));
        assert_eq!(got[0]["field"], json!("game"));
    }

    #[test]
    fn steam_matches_keeps_a_weak_name_but_never_calls_it_strong() {
        // Resident Evil 4 against 2: two of three words agree (66), above the suggestion
        // bar but below the strong one, so it is offered as a weak match only.
        let catalog = json!({"apps": [
            {"id": "re2", "name": "RE2 Recomp", "game": "Resident Evil 2"},
        ]});
        let owned = json!([
            {"appid": 41870, "name": "Resident Evil 4", "playtime_hours": 3.0},
        ]);
        let got = match_owned(&owned, &catalog, &HashMap::new());
        assert_eq!(got.as_array().unwrap().len(), 1);
        assert_eq!(got[0]["score"], json!(66));
        assert_eq!(got[0]["strong"], json!(false));
    }

    #[test]
    fn steam_matches_drops_names_below_the_suggestion_bar() {
        let catalog = json!({"apps": [
            {"id": "re2", "name": "RE2 Recomp", "game": "Resident Evil 2"},
        ]});
        let owned = json!([
            {"appid": 1, "name": "Resident Chronicles Alpha Beta Gamma", "playtime_hours": 3.0},
        ]);
        // Only "Resident" is shared: one of the shorter name's three words, under the 50 bar.
        assert_eq!(match_owned(&owned, &catalog, &HashMap::new()), json!([]));
        assert_eq!(match_owned(&json!([]), &catalog, &HashMap::new()), json!([]));
        assert_eq!(match_owned(&owned, &json!({}), &HashMap::new()), json!([]));
    }

    #[test]
    fn steam_matches_sort_by_score_then_playtime() {
        let catalog = json!({"apps": [
            {"id": "quest", "name": "Quest Recomp", "game": "Original Quest Alpha Beta"},
        ]});
        let owned = json!([
            {"appid": 10, "name": "Original Quest Zeta", "playtime_hours": 1.0},
            {"appid": 20, "name": "Original Quest Alpha Beta", "playtime_hours": 2.0},
            {"appid": 30, "name": "Original Quest Zeta", "playtime_hours": 9.0},
        ]);
        let got = match_owned(&owned, &catalog, &HashMap::new());
        let appids: Vec<u64> = got.as_array().unwrap().iter().map(|g| g["appid"].as_u64().unwrap()).collect();
        // 100 (appid 20) first, then the two weak 66s by playtime (30 before 10).
        assert_eq!(appids, [20, 30, 10]);
    }

    #[test]
    fn owned_games_without_the_list_read_as_none() {
        assert_eq!(parse_owned(&json!({"response": {}})), json!([]));
        assert_eq!(parse_owned(&Value::Null), json!([]));
        assert_eq!(parse_owned(&json!({"response": {"games": "nope"}})), json!([]));
    }

    #[test]
    fn achievements_take_their_readable_names_and_counts() {
        let player = json!({"playerstats": {"achievements": [
            {"apiname": "WIN_ONE", "achieved": 1},
            {"apiname": "WIN_TEN", "achieved": 0},
            {"apiname": "MYSTERY", "achieved": 1},
        ]}});
        let schema = json!({"game": {"achievements": [
            {"name": "WIN_ONE", "displayName": "Win one game", "icon": "https://cdn.example/one.jpg"},
            {"name": "WIN_TEN", "displayName": "Win ten games", "icon": "http://cdn.example/ten.jpg"},
        ]}});
        let got = parse_achievements(&player, &schema);
        assert_eq!(got["unlocked"], json!(2));
        assert_eq!(got["total"], json!(3));
        assert_eq!(got["items"][0], json!({"name": "Win one game", "unlocked": true, "icon": "https://cdn.example/one.jpg"}));
        assert_eq!(got["items"][1], json!({"name": "Win ten games", "unlocked": false, "icon": Value::Null}));
        assert_eq!(got["items"][2], json!({"name": "MYSTERY", "unlocked": true, "icon": Value::Null}));
    }

    #[test]
    fn achievements_without_player_stats_are_an_empty_list() {
        let empty = json!({"unlocked": 0, "total": 0, "items": []});
        assert_eq!(parse_achievements(&json!({}), &json!({})), empty);
        assert_eq!(parse_achievements(&json!({"playerstats": {"success": false}}), &json!({})), empty);
        assert_eq!(parse_achievements(&Value::Null, &Value::Null), empty);
    }

    #[test]
    fn appdetails_gives_the_best_movie_and_the_screenshots() {
        let v = json!({"730": {"success": true, "data": {
            "name": "Counter-Strike 2",
            "short_description": "Terrorists versus counter-terrorists.",
            "movies": [
                {"name": "Launch", "thumbnail": "https://cdn.example/poster.jpg", "mp4": {"480": "https://cdn.example/small.mp4", "max": "https://cdn.example/big.mp4"}},
                {"name": "No max", "mp4": {"480": "https://cdn.example/small.mp4"}},
            ],
            "screenshots": [
                {"thumb": "https://cdn.example/t.jpg", "path_full": "https://cdn.example/f.jpg"},
                {"thumb": "ftp://cdn.example/t.jpg", "path_full": "https://cdn.example/only-full.jpg"},
            ],
        }}});
        let got = parse_appdetails(&v, 730).unwrap();
        assert_eq!(got["name"], json!("Counter-Strike 2"));
        assert_eq!(got["short_description"], json!("Terrorists versus counter-terrorists."));
        assert_eq!(got["movies"], json!([{"name": "Launch", "mp4": "https://cdn.example/big.mp4", "poster": "https://cdn.example/poster.jpg"}]));
        assert_eq!(got["screenshots"][0], json!({"thumb": "https://cdn.example/t.jpg", "full": "https://cdn.example/f.jpg"}));
        assert_eq!(got["screenshots"][1], json!({"thumb": Value::Null, "full": "https://cdn.example/only-full.jpg"}));
    }

    #[test]
    fn appdetails_tolerates_the_fields_steam_leaves_out() {
        let v = json!({"730": {"success": true, "data": {"name": "Bare bones"}}});
        let got = parse_appdetails(&v, 730).unwrap();
        assert_eq!(got, json!({"name": "Bare bones", "short_description": "", "movies": [], "screenshots": []}));
    }

    #[test]
    fn appdetails_unknown_id_is_a_clear_error() {
        assert!(parse_appdetails(&json!({}), 730).unwrap_err().contains("730"));
        assert!(parse_appdetails(&json!({"730": {"success": false}}), 730).is_err());
        assert!(parse_appdetails(&Value::Null, 730).is_err());
    }

    #[test]
    fn library_folders_are_read_from_the_current_vdf_shape() {
        let text = r#""libraryfolders"
{
    "0" { "path" "C:\\Program Files (x86)\\Steam" "apps" { "730" "123" } }
    "1" { "path" "D:\\SteamLibrary" "apps" { "440" "456" } }
}"#;
        assert_eq!(library_paths(text), ["C:\\Program Files (x86)\\Steam", "D:\\SteamLibrary"]);
    }

    #[test]
    fn library_folders_are_read_from_the_old_vdf_shape_too() {
        let text = r#""LibraryFolders" { "1" "E:\\Games\\Steam" "2" "/mnt/data/SteamLibrary" }"#;
        assert_eq!(library_paths(text), ["E:\\Games\\Steam", "/mnt/data/SteamLibrary"]);
        assert!(library_paths("").is_empty());
    }

    #[test]
    fn an_app_manifest_names_the_install_folder_case_insensitively() {
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"730\"\n\t\"installdir\"\t\t\"Counter-Strike 2\"\n}\n";
        assert_eq!(installdir_of(text).as_deref(), Some("Counter-Strike 2"));
        assert_eq!(installdir_of("\"AppState\" { \"name\" \"No folder here\" }"), None);
    }

    #[test]
    fn the_install_folder_comes_from_the_library_that_holds_the_game() {
        let base = std::env::temp_dir().join(format!("recompdeck-steamlib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let steam = base.join("steam");
        let other = base.join("other-library");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(other.join("steamapps")).unwrap();
        std::fs::write(
            other.join("steamapps").join("appmanifest_730.acf"),
            "\"AppState\" { \"installdir\" \"Counter-Strike 2\" }",
        )
        .unwrap();
        // The game's own root has no manifest for it; the listed library does.
        assert_eq!(install_dir_in_library(&steam, 730), None);
        assert_eq!(
            install_dir_in_library(&other, 730),
            Some(other.join("steamapps").join("common").join("Counter-Strike 2"))
        );
        std::fs::write(
            steam.join("steamapps").join("libraryfolders.vdf"),
            format!("\"libraryfolders\" {{ \"0\" {{ \"path\" {:?} }} }}", other.to_string_lossy()),
        )
        .unwrap();
        assert_eq!(
            install_dir_under(&steam, 730),
            Some(other.join("steamapps").join("common").join("Counter-Strike 2"))
        );
        assert_eq!(install_dir_under(&steam, 440), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_manifest_installdir_with_a_path_in_it_is_refused() {
        let base = std::env::temp_dir().join(format!("recompdeck-steamtrav-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("steam");
        std::fs::create_dir_all(root.join("steamapps")).unwrap();
        std::fs::write(
            root.join("steamapps").join("appmanifest_730.acf"),
            r#""AppState" { "installdir" "..\\outside" }"#,
        )
        .unwrap();
        assert_eq!(install_dir_in_library(&root, 730), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_key_is_taken_out_of_an_error_url() {
        let key = "SECRETKEY123";
        let url = format!("https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/?key={key}&steamid={ID}");
        let said = clean(&format!("couldn't connect for {url} ({key})"), key);
        assert!(!said.contains(key), "{said}");
        assert!(said.contains("key=…&steamid="), "{said}");
        assert_eq!(clean("nothing to hide", key), "nothing to hide");
        assert!(!clean("key=OTHERKEY456&x=1", key).contains("OTHERKEY456"));
    }

    #[test]
    fn http_reasons_name_the_key_only_when_steam_refused_it() {
        assert!(http_reason(403).contains("refused the API key"));
        assert!(http_reason(401).contains("refused the API key"));
        assert!(http_reason(429).contains("limiting"));
        assert!(http_reason(503).contains("busy"));
        assert!(!http_reason(403).contains("key="));
    }
}
