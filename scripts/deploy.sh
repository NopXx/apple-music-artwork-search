#!/usr/bin/env bash
# Deploy the artwork container on the prod host from the image CI pushed to GHCR.
# Syncs the repo to origin/main, pulls the image, restarts only the artwork
# service, and waits for the app to answer HTTP.
#
# Called by .github/workflows/deploy.yml with GHCR_USER / GHCR_TOKEN (the job's
# short-lived GITHUB_TOKEN) and IMAGE_TAG (the commit sha).
# Manual run on the server:  bash ~/apps/apple-music-artwork-search/scripts/deploy.sh
#   (works without login once the GHCR package is public; pulls :latest)
# Rollback to an older build:  IMAGE_TAG=<sha> bash scripts/deploy.sh
#
# Assumes the compose project lives in ~/apps, with the artwork service set to
#   image: ${ARTWORK_IMAGE:-ghcr.io/nopxx/apple-music-artwork-search:latest}
set -euo pipefail

APP_DIR="$HOME/apps/apple-music-artwork-search"
COMPOSE_DIR="$HOME/apps"
SERVICE="artwork"
URL="http://127.0.0.1:3002/"
IMAGE="ghcr.io/nopxx/apple-music-artwork-search"

cd "$APP_DIR"
git fetch --prune origin
git reset --hard origin/main
echo "→ repo at: $(git rev-parse --short HEAD) $(git log -1 --pretty=%s)"

if [ -n "${GHCR_TOKEN:-}" ]; then
  echo "$GHCR_TOKEN" | docker login ghcr.io -u "$GHCR_USER" --password-stdin >/dev/null
  # The token dies with the CI job anyway; don't leave it in ~/.docker/config.json.
  trap 'docker logout ghcr.io >/dev/null 2>&1 || true' EXIT
fi

# Pin the exact build when CI passes its sha, so a later :latest can't sneak in.
export ARTWORK_IMAGE="$IMAGE:${IMAGE_TAG:-latest}"
echo "→ image: $ARTWORK_IMAGE"

cd "$COMPOSE_DIR"
docker compose pull "$SERVICE"
docker compose up -d --no-deps "$SERVICE"
# Drop superseded artwork images so the disk doesn't fill up over time.
docker image prune -af --filter "label=org.opencontainers.image.source=https://github.com/NopXx/apple-music-artwork-search" >/dev/null || true

echo "→ waiting for HTTP 200 on $URL..."
for i in $(seq 1 24); do
  code=$(curl -s -o /dev/null -w "%{http_code}" "$URL" || true)
  if [ "$code" = 200 ]; then echo "✅ up"; exit 0; fi
  sleep 5
done
echo "❌ still $code after timeout — check: docker compose logs --tail 50 $SERVICE"; exit 1
