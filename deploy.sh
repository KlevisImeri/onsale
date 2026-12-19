#!/usr/bin/env bash
set -euo pipefail

IMAGE="${IMAGE:-ghcr.io/klevisimeri/onsale:latest}"
REMOTE_HOST="${REMOTE_HOST:-sshkos0}"
REMOTE_DIR="${REMOTE_DIR:-~/onsale}"

echo "==> Running unit & API tests..."
cargo test --features server

echo "==> Building Docker image locally (${IMAGE})..."
docker build -t "${IMAGE}" .

echo "==> Logging Docker into ghcr.io via gh CLI..."
gh auth token | docker login ghcr.io -u KlevisImeri --password-stdin

echo "==> Pushing ${IMAGE} to GitHub Container Registry..."
docker push "${IMAGE}"

echo "==> Deploying to ${REMOTE_HOST}:${REMOTE_DIR}..."
ssh "${REMOTE_HOST}" "mkdir -p ${REMOTE_DIR}/data"
scp docker-compose.yml "${REMOTE_HOST}:${REMOTE_DIR}/docker-compose.yml"
ssh "${REMOTE_HOST}" "cd ${REMOTE_DIR} && docker compose pull && docker compose up -d && docker compose ps"

echo "==> Done! Check health:"
ssh "${REMOTE_HOST}" "curl -fsS http://127.0.0.1:8084/api/health; echo"
