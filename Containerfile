# Containerfile — 同时兼容 docker build 与 podman build。
#
#   docker build -f Containerfile -t ghcr.io/niyueee/just-print:local .
#   podman build -f Containerfile -t ghcr.io/niyueee/just-print:local .

# ---------- 前端构建 ----------
FROM docker.io/oven/bun:1 AS frontend-builder
WORKDIR /app/frontend
COPY frontend/package.json frontend/bun.lock ./
RUN bun install --frozen-lockfile
COPY frontend/ ./
RUN bun run build

# ---------- 后端构建 ----------
FROM docker.io/library/rust:bookworm AS backend-builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src/ ./src/
RUN cargo build --release --locked

# ---------- 运行镜像 ----------
FROM docker.io/library/debian:trixie-slim
# 发布工作流传入仓库地址，让 GHCR 包链接回仓库。
ARG SOURCE_URL=""
LABEL org.opencontainers.image.source=$SOURCE_URL
# printer-driver-hpcups：HPLIP 的 PCL 驱动与 PPD（含 HP LaserJet 4000 等常见机型），
# 让 USB 队列的型号匹配能命中厂商 PPD 而不是通用 PCL 兜底。
# upgrade：apt-get install 只安装列出的包，基础镜像自带的包（libzstd1 等）会停在
# 基础镜像构建时的版本，系统安全更新要等基础镜像重建才进镜像。
#
# APT_REFRESH：CI 与发布构建传入递增的值（run id），让这一层每次都重新执行
# apt-get。否则 BuildKit 会命中旧缓存，基础镜像与 Debian 安全更新停在首次构建
# 的状态，镜像扫描就会在「fixed」漏洞上失败。
ARG APT_REFRESH=local
RUN apt-get update \
    && echo "apt refresh: ${APT_REFRESH}" \
    && apt-get install -y --no-install-recommends \
        avahi-daemon \
        ca-certificates \
        cups \
        cups-client \
        cups-filters \
        curl \
        dbus \
        fonts-liberation \
        fonts-noto-cjk \
        fonts-symbola \
        ghostscript \
        libreoffice-writer \
        libreoffice-calc \
        libreoffice-impress \
        poppler-utils \
        printer-driver-cups-pdf \
        printer-driver-hpcups \
    && apt-get upgrade -y \
    && rm -rf /var/lib/apt/lists/*

# 后端提供 API 与静态前端；入口脚本负责拉起 CUPS 并可选配置调试/发现打印机。
COPY --chmod=0755 container/entrypoint.sh /usr/local/bin/just-print-entrypoint
COPY --from=backend-builder /app/target/release/just-print /usr/local/bin/just-print
COPY --from=frontend-builder /app/frontend/dist /usr/share/just-print/web

ENV JUST_PRINT_ADDR=0.0.0.0:8080
ENV JUST_PRINT_WEB_DIR=/usr/share/just-print/web
ENV JUST_PRINT_CUPS_URI=http://127.0.0.1:631
EXPOSE 8080

# 就绪探针 /readyz 会真实查询 CUPS；CUPS 不可用时容器标记为 unhealthy。
# 用 exec 形式而不是 `sh -c`：hadolint DL3025 要求 JSON 记法，且探针每 30 秒
# 跑一次，少起一个 shell 进程。
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --retries=3 \
    CMD ["curl", "-fsS", "http://127.0.0.1:8080/readyz"]

ENTRYPOINT ["/usr/local/bin/just-print-entrypoint"]
