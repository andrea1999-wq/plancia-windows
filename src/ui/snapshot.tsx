import { useEffect, useRef, useState } from 'preact/hooks'
import { tr } from '../shared/i18n'
import {
  failed,
  type Guest,
  guestName,
  GUESTS,
  guests,
  snapName,
  snaps,
  snapsOf,
  snapshot,
  type Thin,
  thinL,
  trouble,
} from '../shared/panels'
import { Icon } from './icons'
import { ui } from './lib'
import type { Api } from './panels'

interface Found {
  api: Api
  g: Guest
  thin: Thin[]
  host: string
}
/** The machines of all the Proxmox servers connected now. */
async function search(pves: Api[]) {
  const all = await Promise.all(
      pves
        .map(async api => {
          const r = guests(await api.read(GUESTS, 30))
          return r.list
            .filter(g => !g.template)
            .map((g): Found => ({ api, g, thin: g.node === r.host ? r.thin : [], host: r.host }))
        })
        .map(p => p.catch((): Found[] => [])),
    ),
    seen = new Set<string>()
  return all.flat().filter(f => {
    const k = `${f.api.id}/${f.g.node}/${f.g.kind}/${f.g.id}/${f.g.name}`
    return !seen.has(k) && seen.add(k)
  })
}
/**
 * A Proxmox snapshot before a command that changes something. The machine is suggested only when the name in the prompt
 * is exactly its own: when in doubt the user chooses.
 */
export function SnapFirst({
  pves,
  tabId,
  place = '',
  done,
}: {
  pves: () => Promise<Api[]>
  tabId?: string
  place?: string
  done: () => void
}) {
  const [l, setL] = useState<Found[] | null>(null),
    [pick, setPick] = useState(-1),
    [busy, setBusy] = useState(false),
    alive = useRef(true)
  useEffect(
    () => () => {
      alive.current = false
    },
    [],
  )
  const here = /@([\w-]+)/.exec(place)?.[1].toLowerCase(),
    look = async () => {
      setBusy(true)
      const r = await pves().then(search, (): Found[] => [])
      if (!alive.current) return
      const m = r.flatMap((f, i) => (here && f.g.name.toLowerCase().split('.')[0] === here ? [i] : []))
      setL(r)
      setPick(m.length === 1 ? m[0] : -1)
      setBusy(false)
    }
  // The server that receives the command can't guarantee by itself that it has a restore point: the tick stays with the
  // user.
  const target = ui.tabs.find(t => t.id === tabId)?.sessionId,
    self = (a: Api) => a.id === tabId || (!!target && a.server === target)
  const make = async ({ api, g }: Found) => {
    try {
      const name = snapName(),
        o = await api.act(snapshot(g, name, tr`Prima di un comando dato da Plancia`))
      if (!o) return
      const e = failed(o)
      if (e) throw new Error(e)
      // It isn't enough for the job to say "OK": the snapshot must really appear in the machine's list.
      const seen = await api.read(snapsOf(g), 60)
      if (seen.code !== 0) throw new Error(trouble(seen))
      if (!snaps(seen).some(s => s.name === name))
        throw new Error(tr`Proxmox dice di aver creato lo snapshot ${name}, ma nell'elenco non c'è`)
      api.toast(tr`Snapshot ${name} di ${guestName(g)} creato`)
      if (alive.current) {
        setL(null)
        if (!self(api)) done()
        else
          api.toast(
            tr`Lo snapshot lo conferma lo stesso server su cui parte il comando: controllalo tu e metti la spunta a mano`,
          )
      }
    } catch (e: any) {
      api.toast(e.message, true)
    }
  }
  if (!l)
    return (
      <button type="button" class="link u snap1" disabled={busy} onClick={() => void look()}>
        <Icon n="camera" s={14} />
        {busy ? tr`Cerco la macchina su Proxmox…` : tr`Fai prima uno snapshot`}
      </button>
    )
  if (!l.length)
    return <p class="hint">{tr`Nessun Proxmox collegato: apri prima la sessione del nodo che ospita questo server.`}</p>
  const f = l[pick],
    own = l.some(x => x.api.id === tabId && x.host.toLowerCase() === here)
  return (
    <div class="snap1">
      <div class="inline">
        <select value={pick} aria-label={tr`Macchina`} onChange={e => setPick(Number(e.currentTarget.value))}>
          <option value={-1}>{tr`Scegli la macchina…`}</option>
          {l.map((x, i) => (
            <option value={i}>
              {guestName(x.g)} · {x.api.name}
            </option>
          ))}
        </select>
        <button
          type="button"
          class="btn"
          disabled={!f || busy}
          onClick={() => {
            setBusy(true)
            void make(f).finally(() => {
              if (alive.current) setBusy(false)
            })
          }}
        >
          {busy ? tr`Un momento…` : tr`Crea snapshot`}
        </button>
      </div>
      {own && (
        <p class="hint red-t">{tr`Questo comando parte sul Proxmox stesso: lo snapshot protegge solo la macchina che scegli, non il nodo.`}</p>
      )}
      {f?.thin.some(t => thinL(t)) && (
        <p class="hint red-t">{tr`Lo spazio dei dischi virtuali è quasi finito e lo snapshot ne usa ancora.`}</p>
      )}
    </div>
  )
}
