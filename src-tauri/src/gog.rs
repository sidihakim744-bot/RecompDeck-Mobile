//! The player's own GOG library, read experimentally through GOG's official sign-in page —
//! never with a password and never with a session cookie. After signing in there, the player
//! pastes the code (or the full address it lands on) here; that one-time code is exchanged for
//! tokens, and only the refresh token is kept, sealed like the other secrets (secret.rs, the
//! "gog" slot). Access tokens are never saved: every connected call refreshes first and seals
//! the new refresh token it is handed. This only ever reads the owned-games list for name
//! matching; it never downloads a GOG game.
//!
//! The token endpoint puts the client secret and the player's code in the request URL, so
//! (like steam.rs) requests ride on the query instead of the URL the gate sees, and every
//! error leaving here is cleaned of those values first. Nothing here logs a token URL.

use crate::{App, Error};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tauri::State;

type Res<T> = Result<T, Error>;

const TOKEN_URL: &str = "https://auth.gog.com/token";
const REDIRECT_URI: &str = "https://embed.gog.com/on_login_success?origin=client";
const CLIENT_ID: &str = "46899977096215655";
// The official Galaxy client's secret, as published by gogdl, Heroic and Lutris for this
// same sign-in flow. Unofficial and experimental: GOG may stop accepting it without notice.
const CLIENT_SECRET: &str = "9d85c43b1482497dbbce61f6e4aa173a433796eeae2ca8c5f6129f2dc4de46d9";

const EXPIRED_CODE: &str =
    "That code has expired or was already used. Start again from the GOG sign-in page.";
const EXPIRED_SESSION: &str =
    "Your GOG connection has expired. Connect again from the GOG sign-in page.";
const NOT_CONNECTED: &str = "Connect your GOG account first, from the GOG sign-in page.";

#[derive(Debug, PartialEq)]
struct Token {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    user_id: String,
}

/// The one-time code out of what the player pasted: the bare code, or the
/// `code=` parameter of the full sign-in address they ended up on.
fn parse_code(input: &str) -> Option<String> {
    let s = input.trim().trim_matches(['<', '>']);
    if s.is_empty() {
        return None;
    }
    if let Some(code) = code_param(s) {
        return Some(code);
    }
    // An address (or a query) without a code in it is not a code either: say so
    // through the None, rather than handing the whole address to GOG as one.
    if s.starts_with("code=") || s.contains("://") || s.contains('?') {
        return None;
    }
    let bare = s.split_whitespace().next().unwrap_or("");
    let bare = bare.trim_end_matches(['&', '#']);
    (!bare.is_empty()).then(|| bare.to_string())
}

/// The `code` parameter's percent-decoded value, from a full address or a bare query.
fn code_param(s: &str) -> Option<String> {
    let at_start = s.starts_with("code=").then_some("code=".len());
    let start = ["?code=", "&code="]
        .iter()
        .filter_map(|mark| s.find(mark).map(|i| i + mark.len()))
        .chain(at_start)
        .min()?;
    let rest = &s[start..];
    let end = rest
        .find(|c: char| c == '&' || c == '#' || c.is_whitespace())
        .unwrap_or(rest.len());
    let code = percent_decode(&rest[..end]);
    (!code.trim().is_empty()).then(|| code.trim().to_string())
}

/// `%XX` escapes folded back; anything malformed stays as written.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = vec![];
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(n) = u8::from_str_radix(hex, 16) {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An id held as a string or a number, read either way (GOG sends both, by endpoint).
fn id_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn u64_value(v: Option<&Value>) -> u64 {
    match v {
        Some(x) => x
            .as_u64()
            .or_else(|| x.as_i64().filter(|n| *n >= 0).map(|n| n as u64))
            .or_else(|| x.as_str().and_then(|s| s.trim().parse().ok()))
            .unwrap_or(0),
        None => 0,
    }
}

/// A token answer's usable parts. Both tokens must be there; the user id may be
/// absent on a refresh, where the saved one stands.
fn parse_token(v: &Value) -> Option<Token> {
    let access_token = v
        .get("access_token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let refresh_token = v
        .get("refresh_token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if access_token.is_empty() || refresh_token.is_empty() {
        return None;
    }
    Some(Token {
        access_token,
        refresh_token,
        expires_in: u64_value(v.get("expires_in")),
        user_id: id_string(v.get("user_id")),
    })
}

/// One library page: the GOG product ids owned on it, and the token for the next
/// page when the page says there is one. An item counts only when it is the
/// player's GOG copy (`platform_id` "gog", `owned`), and its `external_id` is the
/// product id (the item's own `id` is a library-row id, not the product's).
fn parse_library_page(v: &Value) -> (Vec<String>, Option<String>) {
    let items = v
        .get("items")
        .or_else(|| v.get("releases"))
        .and_then(Value::as_array)
        .or_else(|| v.as_array());
    let mut ids = vec![];
    for item in items.into_iter().flatten() {
        if item.get("platform_id").and_then(Value::as_str) != Some("gog") {
            continue;
        }
        if item.get("owned").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let id = id_string(item.get("external_id"));
        let id = if id.is_empty() {
            id_string(item.get("id"))
        } else {
            id
        };
        if !id.is_empty() {
            ids.push(id);
        }
    }
    let next = v
        .get("next_page_token")
        .or_else(|| v.get("nextPageToken"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (ids, next)
}

/// A product's title, top level (or under `data` where a wrapper puts it). A
/// product GOG answers without one simply has no title to match by.
fn parse_product_title(v: &Value) -> Option<String> {
    let title = v.get("title").and_then(Value::as_str).unwrap_or("");
    let title = if title.trim().is_empty() {
        v.pointer("/data/title")
            .and_then(Value::as_str)
            .unwrap_or("")
    } else {
        title
    };
    (!title.trim().is_empty()).then(|| title.trim().to_string())
}

/// An error text with every secret value taken out: each given value wherever it
/// appears, then any remaining `client_secret=` / `refresh_token=` /
/// `access_token=` / `code=` value cut. A transport error repeats the request
/// URL, secret and code included, so this is the only way one may leave here.
fn clean(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "…");
        }
    }
    for name in ["client_secret=", "refresh_token=", "access_token=", "code="] {
        out = redact_param(&out, name);
    }
    out
}

fn redact_param(text: &str, name: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        match rest.find(name) {
            Some(i) => {
                out.push_str(&rest[..i + name.len()]);
                out.push('…');
                rest = &rest[i + name.len()..];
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

/// What an HTTP answer from GOG means, in the player's words. Status only: never
/// the request (which carries the secret), never the body.
fn http_reason(code: u16) -> String {
    match code {
        401 | 403 => "GOG refused the connection. Your GOG sign-in may have expired; connect again from the GOG sign-in page.".into(),
        404 => "GOG doesn't have that.".into(),
        429 => "GOG is limiting requests right now. Try again in a few minutes.".into(),
        500..=599 => "GOG is busy right now. Try again in a minute.".into(),
        _ => format!("GOG answered {code}."),
    }
}

/// The sealed refresh token for one settings object, opened again: the Credential
/// Manager entry on Windows, the stored text itself where there is no credential
/// store (steam.rs's readable key has the same fallback). A sealed value that
/// can't be read back is no token at all, never the sentinel sent as one.
fn readable_refresh(ui: &Value) -> Option<String> {
    let stored = ui.get("gog_refresh").and_then(Value::as_str).unwrap_or("");
    if stored.is_empty() {
        return None;
    }
    if crate::secret::cred_target_for("gog", stored).is_some() {
        return crate::secret::open_in("gog", stored).filter(|k| !k.is_empty());
    }
    Some(stored.to_string())
}

fn user_id_of(ui: &Value) -> String {
    ui.get("gog_user")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// What the window may know: whether GOG is connected, and to which user id.
/// Never a token.
fn status_value(ui: &Value) -> Value {
    let user_id = user_id_of(ui);
    let connected = readable_refresh(ui).is_some() && !user_id.is_empty();
    json!({"connected": connected, "user_id": user_id})
}

/// Seals a refresh token into the "gog" slot and saves it (the stored sentinel, or
/// the token itself where there is no credential store) beside the user id and
/// when the access token it came with runs out. Returns the user id now saved:
/// the token's own, or the one already saved on a refresh that carried none.
fn save_token(st: &State<'_, App>, token: &Token) -> Res<String> {
    let mut l = st.lib.lock().unwrap();
    let mut ui = if l.settings.ui.is_object() {
        l.settings.ui.clone()
    } else {
        json!({})
    };
    let user_id = if token.user_id.is_empty() {
        user_id_of(&ui)
    } else {
        token.user_id.clone()
    };
    let kept = crate::secret::seal_in("gog", &token.refresh_token)
        .unwrap_or_else(|| token.refresh_token.clone());
    if let Some(obj) = ui.as_object_mut() {
        obj.insert("gog_refresh".into(), Value::String(kept));
        if !user_id.is_empty() {
            obj.insert("gog_user".into(), Value::String(user_id.clone()));
        }
        obj.insert(
            "gog_expiry".into(),
            json!(crate::library::now().saturating_add(token.expires_in)),
        );
    }
    l.settings.ui = ui;
    l.save(&st.dir)?;
    Ok(user_id)
}

/// One token exchange (code for tokens, or a refresh token for a fresh pair),
/// through `net::send` like every other request. The URL the gate sees is the
/// bare token address; the secret, grant and code ride on the query, and every
/// error leaving here is cleaned of them. A refused exchange says `failure`
/// (an expired code, or an expired sign-in), never the request or the body.
async fn token_request(
    http: &reqwest::Client,
    query: &[(&str, &str)],
    secrets: &[&str],
    failure: &str,
) -> Res<Token> {
    let asked = http
        .get(TOKEN_URL)
        .query(query)
        .header("Accept", "application/json")
        .timeout(crate::net::QUICK);
    let resp = crate::net::send(asked, TOKEN_URL, true)
        .await
        .map_err(|e| Error::Msg(clean(&format!("GOG couldn't be reached ({e})"), secrets)))?;
    if !resp.status().is_success() {
        return Err(Error::Msg(failure.into()));
    }
    let v: Value = resp
        .json()
        .await
        .map_err(|_| Error::Msg("GOG sent something unexpected.".into()))?;
    parse_token(&v).ok_or_else(|| Error::Msg(failure.into()))
}

/// One GET to GOG's library or product answers. `auth` is the freshly refreshed
/// access token when the answer needs it; product titles need none.
async fn get_json(
    http: &reqwest::Client,
    url: &str,
    query: &[(&str, &str)],
    auth: Option<&str>,
    secrets: &[&str],
) -> Res<Value> {
    let mut asked = http
        .get(url)
        .query(query)
        .header("Accept", "application/json")
        .timeout(crate::net::QUICK);
    if let Some(token) = auth {
        asked = asked.header("Authorization", format!("Bearer {token}"));
    }
    let resp = crate::net::send(asked, url, true)
        .await
        .map_err(|e| Error::Msg(clean(&format!("GOG couldn't be reached ({e})"), secrets)))?;
    if !resp.status().is_success() {
        return Err(Error::Msg(http_reason(resp.status().as_u16())));
    }
    resp.json()
        .await
        .map_err(|_| Error::Msg("GOG sent something unexpected.".into()))
}

/// A fresh access token for a connected call, and the user it belongs to: the
/// saved refresh token is spent now (the access token is never kept), and the
/// refresh token GOG hands back is sealed over the old one before returning.
async fn fresh_token(st: &State<'_, App>) -> Res<Token> {
    let ui = st.lib.lock().unwrap().settings.ui.clone();
    let refresh = readable_refresh(&ui).ok_or_else(|| Error::Msg(NOT_CONNECTED.into()))?;
    let query = [
        ("client_id", CLIENT_ID),
        ("client_secret", CLIENT_SECRET),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
        ("without_new_session", "1"),
    ];
    let secrets = [refresh.as_str(), CLIENT_SECRET];
    let mut token = token_request(&st.http, &query, &secrets, EXPIRED_SESSION).await?;
    token.user_id = save_token(st, &token)?;
    Ok(token)
}

/// Exchange the sign-in code the player pasted for tokens, seal the refresh
/// token, and save who it belongs to. What comes back says only whether GOG is
/// connected now — never a token, and on failure never the pasted code either.
#[tauri::command]
pub async fn gog_set(st: State<'_, App>, code: String) -> Res<Value> {
    let code = parse_code(&code).ok_or_else(|| {
        Error::Msg("That doesn't look like a GOG code or sign-in address. Paste the code, or the full address from after signing in, and try again.".into())
    })?;
    let query = [
        ("client_id", CLIENT_ID),
        ("client_secret", CLIENT_SECRET),
        ("grant_type", "authorization_code"),
        ("redirect_uri", REDIRECT_URI),
        ("code", code.as_str()),
    ];
    let secrets = [code.as_str(), CLIENT_SECRET];
    let token = token_request(&st.http, &query, &secrets, EXPIRED_CODE).await?;
    if token.user_id.is_empty() {
        return Err(Error::Msg(EXPIRED_CODE.into()));
    }
    let user_id = save_token(&st, &token)?;
    Ok(json!({"connected": true, "user_id": user_id}))
}

/// Whether GOG is connected (a readable refresh token and a user are saved),
/// and to which user id.
#[tauri::command(async)]
pub fn gog_status(st: State<'_, App>) -> Res<Value> {
    let ui = st.lib.lock().unwrap().settings.ui.clone();
    Ok(status_value(&ui))
}

/// Forget the GOG connection: the sealed slot, and the saved user and expiry.
#[tauri::command(async)]
pub fn gog_disconnect(st: State<'_, App>) -> Res<Value> {
    let mut l = st.lib.lock().unwrap();
    let mut ui = if l.settings.ui.is_object() {
        l.settings.ui.clone()
    } else {
        json!({})
    };
    if let Some(obj) = ui.as_object_mut() {
        obj.remove("gog_refresh");
        obj.remove("gog_user");
        obj.remove("gog_expiry");
    }
    l.settings.ui = ui;
    l.save(&st.dir)?;
    crate::secret::forget_in("gog");
    Ok(json!({"connected": false, "user_id": ""}))
}

fn titles_file(dir: &Path) -> PathBuf {
    dir.join("gog-titles.json")
}

/// Product titles fetched before, id to title: a title is asked of GOG once and
/// then read from here, so listing the library again asks only for new games.
fn load_titles(dir: &Path) -> HashMap<String, String> {
    let Ok(text) = std::fs::read_to_string(titles_file(dir)) else {
        return HashMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
        return HashMap::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            let title = v.as_str().unwrap_or("").trim().to_string();
            (!k.is_empty() && !title.is_empty()).then_some((k, title))
        })
        .collect()
}

fn save_titles(dir: &Path, titles: &HashMap<String, String>) {
    let kept = serde_json::to_value(titles).unwrap_or_else(|_| json!({}));
    let _ = std::fs::write(
        titles_file(dir),
        serde_json::to_vec(&kept).unwrap_or_default(),
    );
}

/// The owned GOG games with their titles where GOG (or the cache) has them: a
/// fresh token, every library page until GOG stops handing out a next-page
/// token, then each title not yet cached. A product that won't answer keeps its
/// id with no title — listable, just never matched.
async fn owned_with_titles(st: &State<'_, App>) -> Res<Vec<(String, Option<String>)>> {
    let token = fresh_token(st).await?;
    if token.user_id.trim().is_empty() {
        return Err(Error::Msg(EXPIRED_SESSION.into()));
    }
    let url = format!(
        "https://galaxy-library.gog.com/users/{}/releases",
        token.user_id
    );
    let mut ids: Vec<String> = vec![];
    let mut seen: HashSet<String> = Default::default();
    let mut page_token: Option<String> = None;
    // A page bound, so an answer that always promises a next page cannot loop here forever.
    for _ in 0..200 {
        let query: Vec<(&str, &str)> = page_token
            .as_deref()
            .map_or_else(Vec::new, |t| vec![("page_token", t)]);
        let page = get_json(
            &st.http,
            &url,
            &query,
            Some(&token.access_token),
            &[&token.access_token],
        )
        .await?;
        let (page_ids, next) = parse_library_page(&page);
        for id in page_ids {
            if seen.insert(id.clone()) {
                ids.push(id);
            }
        }
        match next {
            Some(t) if page_token.as_deref() != Some(t.as_str()) => page_token = Some(t),
            _ => break,
        }
    }
    let mut titles = load_titles(&st.dir);
    let mut fetched = false;
    let mut owned: Vec<(String, Option<String>)> = vec![];
    for id in &ids {
        if !titles.contains_key(id) {
            let product_url = format!("https://api.gog.com/products/{id}");
            let query = [("locale", "en-US")];
            if let Ok(v) = get_json(&st.http, &product_url, &query, None, &[]).await {
                if let Some(title) = parse_product_title(&v) {
                    titles.insert(id.clone(), title);
                    fetched = true;
                }
            }
        }
        owned.push((id.clone(), titles.get(id).cloned()));
    }
    if fetched {
        save_titles(&st.dir, &titles);
    }
    Ok(owned)
}

/// The window's list form of the owned games: by title (the id itself where no
/// title was had), so the list reads the same every time.
fn owned_value(owned: &[(String, Option<String>)]) -> Value {
    let mut items: Vec<Value> = owned
        .iter()
        .map(|(id, title)| {
            let name = title
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| id.clone());
            json!({"id": id, "name": name})
        })
        .collect();
    items.sort_by(|a, b| {
        a["name"]
            .as_str()
            .cmp(&b["name"].as_str())
            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
    });
    Value::Array(items)
}

/// The games on the player's GOG account, by title where GOG has one.
#[tauri::command]
pub async fn gog_owned(st: State<'_, App>) -> Res<Value> {
    let owned = owned_with_titles(&st).await?;
    Ok(owned_value(&owned))
}

/// Which catalog recomps each owned GOG game may belong to, by name alone: the
/// same suggestion steam_matches makes, through the one generic matching
/// (steam.rs's `match_named`), with the GOG product id as the key. A game with
/// no title has no name to match and is left out. Nothing is downloaded from
/// this — a name is only a suggestion the player confirms.
#[tauri::command]
pub async fn gog_matches(st: State<'_, App>) -> Res<Value> {
    let owned = owned_with_titles(&st).await?;
    let pairs: Vec<(String, String, f64)> = owned
        .into_iter()
        .filter_map(|(id, title)| title.filter(|t| !t.trim().is_empty()).map(|t| (id, t, 0.0)))
        .collect();
    let cat = crate::cached_catalog(&st);
    let installed: HashMap<String, String> = st
        .lib
        .lock()
        .unwrap()
        .installed
        .iter()
        .map(|(id, g)| (id.clone(), g.name.clone()))
        .collect();
    tokio::task::spawn_blocking(move || {
        let hits = crate::steam::match_named(&pairs, &cat, &installed);
        Value::Array(
            hits.into_iter()
                .map(|h| {
                    json!({
                        "id": h.key,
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
    })
    .await
    .map_err(|e| Error::Msg(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_code_is_taken_as_written() {
        assert_eq!(parse_code("  abc123CODE  ").as_deref(), Some("abc123CODE"));
    }

    #[test]
    fn a_full_sign_in_address_gives_up_its_code() {
        let url = "https://embed.gog.com/on_login_success?origin=client&code=xyz789&other=1";
        assert_eq!(parse_code(url).as_deref(), Some("xyz789"));
    }

    #[test]
    fn a_code_parameter_at_the_start_of_a_query_is_found() {
        assert_eq!(
            parse_code("code=first1&origin=client").as_deref(),
            Some("first1")
        );
        assert_eq!(
            parse_code("https://embed.gog.com/on_login_success?code=first2#done").as_deref(),
            Some("first2")
        );
    }

    #[test]
    fn a_percent_encoded_code_is_decoded() {
        assert_eq!(
            parse_code("https://embed.gog.com/on_login_success?code=ab%2D12%2F3").as_deref(),
            Some("ab-12/3")
        );
    }

    #[test]
    fn an_address_without_a_code_is_no_code() {
        assert_eq!(
            parse_code("https://embed.gog.com/on_login_success?origin=client"),
            None
        );
        assert_eq!(parse_code("https://www.gog.com/"), None);
        assert_eq!(parse_code(""), None);
        assert_eq!(parse_code("   "), None);
    }

    #[test]
    fn a_token_answer_gives_its_parts() {
        let v = json!({"access_token": "a-token", "refresh_token": "r-token", "expires_in": 3600, "user_id": 12345});
        let token = parse_token(&v).unwrap();
        assert_eq!(token.access_token, "a-token");
        assert_eq!(token.refresh_token, "r-token");
        assert_eq!(token.expires_in, 3600);
        assert_eq!(token.user_id, "12345");
    }

    #[test]
    fn a_token_answer_without_both_tokens_is_none() {
        assert_eq!(parse_token(&json!({"refresh_token": "r"})), None);
        assert_eq!(parse_token(&json!({"access_token": "a"})), None);
        assert_eq!(parse_token(&json!({})), None);
    }

    #[test]
    fn a_refresh_answer_may_omit_the_user_and_keep_the_saved_one() {
        let v = json!({"access_token": "a", "refresh_token": "r", "expires_in": "7200", "user_id": "678"});
        let token = parse_token(&v).unwrap();
        assert_eq!(token.expires_in, 7200);
        assert_eq!(token.user_id, "678");
        let bare = json!({"access_token": "a", "refresh_token": "r"});
        assert_eq!(parse_token(&bare).unwrap().user_id, "");
    }

    #[test]
    fn a_library_page_keeps_owned_gog_products_by_external_id() {
        let v = json!({"items": [
            {"id": "row-1", "external_id": "111", "platform_id": "gog", "owned": true},
            {"id": "row-2", "external_id": "222", "platform_id": "steam", "owned": true},
            {"id": "row-3", "external_id": "333", "platform_id": "gog", "owned": false},
            {"id": "444", "platform_id": "gog", "owned": true},
        ], "next_page_token": "page-2"});
        let (ids, next) = parse_library_page(&v);
        assert_eq!(ids, ["111", "444"]);
        assert_eq!(next.as_deref(), Some("page-2"));
    }

    #[test]
    fn a_library_page_without_a_next_token_ends_the_list() {
        let (ids, next) = parse_library_page(&json!({"items": [], "next_page_token": ""}));
        assert!(ids.is_empty());
        assert_eq!(next, None);
        let (ids2, next2) = parse_library_page(
            &json!({"releases": [{"external_id": 555, "platform_id": "gog", "owned": true}]}),
        );
        assert_eq!(ids2, ["555"]);
        assert_eq!(next2, None);
    }

    #[test]
    fn a_product_title_is_its_title_field() {
        assert_eq!(
            parse_product_title(&json!({"id": 111, "title": "Some Game"})).as_deref(),
            Some("Some Game")
        );
        assert_eq!(
            parse_product_title(&json!({"data": {"title": "Wrapped Game"}})).as_deref(),
            Some("Wrapped Game")
        );
        assert_eq!(parse_product_title(&json!({"id": 111})), None);
        assert_eq!(parse_product_title(&json!({"title": "  "})), None);
    }

    #[test]
    fn status_is_connected_only_with_a_token_and_a_user() {
        let both =
            json!({"gog_refresh": "a-plain-refresh", "gog_user": "12345", "gog_expiry": 999});
        assert_eq!(
            status_value(&both),
            json!({"connected": true, "user_id": "12345"})
        );
        let no_user = json!({"gog_refresh": "a-plain-refresh"});
        assert_eq!(
            status_value(&no_user),
            json!({"connected": false, "user_id": ""})
        );
        let no_token = json!({"gog_user": "12345"});
        assert_eq!(
            status_value(&no_token),
            json!({"connected": false, "user_id": "12345"})
        );
    }

    #[test]
    fn status_never_hands_the_refresh_token_back() {
        let ui = json!({"gog_refresh": "SECRET-REFRESH-123", "gog_user": "12345"});
        let said = status_value(&ui).to_string();
        assert!(!said.contains("SECRET-REFRESH-123"), "{said}");
    }

    #[test]
    fn a_secret_is_taken_out_of_an_error_url() {
        let url = format!("https://auth.gog.com/token?client_id={CLIENT_ID}&client_secret={CLIENT_SECRET}&code=ONE-TIME-CODE&refresh_token=THE-REFRESH");
        let said = clean(
            &format!("couldn't connect for {url} ({CLIENT_SECRET})"),
            &[CLIENT_SECRET, "ONE-TIME-CODE", "THE-REFRESH"],
        );
        assert!(!said.contains(CLIENT_SECRET), "{said}");
        assert!(!said.contains("ONE-TIME-CODE"), "{said}");
        assert!(!said.contains("THE-REFRESH"), "{said}");
        assert!(said.contains("client_secret=…"), "{said}");
        assert_eq!(
            clean("nothing to hide", &[CLIENT_SECRET]),
            "nothing to hide"
        );
    }

    #[test]
    fn owned_games_sort_by_title_and_fall_back_to_their_id() {
        let owned = vec![
            ("222".into(), Some("Beta Game".into())),
            ("111".into(), None),
            ("333".into(), Some("Alpha Game".into())),
        ];
        let got = owned_value(&owned);
        let ids: Vec<&str> = got
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["id"].as_str().unwrap())
            .collect();
        // "111" reads as its own id, so it sorts before the titled games.
        assert_eq!(ids, ["111", "333", "222"]);
        assert_eq!(got[0]["name"], json!("111"));
        assert_eq!(got[2]["name"], json!("Beta Game"));
    }

    #[test]
    fn gog_names_match_the_catalog_by_the_same_rule_as_steam() {
        let catalog = json!({"apps": [
            {"id": "witcher3", "name": "A Witcher Recomp", "game": "Witcher 3 Wild Hunt - Game of the Year Edition"},
        ]});
        let pairs = vec![(
            "1207658893".to_string(),
            "The Witcher 3: Wild Hunt".to_string(),
            0.0,
        )];
        let hits = crate::steam::match_named(&pairs, &catalog, &HashMap::new());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].key, "1207658893");
        assert_eq!(hits[0].name, "The Witcher 3: Wild Hunt");
        assert_eq!(hits[0].recomp_id, "witcher3");
        assert_eq!(hits[0].score, 100);
        assert!(hits[0].strong);
        assert_eq!(hits[0].field, "game");
    }

    #[test]
    fn titles_cache_round_trips_through_its_file() {
        let base =
            std::env::temp_dir().join(format!("recompdeck-gogtitles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert!(load_titles(&base).is_empty());
        let titles: HashMap<String, String> = [
            ("111".into(), "Some Game".into()),
            ("222".into(), "  ".into()),
        ]
        .into_iter()
        .collect();
        save_titles(&base, &titles);
        let loaded = load_titles(&base);
        // A blank title is no title: only the real one is kept.
        assert_eq!(loaded.get("111").map(String::as_str), Some("Some Game"));
        assert!(!loaded.contains_key("222"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
