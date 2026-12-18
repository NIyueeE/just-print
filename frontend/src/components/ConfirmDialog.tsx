import type { ComponentChildren } from 'preact'
import { useEffect, useId, useRef } from 'preact/hooks'
import { AlertIcon, SpinnerIcon, XIcon } from '../icons'
import './ConfirmDialog.css'

interface ConfirmDialogProps {
  open: boolean
  title: string
  description?: string
  confirmLabel: string
  busyLabel?: string
  cancelLabel?: string
  busy?: boolean
  error?: string | null
  onConfirm: () => void
  onCancel: () => void
  children?: ComponentChildren
}

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'

/**
 * 模态确认对话框：role="dialog" + aria-modal，焦点陷阱、Esc 关闭、关闭后还原焦点。
 * 用于打印这类不可逆操作，提交前展示打印机/文件/份数/单双面/纸张/分辨率摘要。
 */
export function ConfirmDialog({
  open,
  title,
  description,
  confirmLabel,
  busyLabel = '提交中…',
  cancelLabel = '取消',
  busy = false,
  error = null,
  onConfirm,
  onCancel,
  children,
}: ConfirmDialogProps) {
  const titleId = useId()
  const descriptionId = useId()
  const dialogRef = useRef<HTMLDivElement>(null)
  const scrollRef = useRef<HTMLDivElement>(null)
  const previousFocusRef = useRef<HTMLElement | null>(null)
  const onCancelRef = useRef(onCancel)
  const busyRef = useRef(busy)
  onCancelRef.current = onCancel
  busyRef.current = busy

  // 打开期间锁定页面滚动：移动端在遮罩上滑动会滚动背后的页面，关闭后位置已经跑偏。
  // 滚动条消失带来的横向跳动用等宽 padding 补偿。
  useEffect(() => {
    if (!open) {
      return
    }
    const { body } = document
    const previousOverflow = body.style.overflow
    const previousPaddingRight = body.style.paddingRight
    const gutter = window.innerWidth - document.documentElement.clientWidth
    body.style.overflow = 'hidden'
    if (gutter > 0) {
      body.style.paddingRight = `${gutter}px`
    }
    return () => {
      body.style.overflow = previousOverflow
      body.style.paddingRight = previousPaddingRight
    }
  }, [open])

  // 出现错误时把可滚动区域滚到底部：错误块在摘要下方，
  // 短视口里不滚动就看不到它。
  useEffect(() => {
    const node = scrollRef.current
    if (open && error !== null && node !== null) {
      node.scrollTop = node.scrollHeight
    }
  }, [open, error])

  useEffect(() => {
    if (!open) {
      return
    }
    const node = dialogRef.current
    previousFocusRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null
    const focusable = (): HTMLElement[] =>
      node === null ? [] : Array.from(node.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR))

    const initial = focusable()
    const firstInitial = initial[0]
    if (firstInitial !== undefined) {
      firstInitial.focus()
    } else {
      node?.focus()
    }

    function handleKeyDown(event: KeyboardEvent): void {
      if (event.key === 'Escape') {
        event.preventDefault()
        if (!busyRef.current) {
          onCancelRef.current()
        }
        return
      }
      if (event.key !== 'Tab') {
        return
      }
      const items = focusable()
      if (items.length === 0) {
        event.preventDefault()
        node?.focus()
        return
      }
      const first = items[0]
      const last = items[items.length - 1]
      if (first === undefined || last === undefined) {
        event.preventDefault()
        node?.focus()
        return
      }
      const active = document.activeElement
      const inside = node !== null && active instanceof Node && node.contains(active)
      if (event.shiftKey && (active === first || !inside)) {
        event.preventDefault()
        last.focus()
      } else if (!event.shiftKey && (active === last || !inside)) {
        event.preventDefault()
        first.focus()
      }
    }

    document.addEventListener('keydown', handleKeyDown)
    return () => {
      document.removeEventListener('keydown', handleKeyDown)
      previousFocusRef.current?.focus()
    }
  }, [open])

  if (!open) {
    return null
  }

  return (
    <div class="dialog">
      <div class="dialog__backdrop" aria-hidden="true" />
      <div
        ref={dialogRef}
        class="dialog__panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={description !== undefined ? descriptionId : undefined}
        aria-busy={busy}
        tabIndex={-1}
      >
        <div class="dialog__header">
          <h2 class="dialog__title" id={titleId}>
            {title}
          </h2>
          <button
            type="button"
            class="dialog__close"
            aria-label="关闭对话框"
            onClick={onCancel}
            disabled={busy}
          >
            <XIcon size={16} />
          </button>
        </div>
        {/* 摘要单独滚动：操作按钮固定在面板底部，短视口下不必滚到底也能确认。 */}
        <div class="dialog__scroll" ref={scrollRef}>
          {description !== undefined ? (
            <p class="dialog__description" id={descriptionId}>
              {description}
            </p>
          ) : null}
          {children !== undefined ? <div class="dialog__body">{children}</div> : null}
          {error !== null ? (
            <div class="dialog__error" role="alert">
              <AlertIcon size={16} />
              <span>{error}</span>
            </div>
          ) : null}
        </div>
        <div class="dialog__actions">
          <button type="button" class="ghost" onClick={onCancel} disabled={busy}>
            {cancelLabel}
          </button>
          <button type="button" class="primary" onClick={onConfirm} disabled={busy}>
            {busy ? (
              <>
                <SpinnerIcon size={16} />
                {busyLabel}
              </>
            ) : (
              confirmLabel
            )}
          </button>
        </div>
      </div>
    </div>
  )
}
