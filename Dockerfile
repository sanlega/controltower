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

# 3) iPXE binaries for network boot (GPLv2, ipxe.org) and wimboot for Windows images.
FROM rust:1-bookworm AS ipxe
RUN mkdir /ipxe && cd /ipxe \
    && curl -fsSLo undionly.kpxe https://boot.ipxe.org/undionly.kpxe \
    && for f in ipxe.efi snponly.efi; do curl -fsSLo "$f" "https://boot.ipxe.org/x86_64-efi/$f"; done \
    && curl -fsSLo wimboot https://github.com/ipxe/wimboot/releases/latest/download/wimboot

# 4) Runtime: small, non-root, persistent /data
FROM debian:bookworm-slim
COPY --from=api /src/target/release/amt-control /usr/local/bin/amt-control
# setcap lets the non-root user bind the PXE ports (67/69) when the container runs
# as the amt-pxe service (docker-compose.yml); it has no effect otherwise.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata libcap2-bin \
    && setcap cap_net_bind_service=+ep /usr/local/bin/amt-control \
    && apt-get purge -y libcap2-bin && apt-get autoremove -y \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /app --shell /usr/sbin/nologin amt \
    && mkdir -p /data/images /app/static \
    && chown -R amt:amt /data
COPY --from=web /web/dist /app/static
COPY --from=ipxe /ipxe /app/ipxe
ENV APP_BIND=0.0.0.0:8080 \
    STATIC_DIR=/app/static \
    DATABASE_URL=sqlite:///data/amt.db \
    MEDIA_STORAGE_PATH=/data/images \
    PXE_IPXE_DIR=/app/ipxe \
    RUST_LOG=info
USER amt
WORKDIR /app
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD ["amt-control", "healthcheck"]
ENTRYPOINT ["amt-control"]
