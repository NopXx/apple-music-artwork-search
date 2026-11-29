//! Rust port of `server.js`. Same routes, same JSON shapes:
//!   GET /api/search?term=&limit=&animation=
//!   GET /api/debug?id=&kind=  |  ?term=<appleMusicUrl>
//!   GET /api/stars
//!   everything else → static files from ../public

mod artwork;

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use artwork::{Animation, Artwork, Colors, Upstreams};
use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures::future::join_all;
use serde_json::{json, Value};
use tower_http::services::ServeDir;

const GITHUB_REPO: &str = "NopXx/apple-music-artwork-search";
const STARS_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Clone)]
struct CachedAnim {
    animation: Option<Animation>,
    audio_traits: Vec<Value>,
    colors: Option<Colors>,
}

struct AppState {
    artwork: Artwork,
    anim_cache: Mutex<lru::LruCache<String, CachedAnim>>,
    stars: Mutex<(Option<Value>, Option<Instant>)>,
    http: reqwest::Client,
    github_base: String,
}

type Shared = Arc<AppState>;

/// First value for each key, like Express's `req.query.x` for single params.
fn query(raw: &Option<String>) -> HashMap<String, String> {
    let mut m = HashMap::new();
    if let Some(q) = raw {
        for (k, v) in form_urlencoded::parse(q.as_bytes()) {
            m.entry(k.into_owned()).or_insert_with(|| v.into_owned());
        }
    }
    m
}

/// `Math.min(Number(limit) || 25, 50)`, formatted the way JS stringifies it.
fn js_limit(raw: Option<&String>) -> String {
    let n = match raw.map(|s| s.trim()) {
        None => f64::NAN,
        Some("") => 0.0,
        Some(s) => s.parse::<f64>().unwrap_or(f64::NAN),
    };
    let n = if n.is_nan() || n == 0.0 { 25.0 } else { n };
    let n = n.min(50.0);
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

/// Adds animation / audioTraits / colors to one result, via the LRU cache.
async fn attach_animation(st: &Shared, r: &mut artwork::Item) {
    let cid = match &r.collection_id {
        Value::Number(n) => n.to_string(),
        Value::String(s) if !s.is_empty() => s.clone(),
        _ => return,
    };
    let key = format!("album:{cid}");
    let cached = st.anim_cache.lock().unwrap().get(&key).cloned();
    let c = match cached {
        Some(c) => c,
        None => {
            let d = st.artwork.get_animation(&cid, "album").await;
            let animation = (d.best.is_some() || d.best_tall.is_some()).then(|| Animation {
                best: d.best,
                best_tall: d.best_tall,
                square: d.square,
                tall: d.tall,
            });
            let c = CachedAnim { animation, audio_traits: d.audio_traits, colors: d.colors };
            st.anim_cache.lock().unwrap().put(key, c.clone());
            c
        }
    };
    r.animation = Some(c.animation);
    r.audio_traits = Some(c.audio_traits);
    r.colors = Some(c.colors);
}

async fn api_search(State(st): State<Shared>, RawQuery(raw): RawQuery) -> Response {
    let q = query(&raw);
    let term = q.get("term").cloned().unwrap_or_default();
    if term.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "missing term");
    }
    let limit = js_limit(q.get("limit"));
    let include_anim = !matches!(q.get("animation").map(String::as_str), Some("0" | "false"));

    let mut results = match st.artwork.search_itunes(&term, &limit).await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[api/search] {e}");
            return err(StatusCode::BAD_GATEWAY, e.to_string());
        }
    };

    if include_anim {
        let mut futs = Vec::with_capacity(results.len());
        for r in results.iter_mut() {
            futs.push(Box::pin(attach_animation(&st, r)));
        }
        join_all(futs).await;
    }
    Json(json!({ "results": results })).into_response()
}

async fn api_debug(State(st): State<Shared>, RawQuery(raw): RawQuery) -> Response {
    let q = query(&raw);
    let mut id = q.get("id").cloned().unwrap_or_default();
    let mut kind = q.get("kind").cloned().unwrap_or_else(|| "album".into());
    let term = q.get("term").cloned().unwrap_or_default();
    if !term.is_empty() {
        if let Some(p) = artwork::parse_apple_music_url(&term) {
            id = p.id;
            kind = if p.kind == "track" { "track" } else { "album" }.into();
        }
    }
    if id.is_empty() {
        return err(StatusCode::BAD_REQUEST, "provide id (+kind) or term");
    }
    let result = st.artwork.diagnose_motion(&id, &kind).await;
    let mut out = serde_json::Map::new();
    out.insert("id".into(), json!(id));
    out.insert("kind".into(), json!(kind));
    out.extend(result);
    Json(Value::Object(out)).into_response()
}

/// GitHub star count for the nav badge, cached so visitors share one request.
async fn api_stars(State(st): State<Shared>) -> Response {
    {
        let g = st.stars.lock().unwrap();
        if let (Some(s), Some(at)) = (&g.0, g.1) {
            if !s.is_null() && at.elapsed() < STARS_TTL {
                return Json(json!({ "stars": s })).into_response();
            }
        }
    }
    let fetched: Result<Value, artwork::Error> = async {
        let r = st
            .http
            .get(format!("{}/repos/{GITHUB_REPO}", st.github_base))
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "apple-music-artwork-search")
            .timeout(Duration::from_secs(5))
            .send()
            .await?;
        if !r.status().is_success() {
            return Err(format!("GitHub HTTP {}", r.status().as_u16()).into());
        }
        let data: Value = serde_json::from_slice(&r.bytes().await?)?;
        Ok(data.get("stargazers_count").cloned().unwrap_or(Value::Null))
    }
    .await;
    let mut g = st.stars.lock().unwrap();
    if let Ok(stars) = fetched {
        *g = (Some(stars), Some(Instant::now()));
    }
    // On failure serve the stale count (or null) so the badge just stays hidden.
    Json(json!({ "stars": g.0.clone().unwrap_or(Value::Null) })).into_response()
}

fn public_dir() -> PathBuf {
    if let Ok(p) = std::env::var("PUBLIC_DIR") {
        return p.into();
    }
    let cwd = PathBuf::from("public");
    if cwd.is_dir() {
        return cwd;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("public")
}

fn main() {
    // WORKERS=1 gives a single-threaded runtime, for a like-for-like comparison
    // with Node's single event loop. Default: one worker per core.
    let workers: usize = std::env::var("WORKERS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut rt = tokio::runtime::Builder::new_multi_thread();
    if workers > 0 {
        rt.worker_threads(workers);
    }
    rt.enable_all().build().expect("tokio runtime").block_on(serve());
}

async fn serve() {
    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".into());
    let state = Arc::new(AppState {
        artwork: Artwork::new(Upstreams::from_env()),
        anim_cache: Mutex::new(lru::LruCache::new(NonZeroUsize::new(100).unwrap())),
        stars: Mutex::new((None, None)),
        http: reqwest::Client::new(),
        github_base: std::env::var("GITHUB_API_BASE").unwrap_or_else(|_| "https://api.github.com".into()),
    });

    let app = Router::new()
        .route("/api/search", get(api_search))
        .route("/api/debug", get(api_debug))
        .route("/api/stars", get(api_stars))
        .fallback_service(ServeDir::new(public_dir()))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .expect("bind");
    println!("apple-music-artwork-search (rust) listening on http://localhost:{port}");
    axum::serve(listener, app).await.expect("server");
}

