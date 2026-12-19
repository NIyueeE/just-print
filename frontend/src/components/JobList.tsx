import { useEffect, useRef, useState } from 'preact/hooks'
import {
  ApiError,
  cancelJob,
  currentSessionEpoch,
  errorMessage,
  getJob,
  isAbortError,
  isSessionEpochCurrent,
  isUnauthorized,
  listJobs,
  retryAfterHint,
  type JobStatus,
  type JobView,
} from '../api'
import { formatAbsoluteTime, formatRelativeTime } from '../format'
import { useAuthGuard } from '../hooks/useAuthGuard'
import { usePolling } from '../hooks/usePolling'
import {
  AlertIcon,
  BanIcon,
  CheckIcon,
  ClockIcon,
  InfoIcon,
  PrinterIcon,
  RedoIcon,
  SpinnerIcon,
  TrashIcon,
} from '../icons'
import { summarizeOptions } from '../options'
import {
  createNotice,
  deriveJobCounts,
  isActiveJobStatus,
  MAX_JOB_VIEWS,
  useAppDispatch,
  useAppStateSelector,
  type JobCounts,
  type PendingPrint,
} from '../state'
import { Tooltip } from './Tooltip'
import { ConfirmDialog } from './ConfirmDialog'
import './JobList.css'

type DisplayStatus = JobStatus | 'unknown'

const STATUS_LABEL: Record<DisplayStatus, string> = {
  queued: '排队',
  printing: '打印中',
  completed: '完成',
  failed: '失败',
  canceled: '取消',
  unknown: '清理',
}

const STATUS_TIPS: Record<DisplayStatus, string> = {
  queued: '排队中：等待打印机就绪',
  printing: '打印中：正在输出到打印机',
  completed: '已完成：打印成功',
  failed: '失败：打印出错，可重新打印',
  canceled: '已取消：任务被用户取消',
  unknown: '已清理：CUPS 已清除该任务记录',
}

type JobCountKey = keyof JobCounts

const COUNT_TIPS: Record<JobCountKey, string> = {
  total: '列表中的任务总数（含已结束）',
  active: '进行中：排队中 + 打印中',
  completed: '已完成：打印成功',
  failed: '失败：打印出错',
  canceled: '已取消',
  unknown: '已清理：CUPS 已清除记录',
}

function displayStatus(job: JobView): DisplayStatus {
  return job.status ?? 'unknown'
}

/**
 * 版面展示用的短任务 id。
 *
 * 应用层任务 id 形如 `<printer>-<CUPS 任务号>`，前 8 位只是打印机名——同一台
 * 打印机的所有任务都显示成同一个前缀，排查时毫无区分度。真正能区分任务的是
 * 末尾的任务号；纯数字 id（登记表唯一匹配时接受）原样返回，其余形式退回前 8 位。
 */
export function shortJobId(id: string): string {
  return /-(\d+)$/.exec(id)?.[1] ?? id.slice(0, 8)
}

/** 终态补查的有界并发：避免大量任务串行等待多个 HTTP 超时。 */
export const TERMINAL_LOOKUP_CONCURRENCY = 4

/**
 * 批量补查已从 active 列表消失的本地任务。
 *
 * 404 表示 CUPS 已清理；其它错误必须抛给轮询层，否则本地任务会永远停在
 * queued/printing，而 hasActive 又让轮询继续空转。成功结果按批次返回，
 * 调用方逐批写回状态。
 */
export async function refreshPendingJobs(
  pending: readonly JobView[],
  signal: AbortSignal,
  lookup: (jobId: string, signal: AbortSignal) => Promise<JobView> = getJob,
): Promise<JobView[]> {
  const refreshed: JobView[] = []
  for (let offset = 0; offset < pending.length; offset += TERMINAL_LOOKUP_CONCURRENCY) {
    if (signal.aborted) {
      break
    }
    const batch = pending.slice(offset, offset + TERMINAL_LOOKUP_CONCURRENCY)
    const results = await Promise.all(
      batch.map(async (job) => {
        try {
          return await lookup(job.id, signal)
        } catch (error) {
          if (isAbortError(error)) {
            throw error
          }
          if (isUnauthorized(error)) {
            throw error
          }
          if (error instanceof ApiError && error.status === 404) {
            // CUPS 已清理该任务：保留文件/选项元数据，只把状态标为未知。
            return { ...job, status: null }
          }
          throw error
        }
      }),
    )
    refreshed.push(...results)
  }
  return refreshed
}

function JobStatusIcon({ status }: { status: DisplayStatus }) {
  if (status === 'queued') return <ClockIcon size={16} />
  if (status === 'printing') return <SpinnerIcon size={16} />
  if (status === 'completed') return <CheckIcon size={16} />
  return <AlertIcon size={16} />
}

export function JobList() {
  const dispatch = useAppDispatch()
  const authGuard = useAuthGuard()
  const jobs = useAppStateSelector((state) => state.jobs)
  const printerItems = useAppStateSelector((state) => state.printers.items)
  const tokenValue = useAppStateSelector((state) => state.token)

  const viewsRef = useRef(jobs.views)
  viewsRef.current = jobs.views
  const hydratedRef = useRef(false)
  const [cancelTarget, setCancelTarget] = useState<JobView | null>(null)
  const [cancelBusy, setCancelBusy] = useState(false)
  const [cancelError, setCancelError] = useState<string | null>(null)
  const [clearConfirmOpen, setClearConfirmOpen] = useState(false)

  // 首次挂载（含刷新页面后）拉取一次任务列表，恢复本地视图与计数。
  useEffect(() => {
    if (hydratedRef.current || tokenValue === '') {
      return
    }
    hydratedRef.current = true
    const controller = new AbortController()
    const epoch = currentSessionEpoch()
    listJobs({ limit: MAX_JOB_VIEWS, signal: controller.signal }).then(
      (loaded) => {
        if (isSessionEpochCurrent(epoch) && !controller.signal.aborted) {
          dispatch({ type: 'jobs/upsert', jobs: loaded })
        }
      },
      (error: unknown) => {
        if (isAbortError(error) || controller.signal.aborted || !isSessionEpochCurrent(epoch)) {
          return
        }
        if (authGuard(error)) {
          return
        }
        // 静默失败会让用户以为「没有任务」：把错误显示在任务卡片里。
        dispatch({
          type: 'jobs/error',
          message: `任务列表加载失败：${errorMessage(error)}${retryAfterHint(error)}`,
        })
      },
    )
    return () => {
      controller.abort()
    }
  }, [tokenValue, dispatch, authGuard])

  const hasActive = jobs.views.some((job) => isActiveJobStatus(job.status))
  const counts = deriveJobCounts(jobs.views)
  const terminalCount = counts.completed + counts.failed + counts.canceled + counts.unknown

  // 3 秒轮询进行中的任务；请求不重叠（usePolling 内部守卫）、可中断、失败退避。
  // token 为空（已退出登录）时一并停轮：否则登出后仍会带着空令牌继续请求，
  // 每次轮询都撞一次 401。
  usePolling(
    async (signal) => {
      const epoch = currentSessionEpoch()
      dispatch({ type: 'jobs/polling', value: true })
      try {
        const activeJobs = await listJobs({ active: true, limit: MAX_JOB_VIEWS, signal })
        if (!isSessionEpochCurrent(epoch) || signal.aborted) {
          return
        }
        dispatch({ type: 'jobs/upsert', jobs: activeJobs })

        // 本地认为还在进行、但已不在 active 列表里的任务：有界并发查询终态。
        // 非 404 错误会交给外层，由 usePolling 退避重试，绝不能静默吞掉。
        const activeIds = new Set(activeJobs.map((job) => job.id))
        const pending = viewsRef.current.filter(
          (job) => isActiveJobStatus(job.status) && !activeIds.has(job.id),
        )
        const refreshed = await refreshPendingJobs(pending, signal)
        if (isSessionEpochCurrent(epoch) && refreshed.length > 0) {
          dispatch({ type: 'jobs/upsert', jobs: refreshed })
        }
      } catch (error) {
        if (isAbortError(error) || signal.aborted || !isSessionEpochCurrent(epoch)) {
          return
        }
        if (authGuard(error)) {
          return
        }
        dispatch({
          type: 'jobs/error',
          message: `任务状态刷新失败：${errorMessage(error)}${retryAfterHint(error)}`,
        })
        throw error
      } finally {
        if (isSessionEpochCurrent(epoch)) {
          dispatch({ type: 'jobs/polling', value: false })
        }
      }
    },
    {
      intervalMs: 3000,
      enabled: hasActive && tokenValue !== '',
      backoffBaseMs: 2000,
      backoffMaxMs: 30_000,
    },
  )

  if (jobs.views.length === 0 && jobs.lastError === null) {
    return null
  }

  async function handleCancel(job: JobView): Promise<void> {
    const epoch = currentSessionEpoch()
    setCancelBusy(true)
    setCancelError(null)
    try {
      await cancelJob(job.id)
      if (!isSessionEpochCurrent(epoch)) {
        return
      }
      // 本地立即反映取消，避免刷新前仍显示“打印中”并继续轮询该任务。
      dispatch({ type: 'jobs/upsert', jobs: [{ ...job, status: 'canceled' }] })
      dispatch({
        type: 'notice/add',
        notice: createNotice('success', `已请求取消任务 ${job.id}，状态稍后刷新。`),
      })
      setCancelTarget(null)
    } catch (error) {
      if (!isSessionEpochCurrent(epoch) || authGuard(error)) {
        return
      }
      const message = `取消任务失败：${errorMessage(error)}`
      setCancelError(message)
      dispatch({
        type: 'notice/add',
        notice: createNotice('error', message),
      })
    } finally {
      if (isSessionEpochCurrent(epoch)) {
        setCancelBusy(false)
      }
    }
  }

  function handleReprint(job: JobView): void {
    if (job.file_id === null) {
      return
    }
    const printer = printerItems.find((candidate) => candidate.id === job.printer_id) ?? null
    const summary =
      printer !== null
        ? summarizeOptions(printer, job.options).map((row) => ({
            key: row.key,
            label: row.label,
            value: row.value,
          }))
        : Object.entries(job.options).map(([key, value]) => ({ key, label: key, value }))
    const pending: PendingPrint = {
      items: [
        {
          payload: {
            file_id: job.file_id,
            printer_id: job.printer_id,
            options: job.options,
          },
          fileName: job.file_name ?? job.name ?? '文档',
        },
      ],
      printerName: printer?.name ?? job.printer_id,
      summary,
    }
    // 重新打印是新的逻辑尝试：先清空旧幂等键，再走确认对话框。
    dispatch({ type: 'print/reset-attempt' })
    dispatch({ type: 'print/confirm', pending })
  }

  return (
    <section class="card jobs" aria-labelledby="jobs-title">
      <div class="card__header">
        <span class="card__icon card__icon--jobs" aria-hidden="true">
          <ClockIcon size={18} />
        </span>
        <h2 id="jobs-title">任务状态</h2>
        {terminalCount > 0 ? (
          <button
            type="button"
            class="ghost ghost--sm ghost--icon tip jobs__clear"
            data-tip={`从列表移除已结束的任务（${terminalCount} 个）`}
            aria-label={`从列表移除已结束的任务（${terminalCount} 个）`}
            onClick={() => {
              setClearConfirmOpen(true)
            }}
          >
            <TrashIcon size={14} />
          </button>
        ) : null}
      </div>

      {/* 每个统计项独立成块（Tooltip 包裹的 chip）：窄屏换行发生在统计项之间，
           而不是把「已取消 / 0」这样被拆开； Chip 的专业含义收在 Tooltip 里。 */}
      <p class="jobs__counts" aria-live="polite">
        {(
          [
            ['total', '共', counts.total],
            ['active', '进行', counts.active],
            ['completed', '完成', counts.completed],
            ['failed', '失败', counts.failed],
            ['canceled', '取消', counts.canceled],
          ] as const
        ).map(([key, label, value]) => (
          <Tooltip key={key} tip={COUNT_TIPS[key]} className="tip--start">
            <span class="jobs__count">
              {label} <span class="jobs__count-value">{value}</span>
            </span>
          </Tooltip>
        ))}
        {counts.unknown > 0 ? (
          <Tooltip tip={COUNT_TIPS.unknown} className="tip--start">
            <span class="jobs__count">
              清理 <span class="jobs__count-value">{counts.unknown}</span>
            </span>
          </Tooltip>
        ) : null}
        {jobs.polling ? (
          <span class="jobs__count jobs__count--polling" title="正在刷新任务状态">
            <SpinnerIcon size={12} />
          </span>
        ) : null}
      </p>

      {jobs.lastError !== null ? (
        <div class="inline-error" role="alert">
          <AlertIcon size={16} />
          <span>{jobs.lastError}</span>
        </div>
      ) : null}

      <ul class="jobs__list" aria-busy={jobs.polling}>
        {jobs.views.map((job) => {
          const status = displayStatus(job)
          const printerName =
            printerItems.find((printer) => printer.id === job.printer_id)?.name ?? job.printer_id
          const name = job.file_name ?? job.name ?? job.id
          const active = isActiveJobStatus(job.status)
          return (
            <li key={job.id} class={`job job--${status}`}>
              <span class={`job__icon job__icon--${status}`} aria-hidden="true">
                <JobStatusIcon status={status} />
              </span>
              <div class="job__main">
                <div class="job__topline">
                  <span class="job__name" title={name}>
                    {name}
                  </span>
                  <Tooltip tip={STATUS_TIPS[status]}>
                    <span class={`badge badge--${status}`}>{STATUS_LABEL[status]}</span>
                  </Tooltip>
                </div>
                <div class="job__subline">
                  <span class="job__printer" title={printerName}>
                    <PrinterIcon size={12} />
                    <span class="job__printer-name">{printerName}</span>
                  </span>
                </div>
                <div class="job__meta">
                  {/* 版面只显示任务号，完整 id 悬停可见，也是取消/排查时的依据。 */}
                  <span class="job__id mono" title={`任务 ${job.id}`}>
                    #{shortJobId(job.id)}
                  </span>
                  <span class="job__meta-sep" aria-hidden="true">
                    ·
                  </span>
                  <span class="job__time" title={formatAbsoluteTime(job.created_at_ms)}>
                    {formatRelativeTime(job.created_at_ms)}
                  </span>
                </div>
                {status === 'printing' ? <span class="job__progress" aria-hidden="true" /> : null}
                {status === 'failed' && job.error !== null ? (
                  <span class="job__error">
                    <AlertIcon size={13} />
                    {job.error}
                  </span>
                ) : null}
                {job.file_id === null && !active ? (
                  <Tooltip tip="服务重启后任务元数据（含文件引用）已丢失，无法重新打印">
                    <span class="job__note">
                      <InfoIcon size={12} />
                      元数据已丢失
                    </span>
                  </Tooltip>
                ) : null}
                {active ||
                (job.file_id !== null && (status === 'failed' || status === 'canceled')) ? (
                  <div class="job__actions">
                    {active ? (
                      <button
                        type="button"
                        class="ghost ghost--sm ghost--icon tip"
                        data-tip="取消任务"
                        aria-label={`取消任务 ${job.id}`}
                        onClick={() => {
                          setCancelError(null)
                          setCancelTarget(job)
                        }}
                      >
                        <BanIcon size={14} />
                      </button>
                    ) : null}
                    {job.file_id !== null && (status === 'failed' || status === 'canceled') ? (
                      <button
                        type="button"
                        class="ghost ghost--sm ghost--icon tip"
                        data-tip="用相同文件与选项重新打印"
                        aria-label="重新打印"
                        onClick={() => {
                          handleReprint(job)
                        }}
                      >
                        <RedoIcon size={14} />
                      </button>
                    ) : null}
                  </div>
                ) : null}
              </div>
            </li>
          )
        })}
      </ul>

      <ConfirmDialog
        open={cancelTarget !== null}
        title="取消打印任务"
        description="取消后 CUPS 会尽力停止该任务；已经输出的页面无法撤回。"
        confirmLabel="确认取消"
        busyLabel="正在取消…"
        busy={cancelBusy}
        error={cancelError}
        onConfirm={() => {
          if (cancelTarget !== null) {
            void handleCancel(cancelTarget)
          }
        }}
        onCancel={() => {
          if (!cancelBusy) {
            setCancelTarget(null)
            setCancelError(null)
          }
        }}
      >
        {cancelTarget !== null ? (
          <dl class="confirm-summary">
            <div class="confirm-summary__row">
              <dt>文件</dt>
              <dd>{cancelTarget.file_name ?? cancelTarget.name ?? cancelTarget.id}</dd>
            </div>
            <div class="confirm-summary__row">
              <dt>打印机</dt>
              <dd>
                {printerItems.find((printer) => printer.id === cancelTarget.printer_id)?.name ??
                  cancelTarget.printer_id}
              </dd>
            </div>
            <div class="confirm-summary__row">
              <dt>任务</dt>
              <dd>#{shortJobId(cancelTarget.id)}</dd>
            </div>
          </dl>
        ) : null}
      </ConfirmDialog>

      <ConfirmDialog
        open={clearConfirmOpen}
        title="清除已结束任务"
        description={`从当前列表移除 ${terminalCount} 个已结束任务；CUPS 中的记录不受影响，刷新页面可重新载入。`}
        confirmLabel="清除"
        onConfirm={() => {
          dispatch({ type: 'jobs/clear-finished' })
          setClearConfirmOpen(false)
        }}
        onCancel={() => {
          setClearConfirmOpen(false)
        }}
      />
    </section>
  )
}
