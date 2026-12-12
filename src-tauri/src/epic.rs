//! The player's own Epic library, read experimentally through Epic's official sign-in
//! page — never with a password and never with a session cookie. After signing in
//! there, Epic shows a one-time authorization code (bare, or as JSON); the player
//! pastes it here, that code is exchanged for tokens, and only the refresh token is
//! kept, sealed like the other secrets (secret.rs, the "epic" slot). Access tokens
//! are never saved: every connected call refreshes first and seals the new refresh
//! token it is handed. This only ever reads the owned-games list for name matching;
//! it never downloads an Epic game.
//!
//! The token exchange carries the code in its form body and the client credentials
//! in the Basic header, never in the URL the gate sees, and every error leaving
//! here is cleaned of those values first. Nothing here logs a token, a code, or a
//! continuation URL.

use crate::{App, Error};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tauri::State;

type Res<T> = Result<T, Error>;

const TOKEN_URL: &str = "https://account-public-service-prod03.ol.epicgames.com/account/api/oauth/token";
const LIBRARY_URL: &str = "https://library-service.live.use1a.on.epicgames.com/library/api/public/items";
const CATALOG_URL: &str = "https://catalog-public-service-prod06.ol.epicgames.com/catalog/api/shared/namespace";
// The Epic launcher's own identifiers, as published by Legendary (legendary/api/egs.py,
// checked 2026-12-12) for this same sign-in flow. Unofficial and experimental: Epic
// may stop accepting them without notice.
const CLIENT_ID: &str = "34a02cf8f4414e29b15921876da36f9a";
const CLIENT_SECRET: &str = "daafbccc737745039dffe53d94fc76cf";
const USER_AGENT: &str = "UELauncher/11.0.1-14907503+++Portal+Release-Live Windows/10.0.19041.1.256.64bit";

const EXPIRED_CODE: &str = "That code has expired or was already used. Start again from the Epic sign-in page.";
const EXPIRED_SESSION: &str = "Your Epic connection has expired. Connect again from the Epic sign-in page.";
const NOT_CONNECTED: &str = "Connect your Epic account first, from the Epic sign-in page.";
const CORRECTIVE_ACTION: &str = "Epic asks for an extra step in your browser. Open it, finish there, then connect again with a fresh code.";

#[derive(Debug, PartialEq)]
struct Token {
    access_token: String,
    refresh_token: String,
    account_id: String,
    display_name: String,
}

/// The one-time code out of what the player pasted: the bare code as written, or
/// the `authorizationCode` field of the JSON Epic shows after sign-in. A single
/// token is taken from any trailing text, and a JSON answer without that field
/// is no code, rather than the whole paste handed to Epic as one.
fn extract_code(input: &str) -> Option<String> {
    let s = input.trim().trim_matches(['<', '>']);
    if s.is_empty() {
        return None;
    }
    if s.starts_with('{') {
        let v: Value = serde_json::from_str(s).ok()?;
        let code = v.get("authorizationCode").and_then(Value::as_str).unwrap_or("");
        let code = code.trim();
        return (!code.is_empty()).then(|| code.to_string());
    }
    let bare = s.split_whitespace().next().unwrap_or("");
    let bare = bare.trim_end_matches(['&', '#', ',']);
    (!bare.is_empty()).then(|| bare.to_string())
}

fn id_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// A token answer's usable parts. Both tokens must be there; the account id and
/// display name may be absent on a refresh, where the saved ones stand. An error
/// answer (a corrective-action demand included) is never a token.
fn parse_token(v: &Value) -> Option<Token> {
    if v.get("errorCode").and_then(Value::as_str).is_some() {
        return None;
    }
    let access_token = str_field(v, "access_token");
    let refresh_token = str_field(v, "refresh_token");
    if access_token.is_empty() || refresh_token.is_empty() {
        return None;
    }
    Some(Token {
        access_token,
        refresh_token,
        account_id: id_string(v.get("account_id")),
        display_name: str_field(v, "displayName"),
    })
}

/// Whether Epic stopped the exchange to ask for an extra step in the browser.
/// Only the code is read; the continuation URL in the same answer is never
/// shown, logged, or followed from here.
fn is_corrective_action(v: &Value) -> bool {
    v.get("errorCode").and_then(Value::as_str) == Some("errors.com.epicgames.oauth.corrective_action_required")
}

/// One library page: the owned games on it as "namespace:catalogItemId" keys,
/// and the cursor for the next page when the page says there is one. Only the
/// player's own sandbox entries count (`namespace` "ue", `sandboxType`
/// "PRIVATE", no `appName` — an app name marks a build, not the owned item),
/// and a key repeated on the page is listed once.
fn parse_library_page(v: &Value) -> (Vec<String>, Option<String>) {
    let mut keys: Vec<String> = vec![];
    let mut seen: HashSet<String> = Default::default();
    for item in v.get("records").and_then(Value::as_array).into_iter().flatten() {
        if str_field(item, "namespace") != "ue" {
            continue;
        }
        if str_field(item, "sandboxType") != "PRIVATE" {
            continue;
        }
        if !str_field(item, "appName").is_empty() {
            continue;
        }
        let catalog = str_field(item, "catalogItemId");
        if catalog.is_empty() {
            continue;
        }
        let key = format!("ue:{catalog}");
        if seen.insert(key.clone()) {
            keys.push(key);
        }
    }
    let next = v
        .pointer("/responseMetadata/nextCursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (keys, next)
}

/// A catalog item's title, under its catalog id (the bulk answer's shape) or at
/// the top level where a single-item answer puts it. An item Epic answers
/// without a title simply has no title to match by.
fn parse_catalog_title(v: &Value, catalog_item_id: &str) -> Option<String> {
    let entry = v.get(catalog_item_id).filter(|e| e.is_object()).unwrap_or(v);
    let title = str_field(entry, "title");
    (!title.is_empty()).then_some(title)
}

/// An error text with every secret value taken out: each given value wherever it
/// appears, then any remaining `client_secret=` / `refresh_token=` /
/// `access_token=` / `code=` value cut. A transport error repeats the request,
/// so this is the only way one may leave here. The credentials ride in the
/// Basic header instead of the URL, but the encoded form is cleaned too.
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

/// What an HTTP answer from Epic means, in the player's words. Status only:
/// never the request, never the body (a corrective-action body carries a
/// continuation URL that must never be shown from here).
fn http_reason(code: u16) -> String {
    match code {
        401 | 403 => "Epic refused the connection. Your Epic sign-in may have expired; connect again from the Epic sign-in page.".into(),
        404 => "Epic doesn't have that.".into(),
        429 => "Epic is limiting requests right now. Try again in a few minutes.".into(),
        500..=599 => "Epic is busy right now. Try again in a minute.".into(),
        _ => format!("Epic answered {code}."),
    }
}

/// The Basic credentials, as the header value and as the secret to clean out of
/// any error that might repeat it.
fn basic_auth() -> String {
    base64::engine::general_purpose::STANDARD.encode(format!("{CLIENT_ID}:{CLIENT_SECRET}"))
}

/// The sealed refresh token for one settings object, opened again: the Credential
/// Manager entry on Windows, the stored text itself where there is no credential
/// store (gog.rs's readable token has the same fallback). A sealed value that
/// can't be read back is no token at all, never the sentinel sent as one.
fn readable_refresh(ui: &Value) -> Option<String> {
    let stored = ui.get("epic_refresh").and_then(Value::as_str).unwrap_or("");
    if stored.is_empty() {
        return None;
    }
    if crate::secret::cred_target_for("epic", stored).is_some() {
        return crate::secret::open_in("epic", stored).filter(|k| !k.is_empty());
    }
    Some(stored.to_string())
}

fn account_of(ui: &Value) -> String {
    ui.get("epic_account").and_then(Value::as_str).unwrap_or("").trim().to_string()
}

fn name_of(ui: &Value) -> String {
    ui.get("epic_name").and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// What the window may know: whether Epic is connected, and to which account.
/// Never a token.
fn status_value(ui: &Value) -> Value {
    let account_id = account_of(ui);
    let connected = readable_refresh(ui).is_some() && !account_id.is_empty();
    json!({"connected": connected, "account_id": account_id, "name": name_of(ui)})
}

/// Seals a refresh token into the "epic" slot and saves it (the stored sentinel,
/// or the token itself where there is no credential store) beside the account
/// and display name. Returns the account and name now saved: the token's own,
/// or the ones already saved on a refresh that carried none.
fn save_token(st: &State<'_, App>, token: &Token) -> Res<(String, String)> {
    let mut l = st.lib.lock().unwrap();
    let mut ui = if l.settings.ui.is_object() {
        l.settings.ui.clone()
    } else {
        json!({})
    };
    let account_id = if token.account_id.is_empty() {
        account_of(&ui)
    } else {
        token.account_id.clone()
    };
    let name = if token.display_name.is_empty() {
        name_of(&ui)
    } else {
        token.display_name.clone()
    };
    let kept = crate::secret::seal_in("epic", &token.refresh_token)
        .unwrap_or_else(|| token.refresh_token.clone());
    if let Some(obj) = ui.as_object_mut() {
        obj.insert("epic_refresh".into(), Value::String(kept));
        if !account_id.is_empty() {
            obj.insert("epic_account".into(), Value::String(account_id.clone()));
        }
        if !name.is_empty() {
            obj.insert("epic_name".into(), Value::String(name.clone()));
        }
    }
    l.settings.ui = ui;
    l.save(&st.dir)?;
    Ok((account_id, name))
}

/// One token exchange (code for tokens, or a refresh token for a fresh pair),
/// through `net::send` like every other request: a form POST to the bare token
/// address, the Basic credentials in the header and the launcher's User-Agent,
/// and every error leaving here cleaned of them. A corrective-action answer
/// gets its own clear message (never the continuation URL), and any other
/// refusal says `failure` (an expired code, or an expired sign-in) with a
/// single attempt — a code is one-time, so it is never retried.
async fn token_request(
    http: &reqwest::Client,
    form: &[(&str, &str)],
    secrets: &[&str],
    failure: &str,
) -> Res<Token> {
    let asked = http
        .post(TOKEN_URL)
        .form(form)
        .basic_auth(CLIENT_ID, Some(CLIENT_SECRET))
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/json")
        .timeout(crate::net::QUICK);
    let resp = crate::net::send(asked, TOKEN_URL, true)
        .await
        .map_err(|e| Error::Msg(clean(&format!("Epic couldn't be reached ({e})"), secrets)))?;
    let status = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if is_corrective_action(&v) {
        return Err(Error::Msg(CORRECTIVE_ACTION.into()));
    }
    if !(200..300).contains(&status) {
        if (500..=599).contains(&status) {
            return Err(Error::Msg(http_reason(status)));
        }
        return Err(Error::Msg(failure.into()));
    }
    parse_token(&v).ok_or_else(|| Error::Msg(failure.into()))
}

/// One GET to Epic's library or catalog answers, with the launcher's User-Agent
/// like Legendary's session. `auth` is the freshly refreshed access token when
/// the answer needs it; catalog titles are public and need none.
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
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/json")
        .timeout(crate::net::QUICK);
    if let Some(token) = auth {
        asked = asked.header("Authorization", format!("Bearer {token}"));
    }
    let resp = crate::net::send(asked, url, true)
        .await
        .map_err(|e| Error::Msg(clean(&format!("Epic couldn't be reached ({e})"), secrets)))?;
    if !resp.status().is_success() {
        return Err(Error::Msg(http_reason(resp.status().as_u16())));
    }
    resp.json()
        .await
        .map_err(|_| Error::Msg("Epic sent something unexpected.".into()))
}

/// A fresh access token for a connected call, and the account it belongs to:
/// the saved refresh token is spent now (the access token is never kept), and
/// the refresh token Epic hands back is sealed over the old one before
/// returning.
async fn fresh_token(st: &State<'_, App>) -> Res<Token> {
    let ui = st.lib.lock().unwrap().settings.ui.clone();
    let refresh = readable_refresh(&ui).ok_or_else(|| Error::Msg(NOT_CONNECTED.into()))?;
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
        ("token_type", "eg1"),
    ];
    let basic = basic_auth();
    let secrets = [refresh.as_str(), CLIENT_SECRET, basic.as_str()];
    let mut token = token_request(&st.http, &form, &secrets, EXPIRED_SESSION).await?;
    let (account_id, name) = save_token(st, &token)?;
    token.account_id = account_id;
    token.display_name = name;
    Ok(token)
}

/// Exchange the sign-in code the player pasted for tokens, seal the refresh
/// token, and save who it belongs to. What comes back says only whether Epic
/// is connected now — never a token, and on failure never the pasted code
/// either. The code is spent by this one attempt, corrective action included,
/// so it is never sent twice.
#[tauri::command]
pub async fn epic_set(st: State<'_, App>, code: String) -> Res<Value> {
    let code = extract_code(&code).ok_or_else(|| {
        Error::Msg("That doesn't look like an Epic code. Paste the code, or the full text Epic shows after signing in, and try again.".into())
    })?;
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("token_type", "eg1"),
    ];
    let basic = basic_auth();
    let secrets = [code.as_str(), CLIENT_SECRET, basic.as_str()];
    let token = token_request(&st.http, &form, &secrets, EXPIRED_CODE).await?;
    if token.account_id.is_empty() {
        return Err(Error::Msg(EXPIRED_CODE.into()));
    }
    let (account_id, name) = save_token(&st, &token)?;
    Ok(json!({"connected": true, "account_id": account_id, "name": name}))
}

/// Whether Epic is connected (a readable refresh token and an account are
/// saved), and to which account.
#[tauri::command(async)]
pub fn epic_status(st: State<'_, App>) -> Res<Value> {
    let ui = st.lib.lock().unwrap().settings.ui.clone();
    Ok(status_value(&ui))
}

/// Forget the Epic connection: the sealed slot, and the saved account and name.
#[tauri::command(async)]
pub fn epic_disconnect(st: State<'_, App>) -> Res<Value> {
    let mut l = st.lib.lock().unwrap();
    let mut ui = if l.settings.ui.is_object() {
        l.settings.ui.clone()
    } else {
        json!({})
    };
    if let Some(obj) = ui.as_object_mut() {
        obj.remove("epic_refresh");
        obj.remove("epic_account");
        obj.remove("epic_name");
    }
    l.settings.ui = ui;
    l.save(&st.dir)?;
    crate::secret::forget_in("epic");
    Ok(json!({"connected": false, "account_id": "", "name": ""}))
}

fn titles_file(dir: &Path) -> PathBuf {
    dir.join("epic-titles.json")
}

/// Catalog titles fetched before, "namespace:catalogItemId" to title: a title
/// is asked of Epic once and then read from here, so listing the library again
/// asks only for new games.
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

/// The owned Epic games with their titles where Epic (or the cache) has them: a
/// fresh token, every library page until Epic stops handing out a next cursor,
/// then each title not yet cached. A catalog item that won't answer keeps its
/// key with no title — listable, just never matched.
async fn owned_with_titles(st: &State<'_, App>) -> Res<Vec<(String, Option<String>)>> {
    let token = fresh_token(st).await?;
    if token.account_id.trim().is_empty() {
        return Err(Error::Msg(EXPIRED_SESSION.into()));
    }
    let mut keys: Vec<String> = vec![];
    let mut seen: HashSet<String> = Default::default();
    let mut cursor: Option<String> = None;
    // A page bound, so an answer that always promises a next page cannot loop here forever.
    for _ in 0..200 {
        let mut query: Vec<(&str, &str)> = vec![("includeMetadata", "true")];
        if let Some(c) = cursor.as_deref() {
            query.push(("cursor", c));
        }
        let page = get_json(
            &st.http,
            LIBRARY_URL,
            &query,
            Some(&token.access_token),
            &[&token.access_token, &token.refresh_token],
        )
        .await?;
        let (page_keys, next) = parse_library_page(&page);
        for key in page_keys {
            if seen.insert(key.clone()) {
                keys.push(key);
            }
        }
        match next {
            Some(c) if cursor.as_deref() != Some(c.as_str()) => cursor = Some(c),
            _ => break,
        }
    }
    let mut titles = load_titles(&st.dir);
    let mut fetched = false;
    let mut owned: Vec<(String, Option<String>)> = vec![];
    for key in &keys {
        if !titles.contains_key(key) {
            if let Some((ns, catalog_item_id)) = key.split_once(':') {
                let url = format!("{CATALOG_URL}/{ns}/bulk/items");
                let query = [
                    ("id", catalog_item_id),
                    ("includeDLCDetails", "true"),
                    ("includeMainGameDetails", "true"),
                    ("country", "US"),
                    ("locale", "en-US"),
                ];
                if let Ok(v) = get_json(&st.http, &url, &query, None, &[]).await {
                    if let Some(title) = parse_catalog_title(&v, catalog_item_id) {
                        titles.insert(key.clone(), title);
                        fetched = true;
                    }
                }
            }
        }
        owned.push((key.clone(), titles.get(key).cloned()));
    }
    if fetched {
        save_titles(&st.dir, &titles);
    }
    Ok(owned)
}

/// The window's list form of the owned games: by title (the key itself where no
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

/// The games on the player's Epic account, by title where Epic has one.
#[tauri::command]
pub async fn epic_owned(st: State<'_, App>) -> Res<Value> {
    let owned = owned_with_titles(&st).await?;
    Ok(owned_value(&owned))
}

/// Which catalog recomps each owned Epic game may belong to, by name alone: the
/// same suggestion steam_matches makes, through the one generic matching
/// (steam.rs's `match_named`), with the "namespace:catalogItemId" as the key.
/// A game with no title has no name to match and is left out. Nothing is
/// downloaded from this — a name is only a suggestion the player confirms.
#[tauri::command]
pub async fn epic_matches(st: State<'_, App>) -> Res<Value> {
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
        assert_eq!(extract_code("  abc123CODE  ").as_deref(), Some("abc123CODE"));
    }

    #[test]
    fn a_json_answer_gives_up_its_authorization_code() {
        let pasted = r#"{"authorizationCode":"xyz789code"}"#;
        assert_eq!(extract_code(pasted).as_deref(), Some("xyz789code"));
        let spaced = "  { \"authorizationCode\": \" spaced1 \" }  ";
        assert_eq!(extract_code(spaced).as_deref(), Some("spaced1"));
    }

    #[test]
    fn a_json_answer_without_the_code_field_is_no_code() {
        assert_eq!(extract_code(r#"{"somethingElse":"xyz"}"#), None);
        assert_eq!(extract_code(r#"{"authorizationCode":"  "}"#), None);
        assert_eq!(extract_code("{not json"), None);
        assert_eq!(extract_code(""), None);
        assert_eq!(extract_code("   "), None);
    }

    #[test]
    fn a_token_answer_gives_its_parts() {
        let v = json!({
            "access_token": "a-token",
            "refresh_token": "r-token",
            "expires_at": "2999-01-01T00:00:00.000Z",
            "account_id": "acct-123",
            "displayName": "Some Player",
        });
        let token = parse_token(&v).unwrap();
        assert_eq!(token.access_token, "a-token");
        assert_eq!(token.refresh_token, "r-token");
        assert_eq!(token.account_id, "acct-123");
        assert_eq!(token.display_name, "Some Player");
    }

    #[test]
    fn a_token_answer_without_both_tokens_is_none() {
        assert_eq!(parse_token(&json!({"refresh_token": "r"})), None);
        assert_eq!(parse_token(&json!({"access_token": "a"})), None);
        assert_eq!(parse_token(&json!({})), None);
    }

    #[test]
    fn a_refresh_answer_may_omit_the_account_and_name() {
        let v = json!({"access_token": "a", "refresh_token": "r"});
        let token = parse_token(&v).unwrap();
        assert_eq!(token.account_id, "");
        assert_eq!(token.display_name, "");
    }

    #[test]
    fn a_corrective_action_answer_is_spotted_and_never_a_token() {
        let v = json!({
            "errorCode": "errors.com.epicgames.oauth.corrective_action_required",
            "errorMessage": "Extra step required",
            "continuationUrl": "https://www.epicgames.com/id/verify?secret=CONTINUATION-SECRET",
        });
        assert!(is_corrective_action(&v));
        assert_eq!(parse_token(&v), None);
        // The player's message for it carries no URL and no token value.
        assert!(!CORRECTIVE_ACTION.contains("http"), "{CORRECTIVE_ACTION}");
        assert!(!CORRECTIVE_ACTION.contains("CONTINUATION-SECRET"), "{CORRECTIVE_ACTION}");
        assert!(!is_corrective_action(&json!({"access_token": "a"})));
    }

    #[test]
    fn a_library_page_keeps_only_private_sandbox_items_without_an_app_name() {
        let v = json!({
            "records": [
                {"namespace": "ue", "sandboxType": "PRIVATE", "catalogItemId": "cat1"},
                {"namespace": "ue", "sandboxType": "PRIVATE", "catalogItemId": "cat2", "appName": "AppName2"},
                {"namespace": "ue", "sandboxType": "PUBLIC", "catalogItemId": "cat3"},
                {"namespace": "other", "sandboxType": "PRIVATE", "catalogItemId": "cat4"},
                {"namespace": "ue", "sandboxType": "PRIVATE"},
                {"namespace": "ue", "sandboxType": "PRIVATE", "catalogItemId": "cat1"},
                {"namespace": "ue", "sandboxType": "PRIVATE", "catalogItemId": "cat5", "appName": ""},
            ],
            "responseMetadata": {"nextCursor": "cursor-2"},
        });
        let (keys, next) = parse_library_page(&v);
        // cat2 is a build of a game, not the owned item; cat1 repeats and is listed once.
        assert_eq!(keys, ["ue:cat1", "ue:cat5"]);
        assert_eq!(next.as_deref(), Some("cursor-2"));
    }

    #[test]
    fn a_library_page_without_a_next_cursor_ends_the_list() {
        let (keys, next) = parse_library_page(&json!({"records": [], "responseMetadata": {}}));
        assert!(keys.is_empty());
        assert_eq!(next, None);
        let (keys2, next2) = parse_library_page(&json!({"records": [
            {"namespace": "ue", "sandboxType": "PRIVATE", "catalogItemId": "cat9"},
        ], "responseMetadata": {"nextCursor": ""}}));
        assert_eq!(keys2, ["ue:cat9"]);
        assert_eq!(next2, None);
    }

    #[test]
    fn a_catalog_title_is_the_items_title_field() {
        let v = json!({"cat1": {"title": "Some Game", "namespace": "ue"}});
        assert_eq!(parse_catalog_title(&v, "cat1").as_deref(), Some("Some Game"));
        assert_eq!(parse_catalog_title(&json!({"title": "Bare Game"}), "cat1").as_deref(), Some("Bare Game"));
        assert_eq!(parse_catalog_title(&json!({"cat1": {"namespace": "ue"}}), "cat1"), None);
        assert_eq!(parse_catalog_title(&json!({"cat1": {"title": "  "}}), "cat1"), None);
        assert_eq!(parse_catalog_title(&json!({}), "cat1"), None);
    }

    #[test]
    fn status_is_connected_only_with_a_token_and_an_account() {
        let both = json!({"epic_refresh": "a-plain-refresh", "epic_account": "acct-1", "epic_name": "Player One"});
        assert_eq!(
            status_value(&both),
            json!({"connected": true, "account_id": "acct-1", "name": "Player One"})
        );
        let no_account = json!({"epic_refresh": "a-plain-refresh", "epic_name": "Player One"});
        assert_eq!(
            status_value(&no_account),
            json!({"connected": false, "account_id": "", "name": "Player One"})
        );
        let no_token = json!({"epic_account": "acct-1"});
        assert_eq!(
            status_value(&no_token),
            json!({"connected": false, "account_id": "acct-1", "name": ""})
        );
    }

    #[test]
    fn status_never_hands_the_refresh_token_back() {
        let ui = json!({"epic_refresh": "SECRET-REFRESH-123", "epic_account": "acct-1", "epic_name": "Player One"});
        let said = status_value(&ui).to_string();
        assert!(!said.contains("SECRET-REFRESH-123"), "{said}");
    }

    #[test]
    fn a_secret_is_taken_out_of_an_error_text() {
        let basic = basic_auth();
        let said = clean(
            &format!("couldn't connect (code=ONE-TIME-CODE&refresh_token=THE-REFRESH) for {CLIENT_SECRET} with {basic}"),
            &[CLIENT_SECRET, "ONE-TIME-CODE", "THE-REFRESH", basic.as_str()],
        );
        assert!(!said.contains(CLIENT_SECRET), "{said}");
        assert!(!said.contains("ONE-TIME-CODE"), "{said}");
        assert!(!said.contains("THE-REFRESH"), "{said}");
        assert!(!said.contains(basic.as_str()), "{said}");
        assert!(said.contains("code=…"), "{said}");
        assert_eq!(clean("nothing to hide", &[CLIENT_SECRET]), "nothing to hide");
    }

    #[test]
    fn owned_games_sort_by_title_and_fall_back_to_their_key() {
        let owned = vec![
            ("ue:cat2".into(), Some("Beta Game".into())),
            ("ue:cat1".into(), None),
            ("ue:cat3".into(), Some("Alpha Game".into())),
        ];
        let got = owned_value(&owned);
        let ids: Vec<&str> = got.as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap()).collect();
        // "ue:cat1" reads as its own key, so it sorts after the titled games.
        assert_eq!(ids, ["ue:cat3", "ue:cat2", "ue:cat1"]);
        assert_eq!(got[2]["name"], json!("ue:cat1"));
        assert_eq!(got[1]["name"], json!("Beta Game"));
    }

    #[test]
    fn epic_names_match_the_catalog_by_the_same_rule_as_steam() {
        let catalog = json!({"apps": [
            {"id": "witcher3", "name": "A Witcher Recomp", "game": "Witcher 3 Wild Hunt - Game of the Year Edition"},
        ]});
        let pairs = vec![(
            "ue:abc123".to_string(),
            "The Witcher 3: Wild Hunt".to_string(),
            0.0,
        )];
        let hits = crate::steam::match_named(&pairs, &catalog, &HashMap::new());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].key, "ue:abc123");
        assert_eq!(hits[0].name, "The Witcher 3: Wild Hunt");
        assert_eq!(hits[0].recomp_id, "witcher3");
        assert_eq!(hits[0].score, 100);
        assert!(hits[0].strong);
        assert_eq!(hits[0].field, "game");
    }

    #[test]
    fn titles_cache_round_trips_through_its_file() {
        let base =
            std::env::temp_dir().join(format!("recompdeck-epictitles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert!(load_titles(&base).is_empty());
        let titles: HashMap<String, String> = [
            ("ue:cat1".into(), "Some Game".into()),
            ("ue:cat2".into(), "  ".into()),
        ]
        .into_iter()
        .collect();
        save_titles(&base, &titles);
        let loaded = load_titles(&base);
        // A blank title is no title: only the real one is kept.
        assert_eq!(loaded.get("ue:cat1").map(String::as_str), Some("Some Game"));
        assert!(!loaded.contains_key("ue:cat2"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
