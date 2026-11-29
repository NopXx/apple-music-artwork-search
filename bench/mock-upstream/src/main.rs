//! Local stand-in for every upstream the backend calls (iTunes Search, the
//! Apple Music web player, amp-api, the HLS master playlists, GitHub), so the
//! benchmark measures the servers and not the internet.
//!
//! A search term starting with "cold" returns fresh collectionIds on every
//! request, so the server's animation cache always misses and it runs the full
//! fan-out (1 search + N amp-api + 2N playlist fetches). Any other term returns
//! stable ids, so after the first request only the search call reaches here.
//!
//! Env: PORT (default 4000), MOCK_DELAY_MS (default 0) added to every response.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::extract::{Path, RawQuery};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::json;

static COUNTER: AtomicU64 = AtomicU64::new(1);

fn delay() -> Duration {
    Duration::from_millis(
        std::env::var("MOCK_DELAY_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(0),
    )
}

async fn wait() {
    let d = delay();
    if !d.is_zero() {
        tokio::time::sleep(d).await;
    }
}

fn base() -> String {
    format!("http://127.0.0.1:{}", std::env::var("PORT").unwrap_or_else(|_| "4000".into()))
}

fn param(raw: &Option<String>, key: &str) -> Option<String> {
    let q = raw.as_deref()?;
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.replace('+', " "))
    })
}

fn track(i: u64, collection_id: u64) -> serde_json::Value {
    json!({
        "wrapperType": "track",
        "kind": "song",
        "artistId": 100 + i,
        "collectionId": collection_id,
        "trackId": collection_id * 100 + i,
        "artistName": format!("Artist {i}"),
        "collectionName": format!("Album {collection_id}"),
        "trackName": format!("Song number {i}"),
        "artistViewUrl": format!("https://music.apple.com/us/artist/artist-{i}/{}?uo=4", 100 + i),
        "collectionViewUrl": format!("https://music.apple.com/us/album/album/{collection_id}?i={}&uo=4", collection_id * 100 + i),
        "trackViewUrl": format!("https://music.apple.com/us/album/album/{collection_id}?i={}&uo=4", collection_id * 100 + i),
        "previewUrl": format!("https://audio-ssl.itunes.apple.com/preview/{collection_id}-{i}.m4a"),
        "artworkUrl100": format!("https://is1-ssl.mzstatic.com/image/thumb/Music/{collection_id}/source/100x100bb.jpg"),
        "releaseDate": "2024-05-17T12:00:00Z",
        "trackTimeMillis": 201000,
        "country": "USA",
        "currency": "USD",
        "primaryGenreName": "Pop",
        "isStreamable": true
    })
}

async fn search(RawQuery(raw): RawQuery) -> impl IntoResponse {
    wait().await;
    let term = param(&raw, "term").unwrap_or_default();
    let limit: u64 = param(&raw, "limit").and_then(|s| s.parse().ok()).unwrap_or(25).min(50);
    let cold = term.starts_with("cold");
    let results: Vec<_> = (0..limit)
        .map(|i| {
            let cid = if cold { COUNTER.fetch_add(1, Ordering::Relaxed) + 1_000_000 } else { 5000 + i };
            track(i, cid)
        })
        .collect();
    let body = json!({ "resultCount": results.len(), "results": results });
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], body.to_string())
}

async fn browse() -> impl IntoResponse {
    wait().await;
    let html = format!(
        "<!doctype html><html><head><script type=\"module\" crossorigin src=\"/assets/index-mock123.js\"></script></head><body>{}</body></html>",
        "<div class=\"filler\"></div>".repeat(400)
    );
    ([(header::CONTENT_TYPE, "text/html")], html)
}

async fn bundle() -> impl IntoResponse {
    wait().await;
    let header_b64 = URL_SAFE_NO_PAD.encode(r#"{"alg":"ES256","typ":"JWT","kid":"MOCK"}"#);
    let payload = URL_SAFE_NO_PAD.encode(r#"{"iss":"MOCK","iat":1700000000,"exp":4102444800,"root_https_origin":["apple.com"]}"#);
    let jwt = format!("{header_b64}.{payload}.c2lnbmF0dXJlLW1vY2stc2lnbmF0dXJl");
    let js = format!("{}const t=\"{jwt}\";{}", "var a=1;".repeat(2000), "var b=2;".repeat(2000));
    ([(header::CONTENT_TYPE, "application/javascript")], js)
}

async fn amp(Path((ty, id)): Path<(String, String)>) -> impl IntoResponse {
    wait().await;
    let b = base();
    let body = json!({
        "data": [{
            "id": id,
            "type": ty,
            "attributes": {
                "name": format!("Album {id}"),
                "artwork": { "width": 3000, "height": 3000, "url": "https://example/{w}x{h}bb.jpg",
                    "bgColor": "1a2b3c", "textColor1": "ffffff", "textColor2": "eeeeee",
                    "textColor3": "dddddd", "textColor4": "cccccc" },
                "audioTraits": ["atmos", "lossless", "lossy-stereo", "spatial"],
                "editorialVideo": {
                    "motionDetailSquare": { "previewFrame": {}, "video": format!("{b}/hls/{id}/square.m3u8") },
                    "motionSquareVideo1x1": { "previewFrame": {}, "video": format!("{b}/hls/{id}/square.m3u8") },
                    "motionDetailTall": { "previewFrame": {}, "video": format!("{b}/hls/{id}/tall.m3u8") }
                }
            }
        }]
    });
    ([(header::CONTENT_TYPE, "application/json")], body.to_string())
}

async fn hls(Path((id, name)): Path<(String, String)>) -> impl IntoResponse {
    wait().await;
    let tall = name.starts_with("tall");
    let name = name.trim_end_matches(".m3u8");
    let sizes: &[(u32, u32)] = if tall {
        &[(540, 960), (720, 1280), (1080, 1920), (1440, 2560)]
    } else {
        &[(480, 480), (720, 720), (1080, 1080), (2048, 2048), (3840, 3840)]
    };
    let mut s = String::from("#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for (w, h) in sizes {
        s.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={},AVERAGE-BANDWIDTH={},CODECS=\"avc1.64001f\",RESOLUTION={w}x{h},FRAME-RATE=29.970\nhttps://mvod.itunes.apple.com/itunes-assets/{id}/{name}_{w}x{h}_-.m3u8\n",
            w * h * 3, w * h * 2
        ));
    }
    ([(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")], s)
}

async fn github() -> impl IntoResponse {
    wait().await;
    axum::Json(json!({ "id": 1, "full_name": "NopXx/apple-music-artwork-search", "stargazers_count": 42 }))
}

#[tokio::main]
async fn main() {
    let port = std::env::var("PORT").unwrap_or_else(|_| "4000".into());
    let app = Router::new()
        .route("/search", get(search))
        .route("/lookup", get(search))
        .route("/us/browse", get(browse))
        .route("/assets/index-mock123.js", get(bundle))
        .route("/v1/catalog/us/{ty}/{id}", get(amp))
        .route("/hls/{id}/{name}", get(hls))
        .route("/repos/{owner}/{repo}", get(github));
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await.unwrap();
    println!("mock-upstream listening on {}", base());
    axum::serve(listener, app).await.unwrap();
}
