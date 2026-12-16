# syntax=docker/dockerfile:1

# 1) Frontend (React + Vite)
FROM node:22-bookworm-slim AS web
WORKDIR /web
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

# 2) Backend (Rust, release)
FROM rust:1-bookworm AS api
WORKDIR /src
# Cache dependencies separately from the source.
COPY backend/Cargo.toml backend/Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo build --release --locked \
    && rm -rf src
COPY backend/ ./
RUN touch src/main.rs src/lib.rs && cargo build --release --locked --bin amt-control

# 3) Runtime: small, non-root, persistent /data
FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /app --shell /usr/sbin/nologin amt \
    && mkdir -p /data/images /app/static \
    && chown -R amt:amt /data
COPY --from=api /src/target/release/amt-control /usr/local/bin/amt-control
COPY --from=web /web/dist /app/static
ENV APP_BIND=0.0.0.0:8080 \
    STATIC_DIR=/app/static \
    DATABASE_URL=sqlite:///data/amt.db \
    MEDIA_STORAGE_PATH=/data/images \
    RUST_LOG=info
USER amt
WORKDIR /app
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD ["amt-control", "healthcheck"]
ENTRYPOINT ["amt-control"]
