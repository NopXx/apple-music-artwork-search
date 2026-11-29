# Rust backend image. Build from the repo root (it also needs public/):
#   docker build -f rust-server/Dockerfile -t artwork-rust .
#   docker run -p 3002:3000 artwork-rust
#
# The build stage needs ~1-2 GB RAM because of lto = "fat". On a small VPS,
# switch to lto = "thin" in Cargo.toml or build the image in CI.

# ---- build ----
FROM rust:1-slim-bookworm AS build
WORKDIR /src

# Compile dependencies alone first so this layer stays cached until
# Cargo.toml / Cargo.lock change. Editing src/ only rebuilds our crate.
COPY rust-server/Cargo.toml rust-server/Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs \
 && cargo build --release --locked \
 && rm -rf src

COPY rust-server/src ./src
RUN touch src/main.rs && cargo build --release --locked

# ---- runtime ----
FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --no-create-home app

WORKDIR /app
COPY --from=build /src/target/release/artwork-server /usr/local/bin/artwork-server
COPY public ./public

USER app
ENV PORT=3000
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s \
  CMD curl -fsS "http://127.0.0.1:${PORT}/" -o /dev/null || exit 1
CMD ["artwork-server"]
