/** The commands kept to reuse them, with their values to fill in. */
import { useMemo, useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import { classify } from '../shared/risk'
import { Field, Modal } from './dialogs'
import { Icon } from './icons'
import { activate, attempt, call, set, Snippet, ui, useUi } from './lib'
import { pves } from './mon'
import { SnapFirst } from './snapshot'
import { Backup, close } from './tools'

/** {{name}} in the command = a value to ask for every time. */
export const vars = (c: string) => [...new Set([...c.matchAll(/\{\{\s*([^{}\n]{1,40}?)\s*\}\}/g)].map(m => m[1]))]
const fill = (c: string, v: Record<string, string>) =>
  c.replace(/\{\{\s*([^{}\n]{1,40}?)\s*\}\}/g, (_m, k) => v[k] ?? '')
export function Snippets({ tabId }: { tabId?: string }) {
  const { app, tabs } = useUi(),
    tab = tabs.find(t => t.id === tabId && t.state === 'aperta'),
    [q, setQ] = useState(''),
    [edit, setEdit] = useState<any>(null),
    [use, setUse] = useState<Snippet | null>(null)
  const list = useMemo(() => {
    const m = new Map<string, Snippet[]>()
    for (const c of app!.snippets
      .filter(c => `${c.name} ${c.folder} ${c.command}`.toLowerCase().includes(q.toLowerCase()))
      .sort((a, b) => a.name.localeCompare(b.name, getLang())))
      m.set(c.folder, [...(m.get(c.folder) ?? []), c])
    return [...m].sort((a, b) => a[0].localeCompare(b[0], getLang()))
  }, [app, q])
  if (edit) return <SnippetEditor c={edit} done={() => setEdit(null)} />
  if (use) return <UseSnippet c={use} tabId={tab?.id} back={() => setUse(null)} />
  return (
    <Modal
      title={tr`Comandi salvati`}
      icon="code"
      wide
      foot={
        <>
          <span class="muted grow">{tab ? tr`Da usare su ${tab.title}` : tr`Apri un server per usarli`}</span>
          <button class="btn main" onClick={() => setEdit({})}>{tr`Nuovo comando`}</button>
        </>
      }
    >
      {!!app!.snippets.length && (
        <input class="filter" placeholder={tr`Cerca un comando`} value={q} onInput={e => setQ(e.currentTarget.value)} />
      )}
      <div class="rows">
        {list.map(([g, l]) => (
          <>
            {g && <h3>{g}</h3>}
            {l.map(c => (
              <div class="trow" key={c.id}>
                <button class="hit" onClick={() => setUse(c)}>
                  <b>{c.name}</b>
                  <code>{c.command.split('\n').slice(0, 2).join(' ⏎ ')}</code>
                </button>
                <button class="ib" title={tr`Modifica ${c.name}`} onClick={() => setEdit(c)}>
                  <Icon n="edit" s={14} />
                </button>
              </div>
            ))}
          </>
        ))}
      </div>
      {!list.length && (
        <p class="empty">
          {q
            ? tr`Nessun comando trovato`
            : tr`Salva i comandi che scrivi spesso. Con {{nome}} lasci uno spazio da riempire ogni volta.`}
        </p>
      )}
    </Modal>
  )
}
function SnippetEditor({ c, done }: { c: any; done: () => void }) {
  const { app } = useUi(),
    [f, setF] = useState<any>({ name: '', folder: '', command: '', ...c }),
    [err, setErr] = useState(''),
    txt = (k: string) => ({ value: f[k], onInput: (e: any) => setF({ ...f, [k]: e.currentTarget.value }) })
  return (
    <Modal
      title={c.id ? tr`Modifica comando` : tr`Nuovo comando`}
      icon="code"
      onClose={done}
      foot={
        <>
          {c.id && (
            <button
              class="btn ghost red-t"
              onClick={() =>
                attempt(async () => {
                  await call('snippetDelete', c.id)
                  done()
                })
              }
            >{tr`Elimina`}</button>
          )}
          <span class="grow" />
          <button
            class="btn main"
            onClick={() => call('snippetSave', f).then(done, e => setErr(e.message))}
          >{tr`Salva`}</button>
        </>
      }
    >
      <Field label={tr`Comando`} hint={tr`{{nome}} = valore da chiedere ogni volta. Non scriverci password.`}>
        <textarea
          class="mono"
          rows={4}
          spellcheck={false}
          placeholder={tr`systemctl status {{servizio}}`}
          {...txt('command')}
        />
      </Field>
      <div class="cols">
        <Field label={tr`Nome`}>
          <input placeholder={tr`Stato di un servizio`} {...txt('name')} />
        </Field>
        <Field label={tr`Gruppo`}>
          <input list="grp" {...txt('folder')} />
          <datalist id="grp">
            {[...new Set(app!.snippets.map(x => x.folder).filter(Boolean))].map(x => (
              <option value={x} />
            ))}
          </datalist>
        </Field>
      </div>
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
function UseSnippet({ c, tabId, back }: { c: Snippet; tabId?: string; back: () => void }) {
  const names = vars(c.command),
    [v, setV] = useState<Record<string, string>>({}),
    [bak, setBak] = useState(false),
    cmd = fill(c.command, v),
    risk = classify(cmd),
    full = names.every(n => v[n]?.trim())
  const send = (run: boolean) =>
    attempt(async () => {
      const t = (window as any).__terms[tabId!]
      if (run) await call('write', tabId, cmd.replace(/\n/g, '\r') + '\r')
      else t.paste(cmd)
      close()
      activate(tabId!)
      t.focus()
    })
  return (
    <Modal
      title={c.name}
      icon="code"
      onClose={back}
      foot={
        <>
          <button
            class="btn"
            disabled={!full}
            onClick={() => set({ modal: { type: 'multi', command: cmd } })}
          >{tr`Su più server…`}</button>
          <span class="grow" />
          {tabId && (
            <>
              <button class="btn" disabled={!full} onClick={() => send(false)}>{tr`Solo scrivi`}</button>
              <button
                class={'btn ' + (risk === 'pericoloso' ? 'red' : 'main')}
                disabled={!full || (risk === 'pericoloso' && !bak)}
                onClick={() => send(true)}
              >{tr`Esegui`}</button>
            </>
          )}
        </>
      }
    >
      {names.map((n, i) => (
        <Field label={n}>
          <input autoFocus={!i} value={v[n] ?? ''} onInput={e => setV({ ...v, [n]: e.currentTarget.value })} />
        </Field>
      ))}
      <pre class="cmd">{cmd}</pre>
      <Backup risk={risk} on={bak} set={setBak} />
      {tabId && risk !== 'lettura' && !bak && (
        <SnapFirst pves={pves} tabId={tabId} place={ui.tabs.find(t => t.id === tabId)?.sub} done={() => setBak(true)} />
      )}
      {!tabId && <p class="muted">{tr`Per usarlo qui, apri prima un server.`}</p>}
    </Modal>
  )
}
