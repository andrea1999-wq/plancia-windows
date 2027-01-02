import { FitAddon } from '@xterm/addon-fit'
import { SearchAddon } from '@xterm/addon-search'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { Terminal } from '@xterm/xterm'
import { useEffect, useRef, useState } from 'preact/hooks'
import { stir } from './fresh'
import { attempt, call, covered, toast } from './lib'
import { Icon } from './icons'
import { tr } from '../shared/i18n'

export const THEMES = {
  scuro: {
    background: '#11141c',
    foreground: '#d7dce8',
    cursor: '#7cc4ff',
    cursorAccent: '#11141c',
    selectionBackground: '#2f4a6b',
    black: '#2a3040',
    red: '#ff7a85',
    green: '#7fd99a',
    yellow: '#f0c674',
    blue: '#7cb7ff',
    magenta: '#cba6f7',
    cyan: '#6fdcd2',
    white: '#cdd3e0',
    brightBlack: '#6b7489',
    brightRed: '#ff98a0',
    brightGreen: '#a0e8b4',
    brightYellow: '#f8d994',
    brightBlue: '#a3ceff',
    brightMagenta: '#dcc2fb',
    brightCyan: '#98ebe3',
    brightWhite: '#f4f6fb',
  },
  chiaro: {
    background: '#ffffff',
    foreground: '#262b38',
    cursor: '#1668c4',
    cursorAccent: '#ffffff',
    selectionBackground: '#bcd8f7',
    black: '#262b38',
    red: '#c4273a',
    green: '#1c7a3d',
    yellow: '#8a5a00',
    blue: '#1668c4',
    magenta: '#7d3cb5',
    cyan: '#0c7474',
    white: '#5a6274',
    brightBlack: '#6f788b',
    brightRed: '#d8394c',
    brightGreen: '#23914a',
    brightYellow: '#a06a00',
    brightBlue: '#2a7edb',
    brightMagenta: '#9450cc',
    brightCyan: '#128a8a',
    brightWhite: '#262b38',
  },
}
/** The links come from the server: they open only with Ctrl+click. */
const follow = (e: MouseEvent, u: string) => {
  if (e.ctrlKey || e.metaKey) window.open(u)
  else toast(tr`Ctrl+clic per aprire ${u.length > 80 ? u.slice(0, 80) + '…' : u}`)
}
/** View of a terminal. `start` opens the process or the connection once the dimensions are known. */
export function TermView({
  id,
  visible,
  focused,
  start,
  theme,
  fontSize,
}: {
  id: string
  visible: boolean
  focused: boolean
  start: (cols: number, rows: number) => void
  theme: 'scuro' | 'chiaro'
  fontSize: number
}) {
  const box = useRef<HTMLDivElement>(null),
    t = useRef<Terminal | undefined>(undefined),
    fit = useRef<FitAddon | undefined>(undefined),
    find = useRef<SearchAddon | undefined>(undefined),
    [searching, setSearching] = useState(false),
    q = useRef<HTMLInputElement>(null)
  useEffect(() => {
    const term = new Terminal({
      fontFamily: '"Cascadia Code","JetBrains Mono","Fira Code",Consolas,"DejaVu Sans Mono",monospace',
      fontSize,
      lineHeight: 1.2,
      theme: THEMES[theme],
      cursorBlink: true,
      scrollback: 10000,
      linkHandler: {
        activate: (e, u) => follow(e, u),
        hover: (_e, u) => {
          box.current!.title = u
        },
        leave: () => {
          box.current!.title = ''
        },
      },
      allowProposedApi: true,
      macOptionIsMeta: true,
      rightClickSelectsWord: false,
    })
    const f = new FitAddon(),
      s = new SearchAddon()
    term.loadAddon(f)
    term.loadAddon(s)
    term.loadAddon(new WebLinksAddon(follow))
    term.open(box.current!)
    f.fit()
    t.current = term
    fit.current = f
    find.current = s
    const copy = () => {
      const x = term.getSelection()
      if (x) void call('copy', x)
    }
    // Keys pressed right after a paste wait for it, an Enter for example. Not for long: there may be a question, or a
    // program that doesn't hand over the clipboard, and the terminal's own answers to the server pass here too.
    let held: string | undefined
    const release = () => {
      const d = held
      held = undefined
      if (d) type(d)
    }
    const paste = async () => {
      held ??= ''
      const timer = setTimeout(release, 500)
      const x = await attempt(() => call<string>('paste', term.modes.bracketedPasteMode))
      clearTimeout(timer)
      const after = held
      held = undefined
      if (x) term.paste(x)
      if (after) type(after)
      term.focus()
    }
    term.attachCustomKeyEventHandler(e => {
      if (e.type !== 'keydown') return true
      if (e.ctrlKey && e.shiftKey && e.code === 'KeyC') {
        copy()
        e.preventDefault()
        return false
      }
      if (e.ctrlKey && e.shiftKey && e.code === 'KeyV') {
        void paste()
        e.preventDefault()
        return false
      }
      if (e.ctrlKey && e.shiftKey && e.code === 'KeyF') {
        setSearching(true)
        e.preventDefault()
        return false
      }
      if (e.ctrlKey && e.shiftKey && ['KeyK', 'KeyD', 'KeyW', 'KeyA', 'KeyM'].includes(e.code)) return false
      if (e.ctrlKey && e.code === 'Tab') return false
      return true
    })
    // Like MobaXterm: selecting copies, the right button pastes.
    term.element!.addEventListener('mouseup', e => {
      if (e.button === 0) copy()
    })
    box.current!.addEventListener(
      'paste',
      e => {
        e.preventDefault()
        e.stopPropagation()
        void paste()
      },
      true,
    )
    term.element!.addEventListener('contextmenu', e => {
      e.preventDefault()
      void paste()
    })
    // One call after the other: the engine handles them side by side, and two keys pressed quickly would swap. What is
    // typed while one is under way goes together in the next.
    let last: Promise<unknown> = Promise.resolve(),
      typed = ''
    const then = (f: () => Promise<unknown>) => void (last = last.then(f).catch(() => {})),
      send = () => {
        const text = typed
        typed = ''
        return call('write', id, text)
      },
      type = (d: string) => {
        const waiting = !!typed
        typed += d
        if (!waiting) then(send)
      },
      a = term.onData(d => {
        if (held === undefined) type(d)
        else held += d
      }),
      b = term.onResize(({ cols, rows }) => then(() => call('resize', id, cols, rows)))
    let gone = false,
      drawn = 0
    /** The engine hears how much of the long texts was drawn: a server that writes faster than this has to wait. */
    const draw = (text: string | Uint8Array) => {
      if (gone) return
      stir(id)
      if (typeof text === 'string') return term.write(text)
      term.write(text, () => {
        drawn += text.length
        if (drawn < 1 << 18) return
        void call('drawn', id, drawn).catch(() => {})
        drawn = 0
      })
    }
    let timer = 0
    const ro = new ResizeObserver(() => {
      clearTimeout(timer)
      timer = window.setTimeout(() => {
        if (box.current?.offsetWidth) f.fit()
      }, 40)
    })
    ro.observe(box.current!)
    void window.plancia
      .screen(id, draw)
      .catch(() => {})
      .then(() => {
        if (!gone) start(term.cols, term.rows)
      })
    ;(window as any).__terms ??= {}
    ;(window as any).__terms[id] = term
    return () => {
      gone = true
      ro.disconnect()
      clearTimeout(timer)
      a.dispose()
      b.dispose()
      term.dispose()
      delete (window as any).__terms[id]
    }
  }, [])
  useEffect(() => {
    if (t.current) {
      t.current.options.theme = THEMES[theme]
      t.current.options.fontSize = fontSize
      fit.current?.fit()
    }
  }, [theme, fontSize])
  useEffect(() => {
    if (visible) {
      fit.current?.fit()
      // Clicking a file brings its pane to the front: the keyboard then belongs to the files and not to the shell.
      const files = box.current!.closest('.view')?.querySelector('.files')
      if (focused && !covered() && !files?.contains(document.activeElement)) t.current?.focus()
    }
  }, [visible, focused])
  useEffect(() => {
    if (searching) q.current?.focus()
    // This runs for a new terminal too, and the assistant can open one while someone is typing in a window.
    else if (!covered()) t.current?.focus()
  }, [searching])
  return (
    <div class="term">
      <div class="term-box" ref={box} />
      {searching && (
        <div class="find">
          <Icon n="search" s={14} />
          <input
            ref={q}
            placeholder={tr`Cerca nel terminale`}
            onInput={e => find.current?.findNext(e.currentTarget.value, { incremental: true })}
            onKeyDown={e => {
              if (e.key === 'Escape') setSearching(false)
              if (e.key === 'Enter') find.current?.[e.shiftKey ? 'findNext' : 'findPrevious'](e.currentTarget.value)
            }}
          />
          <button class="ib" title={tr`Chiudi`} onClick={() => setSearching(false)}>
            <Icon n="x" s={14} />
          </button>
        </div>
      )}
    </div>
  )
}
