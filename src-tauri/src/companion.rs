//! The phone half of the companion protocol: pairing with a PC that runs RecompDeck, and
//! talking to it. The PC shows a pairing link as a QR code
//! (`recompdeck://companion?host=..&port=..&token=..&name=..`); scanning it saves the PC's
//! address and its token (companion.json, kept owner-only through secret.rs), and every later
//! call signs with that token.
//!
//! Every failure comes back as a short stable code the window translates with t():
//! "companion-offline" (no answer, timeout, or a broken connection), "companion-unauthorized"
//! (the PC refused the token), the PC's own error code when it names one in its answer, else
//! "companion-failed". No token or address ever goes into an error message.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// One paired PC: where it is, the token it accepted, and the name it gave itself. Older or
/// half-written files parse too: a missing field stays empty.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Saved {
    pub host: String,
    pub port: u16,
    pub token: String,
    pub name: String,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("companion.json")
}

/// The start of a pairing link.
const PREFIX: &str = "recompdeck://companion";

/// A scanned pairing link: the PC's address, port and token, and its name when it gave one
/// (percent-decoded). Errors are stable codes: "companion-bad-link" (wrong shape, or no host
/// or port), "companion-bad-token" (the token isn't the 64 hex characters the protocol uses).
pub fn parse_link(text: &str) -> Result<Saved, String> {
    let text = text.trim();
    let Some((head, rest)) = text.split_at_checked(PREFIX.len()) else {
        return Err("companion-bad-link".into());
    };
    if !head.eq_ignore_ascii_case(PREFIX) {
        return Err("companion-bad-link".into());
    }
    // The link may end in a fragment or carry a path before the query; the pairs are what matter.
    let query = rest.trim_start_matches(['?', '/']).split('#').next().unwrap_or("");
    let mut saved = Saved::default();
    let mut port = String::new();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else { continue };
        match key {
            "host" => saved.host = value.trim().to_string(),
            "port" => port = value.trim().to_string(),
            "token" => saved.token = value.trim().to_string(),
            "name" => saved.name = pct_decode(value),
            _ => {}
        }
    }
    if saved.host.is_empty() {
        return Err("companion-bad-link".into());
    }
    saved.port = port.parse().map_err(|_| "companion-bad-link")?;
    saved.token = saved.token.to_ascii_lowercase();
    if saved.token.len() != 64 || !saved.token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("companion-bad-token".into());
    }
    Ok(saved)
}

/// Percent-decoded text (the name in the link): %20 and friends become the byte they name;
/// anything that isn't a valid escape stays as it is.
fn pct_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The paired PC, when there is one. A file that can't be read or parsed, or one without an
/// address, reads as no pairing (the player pairs again).
pub fn load(dir: &Path) -> Option<Saved> {
    let bytes = std::fs::read(file(dir)).ok()?;
    let s: Saved = serde_json::from_slice(&bytes).ok()?;
    (!s.host.is_empty()).then_some(s)
}

/// Saves the pairing. The token is a secret, so the file goes down owner-only (secret.rs),
/// written whole under a temp name first and only moved in place once it's complete.
pub fn save(dir: &Path, s: &Saved) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let temp = dir.join("companion.json.tmp");
    let bytes = serde_json::to_vec_pretty(s).unwrap_or_default();
    let saved = crate::secret::write_private(&temp, &bytes).and_then(|_| std::fs::rename(&temp, file(dir)));
    if saved.is_err() {
        // A failed write must not leave a half file behind to be read as a pairing.
        let _ = std::fs::remove_file(&temp);
    }
    saved
}

/// Forgets the pairing: the file goes, and with it the token.
pub fn forget(dir: &Path) {
    let _ = std::fs::remove_file(file(dir));
    let _ = std::fs::remove_file(dir.join("companion.json.tmp"));
}

/// How long a call waits for the PC before calling it offline (the protocol's own limit).
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Talks to one paired PC. Every call answers with the PC's JSON, or a stable error code
/// (see the module comment).
pub struct Client {
    pub http: reqwest::Client,
    pub saved: Saved,
}

impl Client {
    pub fn new(saved: Saved) -> Client {
        let http = reqwest::Client::builder().timeout(TIMEOUT).build().unwrap_or_default();
        Client { http, saved }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}:{}/v1/{}", self.saved.host, self.saved.port, path)
    }

    /// GET one endpoint. `auth`: whether to send the token (the PC doesn't ask for it on ping).
    async fn get(&self, path: &str, auth: bool) -> Result<Value, String> {
        let url = self.url(path);
        let mut req = self.http.get(&url);
        if auth {
            req = req.bearer_auth(&self.saved.token);
        }
        let r = req.send().await.map_err(|_| "companion-offline".to_string())?;
        finish(r).await
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let url = self.url(path);
        let r = self.http.post(&url).bearer_auth(&self.saved.token).json(&body).send().await.map_err(|_| "companion-offline".to_string())?;
        finish(r).await
    }

    /// Is the PC there at all? (The one call that needs no token.)
    pub async fn ping(&self) -> Result<Value, String> {
        self.get("ping", false).await
    }

    /// The PC's name, version and counts: {v, name, version, games, jobs, updates}.
    pub async fn status(&self) -> Result<Value, String> {
        self.get("status", true).await
    }

    /// The PC's library: {games: [{id, name, tag, version, state}]}.
    pub async fn library(&self) -> Result<Value, String> {
        self.get("library", true).await
    }

    /// The jobs running on the PC: {jobs: [{id, name, phase, pct}]}.
    pub async fn jobs(&self) -> Result<Value, String> {
        self.get("jobs", true).await
    }

    /// The updates the PC offers: {updates: [{id, name, installed_tag, latest_tag}]}.
    pub async fn updates(&self) -> Result<Value, String> {
        self.get("updates", true).await
    }

    /// Asks the PC to install/queue a game: {queued: true}.
    pub async fn queue(&self, id: &str) -> Result<Value, String> {
        self.post("queue", json!({"id": id})).await
    }

    /// Sends the PC a source URL to add: {added, name, games}.
    pub async fn send_source(&self, url: &str) -> Result<Value, String> {
        self.post("source", json!({"url": url})).await
    }
}

/// One answer from the PC: 2xx gives its JSON; 401 is always the refused token; anything else
/// gives the PC's own error code when it names one (a short string under "error"), else the
/// stable fallback. The body is never passed on: only the code is.
async fn finish(r: reqwest::Response) -> Result<Value, String> {
    if r.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err("companion-unauthorized".into());
    }
    let code = r.status().as_u16();
    let text = r.text().await.map_err(|_| "companion-offline".to_string())?;
    let parsed = serde_json::from_str::<Value>(&text).ok();
    if (200..300).contains(&code) {
        return match parsed {
            Some(v) => Ok(v),
            None => Err("companion-failed".into()),
        };
    }
    let said = parsed.as_ref().and_then(|v| v.get("error")).and_then(Value::as_str).map(str::trim).filter(|w| !w.is_empty() && w.len() <= 300);
    Err(said.unwrap_or("companion-failed").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A token of the shape the protocol uses (64 hex characters).
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// A folder of its own for one test, cleaned up by the test.
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rd-companion-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> Saved {
        Saved { host: "10.0.0.2".into(), port: 8791, token: TOKEN.into(), name: "Deck PC".into() }
    }

    // ---------- parse_link ----------

    #[test]
    fn a_full_link_gives_the_pairing() {
        let link = format!("recompdeck://companion?host=192.168.1.5&port=8791&token={TOKEN}&name=Deck%20PC");
        let s = parse_link(&link).unwrap();
        assert_eq!(s, Saved { host: "192.168.1.5".into(), port: 8791, token: TOKEN.into(), name: "Deck PC".into() });
    }

    #[test]
    fn the_order_of_fields_does_not_matter() {
        let link = format!("recompdeck://companion?name=PC&token={TOKEN}&host=my.pc&port=1234");
        let s = parse_link(&link).unwrap();
        assert_eq!((s.host.as_str(), s.port, s.name.as_str()), ("my.pc", 1234, "PC"));
    }

    #[test]
    fn a_link_without_a_name_still_pairs() {
        let link = format!("recompdeck://companion?host=10.0.0.2&port=8791&token={TOKEN}");
        let s = parse_link(&link).unwrap();
        assert_eq!(s.name, "");
        assert_eq!(s, Saved { host: "10.0.0.2".into(), port: 8791, token: TOKEN.into(), name: String::new() });
    }

    #[test]
    fn a_wrong_scheme_is_rejected() {
        assert_eq!(parse_link("https://example.com?host=a&port=1&token=x").unwrap_err(), "companion-bad-link");
        assert_eq!(parse_link(&format!("recompdeck://other?host=a&port=1&token={TOKEN}")).unwrap_err(), "companion-bad-link");
        assert_eq!(parse_link("not a link at all").unwrap_err(), "companion-bad-link");
    }

    #[test]
    fn a_missing_host_or_port_is_rejected() {
        let token = format!("token={TOKEN}");
        assert_eq!(parse_link(&format!("recompdeck://companion?port=8791&{token}")).unwrap_err(), "companion-bad-link");
        assert_eq!(parse_link(&format!("recompdeck://companion?host=10.0.0.2&{token}")).unwrap_err(), "companion-bad-link");
        assert_eq!(parse_link(&format!("recompdeck://companion?host=10.0.0.2&port=abc&{token}")).unwrap_err(), "companion-bad-link");
        assert_eq!(parse_link(&format!("recompdeck://companion?host=10.0.0.2&port=99999&{token}")).unwrap_err(), "companion-bad-link");
    }

    #[test]
    fn a_bad_token_is_rejected_as_its_own_code() {
        let base = "recompdeck://companion?host=10.0.0.2&port=8791";
        assert_eq!(parse_link(base).unwrap_err(), "companion-bad-token");
        assert_eq!(parse_link(&format!("{base}&token=short")).unwrap_err(), "companion-bad-token");
        let wrong = "z".repeat(64);
        assert_eq!(parse_link(&format!("{base}&token={wrong}")).unwrap_err(), "companion-bad-token");
    }

    #[test]
    fn a_token_in_capitals_is_lowered() {
        let upper = TOKEN.to_ascii_uppercase();
        let link = format!("recompdeck://companion?host=10.0.0.2&port=8791&token={upper}");
        assert_eq!(parse_link(&link).unwrap().token, TOKEN);
    }

    // ---------- save / load / forget ----------

    #[test]
    fn save_load_forget_roundtrip() {
        let dir = temp_dir("roundtrip");
        assert!(load(&dir).is_none());
        let s = sample();
        save(&dir, &s).unwrap();
        assert_eq!(load(&dir), Some(s.clone()));
        // Saving again replaces, it doesn't pile up.
        let s2 = Saved { host: "10.0.0.3".into(), ..s.clone() };
        save(&dir, &s2).unwrap();
        assert_eq!(load(&dir), Some(s2));
        forget(&dir);
        assert!(load(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_or_half_file_reads_as_no_pairing() {
        let dir = temp_dir("broken");
        std::fs::write(dir.join("companion.json"), b"not json").unwrap();
        assert!(load(&dir).is_none());
        // A file without an address pairs nobody.
        std::fs::write(dir.join("companion.json"), br#"{"port":8791,"token":"x"}"#).unwrap();
        assert!(load(&dir).is_none());
        // Missing fields stay empty instead of breaking the read.
        std::fs::write(dir.join("companion.json"), br#"{"host":"10.0.0.2"}"#).unwrap();
        let s = load(&dir).unwrap();
        assert_eq!((s.host.as_str(), s.port, s.name.as_str()), ("10.0.0.2", 0, ""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------- the client, against a stub PC ----------

    /// What the stub PC saw.
    #[derive(Default)]
    struct Seen {
        method: String,
        path: String,
        auth: Option<String>,
        body: String,
    }

    /// An answer the stub sends: a status line, the length, and close after.
    fn respond(code: u16, body: &str) -> String {
        format!("HTTP/1.1 {code} R\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn parse_request(bytes: &[u8]) -> Seen {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let Some(split) = text.find("\r\n\r\n") else {
            return Seen { method: text, ..Default::default() };
        };
        let (head, body) = (&text[..split], &text[split + 4..]);
        let mut lines = head.lines();
        let mut parts = lines.next().unwrap_or("").split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let auth = lines
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case("authorization").then(|| v.trim().to_string())
            });
        Seen { method, path, auth, body: body.to_string() }
    }

    /// A stub PC on a free port: it takes one connection, records the request, answers with
    /// `response`, and closes. Returns the address and the handle that ends with what it saw.
    async fn stub(response: String) -> (std::net::SocketAddr, tokio::task::JoinHandle<Seen>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let Ok((mut sock, _)) = listener.accept().await else {
                return Seen::default();
            };
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut seen = Seen::default();
            loop {
                let n = match sock.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                buf.extend_from_slice(&chunk[..n]);
                let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                // Read the whole body the request says it carries before answering.
                let head = String::from_utf8_lossy(&buf[..p]).into_owned();
                let want: usize = head
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse().ok())
                    .unwrap_or(0);
                while buf.len() < p + 4 + want {
                    let n = match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&chunk[..n]);
                }
                seen = parse_request(&buf);
                break;
            }
            let _ = sock.write_all(response.as_bytes()).await;
            let _ = sock.shutdown().await;
            seen
        });
        (addr, handle)
    }

    /// Runs one call against a fresh stub and gives back its answer and what the stub saw.
    async fn with_stub<F, Fut>(response: String, call: F) -> (Result<Value, String>, Seen)
    where
        F: FnOnce(Client) -> Fut,
        Fut: std::future::Future<Output = Result<Value, String>>,
    {
        let (addr, handle) = stub(response).await;
        let saved = Saved { host: "127.0.0.1".into(), port: addr.port(), token: TOKEN.into(), name: String::new() };
        let result = call(Client::new(saved)).await;
        let seen = handle.await.unwrap();
        (result, seen)
    }

    fn client_on(addr: std::net::SocketAddr) -> Client {
        Client::new(Saved { host: "127.0.0.1".into(), port: addr.port(), token: TOKEN.into(), name: String::new() })
    }

    #[tokio::test]
    async fn ping_asks_without_a_token_and_gives_the_pcs_answer() {
        let (r, seen) = with_stub(respond(200, r#"{"app":"recompdeck","v":1}"#), |c| async move { c.ping().await }).await;
        let v = r.unwrap();
        assert_eq!(v["app"], "recompdeck");
        assert_eq!(v["v"], 1);
        assert_eq!(seen.method, "GET");
        assert_eq!(seen.path, "/v1/ping");
        assert_eq!(seen.auth, None);
    }

    #[tokio::test]
    async fn the_read_endpoints_ask_with_the_token() {
        let answers = [("status", r#"{"v":1,"name":"PC","version":"1.0","games":1,"jobs":0,"updates":0}"#), ("library", r#"{"games":[]}"#), ("jobs", r#"{"jobs":[]}"#), ("updates", r#"{"updates":[]}"#)];
        for (name, body) in answers {
            let (r, seen) = with_stub(respond(200, body), {
                move |c: Client| async move {
                    match name {
                        "status" => c.status().await,
                        "library" => c.library().await,
                        "jobs" => c.jobs().await,
                        _ => c.updates().await,
                    }
                }
            })
            .await;
            assert!(r.is_ok(), "{name} should answer: {:?}", r.err());
            assert_eq!(seen.method, "GET");
            assert_eq!(seen.path, format!("/v1/{name}"));
            assert_eq!(seen.auth, Some(format!("Bearer {TOKEN}")));
        }
    }

    #[tokio::test]
    async fn queue_and_source_send_their_body_with_the_token() {
        let (r, seen) = with_stub(respond(200, r#"{"queued":true}"#), |c| async move { c.queue("sonic").await }).await;
        assert!(r.is_ok());
        assert_eq!(seen.method, "POST");
        assert_eq!(seen.path, "/v1/queue");
        assert_eq!(seen.auth, Some(format!("Bearer {TOKEN}")));
        assert_eq!(serde_json::from_str::<Value>(&seen.body).unwrap()["id"], "sonic");

        let (r, seen) = with_stub(respond(200, r#"{"added":true,"name":"Pack","games":2}"#), |c| async move { c.send_source("https://ex.com/a.zip").await }).await;
        assert!(r.is_ok());
        assert_eq!(seen.path, "/v1/source");
        assert_eq!(serde_json::from_str::<Value>(&seen.body).unwrap()["url"], "https://ex.com/a.zip");
    }

    #[tokio::test]
    async fn a_refused_token_is_unauthorized_whatever_the_body_says() {
        let (r, _) = with_stub(respond(401, r#"{"error":"unauthorized"}"#), |c| async move { c.status().await }).await;
        assert_eq!(r.unwrap_err(), "companion-unauthorized");
        let (r, _) = with_stub(respond(401, "no body here"), |c| async move { c.jobs().await }).await;
        assert_eq!(r.unwrap_err(), "companion-unauthorized");
    }

    #[tokio::test]
    async fn the_pcs_own_error_code_passes_through() {
        let (r, _) = with_stub(respond(502, r#"{"error":"failed","message":"disk full"}"#), |c| async move { c.queue("x").await }).await;
        assert_eq!(r.unwrap_err(), "failed");
        let (r, _) = with_stub(respond(409, r#"{"error":"busy"}"#), |c| async move { c.queue("x").await }).await;
        assert_eq!(r.unwrap_err(), "busy");
        let (r, _) = with_stub(respond(404, r#"{"error":"unknown_game"}"#), |c| async move { c.queue("x").await }).await;
        assert_eq!(r.unwrap_err(), "unknown_game");
    }

    #[tokio::test]
    async fn an_answer_without_a_usable_code_says_failed() {
        // A failure with no JSON at all (a proxy's page, say).
        let (r, _) = with_stub(respond(500, "<html>oops</html>"), |c| async move { c.status().await }).await;
        assert_eq!(r.unwrap_err(), "companion-failed");
        // A success that isn't JSON the phone can read.
        let (r, _) = with_stub(respond(200, "not json"), |c| async move { c.library().await }).await;
        assert_eq!(r.unwrap_err(), "companion-failed");
    }

    #[tokio::test]
    async fn no_pc_answering_is_offline() {
        // A port nothing listens on: the connect fails, which is the PC being unreachable.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let err = client_on(addr).ping().await.unwrap_err();
        assert_eq!(err, "companion-offline");
    }
}