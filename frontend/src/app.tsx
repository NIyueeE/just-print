import { useEffect } from 'preact/hooks'
import {
  clearStoredToken,
  currentSessionEpoch,
  errorMessage,
  getFormats,
  isAbortError,
  isSessionEpochCurrent,
} from './api'
import { ConfirmDialog } from './components/ConfirmDialog'
import { FlowSteps } from './components/FlowSteps'
import { JobList } from './components/JobList'
import { Notices } from './components/Notices'
import { PrinterPanel } from './components/PrinterPanel'
import { ThemeToggle } from './components/ThemeToggle'
import { TokenGate } from './components/TokenGate'
import { Uploader } from './components/Uploader'
import { formatDurationMs } from './format'
import { GitHubIcon, LogoMark, LogoutIcon } from './icons'
import { useAuthGuard } from './hooks/useAuthGuard'
import { optionDoc } from './options'
import { usePrintSubmission } from './print'
import { deriveSteps, useAppDispatch, useAppStateSelector, type StepState } from './state'
import { Tooltip } from './components/Tooltip'
import './app.css'

function sameSteps(
  previous: [StepState, StepState, StepState],
  next: [StepState, StepState, StepState],
): boolean {
  return previous[0] === next[0] && previous[1] === next[1] && previous[2] === next[2]
}

/** 步骤条单独订阅派生状态：任务/上传轮询不必重渲染整棵应用树。 */
function FlowProgress() {
  const stepStates = useAppStateSelector(deriveSteps, sameSteps)
  return (
    <FlowSteps
      steps={[
        { label: '上传文档', state: stepStates[0] },
        { label: '打印设置', state: stepStates[1] },
        { label: '任务状态', state: stepStates[2] },
      ]}
    />
  )
}

export function App() {
  const dispatch = useAppDispatch()
  const authGuard = useAuthGuard()
  const { submit } = usePrintSubmission()
  const tokenValue = useAppStateSelector((state) => state.token)
  const authMessage = useAppStateSelector((state) => state.authMessage)
  const formats = useAppStateSelector((state) => state.formats)
  const print = useAppStateSelector((state) => state.print)
  const hasUnsavedWork = useAppStateSelector(
    (state) =>
      state.print.submitting ||
      state.uploads.items.some(
        (item) =>
          item.phase === 'queued' ||
          item.phase === 'uploading' ||
          item.phase === 'converting' ||
          (item.file !== null && item.result === null),
      ),
  )

  // 支持格式与大小上限完全来自 /api/formats（不再硬编码扩展名列表）。
  useEffect(() => {
    if (tokenValue === '' || formats !== null) {
      return
    }
    const controller = new AbortController()
    const epoch = currentSessionEpoch()
    getFormats(controller.signal).then(
      (loaded) => {
        if (isSessionEpochCurrent(epoch)) {
          dispatch({ type: 'formats/loaded', formats: loaded })
        }
      },
      (error: unknown) => {
        if (isAbortError(error) || controller.signal.aborted || !isSessionEpochCurrent(epoch)) {
          return
        }
        if (authGuard(error)) {
          return
        }
        dispatch({ type: 'formats/error', message: errorMessage(error) })
      },
    )
    return () => {
      controller.abort()
    }
  }, [tokenValue, formats, dispatch, authGuard])

  useEffect(() => {
    if (!hasUnsavedWork) {
      return
    }
    const warnBeforeLeave = (event: BeforeUnloadEvent): void => {
      event.preventDefault()
    }
    window.addEventListener('beforeunload', warnBeforeLeave)
    return () => {
      window.removeEventListener('beforeunload', warnBeforeLeave)
    }
  }, [hasUnsavedWork])

  if (tokenValue === '') {
    return (
      <TokenGate
        message={authMessage}
        onValid={(value) => {
          dispatch({ type: 'auth/validated', token: value })
        }}
      />
    )
  }

  const confirmation = print.confirmation
  // 服务端要求等待时把等待时长写进错误文案，否则用户会立刻重试、再撞一次同样的错误。
  const printError =
    print.error === null
      ? null
      : print.retryAfterMs !== null && print.retryAfterMs > 0
        ? `${print.error}（服务端建议约 ${formatDurationMs(print.retryAfterMs)}后重试）`
        : print.error

  function handleLogout(): void {
    clearStoredToken()
    dispatch({ type: 'auth/logout' })
  }

  return (
    <div class="app-shell">
      <a class="skip-link" href="#main-content">
        跳到主要内容
      </a>
      <header class="app-header">
        <div class="brand">
          <span class="brand__logo" aria-hidden="true">
            <LogoMark size={42} />
          </span>
          <div class="brand__text">
            <h1>Just Print</h1>
            <span class="tagline">CUPS 驱动 · 文档打印服务</span>
          </div>
        </div>
        <div class="header-actions">
          <ThemeToggle />
          <a
            class="ghost ghost--icon github-link"
            href="https://github.com/NIyueeE/just-print"
            target="_blank"
            rel="noreferrer"
            aria-label="Just Print GitHub 仓库"
            title="Just Print GitHub 仓库"
          >
            <GitHubIcon size={18} />
          </a>
          <button
            type="button"
            class="ghost ghost--icon tip"
            data-tip="退出登录"
            aria-label="退出登录"
            onClick={handleLogout}
          >
            <LogoutIcon size={16} />
          </button>
        </div>
      </header>

      <FlowProgress />

      <main class="app-main" id="main-content" tabIndex={-1}>
        <Uploader />
        <PrinterPanel />
        <JobList />
      </main>

      <ConfirmDialog
        open={confirmation !== null}
        title="确认打印"
        description="打印是物理操作，提交后无法撤回。"
        confirmLabel={print.error !== null ? '重试提交' : '确认打印'}
        busyLabel="提交中…"
        busy={print.submitting}
        error={printError}
        onConfirm={() => {
          if (confirmation !== null) {
            void submit(confirmation)
          }
        }}
        onCancel={() => {
          dispatch({ type: 'print/cancel-confirm' })
        }}
      >
        {confirmation !== null ? (
          <dl class="confirm-summary">
            {confirmation.items.length === 1 ? (
              <div class="confirm-summary__row">
                <dt>文件</dt>
                <dd>{confirmation.items[0]?.fileName}</dd>
              </div>
            ) : (
              <div class="confirm-summary__row">
                <dt>文件（{confirmation.items.length} 个）</dt>
                <dd>
                  <ul class="confirm-files">
                    {confirmation.items.map((item) => (
                      <li key={item.payload.file_id}>{item.fileName}</li>
                    ))}
                  </ul>
                </dd>
              </div>
            )}
            <div class="confirm-summary__row">
              <dt>打印机</dt>
              <dd>{confirmation.printerName}</dd>
            </div>
            {confirmation.summary.map((row) => (
              <div class="confirm-summary__row" key={row.label}>
                <dt>
                  {row.key !== null ? (
                    <Tooltip tip={optionDoc(row.key)}>{row.label}</Tooltip>
                  ) : (
                    row.label
                  )}
                </dt>
                <dd>{row.value}</dd>
              </div>
            ))}
          </dl>
        ) : null}
      </ConfirmDialog>

      <Notices />
    </div>
  )
}
