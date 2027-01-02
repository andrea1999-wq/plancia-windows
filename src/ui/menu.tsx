import { useLayoutEffect, useRef, useState } from 'preact/hooks'
import { Icon } from './icons'
import { type MenuItem, type OpenMenu, set } from './lib'

const shut = () => set({ menu: null })
const GAP = 6

/** The menu of the right button. Whoever opens it puts it into `ui.menu`. */
export function Menu({ m }: { m: OpenMenu }) {
  const box = useRef<HTMLDivElement>(null),
    [at, setAt] = useState({ left: m.x, top: m.y }),
    items = () => [...box.current!.querySelectorAll<HTMLElement>('button:enabled')]
  useLayoutEffect(() => {
    // Near the edges it moves back into the window.
    const { width, height } = box.current!.getBoundingClientRect()
    setAt({
      left: Math.max(GAP, Math.min(m.x, innerWidth - width - GAP)),
      top: Math.max(GAP, Math.min(m.y, innerHeight - height - GAP)),
    })
    ;((m.keyboard && items()[0]) || box.current!).focus()
    addEventListener('resize', shut)
    return () => removeEventListener('resize', shut)
  }, [m])
  const step = (by: number) => {
    const l = items(),
      now = l.indexOf(document.activeElement as HTMLElement)
    l[now < 0 ? (by > 0 ? 0 : l.length - 1) : (now + by + l.length) % l.length]?.focus()
  }
  const close = () => {
    shut()
    m.back.focus({ preventScroll: true })
  }
  const run = (i: MenuItem) => {
    close()
    i.run()
  }
  return (
    <div
      ref={box}
      class="menu"
      role="menu"
      tabIndex={-1}
      style={{ left: at.left + 'px', top: at.top + 'px' }}
      onContextMenu={e => e.preventDefault()}
      onFocusOut={e => {
        // A click somewhere else, a question, another window: the menu goes away by itself.
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) shut()
      }}
      onKeyDown={e => {
        if (e.key === 'ArrowDown') step(1)
        else if (e.key === 'ArrowUp') step(-1)
        else if (e.key === 'Home') items()[0]?.focus()
        else if (e.key === 'End') items().at(-1)?.focus()
        else if (e.key === 'Escape' || e.key === 'Tab') close()
        else return
        e.preventDefault()
      }}
    >
      {m.items.map(i => (
        <button
          key={i.label}
          role="menuitem"
          class={i.line ? 'line' : ''}
          disabled={i.off}
          onPointerMove={e => e.currentTarget.focus()}
          onClick={() => run(i)}
        >
          <Icon n={i.icon} s={14} />
          <span>{i.label}</span>
          <small>{i.keys}</small>
        </button>
      ))}
    </div>
  )
}
