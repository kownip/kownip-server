import { useEffect, useId, useRef, useState } from 'react'
import { UploadIcon } from '@kow/shared'
import { isEmpty, useDraft, useOpenDraft, type DraftKeeper, type SaveState } from './draft'
import { Shots } from './Shots'
import { IMAGE_TYPES, MAX_TEXT } from './wire'
import './BugReports.css'

const SAVE_TEXT: Record<SaveState, string> = {
  idle: '', saving: 'Saving…', saved: 'Saved', retrying: 'Not saved, trying again', refused: 'Not saved',
}

const imagesIn = (data: DataTransfer | null) => [...(data?.files ?? [])].filter((file) => file.type.startsWith('image/'))

/** A message in the making: a text that grows, images that are pasted, dropped or picked, and Send. The keeper saves
    every change, so it can go away at any moment. */
export function Composer({ keeper, label, placeholder, sendLabel, startsFocused = false }: {
  keeper: DraftKeeper
  label: string
  placeholder: string
  sendLabel: string
  startsFocused?: boolean
}) {
  const draft = useDraft(keeper)
  useOpenDraft(keeper)
  const id = useId()
  const box = useRef<HTMLDivElement>(null)
  const picker = useRef<HTMLInputElement>(null)
  const [over, setOver] = useState(false)
  const canSend = draft.ready && !draft.sending && !isEmpty(draft)

  // A screenshot can be pasted or dropped anywhere on the composer's dialog or page, not only on the text.
  useEffect(() => {
    const el = box.current
    if (!el) return
    const dialog = el.closest('dialog')
    const isOurs = (target: EventTarget | null) => {
      if (!(target instanceof Element)) return false
      if (target.closest('input, textarea, select, [contenteditable]') && !el.contains(target)) return false
      return dialog ? dialog.contains(target) : !document.querySelector('dialog[open]')
    }
    const onPaste = (event: ClipboardEvent) => {
      const files = imagesIn(event.clipboardData)
      if (files.length === 0 || !isOurs(event.target)) return
      // Text that was copied with the images still goes into the field.
      if (!event.clipboardData?.getData('text/plain')) event.preventDefault()
      keeper.addFiles(files)
    }
    const onDragOver = (event: DragEvent) => {
      if (!event.dataTransfer?.types.includes('Files') || !isOurs(event.target)) return
      event.preventDefault()
      setOver(true)
    }
    const onDragLeave = (event: DragEvent) => { if (!event.relatedTarget) setOver(false) }
    const onDrop = (event: DragEvent) => {
      setOver(false)
      if (!event.dataTransfer?.files.length || !isOurs(event.target)) return
      // Without this the browser leaves the page to show the file.
      event.preventDefault()
      keeper.addFiles(event.dataTransfer.files)
    }
    document.addEventListener('paste', onPaste)
    document.addEventListener('dragover', onDragOver)
    document.addEventListener('dragleave', onDragLeave)
    document.addEventListener('drop', onDrop)
    return () => {
      document.removeEventListener('paste', onPaste)
      document.removeEventListener('dragover', onDragOver)
      document.removeEventListener('dragleave', onDragLeave)
      document.removeEventListener('drop', onDrop)
    }
  }, [keeper])

  const send = () => { if (canSend) void keeper.send() }

  return (
    <div className="bug-composer">
      <div ref={box} className="bug-box" data-over={over || undefined}>
        <label className="sr" htmlFor={id}>{label}</label>
        <textarea
          id={id}
          className="bug-text"
          rows={4}
          maxLength={MAX_TEXT}
          placeholder={placeholder}
          value={draft.text}
          readOnly={draft.sending}
          data-autofocus={startsFocused || undefined}
          aria-keyshortcuts="Meta+Enter Control+Enter"
          onChange={(event) => keeper.setText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey)) return
            event.preventDefault()
            send()
          }}
        />
        <Shots shots={draft.shots} onRemove={draft.sending ? undefined : (key) => keeper.removeShot(key)} />
        <div className="bug-tools">
          <button type="button" className="icon-btn" aria-label="Add images" title="Add images" disabled={draft.sending} onClick={() => picker.current?.click()}><UploadIcon /></button>
          {/* Only these types, so that an iPhone turns its own photo format into JPEG. */}
          <input ref={picker} type="file" hidden multiple accept={IMAGE_TYPES.join(',')} aria-label="Image files"
            onChange={(event) => { keeper.addFiles([...(event.target.files ?? [])]); event.target.value = '' }} />
          <span className="bug-saved" data-state={draft.save} aria-live={draft.save === 'retrying' || draft.save === 'refused' ? 'polite' : 'off'}>{SAVE_TEXT[draft.save]}</span>
          <button type="button" className="btn primary" disabled={!canSend} aria-busy={draft.sending || undefined} onClick={send}>{draft.sending ? 'Sending…' : sendLabel}</button>
        </div>
      </div>
      {draft.problem && <p className="bug-problem" role="alert">{draft.problem}</p>}
    </div>
  )
}
