import { ComponentChildren, FunctionComponent } from 'preact'
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks'
import { tintOf } from '../shared/colors'
import { tr } from '../shared/i18n'
import { clear, shown } from '../shared/names'
import { Icon } from './icons'
import { AskQ, call, type Report, set, tinted, ui } from './lib'

export const close = () => set({ modal: null })
export interface OpenFile {
  tabId: string
  path: string
  text: string
  mtime: number
  /** `text` contains changes that aren't saved yet. */ dirty?: boolean
}
/**
 * Who had the keyboard before a window appeared gets it back when the window closes, unless it has gone somewhere else
 * in the meantime. Returns the window's own element, to be put on it.
 */
export function useKeyboardBack<T extends HTMLElement>() {
  const box = useRef<T>(null),
    before = useRef(ui.menu?.back ?? (document.activeElement as HTMLElement | null))
  useLayoutEffect(
    () => () => {
      const now = document.activeElement
      if (!now || now === document.body || box.current?.contains(now)) before.current?.focus({ preventScroll: true })
    },
    [],
  )
  return box
}
/**
 * For a window that appears by itself, while someone may be clicking or typing somewhere else. What was already on its
 * way must neither answer it nor take it away unread: for half a second the window doesn't listen, and it starts again
 * with every letter, because then somebody is still writing to the terminal behind it (there Tab and Enter follow all
 * the time). `about`: what it shows. `fields`: something can be typed in it.
 */
export function useUnasked(about: unknown, fields = false) {
  const until = useRef(Infinity),
    wait = () => {
      until.current = performance.now() + 500
    }
  useLayoutEffect(() => {
    // Counted from the moment it can be seen: the second frame begins when the first one is on the screen. Should none
    // be drawn, it listens all the same after a while: a question nobody can answer would be worse.
    until.current = performance.now() + 3000
    let frame = requestAnimationFrame(() => (frame = requestAnimationFrame(wait)))
    return () => cancelAnimationFrame(frame)
  }, [about])
  const stray = (e: Event) => {
    if (!e.isTrusted || performance.now() > until.current) return
    e.preventDefault()
    e.stopImmediatePropagation()
  }
  return {
    // This one too: it would leave the keyboard on the button, and the next Enter would press it.
    onMouseDownCapture: stray,
    // Enter and the space bar arrive as clicks.
    onClickCapture: stray,
    onKeyDownCapture: (e: KeyboardEvent) => {
      if (!fields && /^\S$/.test(e.key)) wait()
      if (e.key === 'Tab' || e.key === 'Escape') stray(e)
    },
  }
}
/** With Tab the keyboard goes round in the window: behind it there are buttons nobody can see properly. */
export function goRound(e: KeyboardEvent, box: HTMLElement) {
  if (e.key !== 'Tab' || e.defaultPrevented) return
  const l = [...box.querySelectorAll<HTMLElement>('button,input,select,textarea,a[href]')].filter(
      x => !(x as HTMLButtonElement).disabled && x.offsetParent,
    ),
    at = l.indexOf(document.activeElement as HTMLElement),
    next = e.shiftKey ? (at <= 0 ? l.at(-1) : undefined) : at === l.length - 1 ? l[0] : undefined
  if (!next) return
  e.preventDefault()
  next.focus()
}
export function Modal({
  title,
  icon,
  wide,
  guard,
  onClose = close,
  children,
  foot,
}: {
  title: string
  icon?: string
  wide?: boolean
  /** It appears by itself. */ guard?: ReturnType<typeof useUnasked>
  onClose?: () => void
  children: ComponentChildren
  foot?: ComponentChildren
}) {
  const r = useKeyboardBack<HTMLDivElement>()
  useLayoutEffect(() => {
    const el = r.current!
    if (!el.contains(document.activeElement))
      (el.querySelector<HTMLElement>('[autofocus],input,select,textarea') ?? el).focus()
  }, [title])
  return (
    <div
      class="veil"
      {...guard}
      onMouseDown={e => {
        if (e.target !== e.currentTarget) return
        // Otherwise the click itself would take the keyboard away again.
        e.preventDefault()
        onClose()
      }}
      onKeyDown={e => {
        goRound(e, r.current!)
        if (e.key === 'Escape') {
          e.stopPropagation()
          // Whoever gets the keyboard back would get this key too: in a terminal it is a character.
          e.preventDefault()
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
  const [v, setV] = useState((q.fields ?? []).map(() => '')),
    [ticked, setTicked] = useState(false),
    box = useKeyboardBack<HTMLFormElement>(),
    guard = useUnasked(q.id, !!q.fields)
  // The first field, or the button that changes nothing. Otherwise the keys would go on to whatever is behind.
  // With two ways of doing it the question is not whether: there the usual one has the keyboard.
  useLayoutEffect(
    () => box.current!.querySelector<HTMLElement>(q.other ? '.main' : 'input:not([type=checkbox]),button')!.focus(),
    [],
  )
  // What is at stake is written large, if the text begins with it: a few short lines, for example how many files.
  const text = clear(q.text ?? ''),
    [stake, ...rest] = text.split('\n\n'),
    large = !!q.danger && rest.length > 0 && !/^\/|.{41}/.test(stake)
  const done = (a: string[] | null) => {
    set({ asks: ui.asks.filter(x => x.id !== q.id) })
    if (q.reply) q.reply(!!a)
    else void call('answer', q.id, a).catch(() => {})
  }
  return (
    <div
      class="veil top"
      onMouseDown={e => {
        // A click beside the question answers nothing, and it mustn't take the keyboard away from it either.
        if (e.target === e.currentTarget) e.preventDefault()
      }}
    >
      <form
        ref={box}
        {...({ role: 'alertdialog' } as any)}
        class={'modal ask' + (q.danger ? ' danger' : '')}
        aria-label={shown(q.title)}
        aria-describedby="ask-stake ask-text"
        {...guard}
        onSubmit={e => {
          e.preventDefault()
          done(q.check ? [ticked ? '1' : ''] : v)
        }}
        onKeyDown={e => {
          goRound(e, box.current!)
          if (e.key !== 'Escape') return
          // As in `Modal`.
          e.preventDefault()
          done(null)
        }}
      >
        <header>
          <Icon n={q.danger ? 'warn' : q.fields ? 'key' : q.vaults ? 'copy' : 'shield'} s={q.danger ? 22 : 18} />
          <h2>{shown(q.title)}</h2>
        </header>
        <div class="body">
          {q.vaults && (
            <div class="from-to">
              {q.vaults.map((v, i) => (
                <>
                  {i > 0 && <Icon n="right" s={18} />}
                  <b>
                    <i class="vault-spot" style={tinted(tintOf(v.color))} />
                    {shown(v.name)}
                  </b>
                </>
              ))}
            </div>
          )}
          {large && (
            <p class="pre stake" id="ask-stake">
              {stake}
            </p>
          )}
          {text && (
            <p class="pre" id="ask-text">
              {large ? rest.join('\n\n') : text}
            </p>
          )}
          {q.fields?.map((f, i) => (
            <Field label={f.label}>
              <input
                {...({ type: f.secret ? 'password' : 'text' } as any)}
                value={v[i]}
                onInput={(e: any) => {
                  const n = [...v]
                  n[i] = e.currentTarget.value
                  setV(n)
                }}
              />
            </Field>
          ))}
          {q.check && (
            <label class="check">
              <input type="checkbox" checked={ticked} onChange={e => setTicked(e.currentTarget.checked)} />
              {q.check}
            </label>
          )}
        </div>
        <footer>
          <button type="button" class="btn" onClick={() => done(null)}>{tr`Annulla`}</button>
          {q.other && (
            <button type="button" class="btn" onClick={() => done(['other'])}>
              {q.other}
            </button>
          )}
          <button class={'btn ' + (q.danger ? 'red' : 'main')}>{q.ok}</button>
        </footer>
      </form>
    </div>
  )
}

/** What an operation on files left out, or left somewhere: a notice would be gone before anyone is back at the PC. */
export function ReportView({ r }: { r: Report }) {
  const n = r.skipped.length,
    guard = useUnasked(r),
    shut = () => set({ reports: ui.reports.slice(1) })
  return (
    <Modal
      title={!n ? tr`Avviso` : n === 1 ? tr`1 elemento saltato` : tr`${n} elementi saltati`}
      icon="warn"
      guard={guard}
      onClose={shut}
      foot={<button class="btn main" onClick={shut}>{tr`Chiudi`}</button>}
    >
      {r.text && <p class="pre">{clear(r.text)}</p>}
      {n > 0 && (
        <dl class="skipped">
          {r.skipped.map(([path, why]) => (
            <div>
              {/* Nearly always whole, because it may be the only place that says where something is. */}
              <dt>{shown(path, 4096)}</dt>
              <dd>{clear(why, 1000)}</dd>
            </div>
          ))}
        </dl>
      )}
    </Modal>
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
