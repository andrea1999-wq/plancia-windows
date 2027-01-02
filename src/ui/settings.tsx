/**
 * The settings: one page per subject, in src/ui/settings/.
 *
 * To add one: its type in `Settings` (src/shared/types.ts), its value at the start in `defaults()` (src-tauri/src/app.rs)
 * and one row in the page it belongs to, for example `<Toggle k="monitor" label="…" />`. If it is for all vaults, it goes
 * into a group with that `scope` and its name into `SHARED` (src-tauri/src/vaults.rs): a test compares the two.
 * To add a page: one line in `TABS`.
 */
import { useEffect, useRef, useState } from 'preact/hooks'
import { tr } from '../shared/i18n'
import { Modal } from './dialogs'
import { Icon } from './icons'
import { Ai } from './settings/ai'
import { General } from './settings/general'
import { Security } from './settings/security'
import { Sessions } from './settings/sessions'
import { Vaults } from './settings/vaults'

const TABS = [
  { id: 'general', icon: 'sliders', name: () => tr`Generali`, Page: General },
  { id: 'vaults', icon: 'folder', name: () => tr`Archivi`, Page: Vaults },
  { id: 'security', icon: 'shield', name: () => tr`Sicurezza`, Page: Security },
  { id: 'sessions', icon: 'terminal', name: () => tr`Sessioni`, Page: Sessions },
  { id: 'ai', icon: 'spark', name: () => tr`AI`, Page: Ai },
] as const
export type SettingsTab = (typeof TABS)[number]['id']

export function Settings({ tab }: { tab?: SettingsTab }) {
  const [now, setNow] = useState<SettingsTab>(tab ?? TABS[0].id),
    list = useRef<HTMLElement>(null)
  useEffect(() => {
    if (tab) setNow(tab)
  }, [tab])
  const { Page } = TABS.find(t => t.id === now)!
  /** As in any list of tabs: the arrows move, and Tab goes on to the page. */
  const keys = (e: KeyboardEvent) => {
    const i = TABS.findIndex(t => t.id === now),
      to = { ArrowDown: i + 1, ArrowUp: i - 1 + TABS.length, Home: 0, End: TABS.length - 1 }[e.key]
    if (to === undefined) return
    e.preventDefault()
    setNow(TABS[to % TABS.length].id)
    ;(list.current!.children[to % TABS.length] as HTMLElement).focus()
  }
  return (
    <Modal title={tr`Impostazioni`} icon="gear" wide>
      <nav class="set-tabs" role="tablist" aria-orientation="vertical" ref={list} onKeyDown={keys}>
        {TABS.map(t => (
          <button
            key={t.id}
            id={'set-' + t.id}
            type="button"
            role="tab"
            title={t.name()}
            aria-selected={t.id === now}
            tabIndex={t.id === now ? 0 : -1}
            autoFocus={t.id === now}
            onClick={() => setNow(t.id)}
          >
            <Icon n={t.icon} s={17} />
            <span>{t.name()}</span>
          </button>
        ))}
      </nav>
      {/* The key makes every page start at its top. */}
      <div class="set-page" role="tabpanel" aria-labelledby={'set-' + now} key={now}>
        <Page />
      </div>
    </Modal>
  )
}
