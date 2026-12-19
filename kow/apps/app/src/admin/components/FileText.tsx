/* The two dialogs of a file as text: one to copy or save it, one to paste or choose it. Rules (RuleTransfer.tsx) and the
   layout of the Dashboard (LayoutTransfer.tsx) use them. */
import { useId, useRef, type ReactNode } from 'react'
import { CloneIcon, DownloadIcon, Drawer, UploadIcon, copyText, downloadText } from '@kow/shared'
import './RuleTransfer.css'

/** A file as text, with Copy and Download. */
export function ExportText({ title, note, text, name, fileName, waiting, onClose, onCopied }: {
  title: string
  /** What the text is for and what it holds. */
  note: ReactNode
  /** Nothing yet: it loads, or it failed. `waiting` shows then. */
  text: string | undefined
  /** What was copied, for the message. */
  name: string
  fileName: string
  waiting?: ReactNode
  onClose: () => void
  onCopied: (message: string) => void
}) {
  const copy = () => {
    if (!text) return
    void copyText(text).then((ok) => onCopied(ok ? `Copied ${name}.` : "Couldn't copy. Select the text and copy it."))
  }
  return (
    <Drawer
      title={title}
      onClose={onClose}
      variant="modal"
      className="rule-transfer"
      footer={
        <>
          <button className="btn" type="button" disabled={!text} onClick={() => { if (text) downloadText(fileName, text) }}><DownloadIcon /> Download</button>
          <button className="btn" type="button" disabled={!text} onClick={copy}><CloneIcon /> Copy</button>
          <button className="btn primary" type="button" onClick={onClose}>Done</button>
        </>
      }
    >
      <div className="rule-text-box">
        <p className="drawer-note">{note}</p>
        {text
          ? <textarea className="kow-input rule-json" aria-label="File as JSON" readOnly value={text} rows={16} spellCheck={false} onFocus={(e) => e.currentTarget.select()} />
          : waiting}
      </div>
    </Drawer>
  )
}

/** Text to paste, or a file to choose. Continue, or a chosen file, gives the text to `onRead`. */
export function ImportText({ title, note, example, text, maxBytes, tooLarge, error, reading = false, blocked = false, children, onText, onError, onRead, onClose }: {
  title: string
  note: ReactNode
  /** What such a file looks like. It shows in the empty box until the box has focus. */
  example: string
  text: string
  /** The largest file it opens, and what it says about a larger one. */
  maxBytes: number
  tooLarge: string
  error: string | undefined
  reading?: boolean
  /** There is a question to answer first (`children`). */
  blocked?: boolean
  children?: ReactNode
  onText: (text: string) => void
  onError: (error: string) => void
  onRead: (text: string) => void
  onClose: () => void
}) {
  const textId = useId()
  const picker = useRef<HTMLInputElement>(null)
  const choose = async (file: File | undefined) => {
    if (!file) return
    if (file.size > maxBytes) return onError(tooLarge)
    const content = await file.text()
    onText(content)
    onRead(content)
  }
  return (
    <Drawer
      title={title}
      onClose={onClose}
      variant="modal"
      className="rule-transfer"
      footer={
        <>
          <button className="btn drawer-foot-start" type="button" onClick={() => picker.current?.click()}><UploadIcon /> Choose a file</button>
          <button className="btn" type="button" onClick={onClose}>Cancel</button>
          <button className="btn primary" type="button" disabled={!text.trim() || reading || blocked} onClick={() => onRead(text)}>{reading ? 'Reading…' : 'Continue'}</button>
        </>
      }
    >
      <div className="rule-text-box">
        <p className="drawer-note">{note}</p>
        <input ref={picker} type="file" accept=".json,application/json" hidden aria-label="File to import"
          onChange={(e) => { void choose(e.target.files?.[0]); e.target.value = '' }} />
        <label className="sr" htmlFor={textId}>File as JSON</label>
        <textarea id={textId} className="kow-input rule-json" value={text} rows={16} spellCheck={false} placeholder={example} aria-invalid={error ? true : undefined}
          onChange={(e) => onText(e.target.value)} />
        {children}
        {error && <p className="form-error" role="alert">{error}</p>}
      </div>
    </Drawer>
  )
}
