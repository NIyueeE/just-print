import type { ComponentChildren } from 'preact'
import { act, renderHook } from '@testing-library/preact'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { clearStoredToken } from './api'
import { usePrintSubmission } from './print'
import { printFingerprint } from './idempotency'
import { AppStateProvider, useAppDispatch, useAppState, type PendingPrint } from './state'

const pending: PendingPrint = {
  items: [
    {
      payload: { file_id: 'file-1', printer_id: 'CUPS-PDF', options: {} },
      fileName: 'report.pdf',
    },
  ],
  printerName: 'CUPS-PDF',
  summary: [],
}

function wrapper({ children }: { children?: ComponentChildren }) {
  return <AppStateProvider>{children}</AppStateProvider>
}

function accepted(jobId = 'CUPS-PDF-8', fileName = 'report.pdf', replayed = false): Response {
  return new Response(
    JSON.stringify({
      job_id: jobId,
      printer_id: 'CUPS-PDF',
      status: 'queued',
      created_at_ms: 1,
      file_name: fileName,
    }),
    {
      status: 202,
      headers: {
        'Content-Type': 'application/json',
        ...(replayed ? { 'Idempotency-Replayed': 'true' } : {}),
      },
    },
  )
}

function rejected(code: string, message: string): Response {
  return new Response(JSON.stringify({ error: { code, message } }), {
    status: 400,
    headers: { 'Content-Type': 'application/json' },
  })
}

const batch: PendingPrint = {
  items: [
    {
      payload: { file_id: 'file-1', printer_id: 'CUPS-PDF', options: {} },
      fileName: 'report.pdf',
    },
    {
      payload: { file_id: 'file-2', printer_id: 'CUPS-PDF', options: {} },
      fileName: 'budget.xlsx',
    },
  ],
  printerName: 'CUPS-PDF',
  summary: [],
}

function renderSubmission() {
  return renderHook(
    () => ({
      submission: usePrintSubmission(),
      dispatch: useAppDispatch(),
      state: useAppState(),
    }),
    { wrapper },
  )
}

function requestBody(init: RequestInit | undefined): { file_id: string } {
  const body = init?.body
  if (typeof body !== 'string') {
    throw new Error('打印请求体应为 JSON 字符串')
  }
  return JSON.parse(body) as { file_id: string }
}

function requestKey(init: RequestInit | undefined): string {
  return new Headers(init?.headers).get('Idempotency-Key') ?? ''
}

describe('打印提交的会话隔离', () => {
  beforeEach(() => {
    sessionStorage.setItem('just_print_token', 'old-token')
  })

  afterEach(() => {
    vi.unstubAllGlobals()
    sessionStorage.clear()
  })

  it('登出后迟到的成功响应不会写回任务或通知', async () => {
    let resolveFetch: ((response: Response) => void) | null = null
    vi.stubGlobal(
      'fetch',
      vi.fn(
        () =>
          new Promise<Response>((resolve) => {
            resolveFetch = resolve
          }),
      ),
    )

    const hook = renderHook(
      () => ({
        submission: usePrintSubmission(),
        dispatch: useAppDispatch(),
        state: useAppState(),
      }),
      { wrapper },
    )

    await act(async () => {
      const submission = hook.result.current.submission.submit(pending)
      // 请求发出后、响应回来前退出登录并递增会话代次。
      clearStoredToken()
      hook.result.current.dispatch({ type: 'auth/logout' })
      resolveFetch?.(accepted())
      await submission
    })

    expect(hook.result.current.state.token).toBe('')
    expect(hook.result.current.state.jobs.views).toEqual([])
    expect(hook.result.current.state.notices).toEqual([])
    expect(hook.result.current.state.print.submitting).toBe(false)
  })
})

describe('批量打印提交', () => {
  beforeEach(() => {
    sessionStorage.setItem('just_print_token', 'token')
  })

  afterEach(() => {
    vi.unstubAllGlobals()
    sessionStorage.clear()
  })

  it('submits every file with its own idempotency key and records both jobs', async () => {
    const fetchMock = vi.fn((_input: RequestInfo | URL, init?: RequestInit) => {
      const { file_id } = requestBody(init)
      if (file_id === 'file-1') {
        return Promise.resolve(accepted('CUPS-PDF-8', 'report.pdf'))
      }
      return Promise.resolve(accepted('CUPS-PDF-9', 'budget.xlsx'))
    })
    vi.stubGlobal('fetch', fetchMock)
    const hook = renderSubmission()

    await act(async () => {
      await hook.result.current.submission.submit(batch)
    })

    expect(fetchMock).toHaveBeenCalledTimes(2)
    const keys = fetchMock.mock.calls.map((call) => requestKey(call[1]))
    expect(new Set(keys).size).toBe(2)
    expect(keys.every((key) => key !== '')).toBe(true)
    expect(hook.result.current.state.jobs.views.map((view) => view.id).sort()).toEqual([
      'CUPS-PDF-8',
      'CUPS-PDF-9',
    ])
    expect(hook.result.current.state.print.submitting).toBe(false)
    expect(hook.result.current.state.notices.at(-1)?.message).toContain('2 个任务')
  })

  it('keeps the successful job and reuses keys when retrying the failed file', async () => {
    const keys = new Map<string, string>()
    let failedOnce = false
    const fetchMock = vi.fn((_input: RequestInfo | URL, init?: RequestInit) => {
      const { file_id } = requestBody(init)
      const key = requestKey(init)
      const replayed = keys.get(file_id) === key
      keys.set(file_id, key)
      if (file_id === 'file-2' && !failedOnce) {
        failedOnce = true
        return Promise.resolve(rejected('invalid_controls', '纸张类型不被接受'))
      }
      return Promise.resolve(
        file_id === 'file-1'
          ? accepted('CUPS-PDF-8', 'report.pdf', replayed)
          : accepted('CUPS-PDF-9', 'budget.xlsx', replayed),
      )
    })
    vi.stubGlobal('fetch', fetchMock)
    const hook = renderSubmission()

    await act(async () => {
      await hook.result.current.submission.submit(batch)
    })
    expect(hook.result.current.state.jobs.views).toHaveLength(1)
    expect(hook.result.current.state.print.error).toContain('budget.xlsx')
    expect(hook.result.current.state.print.submitting).toBe(false)

    const firstKeys = new Map(keys)
    await act(async () => {
      await hook.result.current.submission.submit(batch)
    })
    expect(hook.result.current.state.jobs.views).toHaveLength(2)
    expect(hook.result.current.state.print.error).toBeNull()
    for (const [fileId, key] of keys) {
      expect(key).toBe(firstKeys.get(fileId))
    }
    // 第二次尝试里已经成功的文件使用同一把键，由服务端回放而不是重复出纸。
    expect(
      hook.result.current.state.print.attempt?.keys[
        printFingerprint({
          file_id: 'file-1',
          printer_id: 'CUPS-PDF',
          options: {},
        })
      ],
    ).toBe(keys.get('file-1'))
  })
})
