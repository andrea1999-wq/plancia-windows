/** The quick search: servers, tabs and actions from the keyboard. */
import { useMemo, useState } from 'preact/hooks'
import { folderColor } from '../shared/colors'
import { tr } from '../shared/i18n'
import { close, useKeyboardBack } from './dialogs'
import { Icon } from './icons'
import { kindOf, target } from './kinds'
import { addTab, lockNow, openSession, set, split, tinted, useUi, wake } from './lib'
import { activeSsh } from './tools'
import { vaultActions } from './vaults'

export function Palette() {
  const { app } = useUi(),
    [q, setQ] = useState(''),
    [i, setI] = useState(0)
  const all = useMemo(
    () => [
      ...app!.sessions.map(s => ({
        hue: folderColor(app!.colors, s.folder),
        icon: kindOf(s.kind).icon,
        label: s.name,
        sub: `${s.folder ? s.folder + ' · ' : ''}${target(s)}`,
        run: () => openSession(s),
      })),
      ...vaultActions(app!.vaults),
      { icon: 'plus', label: tr`Nuova sessione`, sub: tr`Ctrl+N`, run: () => set({ modal: { type: 'session' } }) },
      { icon: 'folderPlus', label: tr`Nuovo gruppo`, sub: '', run: () => set({ modal: { type: 'group', path: '' } }) },
      {
        icon: 'terminal',
        label: tr`Terminale locale`,
        sub: tr`Questo PC`,
        run: () => addTab({ kind: 'local', title: tr`Locale`, sub: tr`questo PC` }),
      },
      {
        icon: 'gauge',
        label: tr`Dashboard`,
        sub: tr`stato dei server`,
        run: () => set({ modal: null, dash: activeSsh()?.id ?? '' }),
      },
      {
        icon: 'split',
        label: tr`Dividi schermo`,
        sub: tr`Ctrl+Maiusc+D`,
        run: () => {
          close()
          split()
        },
      },
      { icon: 'spark', label: tr`Pannello AI`, sub: tr`Ctrl+Maiusc+A`, run: () => set({ modal: null, aiOpen: true }) },
      { icon: 'tunnel', label: tr`Tunnel`, sub: '', run: () => set({ modal: { type: 'tunnels' } }) },
      { icon: 'shield', label: 'VPN', sub: '', run: () => set({ modal: { type: 'vpn' } }) },
      {
        icon: 'code',
        label: tr`Comandi salvati`,
        sub: '',
        run: () => set({ modal: { type: 'snippets', tabId: activeSsh()?.id } }),
      },
      {
        icon: 'send',
        label: tr`Invia a più server`,
        sub: tr`Ctrl+Maiusc+M`,
        run: () => set({ modal: { type: 'multi' } }),
      },
      ...app!.snippets.map(c => ({
        icon: 'code',
        label: c.name,
        sub: c.command.split('\n')[0],
        run: () => set({ modal: { type: 'snippets', tabId: activeSsh()?.id } }),
      })),
      { icon: 'list', label: tr`Registro AI`, sub: '', run: () => set({ modal: { type: 'audit' } }) },
      {
        icon: 'info',
        label: tr`Informazioni`,
        sub: tr`Versione, proprietario e licenze`,
        run: () => set({ modal: { type: 'info' } }),
      },
      { icon: 'gear', label: tr`Impostazioni`, sub: '', run: () => set({ modal: { type: 'settings' } }) },
      {
        icon: 'lock',
        label: tr`Blocca Plancia`,
        sub: '',
        run: () => {
          close()
          lockNow()
        },
      },
      ...app!.sessions
        .filter(s => s.mac)
        .map(s => ({
          icon: 'power',
          label: tr`Accendi ${s.name}`,
          sub: 'Wake-on-LAN',
          run: () => {
            close()
            void wake(s)
          },
        })),
    ],
    [app],
  )
  const words = q.toLowerCase().split(/\s+/).filter(Boolean),
    hits = all.filter(a => words.every(w => `${a.label} ${a.sub}`.toLowerCase().includes(w))).slice(0, 50),
    n = Math.min(i, hits.length - 1)
  const box = useKeyboardBack<HTMLDivElement>()
  return (
    <div
      class="veil pal"
      onMouseDown={e => {
        if (e.target === e.currentTarget) close()
      }}
    >
      <div class="palette" ref={box} role="dialog" aria-label={tr`Ricerca rapida`}>
        <div class="pal-in">
          <Icon n="search" s={18} />
          <input
            autoFocus
            ref={e => {
              if (!q) e?.focus()
            }}
            placeholder={tr`Cerca un server o un'azione`}
            value={q}
            onInput={e => {
              setQ(e.currentTarget.value)
              setI(0)
            }}
            onKeyDown={e => {
              if (e.key === 'ArrowDown') {
                e.preventDefault()
                setI(Math.min(n + 1, hits.length - 1))
              }
              if (e.key === 'ArrowUp') {
                e.preventDefault()
                setI(Math.max(n - 1, 0))
              }
              if (e.key === 'Enter') hits[n]?.run()
              if (e.key === 'Escape') {
                e.preventDefault()
                close()
              }
            }}
          />
        </div>
        <div class="pal-list">
          {hits.map((h, k) => (
            <button
              key={k}
              ref={e => {
                if (k === n) e?.scrollIntoView({ block: 'nearest' })
              }}
              class={k === n ? 'on' : ''}
              style={tinted((h as any).hue)}
              onMouseMove={() => setI(k)}
              onClick={h.run}
            >
              <Icon n={h.icon} />
              <b>{h.label}</b>
              {(h as any).hue && <i class="blob" />}
              <small>{h.sub}</small>
            </button>
          ))}
          {!hits.length && <p class="empty">{tr`Nessun risultato`}</p>}
        </div>
      </div>
    </div>
  )
}
