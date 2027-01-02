/** What is on the screen of a folder follows what happens on the server, also when somebody else does it. */
import { useEffect, useRef } from 'preact/hooks'
import { call } from './lib'

/** How often the folder is asked whether anything has changed, and how long a terminal must be silent before. */
const EVERY = 4000,
  SILENT = 350,
  /** A file that was only written to changes nothing about its folder. That shows in the list alone, which isn't read more
   * often than this without a better reason. */
  LIST = 10_000

const waiting = new Map<string, () => void>()
/** The terminal of this tab has written something: a command may be over, or an editor has saved. */
export const stir = (tab: string) => waiting.get(tab)?.()

/**
 * `idle`: nothing is going on that a new list would disturb. `read`: reads the list again, without a word, and says whether
 * it was another one.
 */
export function useFresh(
  tab: string,
  dir: string,
  visible: boolean,
  idle: () => boolean,
  read: () => Promise<boolean>,
) {
  const now = useRef({ idle, read })
  now.current = { idle, read }
  useEffect(() => {
    if (!visible || !dir) return
    let over = false,
      busy = false,
      silence: ReturnType<typeof setTimeout> | undefined,
      /** When the folder was changed; `null`: this server doesn't say it. */ seen: number | null | undefined,
      /** There is a reason to read the list once more, but not before this moment. */ due = false,
      next = Date.now() + LIST
    const look = async () => {
      if (over || busy || !now.current.idle() || (seen === null && !due)) return
      busy = true
      try {
        const at = seen === null ? null : await call<number | null>('sftpTouched', tab, dir),
          changed = seen !== undefined && at !== seen
        if (over || !now.current.idle()) return
        seen = at
        if (!changed && !(due && Date.now() > next)) return
        // Servers count in seconds: in the one that has just begun something else may follow.
        due = changed
        next = Date.now() + (changed ? 1000 : LIST)
        // A file that is still growing changes nothing about its folder: it is looked at until it stays as it is.
        if (await now.current.read()) {
          due = true
          next = Math.min(next, Date.now() + 1000)
        }
      } catch {
        // Whoever does something himself hears about it.
      } finally {
        busy = false
      }
    }
    const own = () => {
        clearTimeout(silence)
        due = true
        silence = setTimeout(look, SILENT)
      },
      back = () => {
        due = true
        void look()
      },
      timer = setInterval(() => document.hasFocus() && void look(), EVERY)
    waiting.set(tab, own)
    addEventListener('focus', back)
    void look()
    return () => {
      over = true
      clearTimeout(silence)
      clearInterval(timer)
      removeEventListener('focus', back)
      if (waiting.get(tab) === own) waiting.delete(tab)
    }
  }, [tab, dir, visible])
}
