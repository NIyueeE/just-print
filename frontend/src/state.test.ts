import { createElement } from 'preact'
import type { ComponentChildren } from 'preact'
import { act, renderHook } from '@testing-library/preact'
import { describe, expect, it } from 'vitest'
import { TOKEN_STORAGE_KEY, type JobView, type Printer } from './api'
import { printFingerprint, resolveAttempt } from './idempotency'
import {
  AppStateProvider,
  appReducer,
  createInitialState,
  createNotice,
  deriveJobCounts,
  deriveSteps,
  isActiveJobStatus,
  MAX_ACTIVE_JOB_VIEWS,
  MAX_JOB_AGE_MS,
  MAX_JOB_VIEWS,
  pruneJobs,
  useAppDispatch,
  useAppStateSelector,
  type AppState,
} from './state'

function job(overrides: Partial<JobView>): JobView {
  return {
    id: 'job-1',
    printer_id: 'CUPS-PDF',
    name: null,
    file_id: 'file-1',
    file_name: 'report.pdf',
    status: 'queued',
    error: null,
    created_at_ms: Date.now(),
    options: {},
    ...overrides,
  }
}

function printer(id: string, name: string): Printer {
  return {
    id,
    name,
    state: 'idle',
    accepting_jobs: true,
    make_and_model: null,
    location: null,
    options_error: null,
    options: {
      media: {
        kind: 'keyword',
        default: 'na_letter_8.5x11in',
        values: ['na_letter_8.5x11in', 'iso_a4_210x297mm'],
      },
    },
  }
}

function reduce(...actions: Parameters<typeof appReducer>[1][]): AppState {
  return actions.reduce((state, action) => appReducer(state, action), createInitialState('token'))
}

function pending(payload: {
  file_id: string
  printer_id: string
  options: Record<string, string>
}) {
  return { items: [{ payload, fileName: 'a.pdf' }], printerName: 'CUPS-PDF', summary: [] }
}

function uploadItem(id: string, name = 'a.pdf') {
  return {
    id,
    identity: `${name}\u0000${id}`,
    file: new File(['x'], name, { type: 'application/pdf' }),
    name,
    size: 1,
    phase: 'selected' as const,
    progress: 0,
    result: null,
    error: null,
  }
}

describe('认证与通知', () => {
  it('returns to the gate with an explanatory message on 401', () => {
    const state = reduce({ type: 'auth/invalid', message: '登录状态已失效' })
    expect(state.token).toBe('')
    expect(state.authMessage).toBe('登录状态已失效')
    expect(state.uploads.items).toEqual([])
    expect(state.jobs.views).toEqual([])
  })

  it('stacks notices and dismisses them individually', () => {
    const first = createNotice('error', '提交失败')
    const second = createNotice('success', '已提交')
    const state = reduce(
      { type: 'notice/add', notice: first },
      { type: 'notice/add', notice: second },
      { type: 'notice/dismiss', id: first.id },
    )
    expect(state.notices.map((notice) => notice.id)).toEqual([second.id])
  })

  it('deduplicates identical notices from repeated polling failures', () => {
    const state = reduce(
      { type: 'notice/add', notice: createNotice('error', '提交失败') },
      { type: 'notice/add', notice: createNotice('error', '提交失败') },
    )
    expect(state.notices).toHaveLength(1)
  })
})

describe('上传状态机', () => {
  it('tracks each file through selected → uploading → converting → ready', () => {
    const file = new File(['x'], 'a.pdf', { type: 'application/pdf' })
    let state = reduce({
      type: 'upload/add',
      items: [{ ...uploadItem('u1'), file }],
    })
    expect(state.uploads.items[0]?.phase).toBe('selected')

    state = appReducer(state, { type: 'upload/start', id: 'u1' })
    expect(state.uploads.items[0]?.phase).toBe('uploading')

    state = appReducer(state, { type: 'upload/progress', id: 'u1', percent: 40 })
    expect(state.uploads.items[0]?.phase).toBe('uploading')

    state = appReducer(state, { type: 'upload/progress', id: 'u1', percent: 100 })
    expect(state.uploads.items[0]?.phase).toBe('converting')

    state = appReducer(state, {
      type: 'upload/success',
      id: 'u1',
      result: { id: 'file-1', name: 'a.pdf', size: 1 },
    })
    expect(state.uploads.items[0]?.phase).toBe('ready')
    expect(state.uploads.items[0]?.result?.id).toBe('file-1')

    state = appReducer(state, {
      type: 'upload/preview-loading',
      itemId: 'u1',
      fileId: 'file-1',
    })
    expect(state.uploads.preview?.status).toBe('loading')

    state = appReducer(state, {
      type: 'upload/preview-ready',
      itemId: 'u1',
      fileId: 'file-1',
      url: 'blob:preview',
    })
    expect(state.uploads.preview?.status).toBe('ready')
    expect(state.uploads.preview?.url).toBe('blob:preview')
  })

  it('keeps converted files when another file fails or a preview fails', () => {
    let state = reduce(
      { type: 'upload/add', items: [uploadItem('u1'), uploadItem('u2', 'b.pdf')] },
      {
        type: 'upload/success',
        id: 'u1',
        result: { id: 'file-1', name: 'a.pdf', size: 1 },
      },
      {
        type: 'upload/preview-error',
        itemId: 'u1',
        fileId: 'file-1',
        message: '预览已过期',
      },
      { type: 'upload/error', id: 'u2', message: '上传超时，请重试。' },
    )
    expect(state.uploads.preview?.status).toBe('error')
    expect(state.uploads.items[0]?.result).not.toBeNull()
    expect(state.uploads.items[1]?.phase).toBe('error')
    // 重试该文件不会清掉另一个已经转换好的文件。
    state = appReducer(state, { type: 'upload/requeue', id: 'u2' })
    expect(state.uploads.items[1]?.phase).toBe('selected')
    expect(state.uploads.items[0]?.result).not.toBeNull()
  })

  it('removing a file drops its preview but leaves the other files intact', () => {
    let state = reduce(
      {
        type: 'upload/add',
        items: [uploadItem('u1'), uploadItem('u2', 'b.pdf')],
      },
      { type: 'upload/success', id: 'u2', result: { id: 'file-2', name: 'b.pdf', size: 1 } },
      { type: 'upload/preview-loading', itemId: 'u2', fileId: 'file-2' },
      { type: 'upload/remove', id: 'u2' },
    )
    expect(state.uploads.items).toHaveLength(1)
    expect(state.uploads.items[0]?.id).toBe('u1')
    expect(state.uploads.preview).toBeNull()
    state = appReducer(state, { type: 'upload/reset' })
    expect(state.uploads.items).toEqual([])
  })

  it('keeps converted files when another file is uploaded and reports bulk errors separately', () => {
    let state = reduce(
      { type: 'upload/add', items: [uploadItem('u1')] },
      { type: 'upload/success', id: 'u1', result: { id: 'file-1', name: 'a.pdf', size: 1 } },
      { type: 'upload/add', items: [uploadItem('u2', 'b.pdf')] },
      { type: 'upload/error-set', message: '一次最多处理 50 个文件' },
    )
    expect(state.uploads.items).toHaveLength(2)
    expect(state.uploads.items[0]?.result).not.toBeNull()
    expect(state.uploads.error).toBe('一次最多处理 50 个文件')
    state = appReducer(state, { type: 'upload/error-clear' })
    expect(state.uploads.error).toBeNull()
  })
})

describe('打印机与默认选项', () => {
  it('selects the first printer and derives A4 defaults', () => {
    const state = reduce({
      type: 'printers/loaded',
      printers: [printer('p1', '一号'), printer('p2', '二号')],
    })
    expect(state.selectedPrinterId).toBe('p1')
    expect(state.options['media']).toBe('iso_a4_210x297mm')
  })

  it('keeps the current selection across refreshes and resets options on switch', () => {
    let state = reduce(
      { type: 'printers/loaded', printers: [printer('p1', '一号'), printer('p2', '二号')] },
      { type: 'options/set', key: 'media', value: 'na_letter_8.5x11in' },
    )
    state = appReducer(state, { type: 'printers/loaded', printers: [printer('p1', '一号')] })
    expect(state.selectedPrinterId).toBe('p1')
    expect(state.options['media']).toBe('na_letter_8.5x11in')

    state = appReducer(state, { type: 'printer/select', id: 'p1' })
    expect(state.options['media']).toBe('iso_a4_210x297mm')
  })

  it('keeps the state identity when a printer poll returns the same data', () => {
    const state = reduce({
      type: 'printers/loaded',
      printers: [printer('p1', '一号')],
    })
    const unchanged = appReducer(state, {
      type: 'printers/loaded',
      printers: [printer('p1', '一号')],
    })
    expect(unchanged).toBe(state)

    const changed = appReducer(state, {
      type: 'printers/loaded',
      printers: [{ ...printer('p1', '一号'), state: 'printing' }],
    })
    expect(changed).not.toBe(state)
  })
})

describe('任务视图', () => {
  it('merges updates, counts statuses and clears finished jobs', () => {
    let state = reduce({
      type: 'jobs/upsert',
      jobs: [job({ id: 'a' }), job({ id: 'b', status: 'completed' })],
    })
    expect(state.jobs.views).toHaveLength(2)
    expect(deriveJobCounts(state.jobs.views)).toMatchObject({ total: 2, active: 1, completed: 1 })

    state = appReducer(state, {
      type: 'jobs/upsert',
      jobs: [job({ id: 'a', status: 'completed' })],
    })
    expect(deriveJobCounts(state.jobs.views).active).toBe(0)

    state = appReducer(state, { type: 'jobs/clear-finished' })
    expect(state.jobs.views).toEqual([])
  })

  it('prunes jobs older than the retention window', () => {
    const now = 10 * MAX_JOB_AGE_MS
    const stale = job({ id: 'stale', status: 'completed', created_at_ms: 1 })
    const fresh = job({ id: 'fresh', status: 'completed', created_at_ms: now - 1000 })
    const active = job({ id: 'active', status: 'printing', created_at_ms: 1 })
    const pruned = pruneJobs([stale, fresh, active], now)
    expect(pruned.map((view) => view.id).sort()).toEqual(['active', 'fresh'])
    expect(isActiveJobStatus(active.status)).toBe(true)
  })

  it('does not replace job state when an active poll returns no new information', () => {
    const state = reduce({
      type: 'jobs/upsert',
      jobs: [job({ id: 'job-1', created_at_ms: 1 })],
    })
    const unchanged = appReducer(state, {
      type: 'jobs/upsert',
      jobs: [job({ id: 'job-1', created_at_ms: 1 })],
    })
    expect(unchanged).toBe(state)

    const polling = appReducer(state, { type: 'jobs/polling', value: false })
    expect(polling).toBe(state)
  })

  // 回归：CUPS 队列卡住时任务一直停在 queued/printing，active 曾可以无限
  // 占满 MAX_JOB_VIEWS，把刚打完的任务挤出列表（`MAX_JOB_VIEWS - active.length`
  // 裁成 0），用户看不到刚完成的任务、卡住的任务却占着版面。
  it('keeps finished jobs visible when active jobs pile up', () => {
    const now = 10 * MAX_JOB_AGE_MS
    const stuck = Array.from({ length: MAX_JOB_VIEWS + 10 }, (_, index) =>
      job({ id: `stuck-${index}`, status: 'queued', created_at_ms: now - index }),
    )
    const finished = job({ id: 'done', status: 'completed', created_at_ms: now - 1 })
    const pruned = pruneJobs([...stuck, finished], now)
    expect(pruned.some((view) => view.id === 'done')).toBe(true)
    expect(pruned.length).toBeLessThanOrEqual(MAX_JOB_VIEWS)
    // 进行中被独立上限截断，剩下的位置留给已结束任务。
    expect(pruned.filter((view) => isActiveJobStatus(view.status)).length).toBe(
      MAX_ACTIVE_JOB_VIEWS,
    )
  })
})

describe('步骤与打印尝试', () => {
  it('derives the three flow steps', () => {
    expect(deriveSteps(createInitialState('t'))).toEqual(['active', 'todo', 'todo'])

    const uploaded = reduce(
      { type: 'upload/add', items: [uploadItem('u1')] },
      { type: 'upload/success', id: 'u1', result: { id: 'f', name: 'a.pdf', size: 1 } },
    )
    expect(deriveSteps(uploaded)).toEqual(['done', 'active', 'todo'])

    const printing = appReducer(uploaded, {
      type: 'jobs/upsert',
      jobs: [job({ status: 'printing' })],
    })
    expect(deriveSteps(printing)).toEqual(['done', 'done', 'active'])

    const done = appReducer(uploaded, { type: 'jobs/upsert', jobs: [job({ status: 'completed' })] })
    expect(deriveSteps(done)).toEqual(['done', 'done', 'done'])
  })

  it('settles the idempotency key after a successful submit', () => {
    const payload = { file_id: 'f', printer_id: 'p', options: {} }
    const { attempt } = resolveAttempt(null, [payload], () => 'key-1')
    let state = reduce({ type: 'print/begin', attempt })
    expect(state.print.submitting).toBe(true)
    expect(state.print.attempt?.keys[printFingerprint(payload)]).toBe('key-1')

    state = appReducer(state, { type: 'print/settled' })
    expect(state.print.submitting).toBe(false)
    expect(state.print.attempt?.settled).toBe(true)
  })

  it('clears the busy flag when a submit is aborted', () => {
    const payload = { file_id: 'f', printer_id: 'p', options: {} }
    const { attempt } = resolveAttempt(null, [payload], () => 'key-2')
    let state = appReducer(reduce({ type: 'print/confirm', pending: pending(payload) }), {
      type: 'print/begin',
      attempt,
    })
    expect(state.print.submitting).toBe(true)

    // 取消提交后必须复位，否则确认对话框会永远停在 busy（按钮全禁用、Esc 失效）。
    state = appReducer(state, { type: 'print/abort' })
    expect(state.print.submitting).toBe(false)
    expect(state.print.confirmation).toBeNull()
    expect(state.print.error).toBeNull()
  })
})

describe('状态选择器', () => {
  function Wrapper({ children }: { children?: ComponentChildren }) {
    return createElement(AppStateProvider, null, children)
  }

  it('only rerenders subscribers whose selected value changed', async () => {
    sessionStorage.setItem(TOKEN_STORAGE_KEY, 'token')
    let renders = 0
    const hook = renderHook(
      () => {
        const tokenValue = useAppStateSelector((state) => state.token)
        const jobCount = useAppStateSelector((state) => state.jobs.views.length)
        const dispatch = useAppDispatch()
        renders += 1
        return { tokenValue, jobCount, dispatch }
      },
      { wrapper: Wrapper },
    )
    const initialRenders = renders

    await act(() => {
      hook.result.current.dispatch({ type: 'printers/loading' })
    })
    expect(renders).toBe(initialRenders)

    await act(() => {
      hook.result.current.dispatch({
        type: 'options/set',
        key: 'media',
        value: 'iso_a4_210x297mm',
      })
    })
    expect(renders).toBe(initialRenders)

    await act(() => {
      hook.result.current.dispatch({
        type: 'jobs/upsert',
        jobs: [job({ id: 'job-1', created_at_ms: 1 })],
      })
    })
    expect(renders).toBeGreaterThan(initialRenders)
    expect(hook.result.current.jobCount).toBe(1)
  })
})
