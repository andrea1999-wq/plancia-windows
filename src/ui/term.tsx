import { FitAddon } from '@xterm/addon-fit'
import { SearchAddon } from '@xterm/addon-search'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { Terminal } from '@xterm/xterm'
import { useEffect, useRef, useState } from 'preact/hooks'
import { attempt, call, toast, ui } from './lib'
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
    let gone = false
    t.current = term
    fit.current = f
    find.current = s
    const copy = () => {
      const x = term.getSelection()
      if (x) void call('copy', x)
    }
    // One call after the other: the engine handles them side by side, and two keys pressed quickly would swap. What is
    // typed while one is under way goes together in the next.
    let last: Promise<unknown> = Promise.resolve(),
      batch: { text: string } | undefined,
      pasted: string | undefined
    const then = (f: () => Promise<unknown>) => void (last = last.then(f).catch(() => {}))
    const type = (d: string) => {
      if (batch) return void (batch.text += d)
      const b = (batch = { text: d })
      then(() => {
        if (batch === b) batch = undefined
        return call('write', id, b.text)
      })
    }
    // What is typed after it also has to arrive after it: an Enter, for example.
    const paste = async () => {
      batch = undefined
      then(async () => {
        const x = await attempt(() => call<string>('paste', term.modes.bracketedPasteMode))
        if (gone) return
        pasted = ''
        if (x) term.paste(x)
        const text = pasted
        pasted = undefined
        term.focus()
        if (text) await call('write', id, text)
      })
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
    const a = term.onData(d => {
      if (pasted === undefined) type(d)
      else pasted += d
    })
    // The same for the size, but on its own: a paste may be waiting for an answer. Only the last one counts.
    let size: [number, number] | undefined
    const b = term.onResize(({ cols, rows }) => {
      const waiting = !!size
      size = [cols, rows]
      if (waiting) return
      void (async () => {
        for (let sent; size && sent !== size;) {
          sent = size
          await call('resize', id, ...sent).catch(() => {})
        }
        size = undefined
      })()
    })
    let drawn = 0
    /** The engine hears how much of the long texts was drawn: a server that writes faster than this has to wait. */
    const draw = (text: string | Uint8Array) => {
      if (gone) return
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
      if (focused && !ui.modal && !ui.asks.length) t.current?.focus()
    }
  }, [visible, focused])
  useEffect(() => {
    if (searching) q.current?.focus()
    else t.current?.focus()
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
