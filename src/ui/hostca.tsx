/** The CAs that vouch for servers: the list and the window to add or change one. */
import { useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import type { HostCa } from '../shared/types'
import { Field, Modal } from './dialogs'
import { Icon } from './icons'
import { attempt, call, groupsOf, set, useUi } from './lib'

export function HostCaView() {
  const { app } = useUi(),
    [edit, setEdit] = useState<Partial<HostCa> | null>(null),
    groups = groupsOf(app!)
  if (edit) return <HostCaEditor ca={edit} done={() => setEdit(null)} />
  return (
    <Modal
      title={tr`CA dei server`}
      icon="shield"
      wide
      onClose={() => set({ modal: { type: 'settings', tab: 'security' } })}
      foot={
        <>
          <span class="grow" />
          <button class="btn main" onClick={() => setEdit({})}>{tr`Aggiungi CA`}</button>
        </>
      }
    >
      {app!.hostCas.length ? (
        <div class="rows">
          {[...app!.hostCas]
            .sort((a, b) => a.name.localeCompare(b.name, getLang()))
            .map(c => (
              <div class="trow" key={c.id}>
                <div class="grow">
                  <b>{c.name}</b>
                  <small>
                    {c.folder?.replaceAll('/', ' / ') || tr`Tutti i gruppi`} · {c.hosts}
                  </small>
                  {c.folder && !groups.includes(c.folder) && (
                    <small>
                      <span class="red-t">{tr`Questo gruppo non esiste più: la CA non conta`}</span>
                    </small>
                  )}
                </div>
                <button class="ib" title={tr`Modifica ${c.name}`} onClick={() => setEdit(c)}>
                  <Icon n="edit" s={14} />
                </button>
              </div>
            ))}
        </div>
      ) : (
        <p class="empty">{tr`Nessuna CA salvata: Plancia chiede conferma per ogni server`}</p>
      )}
    </Modal>
  )
}
function HostCaEditor({ ca, done }: { ca: Partial<HostCa>; done: () => void }) {
  const { app } = useUi(),
    [f, setF] = useState<any>({ name: '', publicKey: '', hosts: '', folder: '', ...ca }),
    [err, setErr] = useState(''),
    txt = (k: string) => ({ value: f[k], onInput: (e: any) => setF({ ...f, [k]: e.currentTarget.value }) })
  const save = async () => {
    try {
      if (await call('hostCaSave', f)) done()
    } catch (e: any) {
      setErr(e.message)
    }
  }
  return (
    <Modal
      title={ca.id ? tr`Modifica ${ca.name}` : tr`Aggiungi CA`}
      icon="shield"
      onClose={done}
      foot={
        <>
          {ca.id && (
            <button
              class="btn ghost red-t"
              onClick={() =>
                attempt(async () => {
                  await call('hostCaDelete', ca.id)
                  done()
                })
              }
            >{tr`Elimina`}</button>
          )}
          <span class="grow" />
          <button class="btn main" onClick={save}>{tr`Salva`}</button>
        </>
      }
    >
      <Field label={tr`Nome`}>
        <input autoFocus {...txt('name')} />
      </Field>
      <Field label={tr`Chiave pubblica della CA`}>
        <textarea rows={3} placeholder="ssh-ed25519 AAAA…" {...txt('publicKey')} />
      </Field>
      <Field
        label={tr`Per quali server`}
        hint={tr`Separati da virgola, per esempio *.example.com. Chi ha questa CA può garantire per tutti questi server: scrivi solo i suoi.`}
      >
        <textarea rows={2} placeholder="*.example.com, 10.0.0.*" {...txt('hosts')} />
      </Field>
      <Field
        label={tr`Gruppo`}
        hint={tr`Scegli un gruppo se altri clienti usano gli stessi indirizzi. Li distingue solo se ogni cliente ha la sua CA.`}
      >
        <select value={f.folder} onChange={e => setF({ ...f, folder: e.currentTarget.value })}>
          <option value="">{tr`Tutti i gruppi`}</option>
          {/* Its own group may be gone: it has to stay visible that the CA is not for all of them. */}
          {[...new Set([...groupsOf(app!), f.folder])].filter(Boolean).map(g => (
            <option value={g}>{g.replaceAll('/', ' / ')}</option>
          ))}
        </select>
      </Field>
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
