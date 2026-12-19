import { fireEvent, render, screen, waitFor, within } from '@testing-library/preact'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { AppStateProvider } from '../state'
import { Uploader, validateFile } from './Uploader'

function renderUploader() {
  return render(
    <AppStateProvider>
      <Uploader />
    </AppStateProvider>,
  )
}

describe('Uploader 文件选择', () => {
  it('keeps the native file input hidden and out of the tab order', () => {
    renderUploader()
    const input = document.getElementById('uploader-file-input') as HTMLInputElement
    expect(input).toHaveAttribute('type', 'file')
    expect(input).toHaveClass('visually-hidden')
    expect(input).not.toHaveStyle('display: none')
    // 可见的拖放区按钮已承担键盘入口，原生输入再占一个 Tab 位会重复。
    expect(input.tabIndex).toBe(-1)
    expect(input).toHaveAttribute('aria-hidden', 'true')
  })

  it('opens the picker with Enter and Space on the drop zone', () => {
    renderUploader()
    const input = document.getElementById('uploader-file-input') as HTMLInputElement
    const clickSpy = vi.spyOn(input, 'click').mockImplementation(() => undefined)
    const zone = screen.getByRole('button', { name: /将文件拖放到此处/ })

    fireEvent.keyDown(zone, { key: 'Enter' })
    expect(clickSpy).toHaveBeenCalledTimes(1)

    fireEvent.keyDown(zone, { key: ' ' })
    expect(clickSpy).toHaveBeenCalledTimes(2)

    fireEvent.keyDown(zone, { key: 'a' })
    expect(clickSpy).toHaveBeenCalledTimes(2)
  })

  it('shows the selected file and enables the upload button', async () => {
    renderUploader()
    const input = document.getElementById('uploader-file-input') as HTMLInputElement
    const file = new File(['content'], 'report.pdf', { type: 'application/pdf' })

    fireEvent.change(input, { target: { files: [file] } })

    expect(await screen.findByText('report.pdf')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /上传并转换/ })).toBeEnabled()
  })

  it('accepts multiple files at once and submits them as one batch', async () => {
    renderUploader()
    const input = document.getElementById('uploader-file-input') as HTMLInputElement
    expect(input).toHaveAttribute('multiple')

    const files = [
      new File(['a'], 'report.pdf', { type: 'application/pdf' }),
      new File(['b'], 'budget.xlsx'),
    ]
    fireEvent.change(input, { target: { files } })

    expect(await screen.findByText('report.pdf')).toBeInTheDocument()
    expect(screen.getByText('budget.xlsx')).toBeInTheDocument()
    expect(screen.getByText('已选择 2 个文件')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /上传并转换（2）/ })).toBeEnabled()
  })

  it('skips duplicate selections and lets a single file be removed', async () => {
    renderUploader()
    const input = document.getElementById('uploader-file-input') as HTMLInputElement
    const report = new File(['a'], 'report.pdf', { type: 'application/pdf' })
    const budget = new File(['b'], 'budget.xlsx')

    fireEvent.change(input, { target: { files: [report] } })
    fireEvent.change(input, { target: { files: [report, budget] } })

    expect(await screen.findByText('budget.xlsx')).toBeInTheDocument()
    expect(screen.getAllByText('report.pdf')).toHaveLength(1)

    fireEvent.click(screen.getByRole('button', { name: '移除 budget.xlsx' }))
    const dialog = screen.getByRole('dialog', { name: '移除文件' })
    fireEvent.click(within(dialog).getByRole('button', { name: '移除' }))
    expect(screen.queryByText('budget.xlsx')).not.toBeInTheDocument()
    expect(screen.getByText('已选择 1 个文件')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /上传并转换/ })).toBeEnabled()
  })
})

describe('validateFile', () => {
  const formats = { extensions: ['pdf', 'docx'], max_upload_bytes: 10 }

  it('rejects oversized files with a readable message', () => {
    const file = new File([new Uint8Array(20)], 'big.pdf')
    expect(validateFile(file, formats)).toMatch(/超过上限/)
  })

  it('rejects unsupported extensions', () => {
    const file = new File(['x'], 'virus.exe')
    expect(validateFile(file, formats)).toMatch(/不支持 \.exe/)
  })

  it('accepts supported extensions within the limit', () => {
    const file = new File(['x'], 'ok.PDF')
    expect(validateFile(file, formats)).toBeNull()
  })
})

/** 最小假 XHR：记录并发的两个上传请求，由测试决定何时成功。 */
class FakeUploadXhr {
  static instances: FakeUploadXhr[] = []
  timeout = 0
  status = 0
  responseText = ''
  responseType = ''
  fileName = ''
  onload: (() => void) | null = null
  onerror: (() => void) | null = null
  ontimeout: (() => void) | null = null
  onabort: (() => void) | null = null
  upload = { onprogress: null }

  constructor() {
    FakeUploadXhr.instances.push(this)
  }

  open(): void {
    /* 假件 */
  }

  setRequestHeader(): void {
    /* 假件 */
  }

  send(form: FormData): void {
    const file = form.get('file')
    this.fileName = file instanceof File ? file.name : ''
  }

  abort(): void {
    this.onabort?.()
  }

  succeed(id: string, name: string): void {
    this.status = 201
    this.responseText = JSON.stringify({ id, name, size: 1 })
    this.onload?.()
  }
}

describe('Uploader 批量上传', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    FakeUploadXhr.instances = []
  })

  it('starts two uploads concurrently and marks both files ready', async () => {
    vi.stubGlobal('XMLHttpRequest', FakeUploadXhr)
    renderUploader()
    const input = document.getElementById('uploader-file-input') as HTMLInputElement
    const files = [
      new File(['a'], 'report.pdf', { type: 'application/pdf' }),
      new File(['b'], 'budget.xlsx'),
    ]
    fireEvent.change(input, { target: { files } })
    await screen.findByText('budget.xlsx')

    fireEvent.click(screen.getByRole('button', { name: /上传并转换（2）/ }))
    await waitFor(() => {
      expect(FakeUploadXhr.instances).toHaveLength(2)
    })
    expect(FakeUploadXhr.instances.map((xhr) => xhr.fileName).sort()).toEqual([
      'budget.xlsx',
      'report.pdf',
    ])

    FakeUploadXhr.instances[0]?.succeed('file-1', 'report.pdf')
    FakeUploadXhr.instances[1]?.succeed('file-2', 'budget.xlsx')
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /已转换/ })).toBeDisabled()
    })
    expect(screen.getAllByText('已转换')).toHaveLength(3)
  })
})
