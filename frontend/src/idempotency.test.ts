import { describe, expect, it } from 'vitest'
import { printFingerprint, resolveAttempt, type PrintAttempt } from './idempotency'

const payload = {
  file_id: 'file-1',
  printer_id: 'CUPS-PDF',
  options: { sides: 'two-sided-long-edge', media: 'iso_a4_210x297mm' },
}
const second = { ...payload, file_id: 'file-2' }

describe('打印幂等键', () => {
  it('reuses the same per-file keys while retrying the same batch', () => {
    const first = resolveAttempt(null, [payload, second], () => 'key-1')
    expect(first.reused).toBe(false)
    expect(first.attempt.keys[printFingerprint(payload)]).toBe('key-1')
    expect(first.attempt.keys[printFingerprint(second)]).toBe('key-1')

    const retry = resolveAttempt(first.attempt, [payload, second], () => 'key-2')
    expect(retry.reused).toBe(true)
    expect(retry.attempt.keys[printFingerprint(payload)]).toBe('key-1')
  })

  it('gives each file its own key', () => {
    let next = 0
    const keys = () => `key-${String(++next)}`
    const { attempt } = resolveAttempt(null, [payload, second], keys)
    const firstKey = attempt.keys[printFingerprint(payload)]
    const secondKey = attempt.keys[printFingerprint(second)]
    expect(firstKey).not.toBe(secondKey)
  })

  it('creates new keys when any payload changes', () => {
    const first = resolveAttempt(null, [payload], () => 'key-1')
    const changed = { ...payload, options: { ...payload.options, copies: '2' } }
    const next = resolveAttempt(first.attempt, [changed], () => 'key-2')
    expect(next.reused).toBe(false)
    expect(next.attempt.keys[printFingerprint(changed)]).toBe('key-2')
  })

  it('creates new keys after a confirmed success', () => {
    const first = resolveAttempt(null, [payload], () => 'key-1')
    const settled: PrintAttempt = { ...first.attempt, settled: true }
    const next = resolveAttempt(settled, [payload], () => 'key-2')
    expect(next.reused).toBe(false)
    expect(next.attempt.keys[printFingerprint(payload)]).toBe('key-2')
  })

  it('fingerprints option order-insensitively and ignores batch order', () => {
    const reordered = {
      ...payload,
      options: { media: 'iso_a4_210x297mm', sides: 'two-sided-long-edge' },
    }
    expect(printFingerprint(reordered)).toBe(printFingerprint(payload))

    const first = resolveAttempt(null, [payload, second], () => 'key-1')
    const reversed = resolveAttempt(first.attempt, [second, payload], () => 'key-2')
    expect(reversed.reused).toBe(true)
  })
})
