/** Dragging in the file panel: rows onto folders, here or in another pane, and files from the PC. */
import { useEffect, useRef, useState } from 'preact/hooks'
import { tr } from '../shared/i18n'
import { shown } from '../shared/names'
import { activate, call, covered, on, type TabUi, ui } from './lib'
import { type Entry, join } from './rows'

export interface Item {
  path: string
  dir: boolean
}
export const items = (dir: string, l: Entry[]): Item[] => l.map(e => ({ path: join(dir, e.name), dir: e.dir }))

/** The page can't read what is being dragged until it is dropped: it is kept here. */
const DRAG = 'plancia/files'
export interface Dragged {
  tab: string
  dir: string
  items: Item[]
  /** Started by Plancia itself: the browser doesn't know what it is. `down`: as long as the button is held. */
  own?: 'down' | 'dropped'
}
let dragged: Dragged | null = null
export const dragging = () => !!dragged
/** Where what is being dragged would end. */
export interface Aim {
  to: string
  what: 'upload' | 'move' | 'copy'
}

const fromHere = (types: readonly string[]) => types.includes(DRAG) || !!dragged?.own
/** Until they are dropped, on Linux files from the PC only call themselves a list of addresses. */
const fromPC = (types: readonly string[]) => types.includes('Files') || types.includes('text/uri-list')

// Files held over a tab for a moment open it, as in every file manager: that is the way into another tab.
let over: string | undefined, opening: ReturnType<typeof setTimeout> | undefined
const onto = (tab?: string) => {
  if (tab === over) return
  clearTimeout(opening)
  over = tab
  if (tab) opening = setTimeout(() => activate(tab), 700)
}
addEventListener(
  'dragenter',
  e => {
    const types = e.dataTransfer?.types ?? [],
      tab = (e.target as HTMLElement).closest?.<HTMLElement>('[data-tab]')?.dataset.tab
    onto(fromHere(types) || fromPC(types) ? tab : undefined)
  },
  true,
)
for (const e of ['drop', 'dragend']) addEventListener(e, () => onto(), true)

/** During a drag of its own Plancia says whether Ctrl is held down: not every key arrives here. */
let ctrl = false
on('dragCtrl', (down: boolean) => (ctrl = down))
// Those that do arrive mean the drag, and nothing else here.
for (const k of ['keydown', 'keyup'] as const)
  addEventListener(
    k,
    e => {
      if (dragged?.own !== 'down') return
      e.preventDefault()
      e.stopImmediatePropagation()
    },
    true,
  )
/** Windows lets a program start a drag only with the mouse. */
let mouse = false
addEventListener('pointerdown', e => (mouse = e.pointerType === 'mouse'), true)
/** Out of the window a drag of the browser carries nothing Explorer could use: there Plancia starts one of its own. */
async function out(from: Dragged, text: string) {
  from.own = 'down'
  try {
    const where = await call<'inside' | 'outside' | null>('sftpDrag', from.tab, from.items, label(text)).catch(
      () => null,
    )
    from.own = 'dropped'
    // If it was dropped in here, the page hears of that only now.
    if (where === 'inside' && dragged === from)
      await new Promise<unknown>(ok => {
        addEventListener('drop', ok, { once: true })
        setTimeout(ok, 3000)
      })
  } finally {
    // Also if no panel is left that would listen: as long as it lasts nobody can type.
    if (dragged === from) {
      dragged = null
      dispatchEvent(new Event('dragend'))
    }
  }
}
/** The same as `tag`, as a picture (PNG, in base64) with room for the pointer on the left. */
function label(text: string) {
  const el = document.createElement('div')
  el.className = 'drag-tag'
  el.textContent = text
  document.body.append(el)
  const { width, height } = el.getBoundingClientRect(),
    { backgroundColor, color, font, paddingLeft, borderRadius } = getComputedStyle(el)
  el.remove()
  const pic = document.createElement('canvas'),
    c = pic.getContext('2d')!,
    z = devicePixelRatio,
    left = 14
  pic.width = Math.ceil((left + width) * z)
  pic.height = Math.ceil(height * z)
  c.scale(z, z)
  c.fillStyle = backgroundColor
  c.beginPath()
  c.roundRect(left, 0, width, height, parseFloat(borderRadius) || 0)
  c.fill()
  c.font = font
  c.fillStyle = color
  c.textBaseline = 'middle'
  c.fillText(text, left + parseFloat(paddingLeft), height / 2)
  return pic.toDataURL('image/png').split(',')[1]
}

/** The picture under the pointer. The browser would show the whole row, which hides the folder below it. */
function tag(e: DragEvent, text: string) {
  const el = document.createElement('div')
  el.className = 'drag-tag'
  el.textContent = text
  document.body.append(el)
  e.dataTransfer!.setDragImage(el, -14, 6)
  setTimeout(() => el.remove())
}

interface Todo {
  /** The marked rows, after making sure that the one under the pointer is among them. */ take(id: string): Entry[]
  send(from: Dragged, a: Aim): void
  receive(to: string, data: DataTransfer): void
}
/** Every element with `data-dir` stands for a folder; anywhere else the folder is the one on the screen. */
export function useDrag(t: TabUi, dir: string, { take, send, receive }: Todo) {
  const [aim, setAim] = useState<Aim | null>(null),
    /** What the pointer went into last, inside the panel. */ inside = useRef<EventTarget | null>(null)
  useEffect(() => {
    // Heard by every panel: a drag given up over one of them must not leave its mark there.
    const given = () => {
      dragged = null
      setAim(null)
    }
    addEventListener('dragend', given)
    return () => removeEventListener('dragend', given)
  }, [])
  /** null = it can't be dropped here, undefined = it isn't for the files. */
  const aimAt = (e: DragEvent): Aim | null | undefined => {
    const { types, effectAllowed } = e.dataTransfer!,
      own = fromHere(types) && dragged
    if (!own && !fromPC(types)) return
    const to = (e.target as HTMLElement).closest<HTMLElement>('[data-dir]')?.dataset.dir ?? dir
    if (!dir || t.job || covered()) return null
    if (!own) return { to, what: 'upload' }
    if (own.tab !== t.id) return { to, what: 'copy' }
    // On Linux `ctrlKey` is what was held down at the last key: after a Ctrl+click it stays true. There, while Ctrl is
    // held down, the system leaves only "copy" among what is allowed.
    const copy = ui.app?.platform === 'linux' ? effectAllowed === 'copy' : own.own ? ctrl : e.ctrlKey
    // Into itself, or to where it already is.
    if (own.items.some(i => (to + '/').startsWith(i.path + '/')) || (to === own.dir && !copy)) return null
    return { to, what: copy ? 'copy' : 'move' }
  }
  const aimed = (e: DragEvent) => {
    const a = aimAt(e)
    if (a === undefined) return
    // Also when it can't be dropped: a file from the PC would otherwise be opened in place of Plancia.
    e.preventDefault()
    e.dataTransfer!.dropEffect = !a ? 'none' : a.what === 'move' ? 'move' : 'copy'
    if (a?.to !== aim?.to || a?.what !== aim?.what) setAim(a)
  }
  return {
    aim,
    onDragStart: (e: DragEvent) => {
      const id = (e.target as HTMLElement).dataset.id
      if (!id) return
      const l = take(id)
      dragged = { tab: t.id, dir, items: items(dir, l) }
      const text = l.length === 1 ? shown(l[0].name, 40) : tr`${l.length} elementi`
      if (mouse && ui.app?.explorer) {
        e.preventDefault()
        ctrl = e.ctrlKey
        return void out(dragged, text)
      }
      e.dataTransfer!.setData(DRAG, t.id)
      e.dataTransfer!.effectAllowed = 'copyMove'
      tag(e, text)
    },
    // WebKit speaks of "over" only when the mouse moves, and somebody may be standing still to read where it will end.
    onDragEnter: (e: DragEvent) => {
      inside.current = e.target
      aimed(e)
    },
    onDragOver: aimed,
    // It doesn't say either where the pointer is going. But whatever comes next inside has already been entered.
    onDragLeave: (e: DragEvent) => {
      if (e.target === inside.current) setAim(null)
    },
    onDrop: (e: DragEvent) => {
      const a = aimAt(e)
      setAim(null)
      if (a === undefined) return
      e.preventDefault()
      if (a) a.what === 'upload' ? receive(a.to, e.dataTransfer!) : send(dragged!, a)
    },
  }
}
