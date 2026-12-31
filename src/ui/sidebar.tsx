/** The list of the servers on the left, by group, with its search. */
import { useMemo, useState } from 'preact/hooks'
import { folderColor } from '../shared/colors'
import { getLang, tr } from '../shared/i18n'
import { root } from './app'
import { Icon } from './icons'
import { kindOf, target } from './kinds'
import { addTab, attempt, call, on, openSession, PublicSession, set, tinted, toast, useUi, wake } from './lib'

interface Node {
  name: string
  path: string
  dirs: Map<string, Node>
  items: PublicSession[]
}
function tree(list: PublicSession[], groups: string[]): Node {
  const root: Node = { name: '', path: '', dirs: new Map(), items: [] }
  const at = (folder: string) => {
    let n = root
    for (const p of folder.split('/').filter(Boolean)) {
      let c = n.dirs.get(p)
      if (!c) n.dirs.set(p, (c = { name: p, path: n.path + '/' + p, dirs: new Map(), items: [] }))
      n = c
    }
    return n
  }
  groups.forEach(at)
  for (const s of [...list].sort((a, b) => a.name.localeCompare(b.name, getLang(), { numeric: true })))
    at(s.folder).items.push(s)
  return root
}
/** Dragging a server onto a group. Outside the groups = no group. */
const DRAG = 'application/x-plancia-sessione',
  dropOn = (folder: string) => ({
    onDragOver: (e: DragEvent) => {
      if (e.dataTransfer?.types.includes(DRAG)) {
        e.preventDefault()
        e.stopPropagation()
        ;(e.currentTarget as HTMLElement).classList.add('drop-in')
      }
    },
    onDragLeave: (e: DragEvent) => (e.currentTarget as HTMLElement).classList.remove('drop-in'),
    onDrop: (e: DragEvent) => {
      ;(e.currentTarget as HTMLElement).classList.remove('drop-in')
      const id = e.dataTransfer?.getData(DRAG)
      if (id) {
        e.preventDefault()
        e.stopPropagation()
        void attempt(() => call('sessionMove', id, folder))
      }
    },
  })
const shut = new Set<string>(JSON.parse(localStorage.getItem('shut') ?? '[]'))
function Branch({ n, depth, force }: { n: Node; depth: number; force: boolean }) {
  const { tabs, app } = useUi(),
    [, r] = useState(0),
    isOpen = force || !shut.has(n.path)
  const pad = { paddingLeft: `${10 + depth * 14}px` }
  const folder = n.path.slice(1),
    hue = folderColor(app!.colors, folder),
    ssh = n.items.filter(s => s.kind === 'ssh')
  return (
    <>
      {n.name && (
        <div class={'node dir' + (hue ? ' hue' : '')} style={{ ...pad, ...tinted(hue) }} {...dropOn(folder)}>
          <button
            class="node-main"
            aria-expanded={isOpen}
            onClick={() => {
              shut.has(n.path) ? shut.delete(n.path) : shut.add(n.path)
              localStorage.setItem('shut', JSON.stringify([...shut]))
              r(x => x + 1)
            }}
          >
            <span class={'chev' + (isOpen ? ' open' : '')}>
              <Icon n="chevron" s={12} />
            </span>
            <span class="grow">{n.name}</span>
          </button>
          {ssh.length > 1 && (
            <button
              class="ib"
              title={tr`Apri tutti i server SSH di ${n.name}`}
              onClick={() => ssh.forEach(openSession)}
            >
              <Icon n="play" s={12} />
            </button>
          )}
          <button
            class="ib"
            title={tr`Nuova sessione in ${n.name}`}
            onClick={() => set({ modal: { type: 'session', session: { folder } } })}
          >
            <Icon n="plus" s={13} />
          </button>
          <button
            class="ib"
            title={tr`Modifica gruppo` + ' ' + n.name}
            onClick={() => set({ modal: { type: 'group', path: folder } })}
          >
            <Icon n="edit" s={13} />
          </button>
        </div>
      )}
      {isOpen && (
        <>
          {[...n.dirs.values()]
            .sort((a, b) => a.name.localeCompare(b.name, getLang()))
            .map(d => (
              <Branch key={d.path} n={d} depth={depth + (n.name ? 1 : 0)} force={force} />
            ))}
          {n.items.map(s => {
            const on = app!.desks.includes(s.id) || tabs.some(t => t.sessionId === s.id && t.state === 'aperta')
            return (
              <div
                class={'node' + (hue ? ' hue' : '')}
                key={s.id}
                draggable
                onDragStart={e => {
                  e.dataTransfer!.setData(DRAG, s.id)
                  e.dataTransfer!.effectAllowed = 'move'
                }}
                {...dropOn(s.folder)}
                style={{ paddingLeft: `${10 + (depth + (n.name ? 1 : 0)) * 14}px`, ...tinted(hue) }}
              >
                <button
                  class="node-main"
                  title={`${kindOf(s.kind).name()} · ${target(s, true)}${s.notes ? '\n' + s.notes : ''}`}
                  onDblClick={() => openSession(s)}
                  onKeyDown={e => {
                    if (e.key === 'Enter') openSession(s)
                  }}
                >
                  <i class={on ? 'live' : ''}>
                    <Icon n={kindOf(s.kind).icon} s={15} />
                  </i>
                  <span>{s.name}</span>
                </button>
                {s.mac && !on && (
                  <button class="ib" title={tr`Accendi ${s.name}`} onClick={() => void wake(s)}>
                    <Icon n="power" s={13} />
                  </button>
                )}
                <button
                  class="ib"
                  title={tr`Modifica ${s.name}`}
                  onClick={() => set({ modal: { type: 'session', session: s } })}
                >
                  <Icon n="edit" s={13} />
                </button>
              </div>
            )
          })}
          {n.name && !n.items.length && !n.dirs.size && (
            <p
              class="node-empty"
              style={{ paddingLeft: `${29 + depth * 14}px` }}
              {...dropOn(folder)}
            >{tr`Trascina qui i server`}</p>
          )}
        </>
      )}
    </>
  )
}
export function Sidebar() {
  const { app } = useUi(),
    [q, setQ] = useState(''),
    hits = useMemo(
      () =>
        app!.sessions.filter(s => `${s.name} ${s.host} ${s.user} ${s.folder}`.toLowerCase().includes(q.toLowerCase())),
      [app, q],
    )
  const moba = () =>
    attempt(async () => {
      const r = await call('importMoba')
      if (r)
        toast(
          tr`${r.done} sessioni importate${r.already ? tr`, ${r.already} c'erano già` : ''}${r.skipped ? tr`, ${r.skipped} di altro tipo saltate` : ''}${r.missingKeys ? tr`. ${r.missingKeys} chiavi da reimportare` : ''}. Le password vanno inserite di nuovo.`,
        )
    })
  return (
    <aside class="side">
      <div class="side-top">
        <div class="searchbox">
          <Icon n="search" s={14} />
          <input placeholder={tr`Filtra i server`} value={q} onInput={e => setQ(e.currentTarget.value)} />
        </div>
        <button
          class="ib solid"
          title={tr`Nuova sessione (Ctrl+N)`}
          onClick={() => set({ modal: { type: 'session' } })}
        >
          <Icon n="plus" />
        </button>
        <button class="ib" title={tr`Nuovo gruppo`} onClick={() => set({ modal: { type: 'group', path: '' } })}>
          <Icon n="folderPlus" />
        </button>
      </div>
      <nav class="tree" {...dropOn('')}>
        {app!.sessions.length || app!.groups.length ? (
          <Branch n={tree(hits, q ? [] : app!.groups)} depth={0} force={!!q} />
        ) : (
          <div class="side-empty">
            <p>{tr`Non hai ancora server.`}</p>
            <button class="btn main" onClick={moba}>{tr`Importa da MobaXterm`}</button>
            <button class="btn" onClick={() => set({ modal: { type: 'session' } })}>{tr`Aggiungi a mano`}</button>
          </div>
        )}
        {q && !hits.length && <p class="empty">{tr`Nessun server trovato`}</p>}
      </nav>
      <div class="side-foot">
        <button onClick={() => addTab({ kind: 'local', title: tr`Locale`, sub: tr`questo PC` })}>
          <Icon n="terminal" s={15} />
          {tr`Terminale locale`}
        </button>
        <button onClick={() => set({ modal: { type: 'vpn' } })}>
          <Icon n="shield" s={15} />
          VPN
          {app!.vpns.some(v => v.live.state === 'accesa') && (
            <b class="count">{app!.vpns.filter(v => v.live.state === 'accesa').length}</b>
          )}
        </button>
        <button onClick={() => set({ modal: { type: 'tunnels' } })}>
          <Icon n="tunnel" s={15} />
          {tr`Tunnel`}
          {app!.tunnels.some(t => t.live.state === 'attivo') && (
            <b class="count">{app!.tunnels.filter(t => t.live.state === 'attivo').length}</b>
          )}
        </button>
        <button onClick={() => set({ modal: { type: 'snippets' } })}>
          <Icon n="code" s={15} />
          {tr`Comandi salvati`}
        </button>
        <button onClick={() => set({ modal: { type: 'multi' } })}>
          <Icon n="send" s={15} />
          {tr`Invia a più server`}
        </button>
        <button onClick={moba}>
          <Icon n="import" s={15} />
          {tr`Importa da MobaXterm`}
        </button>
        <button onClick={() => set({ modal: { type: 'audit' } })}>
          <Icon n="list" s={15} />
          {tr`Registro AI`}
        </button>
        <button
          class="ver"
          title={tr`Versione, proprietario e licenze`}
          onClick={() => set({ modal: { type: 'info' } })}
        >
          <Icon n="info" s={15} />
          Plancia {app!.version}
        </button>
      </div>
    </aside>
  )
}
