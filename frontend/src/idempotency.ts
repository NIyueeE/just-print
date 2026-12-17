/* =============================================================================
 * 打印幂等键管理。
 *
 * 规则：
 *   - 每个“逻辑打印尝试”里，每个文件对应一个 `Idempotency-Key`（UUID v4）；
 *   - 同一批负载（文件 + 打印机 + 选项）在重试时复用同一组键，
 *     这样 503/504/网络抖动后的重试不会让已经成功的文件重复出纸；
 *   - 一批全部提交成功后把尝试标记为 settled，下一次打印生成新键；
 *   - 负载变化（换文件、换打印机、改选项）视为新的打印尝试，生成新键。
 * ========================================================================== */

import type { PrintPayload } from './api'

export interface PrintAttempt {
  /** 整批负载指纹（由每个文件的负载指纹排序后组成）。 */
  fingerprint: string
  /** 单个文件负载指纹 → 幂等键。 */
  keys: Record<string, string>
  /** 已确认整批成功（含服务端回放）；settled 的键不再复用。 */
  settled: boolean
}

export function defaultCreateKey(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID()
  }
  return `jp-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`
}

/** 稳定负载指纹：键排序后序列化，避免键顺序影响判断。 */
export function printFingerprint(payload: PrintPayload): string {
  const options = Object.keys(payload.options)
    .sort()
    .map((key) => [key, payload.options[key]] as const)
  return JSON.stringify({ file_id: payload.file_id, printer_id: payload.printer_id, options })
}

export interface ResolvedAttempt {
  attempt: PrintAttempt
  /** true 表示复用了已有键（属于同一次打印尝试的重试）。 */
  reused: boolean
}

/**
 * 为一组打印负载解析幂等键：整批负载与上一次未完成的尝试一致时复用原有键，
 * 否则为每个文件生成新键。
 */
export function resolveAttempt(
  previous: PrintAttempt | null,
  payloads: readonly PrintPayload[],
  createKey: () => string = defaultCreateKey,
): ResolvedAttempt {
  const fingerprints = payloads.map(printFingerprint)
  const fingerprint = JSON.stringify([...fingerprints].sort())
  if (previous !== null && !previous.settled && previous.fingerprint === fingerprint) {
    const complete = fingerprints.every((item) => previous.keys[item] !== undefined)
    if (complete) {
      return { attempt: previous, reused: true }
    }
  }
  const keys: Record<string, string> = {}
  for (const item of fingerprints) {
    if (keys[item] === undefined) {
      keys[item] = createKey()
    }
  }
  return {
    attempt: { fingerprint, keys, settled: false },
    reused: false,
  }
}
