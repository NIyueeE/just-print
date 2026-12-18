/* =============================================================================
 * 全局状态：唯一数据源（reducer + context）。
 *
 * 之前 App / Uploader / PrinterPanel / JobList 各自维护 upload、jobs、finishedIds、
 * views 等副本，容易出现不一致。这里把所有可变状态收敛到一个 reducer：
 *   - 组件只读取派生值（步骤、计数、摘要），不再各自维护镜像状态；
 *   - 任务视图按 id 合并并裁剪；文件/预览不会因为任务消失而被清空；
 *   - 打印幂等键作为打印状态的一部分，跨重试复用。
 * ========================================================================== */

import { createContext, createElement } from 'preact'
import type { ComponentChildren } from 'preact'
import { useContext, useReducer } from 'preact/hooks'
import type { Formats, JobStatus, JobView, Printer, PrintPayload, UploadResult } from './api'
import { getStoredToken } from './api'
import { defaultCreateKey, type PrintAttempt } from './idempotency'
import { deriveDefaults } from './options'

/** 任务视图上限，防止长时间轮询导致内存增长。 */
export const MAX_JOB_VIEWS = 50
export const MAX_FINISHED_JOB_VIEWS = 30
/**
 * 进行中任务的上限：必须明显小于 `MAX_JOB_VIEWS`。
 * CUPS 队列卡住（打印机脱机、缺纸、驱动挂起）时任务会一直停在
 * queued/printing；若进行中没有独立上限，它会占满整个 `MAX_JOB_VIEWS`，
 * 已结束的任务被 `MAX_JOB_VIEWS - active.length` 裁成 0——用户刚打完的
 * 任务从列表里消失，卡住的旧任务却一直占着版面。
 */
export const MAX_ACTIVE_JOB_VIEWS = 20
export const MAX_JOB_AGE_MS = 24 * 60 * 60 * 1000

/* -------------------------------------------------------------------------- */
/* 通知                                                                        */
/* -------------------------------------------------------------------------- */

export type NoticeKind = 'success' | 'error' | 'info'

/** 同时保留的通知上限，避免长时间错误/轮询把内存和版面无限撑大。 */
export const MAX_NOTICES = 20

export interface Notice {
  id: string
  kind: NoticeKind
  message: string
}

export function createNotice(kind: NoticeKind, message: string): Notice {
  return { id: defaultCreateKey(), kind, message }
}

/* -------------------------------------------------------------------------- */
/* 上传                                                                        */
/* -------------------------------------------------------------------------- */

export type UploadPhase = 'selected' | 'queued' | 'uploading' | 'converting' | 'ready' | 'error'

/** 待上传/已上传的一个文件。 */
export interface UploadItem {
  /** 本地稳定 id（与服务器文件 id 无关）。 */
  id: string
  /** 选择时的文件指纹（名称+大小+修改时间），用于去重；原始文件释放后仍保留。 */
  identity: string
  file: File | null
  name: string
  size: number
  phase: UploadPhase
  /** 0–100，100 表示请求体已发完、正在服务端转换。 */
  progress: number
  result: UploadResult | null
  error: string | null
}

export type PreviewStatus = 'idle' | 'loading' | 'ready' | 'error'

/** 同一时刻只保留一个 PDF 预览，避免多个 iframe 同时占内存与解码。 */
export interface UploadPreview {
  itemId: string
  fileId: string
  status: PreviewStatus
  url: string | null
  error: string | null
}

export interface UploadsState {
  items: UploadItem[]
  preview: UploadPreview | null
  /** 批量选择时的整体提示（校验/数量上限），与单文件错误分开。 */
  error: string | null
}

function emptyUploads(): UploadsState {
  return { items: [], preview: null, error: null }
}

function updateUpload(
  state: AppState,
  id: string,
  update: (item: UploadItem) => UploadItem,
): AppState {
  let changed = false
  const items = state.uploads.items.map((item) => {
    if (item.id !== id) {
      return item
    }
    const next = update(item)
    changed = changed || next !== item
    return next
  })
  // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- changed is flipped inside the map callback
  return changed ? { ...state, uploads: { ...state.uploads, items } } : state
}

/* -------------------------------------------------------------------------- */
/* 打印机 / 打印                                                               */
/* -------------------------------------------------------------------------- */

export interface PrintersState {
  items: Printer[]
  status: 'idle' | 'loading' | 'ready' | 'error'
  refreshing: boolean
  error: string | null
}

export interface JobsState {
  views: JobView[]
  polling: boolean
  lastError: string | null
  lastUpdatedMs: number | null
}

export interface PendingPrintItem {
  payload: PrintPayload
  fileName: string
}

export interface PendingPrint {
  /** 这一批文件共用一台打印机与一组选项，每个文件各提交一个 CUPS 任务。 */
  items: PendingPrintItem[]
  printerName: string
  /** key 为 IPP 选项键（用于 Tooltip 解释），文件/打印机等行传 null。 */
  summary: { key: string | null; label: string; value: string }[]
}

export interface PrintState {
  submitting: boolean
  error: string | null
  retryable: boolean
  retryAfterMs: number | null
  attempt: PrintAttempt | null
  confirmation: PendingPrint | null
}

export interface AppState {
  token: string
  /** 因 401 被强制退出登录时的说明文案。 */
  authMessage: string | null
  notices: Notice[]
  uploads: UploadsState
  formats: Formats | null
  formatsError: string | null
  printers: PrintersState
  selectedPrinterId: string
  options: Record<string, string>
  jobs: JobsState
  print: PrintState
}

export function createInitialState(token: string = getStoredToken()): AppState {
  return {
    token,
    authMessage: null,
    notices: [],
    uploads: emptyUploads(),
    formats: null,
    formatsError: null,
    printers: { items: [], status: 'idle', refreshing: false, error: null },
    selectedPrinterId: '',
    options: {},
    jobs: { views: [], polling: false, lastError: null, lastUpdatedMs: null },
    print: {
      submitting: false,
      error: null,
      retryable: false,
      retryAfterMs: null,
      attempt: null,
      confirmation: null,
    },
  }
}

/* -------------------------------------------------------------------------- */
/* Actions                                                                     */
/* -------------------------------------------------------------------------- */

export type Action =
  | { type: 'auth/validated'; token: string }
  | { type: 'auth/invalid'; message: string }
  | { type: 'auth/logout' }
  | { type: 'notice/add'; notice: Notice }
  | { type: 'notice/dismiss'; id: string }
  | { type: 'notice/clear' }
  | { type: 'formats/loaded'; formats: Formats }
  | { type: 'formats/error'; message: string }
  | { type: 'upload/add'; items: UploadItem[] }
  | { type: 'upload/remove'; id: string }
  | { type: 'upload/start'; id: string }
  | { type: 'upload/progress'; id: string; percent: number }
  | { type: 'upload/success'; id: string; result: UploadResult }
  | { type: 'upload/error'; id: string; message: string }
  | { type: 'upload/requeue'; id: string }
  | { type: 'upload/error-clear' }
  | { type: 'upload/error-set'; message: string }
  | { type: 'upload/reset' }
  | { type: 'upload/preview-loading'; itemId: string; fileId: string }
  | { type: 'upload/preview-ready'; itemId: string; fileId: string; url: string }
  | { type: 'upload/preview-error'; itemId: string; fileId: string; message: string }
  | { type: 'upload/preview-close' }
  | { type: 'printers/loading' }
  | { type: 'printers/loaded'; printers: Printer[] }
  | { type: 'printers/refreshing'; value: boolean }
  | { type: 'printers/error'; message: string }
  | { type: 'printer/select'; id: string }
  | { type: 'options/set'; key: string; value: string }
  | { type: 'options/reset' }
  | { type: 'print/confirm'; pending: PendingPrint }
  | { type: 'print/cancel-confirm' }
  | { type: 'print/begin'; attempt: PrintAttempt }
  | { type: 'print/abort' }
  | { type: 'print/reset-attempt' }
  | { type: 'print/settled' }
  | { type: 'print/error'; message: string; retryable: boolean; retryAfterMs: number | null }
  | { type: 'jobs/upsert'; jobs: JobView[] }
  | { type: 'jobs/clear-finished' }
  | { type: 'jobs/polling'; value: boolean }
  | { type: 'jobs/error'; message: string | null }

/* -------------------------------------------------------------------------- */
/* 任务派生                                                                    */
/* -------------------------------------------------------------------------- */

export function isActiveJobStatus(status: JobStatus | null): boolean {
  return status === 'queued' || status === 'printing'
}

export function isTerminalJobStatus(status: JobStatus | null): boolean {
  return status === null || status === 'completed' || status === 'failed' || status === 'canceled'
}

/** 合并任务视图（后来的覆盖先前的），并按上限与时效裁剪。 */
export function mergeJobs(existing: readonly JobView[], incoming: readonly JobView[]): JobView[] {
  const byId = new Map<string, JobView>()
  for (const job of existing) {
    byId.set(job.id, job)
  }
  for (const job of incoming) {
    const previous = byId.get(job.id)
    byId.set(job.id, previous ? { ...previous, ...job } : job)
  }
  return pruneJobs([...byId.values()])
}

export function pruneJobs(views: readonly JobView[], now: number = Date.now()): JobView[] {
  const sorted = [...views].sort((a, b) => b.created_at_ms - a.created_at_ms)
  // active 也设上限（见 MAX_ACTIVE_JOB_VIEWS 的说明）：CUPS 队列卡住时任务
  // 会一直停在 queued/printing，不设限就会把 finished 整个挤出列表。
  const active: JobView[] = []
  const finished: JobView[] = []
  for (const job of sorted) {
    if (isActiveJobStatus(job.status)) {
      if (active.length < MAX_ACTIVE_JOB_VIEWS) {
        active.push(job)
      }
      continue
    }
    if (now - job.created_at_ms > MAX_JOB_AGE_MS) {
      continue
    }
    finished.push(job)
  }
  return [
    ...active,
    ...finished.slice(
      0,
      Math.max(0, Math.min(MAX_FINISHED_JOB_VIEWS, MAX_JOB_VIEWS - active.length)),
    ),
  ]
}

export interface JobCounts {
  total: number
  active: number
  completed: number
  failed: number
  canceled: number
  unknown: number
}

export function deriveJobCounts(views: readonly JobView[]): JobCounts {
  const counts: JobCounts = {
    total: views.length,
    active: 0,
    completed: 0,
    failed: 0,
    canceled: 0,
    unknown: 0,
  }
  for (const job of views) {
    if (isActiveJobStatus(job.status)) {
      counts.active += 1
    } else if (job.status === 'completed') {
      counts.completed += 1
    } else if (job.status === 'failed') {
      counts.failed += 1
    } else if (job.status === 'canceled') {
      counts.canceled += 1
    } else {
      counts.unknown += 1
    }
  }
  return counts
}

export type StepState = 'done' | 'active' | 'todo'

/** 上传 → 打印 → 任务状态 的步骤状态，完全由全局状态派生。 */
export function deriveSteps(state: AppState): [StepState, StepState, StepState] {
  const hasReady = state.uploads.items.some((item) => item.result !== null)
  const uploading = state.uploads.items.some(
    (item) => item.phase === 'uploading' || item.phase === 'converting' || item.phase === 'queued',
  )
  const hasJobs = state.jobs.views.length > 0
  const hasActiveJob = state.jobs.views.some((job) => isActiveJobStatus(job.status))

  const first: StepState = hasReady ? (uploading ? 'active' : 'done') : 'active'
  const second: StepState = hasJobs ? 'done' : hasReady && !uploading ? 'active' : 'todo'
  const third: StepState = !hasJobs ? 'todo' : hasActiveJob ? 'active' : 'done'
  return [first, second, third]
}

/* -------------------------------------------------------------------------- */
/* Reducer                                                                     */
/* -------------------------------------------------------------------------- */

function resetSession(token: string, authMessage: string | null): AppState {
  return {
    ...createInitialState(token),
    authMessage,
  }
}

export function appReducer(state: AppState, action: Action): AppState {
  switch (action.type) {
    case 'auth/validated':
      return { ...state, token: action.token, authMessage: null }

    case 'auth/invalid':
      return resetSession('', action.message)

    case 'auth/logout':
      return resetSession('', null)

    case 'notice/add': {
      const duplicate = state.notices.some(
        (notice) => notice.kind === action.notice.kind && notice.message === action.notice.message,
      )
      if (duplicate) {
        return state
      }
      return {
        ...state,
        notices: [...state.notices, action.notice].slice(-MAX_NOTICES),
      }
    }

    case 'notice/dismiss':
      return { ...state, notices: state.notices.filter((notice) => notice.id !== action.id) }

    case 'notice/clear':
      return { ...state, notices: [] }

    case 'formats/loaded':
      return { ...state, formats: action.formats, formatsError: null }

    case 'formats/error':
      return { ...state, formatsError: action.message }

    case 'upload/add':
      return {
        ...state,
        uploads: {
          ...state.uploads,
          items: [...state.uploads.items, ...action.items],
          error: null,
        },
        print: { ...state.print, error: null, retryable: false, retryAfterMs: null },
      }

    case 'upload/remove':
      return {
        ...state,
        uploads: {
          ...state.uploads,
          items: state.uploads.items.filter((item) => item.id !== action.id),
          preview: state.uploads.preview?.itemId === action.id ? null : state.uploads.preview,
        },
      }

    case 'upload/start':
      return updateUpload(state, action.id, (item) => ({
        ...item,
        phase: 'uploading',
        progress: 0,
        error: null,
        result: null,
      }))

    case 'upload/progress':
      return updateUpload(state, action.id, (item) => ({
        ...item,
        phase: action.percent >= 100 ? 'converting' : 'uploading',
        progress: action.percent,
      }))

    case 'upload/success':
      return updateUpload(state, action.id, (item) => ({
        ...item,
        phase: 'ready',
        progress: 100,
        result: action.result,
        error: null,
      }))

    case 'upload/error':
      return updateUpload(state, action.id, (item) => ({
        ...item,
        phase: 'error',
        error: action.message,
      }))

    case 'upload/requeue':
      return updateUpload(state, action.id, (item) => ({
        ...item,
        phase: 'selected',
        progress: 0,
        error: null,
      }))

    case 'upload/error-clear':
      return { ...state, uploads: { ...state.uploads, error: null } }

    case 'upload/error-set':
      return { ...state, uploads: { ...state.uploads, error: action.message } }

    case 'upload/reset':
      return { ...state, uploads: emptyUploads() }

    case 'upload/preview-loading':
      return {
        ...state,
        uploads: {
          ...state.uploads,
          preview: {
            itemId: action.itemId,
            fileId: action.fileId,
            status: 'loading',
            url: null,
            error: null,
          },
        },
      }

    case 'upload/preview-ready':
      return {
        ...state,
        uploads: {
          ...state.uploads,
          preview: {
            itemId: action.itemId,
            fileId: action.fileId,
            status: 'ready',
            url: action.url,
            error: null,
          },
        },
      }

    case 'upload/preview-error':
      return {
        ...state,
        uploads: {
          ...state.uploads,
          preview: {
            itemId: action.itemId,
            fileId: action.fileId,
            status: 'error',
            url: null,
            error: action.message,
          },
        },
      }

    case 'upload/preview-close':
      return { ...state, uploads: { ...state.uploads, preview: null } }

    case 'printers/loading':
      return { ...state, printers: { ...state.printers, status: 'loading' } }

    case 'printers/loaded': {
      const { printers } = action
      const currentStillPresent = printers.some((printer) => printer.id === state.selectedPrinterId)
      const selectedPrinterId = currentStillPresent
        ? state.selectedPrinterId
        : (printers[0]?.id ?? '')
      const selected = printers.find((printer) => printer.id === selectedPrinterId) ?? null
      return {
        ...state,
        printers: {
          items: printers,
          status: 'ready',
          refreshing: false,
          error: null,
        },
        selectedPrinterId,
        options: currentStillPresent ? state.options : selected ? deriveDefaults(selected) : {},
      }
    }

    case 'printers/refreshing':
      return { ...state, printers: { ...state.printers, refreshing: action.value } }

    case 'printers/error':
      return {
        ...state,
        printers: { ...state.printers, status: 'error', refreshing: false, error: action.message },
      }

    case 'printer/select': {
      const printer = state.printers.items.find((candidate) => candidate.id === action.id)
      return {
        ...state,
        selectedPrinterId: action.id,
        options: printer ? deriveDefaults(printer) : {},
        print: { ...state.print, error: null, retryable: false, retryAfterMs: null },
      }
    }

    case 'options/set':
      return {
        ...state,
        options: { ...state.options, [action.key]: action.value },
        print: { ...state.print, error: null, retryable: false, retryAfterMs: null },
      }

    case 'options/reset': {
      const printer = state.printers.items.find(
        (candidate) => candidate.id === state.selectedPrinterId,
      )
      return { ...state, options: printer ? deriveDefaults(printer) : {} }
    }

    case 'print/confirm':
      return {
        ...state,
        print: {
          ...state.print,
          confirmation: action.pending,
          error: null,
          retryable: false,
          retryAfterMs: null,
        },
      }

    case 'print/cancel-confirm':
      return { ...state, print: { ...state.print, confirmation: null } }

    case 'print/begin':
      return {
        ...state,
        print: {
          ...state.print,
          submitting: true,
          error: null,
          retryable: false,
          retryAfterMs: null,
          attempt: action.attempt,
        },
      }

    case 'print/abort':
      // 提交被取消（例如退出登录或用户中止）：必须清掉 submitting，
      // 否则确认对话框会永远停在 busy（全部按钮禁用、Esc 也失效）。
      return {
        ...state,
        print: {
          ...state.print,
          submitting: false,
          confirmation: null,
          error: null,
          retryable: false,
          retryAfterMs: null,
        },
      }

    case 'print/reset-attempt':
      return {
        ...state,
        print: { ...state.print, attempt: null, error: null, retryable: false, retryAfterMs: null },
      }

    case 'print/settled':
      return {
        ...state,
        print: {
          ...state.print,
          submitting: false,
          error: null,
          retryable: false,
          retryAfterMs: null,
          confirmation: null,
          attempt: state.print.attempt ? { ...state.print.attempt, settled: true } : null,
        },
      }

    case 'print/error':
      return {
        ...state,
        print: {
          ...state.print,
          submitting: false,
          error: action.message,
          retryable: action.retryable,
          retryAfterMs: action.retryAfterMs,
        },
      }

    case 'jobs/upsert':
      return {
        ...state,
        jobs: {
          ...state.jobs,
          views: mergeJobs(state.jobs.views, action.jobs),
          lastError: null,
          lastUpdatedMs: Date.now(),
        },
      }

    case 'jobs/clear-finished':
      return {
        ...state,
        jobs: {
          ...state.jobs,
          views: state.jobs.views.filter((job) => isActiveJobStatus(job.status)),
        },
      }

    case 'jobs/polling':
      return { ...state, jobs: { ...state.jobs, polling: action.value } }

    case 'jobs/error':
      return { ...state, jobs: { ...state.jobs, lastError: action.message } }
  }
}

/* -------------------------------------------------------------------------- */
/* Context                                                                     */
/* -------------------------------------------------------------------------- */

export interface AppContextValue {
  state: AppState
  dispatch: (action: Action) => void
}

const AppStateContext = createContext<AppContextValue | null>(null)

export function AppStateProvider({ children }: { children: ComponentChildren }) {
  const [state, dispatch] = useReducer(appReducer, undefined, () => createInitialState())
  return createElement(AppStateContext.Provider, { value: { state, dispatch } }, children)
}

export function useAppState(): AppState {
  const context = useContext(AppStateContext)
  if (context === null) {
    throw new Error('useAppState 必须在 AppStateProvider 内使用')
  }
  return context.state
}

export function useAppDispatch(): (action: Action) => void {
  const context = useContext(AppStateContext)
  if (context === null) {
    throw new Error('useAppDispatch 必须在 AppStateProvider 内使用')
  }
  return context.dispatch
}
