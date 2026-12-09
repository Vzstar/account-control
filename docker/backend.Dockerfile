FROM rust:1-bookworm AS rust-builder
WORKDIR /src

ARG USE_RSPROXY=1
RUN if [ "$USE_RSPROXY" = "1" ]; then \
      mkdir -p /usr/local/cargo && \
      printf '[source.crates-io]\nreplace-with = "rsproxy-sparse"\n\n[source.rsproxy-sparse]\nregistry = "sparse+https://rsproxy.cn/index/"\n' > /usr/local/cargo/config.toml; \
    fi

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN cargo build --release --bin account-control-server

FROM node:22-bookworm-slim AS node-builder
WORKDIR /src/web

RUN corepack enable && corepack prepare pnpm@11.3.0 --activate

COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml web/tsconfig.base.json ./
COPY web/packages/shared-types ./packages/shared-types
COPY web/packages/card-renderer ./packages/card-renderer

RUN pnpm install --frozen-lockfile --filter @account-control/shared-types... --filter @account-control/card-renderer... \
    && pnpm --filter @account-control/shared-types build \
    && pnpm --filter @account-control/card-renderer build

FROM python:3.12-bookworm AS runtime
WORKDIR /app

ENV DEBIAN_FRONTEND=noninteractive
ARG APT_MIRROR=mirrors.aliyun.com
RUN if [ -f /etc/apt/sources.list.d/debian.sources ]; then \
      sed -i "s|http://deb.debian.org|https://${APT_MIRROR}|g; s|http://security.debian.org|https://${APT_MIRROR}|g" /etc/apt/sources.list.d/debian.sources; \
    fi && \
    apt-get update && \
    PKGS="chromium xvfb x11vnc novnc websockify fluxbox fonts-noto-cjk curl ca-certificates" && \
    apt-get install --print-uris -qq -y --no-install-recommends $PKGS \
      | awk '{gsub(/\x27/, "", $1); print $1, $2}' \
      | xargs -n 2 -P 8 sh -c 'curl -fsSL --retry 3 --max-time 120 -o "/var/cache/apt/archives/$2" "$1"' _ && \
    apt-get install -y --no-install-recommends $PKGS \
    && rm -rf /var/lib/apt/lists/* /var/cache/apt/archives/*.deb

# Copy Node 22 binary from node-builder for the TypeScript card renderer runner
COPY --from=node-builder /usr/local/bin/node /usr/local/bin/node

# Extract standalone NotoSansSC Regular + Bold .otf from NotoSansCJK .ttc for Satori
ARG PIP_INDEX_URL=https://pypi.tuna.tsinghua.edu.cn/simple
COPY docker/extract_noto_sc.py /tmp/extract_noto_sc.py
RUN pip install --no-cache-dir -i "${PIP_INDEX_URL}" fonttools \
    && python3 /tmp/extract_noto_sc.py \
    && rm -f /tmp/extract_noto_sc.py \
    && pip uninstall -y fonttools

# Install Python XHS browser runner into system Python (no external Chromium download needed)
COPY runners/xhs-browser /app/runners/xhs-browser
RUN pip install --no-cache-dir -i "${PIP_INDEX_URL}" --no-build-isolation hatchling \
    && pip install --no-cache-dir -i "${PIP_INDEX_URL}" /app/runners/xhs-browser

# Copy built Rust server binary and TypeScript card renderer
COPY --from=rust-builder /src/target/release/account-control-server /app/bin/account-control-server
COPY --from=node-builder /src/web /app/web
COPY docker/backend-entrypoint.sh /app/bin/backend-entrypoint.sh

RUN sed -i 's/\r$//' /app/bin/backend-entrypoint.sh \
    && chmod +x /app/bin/backend-entrypoint.sh \
    && mkdir -p /app/data

ENV ACCOUNT_CONTROL_BIND=0.0.0.0:8787 \
    ACCOUNT_CONTROL_DATA_DIR=/app/data \
    CARD_RENDERER_CMD="node /app/web/packages/card-renderer/dist/cli.js" \
    CARD_RENDERER_FONT_DIR="/usr/share/fonts/opentype/noto" \
    XHS_BROWSER_RUNNER_CMD="xhs-browser-runner" \
    XHS_BROWSER_ENGINE="playwright" \
    XHS_BROWSER_TRANSPORT="hybrid_fetch" \
    XHS_RUNNER_CHROMIUM_PATH="/usr/bin/chromium" \
    XHS_RUNNER_NO_SANDBOX="1" \
    DISPLAY=":99"

EXPOSE 8787 6080

HEALTHCHECK --interval=10s --timeout=5s --start-period=10s --retries=6 \
  CMD curl -sf http://127.0.0.1:8787/api/v1/health || exit 1

ENTRYPOINT ["/app/bin/backend-entrypoint.sh"]
