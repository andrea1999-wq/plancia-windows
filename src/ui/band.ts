/** A rectangle drawn with the mouse marks the rows it touches, as on the desktop: one sees which ones while it grows. */
import type { RefObject } from 'preact'
import { useEffect, useRef, useState } from 'preact/hooks'
import * as S from '../shared/select'

/**
 * On the picture or the name of a row begins a drag of the files, beside them a rectangle. What is marked already can be
 * taken anywhere: whoever has just marked it means the files.
 */
const onFile = (e: MouseEvent) =>
  !!(e.target as Element).closest('.row > .ico, .row .grab, input' + (e.ctrlKey || e.shiftKey ? '' : ', .row.sel'))

type Band = Record<'left' | 'top' | 'width' | 'height', string>
/** So far the mouse moves also during an ordinary click. */
const FAR = 4
/** How close to the edge the list begins to move. */
const EDGE = 14

/** What follows the button going up is a click, and it would mark the one row below the pointer. */
function noClick() {
  const mine = (e: Event) => e.stopPropagation()
  addEventListener('click', mine, { capture: true, once: true })
  setTimeout(() => removeEventListener('click', mine, { capture: true }))
}

export function useBand(list: RefObject<HTMLDivElement | null>, marks: S.Marks, setMarks: (m: S.Marks) => void) {
  const [band, setBand] = useState<Band | null>(null),
    now = useRef({ marks, setMarks }),
    /** The button went down beside a name: whatever follows isn't a drag of files. */ beside = useRef(false),
    end = useRef<(() => void) | undefined>(undefined)
  now.current = { marks, setMarks }
  useEffect(() => () => end.current?.(), [])

  const onMouseDown = (e: MouseEvent) => {
    end.current?.()
    beside.current = false
    if (e.button || onFile(e)) return
    beside.current = true
    const el = list.current!,
      at = el.getBoundingClientRect(),
      over = new AbortController(),
      before = now.current.marks,
      k = { ctrl: e.ctrlKey, shift: e.shiftKey },
      inside = (m: MouseEvent) => ({
        x: Math.max(0, Math.min(m.clientX - at.left, el.clientWidth)),
        y: Math.max(0, Math.min(m.clientY - at.top + el.scrollTop, el.scrollHeight)),
      }),
      from = inside(e)
    // The scroll bar.
    if (e.clientX - at.left >= el.clientWidth) return
    let mouse = e,
      drawn = '',
      touched = '',
      moved = false,
      frame = 0
    /** The first row that ends below this height; the rows are in order, and there can be thousands. */
    const rows = el.getElementsByClassName('row') as HTMLCollectionOf<HTMLElement>,
      below = (y: number) => {
        let a = 0,
          b = rows.length
        while (a < b) {
          const m = (a + b) >> 1
          if (rows[m].offsetTop + rows[m].offsetHeight > y) b = m
          else a = m + 1
        }
        return a
      }
    const draw = () => {
      const to = inside(mouse),
        [top, bottom] = [from.y, to.y].sort((a, b) => a - b),
        left = Math.min(from.x, to.x),
        box = {
          left: `${left}px`,
          top: `${top}px`,
          width: `${Math.abs(to.x - from.x)}px`,
          height: `${bottom - top}px`,
        },
        ids: string[] = []
      for (let i = below(top); i < rows.length && rows[i].offsetTop < bottom; i++) ids.push(rows[i].dataset.id ?? '')
      if (to.y < from.y) ids.reverse()
      if (Object.values(box).join() !== drawn) setBand(box)
      drawn = Object.values(box).join()
      // Only the folder above has a row that is never marked.
      const files = ids.filter(id => id && id !== '..')
      if (files.join('/') !== touched) now.current.setMarks(S.band(before, files, k))
      touched = files.join('/')
    }
    // Once per picture, however fast the mouse is: with thousands of rows each time counts.
    const roll = () => {
      frame = requestAnimationFrame(roll)
      if (moved) draw()
      moved = false
      const up = mouse.clientY - at.top - EDGE,
        down = mouse.clientY - at.bottom + EDGE,
        by = up < 0 ? up : down > 0 ? down : 0,
        was = el.scrollTop
      if (!by) return
      el.scrollTop += Math.sign(by) * Math.min(30, Math.ceil(Math.abs(by) / 4))
      if (el.scrollTop !== was) draw()
    }
    const stop = (back = false) => {
      if (end.current !== stop) return
      end.current = undefined
      over.abort()
      cancelAnimationFrame(frame)
      if (!frame) return
      setBand(null)
      if (back) now.current.setMarks(before)
    }
    end.current = stop
    const o = { capture: true, signal: over.signal }
    addEventListener(
      'mousemove',
      m => {
        // The button was let go where nobody has told us.
        if (!(m.buttons & 1)) return stop()
        mouse = m
        moved = true
        if (frame || Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < FAR) return
        if (!k.ctrl && !k.shift) now.current.setMarks(S.none(before))
        roll()
      },
      o,
    )
    addEventListener(
      'mouseup',
      () => {
        if (frame) {
          draw()
          noClick()
        }
        stop()
      },
      o,
    )
    addEventListener(
      'keydown',
      x => {
        if (!frame) return
        x.preventDefault()
        x.stopImmediatePropagation()
        if (x.key !== 'Escape') return
        stop(true)
        addEventListener('mouseup', noClick, { capture: true, once: true })
      },
      o,
    )
    addEventListener('blur', () => stop(), { signal: over.signal })
  }
  return { band, beside, onMouseDown }
}
