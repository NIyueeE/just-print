#!/bin/sh
set -eu

# 准备 CUPS 运行目录（容器以 root 启动，cupsd 运行后降权到 lp）。
mkdir -p /var/run/cups /var/spool/cups /var/cache/cups /var/log/cups /run/dbus
chown -R lp:lp /var/run/cups /var/spool/cups /var/cache/cups /var/log/cups 2>/dev/null || true

# cups-pdf 输出目录：后端以 lp 用户创建 /var/spool/cups-pdf/<提交用户>。
mkdir -p /var/spool/cups-pdf
chown lp:lp /var/spool/cups-pdf 2>/dev/null || true

# 可选：局域网 IPP Everywhere 自动发现依赖 mDNS / Avahi。
# 重启同一命名空间或宿主已提供 D-Bus 时 system bus socket 已存在；启动失败也不该
# 让整个容器退出——CUPS 和打印本身不依赖它们。
if [ "${JUST_PRINT_DISCOVER_IPP:-0}" = "1" ]; then
  if [ ! -S /run/dbus/system_bus_socket ]; then
    dbus-daemon --system --fork || echo "warning: D-Bus 启动失败，跳过 Avahi 初始化" >&2
  fi
  if [ -S /run/dbus/system_bus_socket ]; then
    avahi-daemon --daemonize --no-chroot || echo "warning: Avahi 启动失败，局域网发现不可用" >&2
  fi
fi

# 启动 CUPS 并等待调度器就绪。
cupsd
for _ in $(seq 1 30); do
  if [ -S /var/run/cups/cups.sock ]; then
    break
  fi
  sleep 1
done
if ! lpstat -r 2>/dev/null | grep -q "scheduler is running"; then
  echo "error: CUPS scheduler did not start" >&2
  exit 1
fi

# CUPS 2.4.10 + cups-filters 1.28.x：pdftopdf 依据 PPD 的 *cupsManualCopies
# 决定 copies 是由过滤器复制页面还是交给打印机硬件。cups-pdf 的示例 PPD
# 未声明该属性，且它的后端不处理 argv[4] 的份数，结果界面选多份仍只输出一份。
# 在创建/加载队列前把该自带的 PPD 标记为软件复制；只处理 cups-pdf，避免影响
# 真正支持硬件复制的打印机。
force_manual_copies_ppd() {
  _ppd="$1"
  [ -f "$_ppd" ] || return 0
  if grep -q '^\*cupsManualCopies:' "$_ppd"; then
    sed -i 's/^\*cupsManualCopies:.*/*cupsManualCopies: True/' "$_ppd"
  else
    printf '\n*cupsManualCopies: True\n' >> "$_ppd"
  fi
}

# 调试打印机：cups-pdf（无真实打印机环境下的端到端验证）。
if [ "${JUST_PRINT_CUPS_PDF:-0}" = "1" ]; then
  # 固定输出目录，便于在容器内直接检查生成的 PDF。
  # ${USER} 故意不用 shell 展开：这是 cups-pdf.conf 自己的变量，运行时按提交
  # 作业的用户（容器内为 lp）解析。shellcheck 的 SC2016 在这里是误报，显式豁免。
  # shellcheck disable=SC2016
  sed -i 's|^Out .*|Out /var/spool/cups-pdf/${USER}|' /etc/cups/cups-pdf.conf
  force_manual_copies_ppd /usr/share/ppd/cups-pdf/CUPS-PDF_opt.ppd
  if ! lpstat -p CUPS-PDF >/dev/null 2>&1; then
    lpadmin -p CUPS-PDF -E -v cups-pdf:/ -m lsb/usr/cups-pdf/CUPS-PDF_opt.ppd
  elif ! grep -q '^\*cupsManualCopies: True' /etc/cups/ppd/CUPS-PDF.ppd 2>/dev/null; then
    # 旧镜像或持久化的 /etc/cups 里已有队列：从修正后的 PPD 重新生成并加载。
    lpadmin -p CUPS-PDF -m lsb/usr/cups-pdf/CUPS-PDF_opt.ppd
  fi
  echo "CUPS-PDF debug printer ready"
fi

# 可选：用 ippfind 发现局域网内的 IPP Everywhere 打印机并自动添加。
if [ "${JUST_PRINT_DISCOVER_IPP:-0}" = "1" ]; then
  timeout 20 ippfind \
    --exec lpadmin -p '{service_name}' -E -v '{}' -m everywhere \; \
    2>/dev/null || true
fi

# 把 JUST_PRINT_USB_OPTIONS（逗号或空格分隔的 key=value）拆成空白分隔列表。
usb_extra_options() {
  printf '%s' "${JUST_PRINT_USB_OPTIONS:-}" | tr ',' ' '
}

# USB URI 的厂商/型号字段可能带 %20 等转义；还原常见的空格与加号。
usb_decode() {
  sed -e 's/+/ /g' -e 's/%20/ /g'
}

# 取 usb://MFG/MDL?serial=... 的厂商字段（第一段路径）。
usb_mfg() {
  printf '%s' "$1" | sed -E 's#^usb://##; s#[?].*$##; s#/.*$##' | usb_decode
}

# 取 usb://MFG/MDL?serial=... 的型号字段（第二段路径）。
usb_mdl() {
  printf '%s' "$1" | sed -E 's#^usb://##; s#[?].*$##; s#^[^/]*/##; s#/.*$##' | usb_decode
}

# 组装 IEEE 1284 device-id 片段，供 `lpinfo -m --device-id` 使用。
usb_device_id() {
  _id=""
  if [ -n "$1" ]; then
    _id="MFG:$1;"
  fi
  if [ -n "$2" ]; then
    _id="${_id}MDL:$2;"
  fi
  printf '%s' "$_id"
}

# 判断 `lpinfo -m` 的某一行是否真的属于该厂商/型号。
# `lpinfo -m --device-id` 在部分 CUPS 版本上可能忽略过滤条件而返回完整列表，
# 直接取第一行会选到无关驱动（例如把 Lenovo 选成 HPLIP 的 "Apollo 2100"），
# 因此这里要求：厂商在 MakeModel 中作为独立词出现，且型号里的首段数字也出现。
ppd_line_matches_device() {
  _line="$1"
  _vendor="$(printf '%s' "$2" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9')"
  _digits="$(printf '%s' "$3" | grep -o '[0-9][0-9]*' | head -n 1 || true)"
  _mm="$(printf '%s' "$_line" | sed 's/^[^ ]* //' | tr '[:upper:]' '[:lower:]')"
  _mm_words=" $(printf '%s' "$_mm" | tr -c 'a-z0-9' ' ' | tr -s ' ') "
  [ -n "$_vendor" ] || return 1
  case "$_mm_words" in
    *" $_vendor "*) ;;
    *) return 1 ;;
  esac
  if [ -n "$_digits" ]; then
    case "$(printf '%s' "$_mm" | tr -cd '0-9 ')" in
      *"$_digits"*) return 0 ;;
      *) return 1 ;;
    esac
  fi
  return 0
}

# 自动添加 USB 打印机队列（默认开启；JUST_PRINT_AUTO_USB=0 关闭）。
# 需要容器映射 /dev/bus/usb 供 lpinfo 枚举。
#
# 驱动选择顺序：
#   1) 用 USB URI 里的厂商/型号拼出 1284 device-id 交给 `lpinfo -m --device-id`，
#      再逐行校验候选是否真的属于该厂商/型号——CUPS 的 device-id 过滤并不可靠，
#      会把大量无关 PPD（甚至标签机）一并返回；
#   2) 没有可信候选就回落到通用 PCL PPD，并提示可用 JUST_PRINT_USB_PPD 固定驱动。
# 这里不做任何"按型号猜驱动"的模糊匹配：跨厂商猜错会直接打出乱码，
# 宁可退回通用驱动；显式指定驱动的能力由 JUST_PRINT_USB_PPD 提供。
# `JUST_PRINT_USB_OPTIONS` 用于声明硬件相关的 PPD 选项（如双面器
# OptionDuplex=True / Option1=True）。
auto_add_usb_printers() {
  if [ "${JUST_PRINT_AUTO_USB:-1}" = "0" ]; then
    return 0
  fi

  usb_uris="$(lpinfo -v 2>/dev/null | sed -n 's/^direct \(usb:\/\/.*\)$/\1/p' | sort -u)"
  if [ -z "$usb_uris" ]; then
    return 0
  fi

  generic_ppd="drv:///sample.drv/generpcl.ppd"
  extra_options="$(usb_extra_options)"

  printf '%s\n' "$usb_uris" | while IFS= read -r uri; do
    mfg="$(usb_mfg "$uri")"
    mdl="$(usb_mdl "$uri")"
    model="$(printf '%s' "$mdl" |
      sed -E 's#[^A-Za-z0-9]+#-#g; s#^-+##; s#-+$##' |
      tr '[:upper:]' '[:lower:]')"
    serial="$(printf '%s' "$uri" |
      sed -n 's/.*[?&]serial=\([^&]*\).*/\1/p' |
      tr '[:upper:]' '[:lower:]' |
      sed 's/[^a-z0-9]//g')"

    if [ -n "$model" ]; then
      name="usb-${model}"
      if [ -n "$serial" ]; then
        name="${name}-${serial}"
      fi
    else
      name="usb-printer"
    fi

    if lpstat -p "$name" >/dev/null 2>&1; then
      # 队列已存在（例如持久化了 /etc/cups）：仍然应用/更新选项声明。
      if [ -n "$extra_options" ]; then
        set -- -p "$name"
        for opt in $extra_options; do
          case "$opt" in
            *=*) set -- "$@" -o "$opt" ;;
            *) echo "warning: 忽略非法的 JUST_PRINT_USB_OPTIONS 项: $opt" >&2 ;;
          esac
        done
        if [ "$#" -gt 2 ]; then
          if ! update_error="$(lpadmin "$@" 2>&1)"; then
            echo "warning: failed to update options for USB printer $name: $update_error" >&2
          else
            echo "updated USB printer options: $name"
          fi
        fi
      fi
      echo "skip USB printer auto-add: $name 已存在"
      continue
    fi

    ppd="${JUST_PRINT_USB_PPD:-$generic_ppd}"
    if [ -z "${JUST_PRINT_USB_PPD:-}" ]; then
      matched=""
      device_id="$(usb_device_id "$mfg" "$mdl")"
      if [ -n "$device_id" ]; then
        candidates_file="$(mktemp)"
        if lpinfo -m --device-id "$device_id" >"$candidates_file" 2>/dev/null; then
          while IFS= read -r line; do
            [ -n "$line" ] || continue
            if ppd_line_matches_device "$line" "$mfg" "$mdl"; then
              matched="$(printf '%s' "$line" | cut -d' ' -f1)"
              break
            fi
          done < "$candidates_file"
        fi
        rm -f "$candidates_file"
      fi
      if [ -n "$matched" ]; then
        ppd="$matched"
      else
        echo "note: 未找到 $mfg $mdl 的专用驱动（device-id: $device_id），使用通用 PPD $generic_ppd" >&2
        echo "note: 如需指定厂商 PPD，设置 JUST_PRINT_USB_PPD（驱动 URI 或 PPD 路径）" >&2
      fi
    fi

    set -- -p "$name" -E -v "$uri" -m "$ppd"
    added_options=0
    for opt in $extra_options; do
      case "$opt" in
        *=*)
          set -- "$@" -o "$opt"
          added_options=1
          ;;
        *) echo "warning: 忽略非法的 JUST_PRINT_USB_OPTIONS 项: $opt" >&2 ;;
      esac
    done
    # 依次尝试：带选项 → 不带选项 → 通用 PPD。中间失败不刷屏，
    # 但保留最后一次的错误，全部失败时一并打印（例如选项名写错时能直接看到原因）。
    last_error=""
    if last_error="$(lpadmin "$@" 2>&1)"; then
      echo "auto-added USB printer: $name ($uri, $ppd)"
      continue
    fi
    if [ "$added_options" = "1" ]; then
      # 选项名/值不被该 PPD 接受时，退回不带选项重试，避免因一个拼写错误
      # 导致整台打印机都建不出来。
      echo "warning: lpadmin 拒绝 JUST_PRINT_USB_OPTIONS，改为不带选项重试 $name" >&2
      set -- -p "$name" -E -v "$uri" -m "$ppd"
      if last_error="$(lpadmin "$@" 2>&1)"; then
        echo "auto-added USB printer (without options): $name ($uri, $ppd)"
        continue
      fi
    fi
    if [ "$ppd" != "$generic_ppd" ]; then
      # PPD 不可用（例如 JUST_PRINT_USB_PPD 写错）时回落到通用 PPD。
      echo "warning: PPD $ppd 不可用，回落到通用 PPD $generic_ppd" >&2
      set -- -p "$name" -E -v "$uri" -m "$generic_ppd"
      if last_error="$(lpadmin "$@" 2>&1)"; then
        echo "auto-added USB printer (generic PPD): $name ($uri, $generic_ppd)"
        continue
      fi
    fi
    echo "warning: failed to auto-add USB printer $name ($uri, $ppd): $last_error" >&2
  done
}

auto_add_usb_printers

exec /usr/local/bin/just-print
