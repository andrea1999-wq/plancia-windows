import { ComponentChildren, FunctionComponent } from 'preact'
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks'
import { tr } from '../shared/i18n'
import { Icon } from './icons'
import { AskQ, call, set, ui } from './lib'

export const close = () => set({ modal: null })
export interface OpenFile {
  tabId: string
  path: string
  text: string
  mtime: number
}
export function Modal({
  title,
  icon,
  wide,
  onClose = close,
  children,
  foot,
}: {
  title: string
  icon?: string
  wide?: boolean
  onClose?: () => void
  children: ComponentChildren
  foot?: ComponentChildren
}) {
  const r = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const el = r.current!
    if (!el.contains(document.activeElement))
      (el.querySelector<HTMLElement>('[autofocus],input,select,textarea') ?? el).focus()
  }, [title])
  return (
    <div
      class="veil"
      onMouseDown={e => {
        if (e.target === e.currentTarget) onClose()
      }}
      onKeyDown={e => {
        if (e.key === 'Escape') {
          e.stopPropagation()
          onClose()
        }
      }}
    >
      <div
        class={'modal' + (wide ? ' wide' : '')}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        tabIndex={-1}
        ref={r}
      >
        <header>
          {icon && <Icon n={icon} s={18} />}
          <h2>{title}</h2>
          <button class="ib" title={tr`Chiudi`} onClick={onClose}>
            <Icon n="x" />
          </button>
        </header>
        <div class="body">{children}</div>
        {foot && <footer>{foot}</footer>}
      </div>
    </div>
  )
}
export const Field = ({
  label,
  hint,
  children,
}: {
  label: string
  hint?: ComponentChildren
  children: ComponentChildren
}) => (
  <label class="field">
    <span>{label}</span>
    {children}
    {hint && <small>{hint}</small>}
  </label>
)

export function AskDialog({ q }: { q: AskQ }) {
  const [v, setV] = useState((q.fields ?? []).map(() => ''))
  const done = (a: string[] | null) => {
    set({ asks: ui.asks.filter(x => x.id !== q.id) })
    void call('answer', q.id, a).catch(() => {})
  }
  return (
    <div class="veil top">
      <form
        {...({ role: 'alertdialog' } as any)}
        class={'modal ask' + (q.danger ? ' danger' : '')}
        aria-label={q.title}
        onSubmit={e => {
          e.preventDefault()
          done(v)
        }}
        onKeyDown={e => {
          if (e.key === 'Escape') done(null)
        }}
      >
        <header>
          <Icon n={q.danger ? 'warn' : q.fields ? 'key' : 'shield'} s={18} />
          <h2>{q.title}</h2>
        </header>
        <div class="body">
          {q.text && <p class="pre">{q.text}</p>}
          {q.fields?.map((f, i) => (
            <Field label={f.label}>
              <input
                {...({ type: f.secret ? 'password' : 'text' } as any)}
                autoFocus={!i}
                value={v[i]}
                onInput={(e: any) => {
                  const n = [...v]
                  n[i] = e.currentTarget.value
                  setV(n)
                }}
              />
            </Field>
          ))}
        </div>
        <footer>
          <button type="button" class="btn" autoFocus={!q.fields} onClick={() => done(null)}>{tr`Annulla`}</button>
          <button class={'btn ' + (q.danger ? 'red' : 'main')}>{q.ok}</button>
        </footer>
      </form>
    </div>
  )
}

/** The editor is a large part of the program and most days nobody opens a file: it is read from disk the first time. */
export function FileEditor(p: { m: OpenFile }) {
  const [Editor, setEditor] = useState<FunctionComponent<{ m: OpenFile }> | null>(null)
  useEffect(() => {
    void import('./editor').then(m => setEditor(() => m.FileEditor))
  }, [])
  return Editor && <Editor {...p} />
}
