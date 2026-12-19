#!/bin/sh
# 容器冒烟测试：构建镜像 → 起容器 → 按 api.md 契约跑端到端断言。
#
# 与 CI 对齐：CI 的 smoke 作业直接调用本脚本（podman 或 docker 均可），
# 所以本地跑通过 ≈ CI smoke 通过。用法：
#   scripts/smoke.sh                  # 构建镜像 + 跑全量断言
#   scripts/smoke.sh --no-build       # 跳过构建，复用 SMOKE_IMAGE 指向的镜像
#   SMOKE_IMAGE=foo:bar scripts/smoke.sh --no-build   # 同上
#
# 与 ci.yml 旧版的关系：旧版把断言内联在工作流里，导致本地无法复用；
# 现在两者共用这一份脚本。
set -eu

repo_root="$(git rev-parse --show-toplevel)"
cd "$repo_root"

skip_build=0
for arg in "$@"; do
  case "$arg" in
    --no-build) skip_build=1 ;;
    *)
      echo "smoke: unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

IMAGE="${SMOKE_IMAGE:-${IMAGE:-just-print:smoke}}"
# 默认值只用于本地/CI 冒烟：至少 32 个可见 ASCII 字符，且不是凭证。
TOKEN="${JUST_PRINT_TOKEN:-dummy-smoke-token-0123456789abcdef01234567}"
PORT="${SMOKE_PORT:-18080}"
APT_REFRESH="${APT_REFRESH:-local}"
SOURCE_URL="${SOURCE_URL:-}"
PLATFORM="${PLATFORM:-}"

# 运行时：优先 docker（GitHub runner 原生），其次 podman；都不可用则跳过。
if command -v docker >/dev/null 2>&1; then
  runtime=docker
elif command -v podman >/dev/null 2>&1; then
  runtime=podman
else
  echo "smoke: SKIP (no docker or podman)"
  exit 0
fi

if [ "$skip_build" -eq 0 ]; then
  echo "==> building image with $runtime"
  build_image() {
    engine="$1"
    shift
    if [ -n "$PLATFORM" ]; then
      "$engine" build --platform "$PLATFORM" "$@"
    else
      "$engine" build "$@"
    fi
  }
  if [ "$runtime" = docker ]; then
    build_image docker \
      --build-arg "APT_REFRESH=$APT_REFRESH" \
      --build-arg "SOURCE_URL=$SOURCE_URL" \
      -f Containerfile -t "$IMAGE" .
  else
    build_image podman --format docker \
      --build-arg "APT_REFRESH=$APT_REFRESH" \
      --build-arg "SOURCE_URL=$SOURCE_URL" \
      -f Containerfile -t "$IMAGE" .
  fi
fi

cid=""
cleanup() {
  _status=$?
  # 非零退出时先 dump 容器日志，便于定位是哪一步断言失败；必须在 rm 之前，
  # 且容器以 --rm 启动，删除后就再也取不到日志。dash 等 POSIX sh 对
  # `trap ... ERR` 支持不完整（会报 "bad trap"），所以统一在 EXIT 里分流。
  if [ "$_status" -ne 0 ] && [ -n "$cid" ]; then
    echo "=== SMOKE FAILED (exit $_status): container logs (tail 150) ==="
    "$runtime" logs "$cid" 2>&1 | tail -150 || true
  fi
  if [ -n "$cid" ]; then
    "$runtime" rm -f "$cid" >/dev/null 2>&1 || true
  fi
  return 0
}
trap cleanup EXIT

echo "==> starting container"
cid="$("$runtime" run -d --rm -p "127.0.0.1:$PORT:8080" \
  -e "JUST_PRINT_TOKEN=$TOKEN" \
  -e "JUST_PRINT_PUBLIC_BASE_URL=http://127.0.0.1:$PORT" \
  -e JUST_PRINT_CUPS_PDF=1 \
  "$IMAGE")"

step() { echo "==> smoke: $*"; }

step "wait for /healthz"
for _ in $(seq 1 60); do
  if curl -fsS "http://127.0.0.1:$PORT/healthz" >/dev/null; then
    break
  fi
  sleep 1
done
curl -fsS "http://127.0.0.1:$PORT/healthz" >/dev/null

step "readiness (/readyz queries CUPS)"
for _ in $(seq 1 30); do
  if curl -fsS "http://127.0.0.1:$PORT/readyz" >/dev/null; then
    break
  fi
  sleep 1
done
curl -fsS "http://127.0.0.1:$PORT/readyz" >/dev/null

step "static frontend"
curl -fsS "http://127.0.0.1:$PORT/" | grep -q '<div id="app">'

step "toolchain and CUPS-PDF"
"$runtime" exec "$cid" soffice --version
"$runtime" exec "$cid" gs --version
"$runtime" exec "$cid" lpstat -r | grep -q 'scheduler is running'
"$runtime" exec "$cid" lpstat -p CUPS-PDF | grep -q 'CUPS-PDF'

step "conversions (text + emoji font)"
"$runtime" exec -w /tmp "$cid" sh -c \
  'printf "hello" > sample.txt && soffice --headless --convert-to pdf --outdir /tmp /tmp/sample.txt >/dev/null && test -s /tmp/sample.pdf'
"$runtime" exec -w /tmp "$cid" sh -c \
  'printf "emoji: 😀 🎉 👍 ❤️ ☀️" > /tmp/ci-emoji.txt && soffice --headless --convert-to pdf --outdir /tmp /tmp/ci-emoji.txt >/dev/null && pdffonts /tmp/ci-emoji.pdf | grep -qi symbola'

step "auth: /api without token -> 401"
test "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/api/printers")" = 401

step "upload: empty file -> 400"
test "$(curl -s -o /dev/null -w '%{http_code}' \
  -H "Authorization: Bearer $TOKEN" \
  -F 'file=@/dev/null;filename=empty.txt' \
  "http://127.0.0.1:$PORT/api/files")" = 400

step "formats"
formats_json="$(curl -fsS -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:$PORT/api/formats")"
printf '%s' "$formats_json" | grep -q '"extensions"'
printf '%s' "$formats_json" | grep -q '"pdf"'

step "printers"
printers_json="$(curl -s -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:$PORT/api/printers")"
if ! printf '%s' "$printers_json" | grep -q '"id":"CUPS-PDF"'; then
  echo "printers response: $printers_json"
  exit 1
fi

step "upload txt -> preview"
printf 'hello just-print' > /tmp/ci-sample.txt
file_json="$(curl -s -H "Authorization: Bearer $TOKEN" \
  -F 'file=@/tmp/ci-sample.txt;filename=ci-sample.txt' \
  "http://127.0.0.1:$PORT/api/files")"
file_id="$(printf '%s' "$file_json" | sed -n 's/.*"id":"\([0-9a-f]\{32\}\)".*/\1/p')"
if [ -z "$file_id" ]; then
  echo "upload response: $file_json"
  exit 1
fi
curl -fsS -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:$PORT/api/files/$file_id" -o /tmp/ci-preview.pdf
head -c 5 /tmp/ci-preview.pdf | grep -q '%PDF-'

step "markdown -> styled PDF"
# printf 用单引号：反引号与 * 原样写入文件，不参与 shell 展开（SC2016 误报）。
# shellcheck disable=SC2016
printf '# Just Print MD Test\n\n**bold text**\n\n```\ncode block line\n```\n' > /tmp/ci-sample.md
md_json="$(curl -s -H "Authorization: Bearer $TOKEN" \
  -F 'file=@/tmp/ci-sample.md;filename=ci-sample.md' \
  "http://127.0.0.1:$PORT/api/files")"
md_id="$(printf '%s' "$md_json" | sed -n 's/.*"id":"\([0-9a-f]\{32\}\)".*/\1/p')"
if [ -z "$md_id" ]; then
  echo "markdown upload response: $md_json"
  exit 1
fi
md_text="$(curl -fsS -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:$PORT/api/files/$md_id" | "$runtime" exec -i "$cid" pdftotext - -)"
printf '%s' "$md_text" | grep -q 'Just Print MD Test'
printf '%s' "$md_text" | grep -q 'code block line'
if printf '%s' "$md_text" | grep -q '^# Just Print'; then
  echo "raw markdown leaked into PDF"
  exit 1
fi

step "print: missing printer -> 404"
test "$(curl -s -o /dev/null -w '%{http_code}' \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d "{\"file_id\":\"$file_id\",\"printer_id\":\"missing\"}" \
  "http://127.0.0.1:$PORT/api/print")" = 404

step "print over IPP -> wait completed"
print_json="$(curl -s -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d "{\"file_id\":\"$file_id\",\"printer_id\":\"CUPS-PDF\",\"options\":{}}" \
  "http://127.0.0.1:$PORT/api/print")"
job_id="$(printf '%s' "$print_json" | sed -n 's/.*"job_id":"\([^"]*\)".*/\1/p')"
if [ -z "$job_id" ]; then
  echo "print response: $print_json"
  exit 1
fi
job_json=""
for _ in $(seq 1 30); do
  job_json="$(curl -s -H "Authorization: Bearer $TOKEN" \
    "http://127.0.0.1:$PORT/api/jobs/$job_id")"
  if printf '%s' "$job_json" | grep -q '"status":"completed"'; then
    break
  fi
  sleep 1
done
if ! printf '%s' "$job_json" | grep -q '"status":"completed"'; then
  echo "job response: $job_json"
  exit 1
fi
"$runtime" exec "$cid" sh -c \
  'find /var/spool/cups-pdf -name "*.pdf" -size +0c | grep -q .'

step "print: copies option produces multiple copies"
copies_json="$(curl -s -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d "{\"file_id\":\"$file_id\",\"printer_id\":\"CUPS-PDF\",\"options\":{\"copies\":\"2\"}}" \
  "http://127.0.0.1:$PORT/api/print")"
copies_job_id="$(printf '%s' "$copies_json" | sed -n 's/.*"job_id":"\([^"]*\)".*/\1/p')"
if [ -z "$copies_job_id" ]; then
  echo "copies print response: $copies_json"
  exit 1
fi
copies_job_num="${copies_job_id##*-}"
copies_job_json=""
for _ in $(seq 1 30); do
  copies_job_json="$(curl -s -H "Authorization: Bearer $TOKEN" \
    "http://127.0.0.1:$PORT/api/jobs/$copies_job_id")"
  if printf '%s' "$copies_job_json" | grep -q '"status":"completed"'; then
    break
  fi
  sleep 1
done
if ! printf '%s' "$copies_job_json" | grep -q '"status":"completed"'; then
  echo "copies job response: $copies_job_json"
  exit 1
fi
copies_pdf="$("$runtime" exec "$cid" sh -c \
  "find /var/spool/cups-pdf -name '*job_${copies_job_num}.pdf' | head -1")"
if [ -z "$copies_pdf" ]; then
  echo "copies output PDF for job $copies_job_num not found"
  exit 1
fi
if ! "$runtime" exec "$cid" pdfinfo "$copies_pdf" | grep -q '^Pages:[[:space:]]*2$'; then
  echo "copies output PDF does not contain 2 pages: $copies_pdf"
  "$runtime" exec "$cid" pdfinfo "$copies_pdf" || true
  exit 1
fi

step "invalid controls -> 400"
test "$(curl -s -o /dev/null -w '%{http_code}' \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d "{\"file_id\":\"$file_id\",\"printer_id\":\"CUPS-PDF\",\"options\":{\"DefinitelyNotAnOption\":\"x\"}}" \
  "http://127.0.0.1:$PORT/api/print")" = 400

step "idempotency: same key replays the same job"
key="smoke-idem-1"
body="{\"file_id\":\"$file_id\",\"printer_id\":\"CUPS-PDF\",\"options\":{}}"
first="$(curl -s -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' -H "Idempotency-Key: $key" \
  -d "$body" "http://127.0.0.1:$PORT/api/print")"
second="$(curl -s -D /tmp/idem-headers -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' -H "Idempotency-Key: $key" \
  -d "$body" "http://127.0.0.1:$PORT/api/print")"
first_id="$(printf '%s' "$first" | sed -n 's/.*"job_id":"\([^"]*\)".*/\1/p')"
second_id="$(printf '%s' "$second" | sed -n 's/.*"job_id":"\([^"]*\)".*/\1/p')"
if [ -z "$first_id" ] || [ "$first_id" != "$second_id" ]; then
  echo "first: $first"
  echo "second: $second"
  exit 1
fi
grep -qi 'idempotency-replayed: true' /tmp/idem-headers

step "jobs list + cancel"
curl -fsS -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:$PORT/api/jobs?limit=5" | grep -q '"jobs"'
# 用 printf 拼换行分隔符：`$'\n'` 是 bash 专有语法，dash（/bin/sh）下不展开。
nl="$(printf '\nx')"
nl="${nl%x}"
cancel_response="$(curl -s -w "${nl}%{http_code}" -X DELETE \
  -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:$PORT/api/jobs/$first_id")"
cancel_status="${cancel_response##*"$nl"}"
cancel_body="${cancel_response%"$nl"*}"
case "$cancel_status" in
  204|404|409) ;;
  *) echo "unexpected cancel status: $cancel_status body: $cancel_body"; exit 1 ;;
esac

step "delete uploaded file"
test "$(curl -s -o /dev/null -w '%{http_code}' -X DELETE \
  -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:$PORT/api/files/$md_id")" = 204

# ---------------------------------------------------------------- MCP 端点
#
# 终端优先的 MCP：控制面走 /mcp（Bearer + 设备头），数据面走一次性票据 +
# curl。这里验证两件事都真的能出纸，而不只是返回 200。

step "mcp: auth and device header are enforced"
test "$(curl -s -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/mcp" \
  -H 'Content-Type: application/json' -d '{}')" = 401
test "$(curl -s -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/mcp" \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -d '{}')" = 400

# 2026-07-28 是无状态协议：每个请求自带元数据，且要带 Mcp-Method；
# tools/call 还要带 Mcp-Name。两个 helper 分开写，避免拼条件请求头。
mcp_meta='"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}'
mcp_rpc() {
  curl -sS -X POST "http://127.0.0.1:$PORT/mcp" \
    -H "Authorization: Bearer $TOKEN" \
    -H 'X-Just-Print-Device: CUPS-PDF' \
    -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -H 'MCP-Protocol-Version: 2026-07-28' \
    -H "Mcp-Method: $2" \
    -d "$1"
}
mcp_tool() {
  curl -sS -X POST "http://127.0.0.1:$PORT/mcp" \
    -H "Authorization: Bearer $TOKEN" \
    -H 'X-Just-Print-Device: CUPS-PDF' \
    -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -H 'MCP-Protocol-Version: 2026-07-28' \
    -H 'Mcp-Method: tools/call' \
    -H "Mcp-Name: $2" \
    -d "$1"
}

step "mcp: tools/list"
tools_json="$(mcp_rpc "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{$mcp_meta}}" tools/list)"
for tool in create_upload_ticket print_document get_device cancel_job list_jobs; do
  if ! printf '%s' "$tools_json" | grep -q "\"name\":\"$tool\""; then
    echo "tools/list missing $tool: $tools_json"
    exit 1
  fi
done

# 签发票据并取出上传地址：响应里 text 与 structuredContent 各有一份，
# 这里匹配的是 structuredContent 里未转义的那份。
issue_ticket() {
  mcp_tool "{\"jsonrpc\":\"2.0\",\"id\":$1,\"method\":\"tools/call\",\"params\":{\"name\":\"create_upload_ticket\",\"arguments\":{\"filename\":\"$2\"},$mcp_meta}}" \
    create_upload_ticket | sed -n 's/.*"upload_url":"\([^"]*\)".*/\1/p'
}

step "mcp: ticket upload carries a real PDF"
upload_url="$(issue_ticket 2 smoke.pdf)"
if [ -z "$upload_url" ]; then
  echo "create_upload_ticket did not return upload_url"
  exit 1
fi
case "$upload_url" in
  "http://127.0.0.1:$PORT/uploads/"*) ;;
  *)
    echo "upload_url did not use JUST_PRINT_PUBLIC_BASE_URL: $upload_url"
    exit 1
    ;;
esac
curl -fsS -X POST --data-binary @/tmp/ci-preview.pdf "$upload_url" -o /tmp/ci-mcp-upload.json
mcp_file_id="$(sed -n 's/.*"id":"\([0-9a-f]\{32\}\)".*/\1/p' /tmp/ci-mcp-upload.json)"
if [ -z "$mcp_file_id" ]; then
  echo "mcp upload response: $(cat /tmp/ci-mcp-upload.json)"
  exit 1
fi

step "mcp: ticket is single use"
test "$(curl -s -o /dev/null -w '%{http_code}' -X POST \
  --data-binary @/tmp/ci-preview.pdf "$upload_url")" = 401

step "mcp: ticket upload rejects non-PDF"
note_url="$(issue_ticket 3 note.txt)"
printf 'not a pdf' > /tmp/ci-mcp-note.txt
test "$(curl -s -o /dev/null -w '%{http_code}' -X POST \
  --data-binary @/tmp/ci-mcp-note.txt "$note_url")" = 415

step "mcp: print_document submits a job"
mcp_print_json="$(mcp_tool "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"print_document\",\"arguments\":{\"file_id\":\"$mcp_file_id\",\"options\":{}},$mcp_meta}}" print_document)"
mcp_job="$(printf '%s' "$mcp_print_json" | sed -n 's/.*"job_id":"\([^"]*\)".*/\1/p')"
if [ -z "$mcp_job" ]; then
  echo "mcp print response: $mcp_print_json"
  exit 1
fi

step "mcp: job reaches completed"
mcp_job_json=""
for _ in $(seq 1 30); do
  mcp_job_json="$(curl -s -H "Authorization: Bearer $TOKEN" \
    "http://127.0.0.1:$PORT/api/jobs/$mcp_job")"
  if printf '%s' "$mcp_job_json" | grep -q '"status":"completed"'; then
    break
  fi
  sleep 1
done
if ! printf '%s' "$mcp_job_json" | grep -q '"status":"completed"'; then
  echo "mcp job response: $mcp_job_json"
  exit 1
fi

step "mcp: list_jobs is scoped to the device"
mcp_jobs_json="$(mcp_tool "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"list_jobs\",\"arguments\":{\"limit\":5},$mcp_meta}}" list_jobs)"
printf '%s' "$mcp_jobs_json" | grep -q "$mcp_job"

echo "smoke: all checks passed"
