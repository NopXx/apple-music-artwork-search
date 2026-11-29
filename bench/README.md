# Node vs Rust backend benchmark

`rust-server/` is a port of `server.js` + `lib/artwork.js` to Rust (axum + tokio + reqwest).
It has the same routes, the same JSON output and the same static files.
`bench/parity.mjs` checks this by sending identical requests to both servers and comparing the responses.

## What is measured

Both servers call a **local mock upstream** (`bench/mock-upstream`) instead of iTunes / Apple Music / GitHub.
That way the numbers measure the servers rather than internet latency, and nobody gets rate-limited.
The upstream URLs come from env vars, so production behaviour is unchanged:
`ITUNES_BASE`, `APPLE_MUSIC_BASE`, `AMP_API_BASE`, `GITHUB_API_BASE`.

| scenario | request | work per request |
|---|---|---|
| `static` | `GET /app.js` (29 KB) | read and send a file |
| `search-warm` | `/api/search?term=hello` | 1 upstream call + map 25 results; animation data comes from the LRU cache |
| `search-cold` | `/api/search?term=cold` | the mock returns new album ids every time, so the cache always misses: 1 search + 25 amp-api + 50 m3u8 = **76 upstream calls** |

| server | |
|---|---|
| `node` | `node server.js` (Node 24, Express 4, built-in `fetch`) |
| `rust` | tokio multi-thread, one worker per core |
| `rust-1core` | `WORKERS=1`: a single worker thread, comparable to Node's single event loop |

Metrics: requests/sec and p50/p99 latency (from oha). CPU is the server process's CPU time during the run.
It is reported both as average cores in use and as CPU-ms per 1,000 requests (efficiency).
Memory is the working set (RSS), measured once at idle and sampled every 100 ms during the run to get the peak.

## Results (2026-11-29, median of 3 runs × 15 s, 64 connections, 0 failures)

| scenario | server | req/s | p50 ms | p99 ms | CPU cores | CPU-ms / 1k req | RAM idle MB | RAM peak MB |
|---|---|--:|--:|--:|--:|--:|--:|--:|
| static | node | 5,493 | 11.2 | 21.5 | 2.07 | 381 | 50.7 | 219 |
| static | rust | **9,449** | 6.6 | 11.7 | 4.40 | 469 | 6.9 | **20** |
| static | rust-1core | 7,639 | 8.4 | 13.9 | 2.51 | **373** | 6.7 | 15 |
| search-warm | node | 1,240 | 51.5 | 75.8 | 1.14 | 966 | 50.8 | 281 |
| search-warm | rust | **4,704** | 12.5 | 31.7 | 4.19 | 897 | 7.0 | **24** |
| search-warm | rust-1core | 1,498 | 40.4 | 83.0 | 0.93 | **626** | 6.7 | 16 |
| search-cold | node | 60 | 1,067 | 1,345 | 1.30 | 21,568 | 50.5 | 519 |
| search-cold | rust | **570** | 110 | 195 | 4.48 | 7,872 | 6.9 | **141** |
| search-cold | rust-1core | 139 | 436 | 934 | 0.97 | **7,020** | 6.7 | 117 |

Summary:
- **Speed:** Rust (all cores) is 1.7× faster on static files, 3.8× on warm search and 9.5× on cold search.
  The gap grows with the number of upstream calls per request.
- **Same single core:** Rust is 1.2–2.3× faster. CPU per request is about the same for static files, 1.5× lower on warm search and 3× lower on cold search.
  The difference shows most in cold search, where Node's built-in `fetch` (undici) is expensive for 76 calls per request.
- **RAM:** Rust idles at about 7 MB versus Node's 51 MB. Under load the peak is 4–12× lower (20–141 MB versus 219–519 MB).
- **CPU:** when it can, Rust uses several cores at once (about 4.4 cores), which is why its throughput is higher.
  Per request it uses less CPU or about the same. Node is stuck at about 1 core for JS work and cannot use more without cluster/workers.

## Running it

```powershell
cargo install oha
cargo build --release --manifest-path rust-server/Cargo.toml
cargo build --release --manifest-path bench/mock-upstream/Cargo.toml
node bench/parity.mjs                                   # check output parity first
powershell -ExecutionPolicy Bypass -File bench/run.ps1  # -Duration 15s -Connections 64 -Repeats 3
```

The results go to `bench/results/` (git-ignored).

## Caveats

- The load generator, the mock and the server all run on the same machine, so they compete for CPU.
  Absolute numbers come out lower than on a dedicated server. The comparison is still fair because every server faces the same conditions.
- Windows 11, AMD Ryzen 5 5600 (6C/12T), 16 GB RAM.
- `rust-1core` limits only the async worker threads. Tokio's blocking pool (used for file IO) still exists, just as Node's libuv threadpool does.
