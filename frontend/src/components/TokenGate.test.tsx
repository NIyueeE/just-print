import { fireEvent, render, screen, waitFor } from '@testing-library/preact'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { MIN_TOKEN_LENGTH } from '../api'
import { TokenGate } from './TokenGate'

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

afterEach(() => {
  vi.unstubAllGlobals()
  sessionStorage.clear()
})

describe('TokenGate', () => {
  it('focuses the token field on mount and explains the minimum length', () => {
    render(<TokenGate onValid={vi.fn()} />)
    const input = screen.getByLabelText('访问令牌')
    expect(input).toHaveFocus()
    expect(screen.getByText(/至少 32 个可见 ASCII 字符/)).toBeInTheDocument()
  })

  it('rejects short tokens locally without sending a request', () => {
    const fetchMock = vi.fn()
    vi.stubGlobal('fetch', fetchMock)
    const onValid = vi.fn()
    render(<TokenGate onValid={onValid} />)
    const input = screen.getByLabelText('访问令牌')
    fireEvent.input(input, { target: { value: 'a'.repeat(MIN_TOKEN_LENGTH - 1) } })
    fireEvent.click(screen.getByRole('button', { name: /进入/ }))
    expect(screen.getByRole('alert')).toHaveTextContent(`至少需要 ${MIN_TOKEN_LENGTH}`)
    expect(fetchMock).not.toHaveBeenCalled()
    expect(onValid).not.toHaveBeenCalled()
  })

  it('validates through /api/auth and rejects read-only tokens', async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(json({ scope: 'full' }))
      .mockResolvedValueOnce(json({ scope: 'read' }))
    vi.stubGlobal('fetch', fetchMock)
    const onValid = vi.fn()
    render(<TokenGate onValid={onValid} />)
    const input = screen.getByLabelText('访问令牌')
    const token = 'a'.repeat(MIN_TOKEN_LENGTH)

    fireEvent.input(input, { target: { value: token } })
    fireEvent.click(screen.getByRole('button', { name: /进入/ }))
    await waitFor(() => {
      expect(onValid).toHaveBeenCalledWith(token)
    })
    expect(fetchMock.mock.calls[0]?.[0]).toBe('/api/auth')

    fireEvent.input(input, { target: { value: `${token}b` } })
    fireEvent.click(screen.getByRole('button', { name: /进入/ }))
    expect(await screen.findByRole('alert')).toHaveTextContent('只读权限')
    expect(onValid).toHaveBeenCalledTimes(1)
  })
})
