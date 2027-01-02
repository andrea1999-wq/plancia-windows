/** The rows of the file panel. */
import { Component } from 'preact'
import { useLayoutEffect, useRef } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import { shown } from '../shared/names'
import { Icon } from './icons'
import { covered, size } from './lib'

export interface Entry {
  name: string
  dir: boolean
  link: boolean
  size: number
  mtime: number
  mode: number
}
/** S3 can have a file and a folder with the same name: the name alone isn't enough. */
export const idOf = (e: Entry) => e.name + (e.dir ? '/' : '')
export const join = (d: string, n: string) => (d === '/' ? '' : d) + '/' + n
export const rowId = (tab: string, id: string) => `f-${tab}-${encodeURIComponent(id)}`

const perms = (m: number) =>
  [6, 3, 0].map(s => ((m >> s) & 4 ? 'r' : '-') + ((m >> s) & 2 ? 'w' : '-') + ((m >> s) & 1 ? 'x' : '-')).join('')

/** Making a formatter is slow, using it isn't: with one per row, a folder of 2000 files took half a second per key. */
let dates: { lang: string; format: Intl.DateTimeFormat } | undefined
export const when = (s: number) => {
  const lang = getLang(),
    d = new Date(s * 1000)
  if (dates?.lang !== lang)
    dates = { lang, format: new Intl.DateTimeFormat(lang, { dateStyle: 'short', timeStyle: 'short' }) }
  return !s || isNaN(+d) ? '' : dates.format.format(d)
}

interface RowProps {
  e: Entry
  tab: string
  /** The folder it is in. */ dir: string
  whole: boolean
  marked: boolean
  cursor: boolean
  cut: boolean
  /** Something is being dragged over it. */ aimed: boolean
  lang: string
}
/** Drawn again only when something about it changes: a folder can have thousands of rows. */
export class Row extends Component<RowProps> {
  shouldComponentUpdate(next: RowProps) {
    return (Object.keys(next) as (keyof RowProps)[]).some(k => next[k] !== this.props[k])
  }
  render({ e, tab, dir, whole, marked, cursor, cut, aimed }: RowProps) {
    const id = idOf(e),
      name = shown(e.name),
      date = when(e.mtime)
    return (
      <div
        id={rowId(tab, id)}
        data-id={id}
        data-dir={e.dir ? join(dir, e.name) : undefined}
        role="option"
        aria-selected={marked}
        draggable
        class={
          'row' +
          (e.dir ? ' dir' : '') +
          (marked ? ' sel' : '') +
          (cursor ? ' cur' : '') +
          (cut ? ' cut' : '') +
          (aimed ? ' drop-in' : '')
        }
        title={[name, [e.mode ? perms(e.mode) : '', date].filter(Boolean).join(' · ')].filter(Boolean).join('\n')}
      >
        <Icon n={e.dir ? 'folder' : 'file'} s={15} />
        <span>
          <bdi class="grab">{name}</bdi>
        </span>
        {whole && <small class="when">{date}</small>}
        <small class="size">{e.dir ? '' : size(e.size)}</small>
      </div>
    )
  }
}

/** The row where a name is typed: a new folder, or another name for something that is there. */
export function NameRow({
  dir,
  from = '',
  save,
  close,
  back,
}: {
  dir: boolean
  from?: string
  /** `leaving`: the field won't be there any more to try again. */ save: (name: string, leaving?: boolean) => void
  close: () => void
  /** The keyboard returns to the list. */ back: () => void
}) {
  const field = useRef<HTMLInputElement>(null),
    done = useRef(false),
    pressed = useRef(false)
  useLayoutEffect(() => {
    const dot = dir ? -1 : from.lastIndexOf('.'),
      own = field.current!,
      press = (e: MouseEvent) => (pressed.current = e.type === 'mousedown')
    own.focus()
    own.setSelectionRange(0, dot > 0 ? dot : from.length)
    window.addEventListener('mousedown', press, true)
    window.addEventListener('mouseup', press, true)
    return () => {
      window.removeEventListener('mousedown', press, true)
      window.removeEventListener('mouseup', press, true)
      done.current = true
      if (document.activeElement === own) back()
    }
  }, [])
  return (
    <div class="row">
      <Icon n={dir ? 'folder' : 'file'} s={15} />
      <input
        ref={field}
        class="rename"
        aria-label={from ? tr`Rinomina` : tr`Nuova cartella`}
        defaultValue={from}
        onKeyDown={e => {
          if (e.key === 'Enter' && !e.repeat) save(e.currentTarget.value)
          if (e.key === 'Escape') {
            done.current = true
            close()
          }
        }}
        // Clicking elsewhere takes what was typed, as in every file manager. Going to another window or answering a
        // question leaves the field as it is.
        onBlur={e => {
          const own = e.currentTarget
          if (done.current || document.activeElement === own || covered()) return
          done.current = true
          const end = () => (own.value.trim() && own.value !== from ? save(own.value, true) : close())
          if (!pressed.current) return end()
          // The button is still down: if the rows moved now, the click would end on another one.
          const over = new AbortController()
          for (const k of ['mouseup', 'dragend'])
            window.addEventListener(k, () => (over.abort(), end()), { capture: true, signal: over.signal })
        }}
      />
    </div>
  )
}
