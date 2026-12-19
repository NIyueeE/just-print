import { useEffect, useRef, useState } from 'preact/hooks'
import {
  ApiError,
  currentSessionEpoch,
  deleteFile,
  errorMessage,
  fetchPreview,
  getFormats,
  isAbortError,
  isSessionEpochCurrent,
  uploadFile,
  type Formats,
} from '../api'
import { formatBytes } from '../format'
import { useAuthGuard } from '../hooks/useAuthGuard'
import {
  AlertIcon,
  BanIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronUpIcon,
  EyeIcon,
  FileTextIcon,
  RefreshIcon,
  SpinnerIcon,
  UploadIcon,
  XIcon,
} from '../icons'
import { defaultCreateKey } from '../idempotency'
import { createNotice, useAppDispatch, useAppStateSelector, type UploadItem } from '../state'
import { ConfirmDialog } from './ConfirmDialog'
import { Tooltip } from './Tooltip'
import './Uploader.css'

type FileCategory = 'pdf' | 'office' | 'image' | 'text' | 'other'

/** 一次最多保留的文件数：列表过长既难管理，也会放大浏览器与服务器压力。 */
export const MAX_UPLOAD_FILES = 50
/** 同时进行的上传/转换数量：与后端转换槽默认值一致，避免在细管里排长队。 */
export const UPLOAD_CONCURRENCY = 2

const OFFICE_EXTS = new Set([
  'doc',
  'docm',
  'docx',
  'dot',
  'dotm',
  'dotx',
  'xls',
  'xlsb',
  'xlsm',
  'xlsx',
  'xlt',
  'xltm',
  'xltx',
  'xlw',
  'ppt',
  'pptm',
  'pptx',
  'pot',
  'potm',
  'potx',
  'pps',
  'ppsx',
  'odt',
  'ods',
  'odp',
  'odg',
  'rtf',
  'csv',
  'tsv',
  'pages',
  'numbers',
  'key',
  'pub',
  'wps',
  'wpd',
  'et',
  'ett',
  'dps',
  'dpt',
])
const IMAGE_EXTS = new Set([
  'png',
  'jpg',
  'jpeg',
  'jpe',
  'jfif',
  'gif',
  'webp',
  'bmp',
  'tif',
  'tiff',
  'svg',
  'svgz',
  'psd',
  'eps',
  'emf',
  'wmf',
  'xbm',
  'pbm',
  'pgm',
  'ppm',
])
const TEXT_EXTS = new Set(['txt', 'md', 'htm', 'html', 'xhtml', 'xml'])

const CATEGORY_LABEL: Record<FileCategory, string> = {
  pdf: 'PDF',
  office: 'Office 文档',
  image: '图片',
  text: '文本',
  other: '文件',
}

const PHASE_LABEL: Record<UploadItem['phase'], string> = {
  selected: '待上传',
  queued: '排队中',
  uploading: '上传中',
  converting: '转换中',
  ready: '已转换',
  error: '失败',
}

function fileExtension(name: string): string {
  const index = name.lastIndexOf('.')
  return index >= 0 ? name.slice(index + 1).toLowerCase() : ''
}

function fileCategory(name: string): FileCategory {
  const ext = fileExtension(name)
  if (ext === 'pdf') return 'pdf'
  if (OFFICE_EXTS.has(ext)) return 'office'
  if (IMAGE_EXTS.has(ext)) return 'image'
  if (TEXT_EXTS.has(ext)) return 'text'
  return 'other'
}

function fileIdentity(file: File): string {
  return `${file.name}\u0000${String(file.size)}\u0000${String(file.lastModified)}`
}

/** 客户端预校验：大小上限与扩展名都来自 `GET /api/formats`。 */
export function validateFile(file: File, formats: Formats | null): string | null {
  if (formats === null) {
    return null
  }
  if (formats.max_upload_bytes > 0 && file.size > formats.max_upload_bytes) {
    return `文件大小 ${formatBytes(file.size)} 超过上限 ${formatBytes(formats.max_upload_bytes)}。`
  }
  const ext = fileExtension(file.name)
  if (ext.length === 0) {
    return '无法识别文件扩展名，请选择带有扩展名的文件。'
  }
  const supported = formats.extensions.some((candidate) => candidate.toLowerCase() === ext)
  if (!supported) {
    return `不支持 .${ext} 格式，请查看下方支持格式说明。`
  }
  return null
}

export function friendlyUploadError(error: unknown): string {
  if (error instanceof ApiError) {
    switch (error.code) {
      case 'payload_too_large':
        return '文件超过服务器允许的大小上限。'
      case 'unsupported_media_type':
        return '服务器不支持该文件格式。'
      case 'conversion_failed':
        return '文档转换失败，请确认文件可以正常打开。'
      case 'service_unavailable':
        return error.retryAfterMs !== null
          ? `服务繁忙，请约 ${Math.ceil(error.retryAfterMs / 1000)} 秒后重试。`
          : '服务繁忙，请稍后重试。'
      case 'timeout':
        return '上传超时，请重试。'
      case 'gateway_timeout':
        return '服务端处理超时（可能仍在转换），请稍后重试或换更小的文件。'
      case 'network':
        return '网络异常，请检查连接后重试。'
      default:
        return error.message
    }
  }
  return errorMessage(error)
}

interface UploadRun {
  cancelled: boolean
  controllers: Map<string, AbortController>
}

function isActivePhase(phase: UploadItem['phase']): boolean {
  return phase === 'queued' || phase === 'uploading' || phase === 'converting'
}

export function Uploader() {
  const dispatch = useAppDispatch()
  const authGuard = useAuthGuard()
  const uploads = useAppStateSelector((state) => state.uploads)
  const formats = useAppStateSelector((state) => state.formats)
  const formatsError = useAppStateSelector((state) => state.formatsError)
  const [dragging, setDragging] = useState(false)
  const [previewOpen, setPreviewOpen] = useState(true)
  const [removeTarget, setRemoveTarget] = useState<UploadItem | null>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const uploadRunRef = useRef<UploadRun | null>(null)
  const previewControllerRef = useRef<AbortController | null>(null)
  const itemsRef = useRef(uploads.items)
  const previewRef = useRef(uploads.preview)
  itemsRef.current = uploads.items
  previewRef.current = uploads.preview

  const busy = uploads.items.some((item) => isActivePhase(item.phase))
  const accept = formats
    ? formats.extensions.map((extension) => `.${extension}`).join(',')
    : undefined
  const preview = uploads.preview
  const previewItem =
    preview === null ? null : (uploads.items.find((item) => item.id === preview.itemId) ?? null)
  const previewUrl = preview?.status === 'ready' ? preview.url : null

  // 预览 blob URL 的回收：URL 变化或组件卸载时释放旧地址。
  useEffect(() => {
    return () => {
      if (previewUrl !== null) {
        URL.revokeObjectURL(previewUrl)
      }
    }
  }, [previewUrl])

  function cancelUploads(): void {
    const run = uploadRunRef.current
    if (run !== null) {
      run.cancelled = true
      for (const controller of run.controllers.values()) {
        controller.abort()
      }
      run.controllers.clear()
    }
  }

  useEffect(() => {
    return () => {
      if (uploadRunRef.current !== null) {
        uploadRunRef.current.cancelled = true
        uploadRunRef.current.controllers.forEach((controller) => {
          controller.abort()
        })
      }
      previewControllerRef.current?.abort()
    }
  }, [])

  function openPicker(): void {
    if (!busy) {
      inputRef.current?.click()
    }
  }

  function addFiles(files: File[]): void {
    if (files.length === 0) {
      return
    }
    const existing = new Set(itemsRef.current.map((item) => item.identity))
    const additions: UploadItem[] = []
    let duplicates = 0
    let overflow = 0
    for (const file of files) {
      const identity = fileIdentity(file)
      if (existing.has(identity)) {
        duplicates += 1
        continue
      }
      if (itemsRef.current.length + additions.length >= MAX_UPLOAD_FILES) {
        overflow += 1
        continue
      }
      existing.add(identity)
      const invalid = validateFile(file, formats)
      additions.push({
        id: defaultCreateKey(),
        identity,
        file: invalid === null ? file : null,
        name: file.name,
        size: file.size,
        phase: invalid === null ? 'selected' : 'error',
        progress: 0,
        result: null,
        error: invalid,
      })
    }
    if (additions.length > 0) {
      dispatch({ type: 'upload/add', items: additions })
    }
    if (overflow > 0) {
      // 批量选择问题放在卡片顶部；单文件校验错误直接显示在对应行里。
      const message = `一次最多处理 ${MAX_UPLOAD_FILES} 个文件，已忽略超出的 ${overflow} 个。`
      dispatch({ type: 'upload/error-set', message })
      dispatch({ type: 'notice/add', notice: createNotice('error', message) })
    }
    if (duplicates > 0) {
      dispatch({
        type: 'notice/add',
        notice: createNotice('info', `已跳过 ${duplicates} 个重复选择的文件。`),
      })
    }
  }

  /** 重新拉取 /api/formats（首次加载失败后由用户手动触发）。 */
  async function reloadFormats(): Promise<void> {
    const epoch = currentSessionEpoch()
    try {
      const loaded = await getFormats()
      if (isSessionEpochCurrent(epoch)) {
        dispatch({ type: 'formats/loaded', formats: loaded })
      }
    } catch (requestError) {
      if (!isSessionEpochCurrent(epoch) || authGuard(requestError)) {
        return
      }
      dispatch({ type: 'formats/error', message: errorMessage(requestError) })
    }
  }

  async function loadPreview(itemId: string, fileId: string): Promise<void> {
    const epoch = currentSessionEpoch()
    previewControllerRef.current?.abort()
    const controller = new AbortController()
    previewControllerRef.current = controller
    dispatch({ type: 'upload/preview-loading', itemId, fileId })
    try {
      const blob = await fetchPreview(fileId, controller.signal)
      if (controller.signal.aborted || !isSessionEpochCurrent(epoch)) {
        return
      }
      if (!itemsRef.current.some((item) => item.id === itemId)) {
        return
      }
      dispatch({
        type: 'upload/preview-ready',
        itemId,
        fileId,
        url: URL.createObjectURL(blob),
      })
    } catch (requestError) {
      if (controller.signal.aborted || isAbortError(requestError)) {
        return
      }
      if (
        !isSessionEpochCurrent(epoch) ||
        authGuard(requestError) ||
        !itemsRef.current.some((item) => item.id === itemId)
      ) {
        return
      }
      const message =
        requestError instanceof ApiError && requestError.status === 404
          ? '预览已过期（服务可能已重启或文件超过保留时间），请重新上传。'
          : `预览加载失败：${errorMessage(requestError)}`
      dispatch({ type: 'upload/preview-error', itemId, fileId, message })
    } finally {
      if (previewControllerRef.current === controller) {
        previewControllerRef.current = null
      }
    }
  }

  function openPreview(item: UploadItem): void {
    if (item.result === null) {
      return
    }
    setPreviewOpen(true)
    const current = previewRef.current
    if (current?.itemId === item.id && current.status !== 'error') {
      return
    }
    void loadPreview(item.id, item.result.id)
  }

  function closePreview(): void {
    previewControllerRef.current?.abort()
    previewControllerRef.current = null
    dispatch({ type: 'upload/preview-close' })
  }

  async function handleUploadAll(): Promise<void> {
    if (busy) {
      return
    }
    const epoch = currentSessionEpoch()
    const pending = itemsRef.current.filter(
      (item) =>
        item.file !== null &&
        item.result === null &&
        (item.phase === 'selected' || item.phase === 'error'),
    )
    if (pending.length === 0) {
      return
    }
    const run: UploadRun = { cancelled: false, controllers: new Map() }
    uploadRunRef.current = run
    let cursor = 0
    let converted = 0
    let failed = 0
    const ready: { itemId: string; fileId: string }[] = []

    const worker = async (): Promise<void> => {
      for (;;) {
        if (run.cancelled || !isSessionEpochCurrent(epoch)) {
          return
        }
        const next = pending[cursor]
        cursor += 1
        if (next === undefined) {
          return
        }
        if (!itemsRef.current.some((item) => item.id === next.id)) {
          continue
        }
        const file = next.file
        if (file === null) {
          continue
        }
        const controller = new AbortController()
        run.controllers.set(next.id, controller)
        dispatch({ type: 'upload/start', id: next.id })
        try {
          const result = await uploadFile(file, {
            signal: controller.signal,
            onProgress: (percent) => {
              if (isSessionEpochCurrent(epoch) && !controller.signal.aborted) {
                dispatch({ type: 'upload/progress', id: next.id, percent })
              }
            },
          })
          if (!isSessionEpochCurrent(epoch)) {
            return
          }
          // 服务端已经转换成功就登记结果，即使取消发生在响应返回的同一刻；
          // 否则条目会永远停在「上传中」，文件也只能等 TTL 清理。
          dispatch({ type: 'upload/success', id: next.id, result })
          ready.push({ itemId: next.id, fileId: result.id })
          converted += 1
        } catch (requestError) {
          if (!isSessionEpochCurrent(epoch)) {
            return
          }
          if (controller.signal.aborted || isAbortError(requestError)) {
            dispatch({ type: 'upload/requeue', id: next.id })
            continue
          }
          if (authGuard(requestError)) {
            return
          }
          dispatch({
            type: 'upload/error',
            id: next.id,
            message: friendlyUploadError(requestError),
          })
          failed += 1
        } finally {
          run.controllers.delete(next.id)
        }
      }
    }

    await Promise.all(
      Array.from({ length: Math.min(UPLOAD_CONCURRENCY, pending.length) }, () => worker()),
    )
    if (uploadRunRef.current === run) {
      uploadRunRef.current = null
    }
    if (!isSessionEpochCurrent(epoch)) {
      return
    }
    if (converted > 0 && failed === 0) {
      dispatch({
        type: 'notice/add',
        notice: createNotice('success', `已将 ${converted} 个文件转换为 PDF`),
      })
    } else if (converted > 0) {
      dispatch({
        type: 'notice/add',
        notice: createNotice('info', `已转换 ${converted} 个文件，${failed} 个失败`),
      })
    } else if (failed > 0) {
      dispatch({
        type: 'notice/add',
        notice: createNotice('error', `有 ${failed} 个文件上传失败，请查看文件列表`),
      })
    }
    const first = ready[0]
    if (previewRef.current === null && first !== undefined) {
      setPreviewOpen(true)
      void loadPreview(first.itemId, first.fileId)
    }
  }

  function cancelUpload(): void {
    if (uploadRunRef.current === null) {
      return
    }
    cancelUploads()
    dispatch({
      type: 'notice/add',
      notice: createNotice('info', '已取消上传，未完成的文件保留在列表中，可重新上传。'),
    })
  }

  /** 移除一个文件；已上传的会顺带请求 DELETE /api/files/{id}。 */
  async function handleRemove(id: string): Promise<void> {
    const item = itemsRef.current.find((candidate) => candidate.id === id)
    if (item === undefined) {
      return
    }
    const run = uploadRunRef.current
    const active = run?.controllers.get(id)
    if (active !== undefined) {
      active.abort()
      run?.controllers.delete(id)
    }
    if (previewRef.current?.itemId === id) {
      previewControllerRef.current?.abort()
      previewControllerRef.current = null
    }
    // 先更新 UI，预览与列表状态不等待服务端删除结果。
    dispatch({ type: 'upload/remove', id })
    const result = item.result
    if (result === null) {
      return
    }
    const epoch = currentSessionEpoch()
    // 刚中断的预览请求可能还持有后端 FileGuard 几毫秒，DELETE 会短暂返回 409。
    // 这时重试几次比立刻提示「正在被打印或预览、未删除」准确得多。
    for (let attempt = 0; ; attempt += 1) {
      try {
        await deleteFile(result.id)
        return
      } catch (error) {
        if (!isSessionEpochCurrent(epoch) || isAbortError(error)) {
          return
        }
        if (authGuard(error)) {
          return
        }
        if (error instanceof ApiError && error.code === 'conflict' && attempt < 2) {
          await new Promise<void>((resolve) => {
            window.setTimeout(resolve, 250 * (attempt + 1))
          })
          if (!isSessionEpochCurrent(epoch)) {
            return
          }
          continue
        }
        if (error instanceof ApiError && error.code === 'conflict') {
          dispatch({
            type: 'notice/add',
            notice: createNotice('info', '文件正在被打印或预览，暂未从服务器删除。'),
          })
          return
        }
        if (!(error instanceof ApiError && error.status === 404)) {
          dispatch({
            type: 'notice/add',
            notice: createNotice('error', `删除服务器文件失败：${errorMessage(error)}`),
          })
        }
        return
      }
    }
  }

  const maxSizeLabel =
    formats !== null && formats.max_upload_bytes > 0
      ? formatBytes(formats.max_upload_bytes)
      : '由服务器限制'
  const formatCount = formats?.extensions.length ?? null
  const pendingCount = uploads.items.filter(
    (item) =>
      item.file !== null &&
      item.result === null &&
      (item.phase === 'selected' || item.phase === 'error'),
  ).length
  const allReady = uploads.items.length > 0 && uploads.items.every((item) => item.result !== null)
  const converting = uploads.items.some((item) => item.phase === 'converting')
  const activeCount = uploads.items.filter((item) => isActivePhase(item.phase)).length
  const dropPhase = busy
    ? converting
      ? 'converting'
      : 'uploading'
    : uploads.items.length === 0
      ? 'empty'
      : uploads.items.every((item) => item.phase === 'error')
        ? 'error'
        : uploads.items.some((item) => item.result !== null)
          ? 'ready'
          : 'selected'

  return (
    <section class="card uploader" aria-labelledby="uploader-title">
      <div class="card__header">
        <span class="card__icon card__icon--upload" aria-hidden="true">
          <UploadIcon size={18} />
        </span>
        <h2 id="uploader-title">上传文档</h2>
        <span class="uploader__meta">
          {formatCount !== null ? (
            <>
              <Tooltip tip="格式列表来自服务器 /api/formats，所有格式都会先转换为 PDF 再打印">
                支持 {formatCount} 种格式
              </Tooltip>
              <span class="uploader__meta-sep" aria-hidden="true">
                ·
              </span>
              <Tooltip tip="单个文件的大小上限，超出会在上传前被拒绝">最大 {maxSizeLabel}</Tooltip>
            </>
          ) : (
            <Tooltip tip="支持 PDF、Office、图片、HTML、CSV 等格式，统一转换为 PDF 后打印">
              格式由服务器裁定
            </Tooltip>
          )}
        </span>
      </div>
      {formatsError !== null ? (
        <div class="inline-hint inline-hint--warning" role="status">
          <AlertIcon size={15} />
          <Tooltip tip={formatsError}>
            <span>格式列表读取失败，将由服务器校验</span>
          </Tooltip>
          <button
            type="button"
            class="ghost ghost--sm ghost--icon tip"
            data-tip="重新读取支持格式列表"
            aria-label="重新读取支持格式列表"
            onClick={() => void reloadFormats()}
          >
            <RefreshIcon size={14} />
          </button>
        </div>
      ) : null}

      {/* 拖放是纯指针交互；内层 role="button" 的 target 负责键盘入口。 */}
      {/* eslint-disable-next-line jsx-a11y/no-static-element-interactions -- pointer-only drag wrapper; the nested role=button target owns keyboard interaction */}
      <div
        class="uploader__dropzone"
        data-phase={dropPhase}
        data-dragging={dragging ? 'true' : 'false'}
        onDragEnter={(event) => {
          event.preventDefault()
          if (!busy) setDragging(true)
        }}
        onDragOver={(event) => {
          event.preventDefault()
          if (!busy) setDragging(true)
        }}
        onDragLeave={(event) => {
          const related = event.relatedTarget
          if (related instanceof Node && event.currentTarget.contains(related)) {
            return
          }
          setDragging(false)
        }}
        onDrop={(event) => {
          event.preventDefault()
          setDragging(false)
          if (busy) return
          const dropped = event.dataTransfer?.files
          if (dropped !== undefined && dropped.length > 0) {
            addFiles(Array.from(dropped))
          }
        }}
      >
        <input
          ref={inputRef}
          id="uploader-file-input"
          class="visually-hidden"
          type="file"
          multiple
          accept={accept}
          disabled={busy}
          tabIndex={-1}
          aria-hidden="true"
          aria-describedby="uploader-hint"
          onChange={(event) => {
            const target = event.currentTarget
            const selected = target.files ? Array.from(target.files) : []
            addFiles(selected)
            target.value = ''
          }}
        />
        <div
          class="uploader__target"
          role="button"
          tabIndex={0}
          aria-label="选择要打印的文件，或将文件拖放到此处"
          aria-describedby="uploader-hint"
          aria-controls="uploader-file-input"
          aria-disabled={busy || undefined}
          onClick={openPicker}
          onKeyDown={(event) => {
            if (event.key === ' ' || event.key === 'Enter') {
              event.preventDefault()
              openPicker()
            }
          }}
        >
          <span class="uploader__icon" aria-hidden="true">
            {uploads.items.length > 0 ? <FileTextIcon size={26} /> : <UploadIcon size={26} />}
          </span>
          {uploads.items.length > 0 ? (
            <span class="uploader__file">
              <span class="uploader__file-row">
                <strong class="uploader__file-name">已选择 {uploads.items.length} 个文件</strong>
              </span>
              <span class="muted">
                点击或拖拽可继续添加 · 已转换{' '}
                {uploads.items.filter((item) => item.result !== null).length} 个
              </span>
            </span>
          ) : (
            <span class="uploader__prompt">
              <strong>点击选择文件，或将文件拖到这里</strong>
              <span class="muted">
                可一次选择多个文件 · 最大 {maxSizeLabel}
                {formatCount !== null ? ` · ${formatCount} 种格式` : ''}
              </span>
            </span>
          )}
        </div>

        {/* 键盘操作说明只保留在可访问性树里：aria-describedby 指向它，
            视觉上由图标与按钮文案承担，避免版面噪音。 */}
        <p class="uploader__hint visually-hidden" id="uploader-hint">
          支持键盘操作：按 Tab 聚焦本区域，按 Enter 或空格打开文件选择器，可一次选择多个文件。
        </p>

        {uploads.error !== null ? (
          <p class="uploader__error" role="alert">
            <AlertIcon size={15} />
            <span>{uploads.error}</span>
            <button
              type="button"
              class="uploader__dismiss"
              aria-label="关闭错误提示"
              onClick={() => {
                dispatch({ type: 'upload/error-clear' })
              }}
            >
              <XIcon size={14} />
            </button>
          </p>
        ) : null}

        {uploads.items.length > 0 ? (
          <ul class="uploader__files" aria-label="已选择的文件">
            {uploads.items.map((item) => {
              const active = isActivePhase(item.phase)
              const category = fileCategory(item.name)
              return (
                <li key={item.id} class="uploader__file-item">
                  <div class="uploader__file-item-head">
                    <span class={`file-chip file-chip--${category}`}>
                      {CATEGORY_LABEL[category]}
                    </span>
                    <span class="uploader__file-item-name" title={item.name}>
                      {item.name}
                    </span>
                    <span class="muted uploader__file-item-size">{formatBytes(item.size)}</span>
                    <span class={`uploader__status uploader__status--${item.phase}`} role="status">
                      {PHASE_LABEL[item.phase]}
                      {item.phase === 'uploading' ? ` ${item.progress}%` : ''}
                    </span>
                    {item.result !== null ? (
                      <button
                        type="button"
                        class="ghost ghost--sm ghost--icon tip"
                        data-tip={`预览 ${item.name}`}
                        aria-label={`预览 ${item.name}`}
                        disabled={busy}
                        onClick={() => {
                          openPreview(item)
                        }}
                      >
                        <EyeIcon size={14} />
                      </button>
                    ) : null}
                    {!active ? (
                      <button
                        type="button"
                        class="ghost ghost--sm ghost--icon tip"
                        data-tip={`移除 ${item.name}`}
                        aria-label={`移除 ${item.name}`}
                        onClick={() => {
                          setRemoveTarget(item)
                        }}
                      >
                        <XIcon size={14} />
                      </button>
                    ) : null}
                  </div>
                  {item.phase === 'uploading' || item.phase === 'converting' ? (
                    <progress
                      class="uploader__item-progress"
                      max={100}
                      value={item.phase === 'converting' ? 100 : item.progress}
                      aria-label={`${item.name} 上传进度`}
                    />
                  ) : null}
                  {item.error !== null ? (
                    <p class="uploader__file-error" role="alert">
                      <AlertIcon size={14} />
                      <span>{item.error}</span>
                    </p>
                  ) : null}
                </li>
              )
            })}
          </ul>
        ) : null}

        {busy ? (
          <div class="uploader__progress" aria-busy="true">
            <div class="uploader__progress-head">
              <span>{converting ? '转换中…' : '正在上传…'}</span>
              <span class="uploader__progress-value">{activeCount} 个进行中</span>
            </div>
            <button
              type="button"
              class="ghost ghost--sm ghost--icon tip"
              data-tip="取消上传"
              aria-label="取消上传"
              onClick={cancelUpload}
            >
              <BanIcon size={14} />
            </button>
          </div>
        ) : null}

        <div class="uploader__actions">
          <button
            type="button"
            class="primary"
            disabled={pendingCount === 0 || busy}
            onClick={() => void handleUploadAll()}
          >
            {busy ? (
              <>
                <SpinnerIcon size={16} />
                {converting ? '转换中…' : '上传中…'}
              </>
            ) : allReady ? (
              <>
                <CheckIcon size={16} />
                已转换
              </>
            ) : (
              <>
                <UploadIcon size={16} />
                上传并转换{pendingCount > 1 ? `（${pendingCount}）` : ''}
              </>
            )}
          </button>
        </div>
      </div>

      {preview !== null && previewItem !== null ? (
        <div class="uploader__preview">
          <div class="uploader__preview-head">
            <EyeIcon size={16} />
            <h3 class="uploader__preview-name" title={previewItem.name}>
              {previewItem.name}
            </h3>
            <span class="muted">{formatBytes(previewItem.size)}</span>
            <button
              type="button"
              class="ghost ghost--sm tip uploader__preview-toggle"
              data-tip={previewOpen ? '收起预览' : '展开预览'}
              aria-label={previewOpen ? '收起预览' : '展开预览'}
              aria-expanded={previewOpen}
              aria-controls="uploader-preview-frame"
              onClick={() => {
                setPreviewOpen((open) => !open)
              }}
            >
              {previewOpen ? <ChevronUpIcon size={14} /> : <ChevronDownIcon size={14} />}
            </button>
            <button
              type="button"
              class="ghost ghost--sm ghost--icon tip"
              data-tip="关闭预览"
              aria-label="关闭预览"
              onClick={closePreview}
            >
              <XIcon size={14} />
            </button>
          </div>
          {previewOpen ? (
            preview.status === 'ready' && preview.url !== null ? (
              <iframe
                id="uploader-preview-frame"
                class="uploader__preview-frame"
                title={`转换后的 PDF 预览：${previewItem.name}`}
                src={preview.url}
              />
            ) : preview.status === 'error' ? (
              <p class="uploader__preview-note" role="status">
                <AlertIcon size={15} />
                <span>{preview.error}</span>
                <button
                  type="button"
                  class="ghost ghost--sm"
                  onClick={() => {
                    void loadPreview(previewItem.id, preview.fileId)
                  }}
                >
                  <RefreshIcon size={14} />
                  重试预览
                </button>
              </p>
            ) : (
              <p class="uploader__preview-note" role="status">
                <SpinnerIcon size={15} />
                预览加载中…
              </p>
            )
          ) : null}
        </div>
      ) : null}

      <ConfirmDialog
        open={removeTarget !== null}
        title="移除文件"
        description={
          removeTarget?.result !== null && removeTarget?.result !== undefined
            ? '已上传的文件会同时从服务器删除，需要重新上传后才能打印。'
            : '移除后需要重新选择该文件。'
        }
        confirmLabel="移除"
        onConfirm={() => {
          const target = removeTarget
          setRemoveTarget(null)
          if (target !== null) {
            void handleRemove(target.id)
          }
        }}
        onCancel={() => {
          setRemoveTarget(null)
        }}
      >
        {removeTarget !== null ? (
          <dl class="confirm-summary">
            <div class="confirm-summary__row">
              <dt>文件</dt>
              <dd>{removeTarget.name}</dd>
            </div>
            <div class="confirm-summary__row">
              <dt>状态</dt>
              <dd>{removeTarget.result !== null ? '已上传' : '尚未上传'}</dd>
            </div>
          </dl>
        ) : null}
      </ConfirmDialog>
    </section>
  )
}
