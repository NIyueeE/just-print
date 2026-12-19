import { useEffect, useState } from 'preact/hooks'
import { AlertIcon, CheckIcon, InfoIcon, XIcon } from '../icons'
import { useAppDispatch, useAppStateSelector, type Notice } from '../state'
import './Notices.css'

/** 成功/信息提示自动消失；错误必须由用户显式关闭。 */
export const AUTO_DISMISS_MS = 6000

function NoticeItem({ notice }: { notice: Notice }) {
  const dispatch = useAppDispatch()
  const [hovered, setHovered] = useState(false)
  const [focused, setFocused] = useState(false)
  const paused = hovered || focused

  useEffect(() => {
    if (notice.kind === 'error' || paused) {
      return
    }
    const timer = window.setTimeout(() => {
      dispatch({ type: 'notice/dismiss', id: notice.id })
    }, AUTO_DISMISS_MS)
    return () => {
      window.clearTimeout(timer)
    }
  }, [dispatch, notice.id, notice.kind, paused])

  const isError = notice.kind === 'error'

  return (
    // 悬停/聚焦时暂停自动收起，避免用户还没读完提示就消失。
    // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions
    <li
      class={`notice notice--${notice.kind}`}
      role={isError ? 'alert' : 'status'}
      onMouseEnter={() => {
        setHovered(true)
      }}
      onMouseLeave={() => {
        setHovered(false)
      }}
      onFocus={() => {
        setFocused(true)
      }}
      onBlur={(event) => {
        const related = event.relatedTarget
        if (!(related instanceof Node) || !event.currentTarget.contains(related)) {
          setFocused(false)
        }
      }}
    >
      <span class="notice__icon" aria-hidden="true">
        {notice.kind === 'success' ? (
          <CheckIcon size={16} />
        ) : isError ? (
          <AlertIcon size={16} />
        ) : (
          <InfoIcon size={16} />
        )}
      </span>
      <span class="notice__message">{notice.message}</span>
      <button
        type="button"
        class="notice__dismiss"
        aria-label={isError ? '关闭错误提示' : '关闭提示'}
        onClick={() => {
          dispatch({ type: 'notice/dismiss', id: notice.id })
        }}
      >
        <XIcon size={14} />
      </button>
    </li>
  )
}

export function Notices() {
  const notices = useAppStateSelector((state) => state.notices)
  if (notices.length === 0) {
    return null
  }
  return (
    <div class="notices">
      <ul class="notices__list">
        {notices.map((notice) => (
          <NoticeItem key={notice.id} notice={notice} />
        ))}
      </ul>
    </div>
  )
}
