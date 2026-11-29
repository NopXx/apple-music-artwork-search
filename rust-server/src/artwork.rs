//! Port of `lib/artwork.js`: iTunes search, Apple Music motion artwork and
//! audio traits, m3u8 variant parsing. Output shapes match the Node version.

use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine;
use futures::future::join_all;
use indexmap::IndexMap;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Map, Value};
use tokio::sync::Mutex;
use url::Url;

const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
const TIMEOUT: Duration = Duration::from_millis(8000);
const BUNDLE_TIMEOUT: Duration = Duration::from_millis(15000);

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

static RE_UPSIZE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)/\d+x\d+bb\.(jpg|png)$").unwrap());
static RE_MUSIC_HOST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(^|\.)music\.apple\.com$").unwrap());
static RE_ITUNES_HOST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(^|\.)itunes\.apple\.com$").unwrap());
static RE_DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+$").unwrap());
static RE_RESOLUTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"RESOLUTION=(\d+)x(\d+)").unwrap());
static RE_BUNDLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"/assets/index[^"']*\.js"#).unwrap());
static RE_JWT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"eyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+").unwrap()
});
static RE_HEX6: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-fA-F]{6}$").unwrap());

/// Lenient base64 like Node's `Buffer.from(s, 'base64')` for JWT payloads.
static B64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::URL_SAFE,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// Upstream base URLs, overridable via env so benchmarks can use a mock.
pub struct Upstreams {
    pub itunes: String,
    pub music: String,
    pub amp: String,
}

impl Upstreams {
    pub fn from_env() -> Self {
        let get = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
        Self {
            itunes: get("ITUNES_BASE", "https://itunes.apple.com"),
            music: get("APPLE_MUSIC_BASE", "https://music.apple.com"),
            amp: get("AMP_API_BASE", "https://amp-api.music.apple.com"),
        }
    }
}

pub struct Artwork {
    http: reqwest::Client,
    up: Upstreams,
    token: Mutex<(Option<String>, i64)>,
}

// ---------- JS-ish helpers ----------

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `it.key || null`
fn or_null(it: &Value, key: &str) -> Value {
    let v = it.get(key);
    if truthy(v) {
        v.cloned().unwrap()
    } else {
        Value::Null
    }
}

fn js_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn upsize_artwork(url: &str, size: u32) -> Option<String> {
    if url.is_empty() {
        return None;
    }
    let rep = format!("/{size}x{size}bb.$1");
    Some(RE_UPSIZE.replace(url, rep.as_str()).into_owned())
}

/// Mirrors `new URL(raw)` + `searchParams.delete(...)` + `toString()`.
pub fn sanitize_apple_url(raw: Option<&Value>, drop_track_id: bool) -> Value {
    if !truthy(raw) {
        return Value::Null;
    }
    let raw = js_str(raw.unwrap());
    let Ok(mut u) = Url::parse(&raw) else {
        return Value::String(raw);
    };
    let kept: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| k != "uo" && !(drop_track_id && k == "i"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        u.set_query(None);
    } else {
        u.query_pairs_mut().clear().extend_pairs(kept);
    }
    Value::String(u.to_string())
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Animation {
    pub best: Option<String>,
    pub best_tall: Option<String>,
    pub square: IndexMap<String, String>,
    pub tall: IndexMap<String, String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Colors {
    pub bg: Option<String>,
    pub text1: Option<String>,
    pub text2: Option<String>,
    pub text3: Option<String>,
    pub text4: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    pub track_id: Value,
    pub collection_id: Value,
    pub track: Value,
    pub artist: Value,
    pub album: Value,
    pub artwork_small: Value,
    pub artwork: Option<String>,
    pub artwork_hi: Option<String>,
    pub artwork_ultra: Option<String>,
    pub track_view_url: Value,
    pub collection_view_url: Value,
    pub artist_view_url: Value,
    pub release_date: Value,
    pub preview_url: Value,
    // Only present when the search asked for animation (Node adds them lazily).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animation: Option<Option<Animation>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_traits: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colors: Option<Option<Colors>>,
}

fn first_truthy(it: &Value, keys: &[&str]) -> Value {
    for k in keys {
        if truthy(it.get(*k)) {
            return it[*k].clone();
        }
    }
    Value::String(String::new())
}

fn map_itunes_item(it: &Value) -> Item {
    let small = first_truthy(it, &["artworkUrl100"]);
    let small_s = js_str(&small);
    Item {
        id: if truthy(it.get("trackId")) {
            Some(it["trackId"].clone())
        } else {
            it.get("collectionId").cloned()
        },
        track_id: or_null(it, "trackId"),
        collection_id: or_null(it, "collectionId"),
        track: first_truthy(it, &["trackName", "collectionName"]),
        artist: first_truthy(it, &["artistName"]),
        album: first_truthy(it, &["collectionName"]),
        artwork: upsize_artwork(&small_s, 600),
        artwork_hi: upsize_artwork(&small_s, 1000),
        artwork_ultra: upsize_artwork(&small_s, 3000),
        artwork_small: small,
        track_view_url: sanitize_apple_url(it.get("trackViewUrl"), false),
        collection_view_url: sanitize_apple_url(it.get("collectionViewUrl"), true),
        artist_view_url: or_null(it, "artistViewUrl"),
        release_date: or_null(it, "releaseDate"),
        preview_url: or_null(it, "previewUrl"),
        animation: None,
        audio_traits: None,
        colors: None,
    }
}

pub struct Parsed {
    pub id: String,
    pub kind: &'static str,
}

/// Apple Music URLs:
///   https://music.apple.com/<cc>/album/<slug>/<albumId>?i=<trackId>
///   https://music.apple.com/<cc>/album/<slug>/<albumId>
///   https://music.apple.com/<cc>/song/<slug>/<trackId>
pub fn parse_apple_music_url(input: &str) -> Option<Parsed> {
    let u = Url::parse(input).ok()?;
    let host = u.host_str()?;
    if !RE_MUSIC_HOST.is_match(host) && !RE_ITUNES_HOST.is_match(host) {
        return None;
    }
    if let Some((_, i)) = u.query_pairs().find(|(k, _)| k == "i") {
        if RE_DIGITS.is_match(&i) {
            return Some(Parsed { id: i.into_owned(), kind: "track" });
        }
    }
    let segs: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    let last = *segs.last()?;
    if RE_DIGITS.is_match(last) {
        let kind = if segs.contains(&"song") { "track" } else { "album" };
        return Some(Parsed { id: last.to_string(), kind });
    }
    None
}

fn pick_best(map: &IndexMap<String, String>) -> Option<String> {
    if map.is_empty() {
        return None;
    }
    let num = |k: &str| -> i64 {
        k.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    };
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort_by_key(|k| std::cmp::Reverse(num(k)));
    let preferred = keys.iter().find(|k| num(k) <= 1080).unwrap_or(&keys[0]);
    map.get(*preferred).cloned()
}

#[derive(Default)]
struct Variants {
    square: IndexMap<String, String>,
    tall: IndexMap<String, String>,
}

fn merge(parsed: Vec<Variants>) -> Variants {
    let mut out = Variants::default();
    for p in parsed {
        out.square.extend(p.square); // same semantics as Object.assign
        out.tall.extend(p.tall);
    }
    out
}

pub struct AnimationData {
    pub best: Option<String>,
    pub best_tall: Option<String>,
    pub square: IndexMap<String, String>,
    pub tall: IndexMap<String, String>,
    pub audio_traits: Vec<Value>,
    pub colors: Option<Colors>,
}

struct Amp {
    masters: Vec<String>,
    audio_traits: Vec<Value>,
    colors: Option<Colors>,
}

impl Amp {
    fn empty() -> Self {
        Self { masters: vec![], audio_traits: vec![], colors: None }
    }
}

fn masters_from(ev: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(Value::Object(ev)) = ev {
        for v in ev.values() {
            if let Some(Value::String(s)) = v.get("video") {
                if !out.contains(s) {
                    out.push(s.clone());
                }
            }
        }
    }
    out
}

fn err_str(e: &Error) -> String {
    format!("Error: {e}")
}

impl Artwork {
    pub fn new(up: Upstreams) -> Self {
        let http = reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .expect("http client");
        Self { http, up, token: Mutex::new((None, 0)) }
    }

    async fn fetch_text(&self, url: &str, timeout: Duration, browser: bool) -> Result<String> {
        let mut req = self.http.get(url).timeout(timeout);
        if browser {
            req = req.header("User-Agent", UA).header("Accept", "text/html");
        }
        let r = req.send().await?;
        if !r.status().is_success() {
            return Err(format!("HTTP {}", r.status().as_u16()).into());
        }
        Ok(r.text().await?)
    }

    async fn fetch_json(&self, url: &str) -> Result<Value> {
        let text = self.fetch_text(url, TIMEOUT, false).await?;
        Ok(serde_json::from_str(&text)?)
    }

    async fn lookup_by_id(&self, id: &str, kind: &str) -> Result<Option<Value>> {
        // Build the query in its own scope: the serializer isn't Send.
        let q = {
            let mut q = form_urlencoded::Serializer::new(String::new());
            q.append_pair("id", id);
            if kind == "album" {
                q.append_pair("entity", "song");
                q.append_pair("limit", "1");
            }
            q.finish()
        };
        let url = format!("{}/lookup?{q}", self.up.itunes);
        let data = self.fetch_json(&url).await?;
        let results = data.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
        if kind == "album" {
            if let Some(t) = results.iter().find(|r| r.get("wrapperType") == Some(&json!("track"))) {
                return Ok(Some(t.clone()));
            }
        }
        Ok(results.into_iter().next())
    }

    pub async fn search_itunes(&self, input: &str, limit: &str) -> Result<Vec<Item>> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Ok(vec![]);
        }
        if let Some(p) = parse_apple_music_url(trimmed) {
            let item = self.lookup_by_id(&p.id, p.kind).await?;
            return Ok(item.iter().map(map_itunes_item).collect());
        }
        let q = form_urlencoded::Serializer::new(String::new())
            .append_pair("term", trimmed)
            .append_pair("media", "music")
            .append_pair("entity", "musicTrack")
            .append_pair("limit", limit)
            .finish();
        let url = format!("{}/search?{}", self.up.itunes, q);
        let data = self.fetch_json(&url).await?;
        Ok(data
            .get("results")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(map_itunes_item).collect())
            .unwrap_or_default())
    }

    async fn parse_m3u8_variants(&self, master: &str) -> Variants {
        let text = match self.fetch_text(master, TIMEOUT, false).await {
            Ok(t) => t,
            Err(e) => {
                eprintln!("[artwork] master playlist error: {e}");
                return Variants::default();
            }
        };
        let mut out = Variants::default();
        let mut px: std::collections::HashMap<String, u64> = Default::default();
        let mut current: Option<&str> = None;
        for raw in text.split('\n') {
            let line = raw.trim();
            if line.starts_with("#EXT-X-STREAM-INF") {
                current = Some(line);
            } else if line.starts_with("https://") && line.ends_with(".m3u8") && current.is_some() {
                if let Some(m) = RE_RESOLUTION.captures(current.unwrap()) {
                    let w: u64 = m[1].parse().unwrap_or(0);
                    let h: u64 = m[2].parse().unwrap_or(0);
                    let mp4 = if line.contains("_-.m3u8") {
                        line.replacen("_-.m3u8", "_-.mp4", 1)
                    } else {
                        format!("{}-.mp4", &line[..line.len() - ".m3u8".len()])
                    };
                    let is_tall = h > w;
                    let pixels = w * h;
                    let label = format!("{h}p");
                    let key = format!("{}{label}", if is_tall { "t:" } else { "s:" });
                    let bucket = if is_tall { &mut out.tall } else { &mut out.square };
                    if !bucket.contains_key(&label) || pixels > px.get(&key).copied().unwrap_or(0) {
                        bucket.insert(label, mp4);
                        px.insert(key, pixels);
                    }
                }
                current = None;
            }
        }
        out
    }

    /// Fetch and merge every master playlist concurrently. Built with a plain
    /// loop: `join_all(iter.map(|m| ...))` trips a rustc HRTB bug that makes the
    /// handler future non-Send.
    async fn parse_all(&self, masters: &[String]) -> Variants {
        let mut futs = Vec::with_capacity(masters.len());
        for m in masters {
            futs.push(Box::pin(self.parse_m3u8_variants(m)));
        }
        merge(join_all(futs).await)
    }

    async fn fetch_token_fresh(&self) -> Result<String> {
        let html = self
            .fetch_text(&format!("{}/us/browse", self.up.music), TIMEOUT, true)
            .await?;
        let bundle = RE_BUNDLE
            .find(&html)
            .ok_or("cannot locate Apple Music JS bundle")?
            .as_str()
            .to_string();
        let js = self
            .fetch_text(&format!("{}{bundle}", self.up.music), BUNDLE_TIMEOUT, false)
            .await?;
        let jwt = RE_JWT.find(&js).ok_or("cannot extract dev token from bundle")?;
        Ok(jwt.as_str().to_string())
    }

    /// Apple Music developer token, extracted once from the web player bundle.
    /// Unlike the Node version, concurrent callers wait on one fetch.
    async fn dev_token(&self) -> Result<String> {
        let mut g = self.token.lock().await;
        let now = now_secs();
        if let Some(t) = &g.0 {
            if g.1 - now > 300 {
                return Ok(t.clone());
            }
        }
        let jwt = self.fetch_token_fresh().await?;
        let mut exp = now + 86400;
        if let Some(payload) = jwt.split('.').nth(1) {
            if let Ok(bytes) = B64.decode(payload) {
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                    if let Some(e) = v.get("exp").and_then(Value::as_i64) {
                        if e != 0 {
                            exp = e;
                        }
                    }
                }
            }
        }
        *g = (Some(jwt.clone()), exp);
        Ok(jwt)
    }

    fn type_for(kind: &str) -> Option<&'static str> {
        match kind {
            "album" => Some("albums"),
            "track" => Some("songs"),
            _ => None,
        }
    }

    async fn fetch_album_amp(&self, id: &str, kind: &str) -> Result<Amp> {
        let Some(ty) = Self::type_for(kind) else {
            return Ok(Amp::empty());
        };
        let token = self.dev_token().await?;
        let url = format!(
            "{}/v1/catalog/us/{ty}/{id}?extend=editorialVideo,audioTraits",
            self.up.amp
        );
        let r = self
            .http
            .get(&url)
            .timeout(TIMEOUT)
            .header("Authorization", format!("Bearer {token}"))
            .header("Origin", "https://music.apple.com")
            .header("Accept", "application/json")
            .send()
            .await?;
        if r.status().as_u16() == 401 {
            *self.token.lock().await = (None, 0);
        }
        if !r.status().is_success() {
            return Ok(Amp::empty());
        }
        let data: Value = serde_json::from_slice(&r.bytes().await?)?;
        let attrs = data.pointer("/data/0/attributes").cloned().unwrap_or(json!({}));
        let masters = masters_from(attrs.get("editorialVideo"));
        let audio_traits = attrs
            .get("audioTraits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let art = attrs.get("artwork").cloned().unwrap_or(json!({}));
        let hex = |k: &str| match art.get(k) {
            Some(Value::String(c)) if RE_HEX6.is_match(c) => Some(format!("#{c}")),
            _ => None,
        };
        let colors = truthy(art.get("bgColor")).then(|| Colors {
            bg: hex("bgColor"),
            text1: hex("textColor1"),
            text2: hex("textColor2"),
            text3: hex("textColor3"),
            text4: hex("textColor4"),
        });
        Ok(Amp { masters, audio_traits, colors })
    }

    pub async fn get_animation(&self, id: &str, kind: &str) -> AnimationData {
        let amp = match self.fetch_album_amp(id, kind).await {
            Ok(a) => a,
            Err(e) => {
                eprintln!("[artwork] amp-api error: {e}");
                Amp::empty()
            }
        };
        let v = self.parse_all(&amp.masters).await;
        AnimationData {
            best: pick_best(&v.square),
            best_tall: pick_best(&v.tall),
            square: v.square,
            tall: v.tall,
            audio_traits: amp.audio_traits,
            colors: amp.colors,
        }
    }

    /// Step-by-step diagnostics for the motion pipeline (token → amp-api → m3u8).
    pub async fn diagnose_motion(&self, id: &str, kind: &str) -> Map<String, Value> {
        let mut steps = Map::new();
        let fail = |steps: Map<String, Value>| {
            let mut m = Map::new();
            m.insert("ok".into(), json!(false));
            m.insert("steps".into(), Value::Object(steps));
            m
        };

        // 1. dev token
        let token: Result<String> = async {
            let html = self
                .fetch_text(&format!("{}/us/browse", self.up.music), TIMEOUT, true)
                .await?;
            let bundle = RE_BUNDLE.find(&html).map(|m| m.as_str().to_string());
            steps.insert(
                "browseHtml".into(),
                json!({ "ok": true, "len": html.encode_utf16().count(), "bundle": bundle }),
            );
            let bundle = bundle.ok_or("bundle not found in browse HTML")?;
            let js = self
                .fetch_text(&format!("{}{bundle}", self.up.music), BUNDLE_TIMEOUT, false)
                .await?;
            let jwt = RE_JWT.find(&js).map(|m| m.as_str().to_string());
            steps.insert(
                "bundleJs".into(),
                json!({ "ok": true, "len": js.encode_utf16().count(), "jwtFound": jwt.is_some() }),
            );
            let jwt = jwt.ok_or("jwt not found in bundle")?;
            steps.insert(
                "token".into(),
                json!({ "ok": true, "preview": format!("{}…", &jwt[..24.min(jwt.len())]) }),
            );
            Ok(jwt)
        }
        .await;
        let token = match token {
            Ok(t) => t,
            Err(e) => {
                steps.insert("token".into(), json!({ "ok": false, "error": err_str(&e) }));
                return fail(steps);
            }
        };

        // 2. amp-api
        let ty = Self::type_for(kind).unwrap_or("undefined");
        let amp_url = format!("{}/v1/catalog/us/{ty}/{id}?extend=editorialVideo", self.up.amp);
        let amp: Result<std::result::Result<Vec<String>, ()>> = async {
            let r = self
                .http
                .get(&amp_url)
                .timeout(TIMEOUT)
                .header("Authorization", format!("Bearer {token}"))
                .header("Origin", "https://music.apple.com")
                .header("Accept", "application/json")
                .send()
                .await?;
            let status = r.status();
            let body = r.text().await?;
            let mut step = json!({ "ok": status.is_success(), "status": status.as_u16(), "len": body.encode_utf16().count() });
            if !status.is_success() {
                step["bodyPreview"] = json!(body.chars().take(300).collect::<String>());
                steps.insert("ampApi".into(), step);
                return Ok(Err(()));
            }
            steps.insert("ampApi".into(), step);
            let data: Value = serde_json::from_str(&body)?;
            let ev = data.pointer("/data/0/attributes/editorialVideo").cloned();
            let masters = masters_from(ev.as_ref());
            let keys: Vec<String> = match &ev {
                Some(Value::Object(o)) => o.keys().cloned().collect(),
                _ => vec![],
            };
            steps.insert("editorialVideo".into(), json!({ "keys": keys, "masters": masters }));
            Ok(Ok(masters))
        }
        .await;
        let masters = match amp {
            Ok(Ok(m)) => m,
            Ok(Err(())) => return fail(steps),
            Err(e) => {
                steps.insert("ampApi".into(), json!({ "ok": false, "error": err_str(&e) }));
                return fail(steps);
            }
        };

        // 3. m3u8 parse
        let v = self.parse_all(&masters).await;
        steps.insert(
            "variants".into(),
            json!({
                "squareKeys": v.square.keys().collect::<Vec<_>>(),
                "tallKeys": v.tall.keys().collect::<Vec<_>>(),
            }),
        );
        let mut m = Map::new();
        m.insert("ok".into(), json!(true));
        m.insert("steps".into(), Value::Object(steps));
        m.insert("best".into(), json!(pick_best(&v.square)));
        m.insert("bestTall".into(), json!(pick_best(&v.tall)));
        m
    }
}
