/** The same command on more servers. */
import { useEffect, useRef, useState } from 'preact/hooks'
import { tr } from '../shared/i18n'
import { classify } from '../shared/risk'
import { Modal } from './dialogs'
import { attempt, call, MultiResult, on, openSession, tint, tinted, toast, useUi } from './lib'
import { vars } from './snippets'
import { activeSsh, Backup, RISK } from './tools'

export function Multi({ command = '' }: { command?: string }) {
  const { app, tabs } = useUi(),
    open = tabs.filter(t => t.kind === 'ssh' && !t.inside && t.state === 'aperta'),
    [sel, pick] = useState<string[]>(() => {
      const t = activeSsh()
      return t ? [t.id] : []
    }),
    [cmd, setCmd] = useState(command),
    [bak, setBak] = useState(false),
    [res, setRes] = useState<Record<string, MultiResult>>({}),
    [run, setRun] = useState(''),
    now = useRef(''),
    setSel = (l: string[]) => {
      pick(l)
      setBak(false)
    }
  useEffect(() => on('multi', (m: MultiResult) => m.run === now.current && setRes(r => ({ ...r, [m.tabId]: m }))), [])
  const risk = classify(cmd),
    chosen = sel.filter(id => open.some(t => t.id === id)),
    busy = Object.values(res).some(r => r.state === 'corso'),
    closed = app!.sessions.filter(s => s.kind === 'ssh' && !open.some(t => t.sessionId === s.id))
  const of = (id: string) => {
      const s = app!.sessions.find(s => s.id === tabs.find(t => t.id === id)?.sessionId)
      return s && { folder: s.folder, at: `${s.host}:${s.port}` }
    },
    twin = (id: string) => open.find(t => t.id !== id && of(t.id)?.at === of(id)?.at)
  const groups = [...new Set(chosen.map(id => of(id)?.folder || tr`senza gruppo`))]
  // The send's name is created here: the first results arrive before the answer, and those of an old send must not be
  // mixed in.
  const go = () =>
    attempt(async () => {
      const id = (now.current = crypto.randomUUID())
      setRes({})
      setRun(id)
      setBak(false)
      try {
        await call('multi', chosen, cmd, bak, id)
      } catch (e) {
        setRun('')
        throw e
      }
    })
  return (
    <Modal
      title={tr`Invia a più server`}
      icon="send"
      wide
      foot={
        <>
          <span class="muted grow">
            {busy
              ? tr`In corso…`
              : run
                ? tr`Finito su ${Object.values(res).filter(r => r.state === 'fatto').length} di ${Object.keys(res).length}`
                : tr`Parte solo dove il terminale è libero`}
          </span>
          <button
            class={'btn ' + (risk === 'pericoloso' ? 'red' : 'main')}
            disabled={busy || !cmd.trim() || !!vars(cmd).length || !chosen.length || (risk === 'pericoloso' && !bak)}
            onClick={go}
          >{tr`Esegui su ${chosen.length} server`}</button>
        </>
      }
    >
      <div class="cols multi">
        <div>
          <div class="inline">
            <b class="grow">{tr`Server aperti`}</b>
            {open.length > 1 && (
              <button class="link" onClick={() => setSel(chosen.length === open.length ? [] : open.map(t => t.id))}>
                {chosen.length === open.length ? tr`Nessuno` : tr`Tutti`}
              </button>
            )}
          </div>
          <div class="picks">
            {open.map(t => (
              <label class="check">
                <input
                  type="checkbox"
                  checked={sel.includes(t.id)}
                  onChange={e => setSel(e.currentTarget.checked ? [...sel, t.id] : sel.filter(x => x !== t.id))}
                />
                <span>
                  {tint(app!, t.sessionId) && <i class="blob" style={tinted(tint(app!, t.sessionId))} />}
                  {t.title}
                  <small>{[t.sub, of(t.id)?.folder].filter(Boolean).join(' · ')}</small>
                  {twin(t.id) && <small class="red-t">{tr`Stesso indirizzo di ${twin(t.id)!.title}`}</small>}
                </span>
              </label>
            ))}
            {!open.length && <p class="muted">{tr`Nessun server SSH aperto.`}</p>}
          </div>
          {!!closed.length && (
            <select
              value=""
              onChange={e => {
                const s = closed.find(x => x.id === e.currentTarget.value)
                e.currentTarget.value = ''
                if (s) {
                  openSession(s)
                  toast(tr`Quando è collegato, riapri "Invia a più server"`)
                }
              }}
            >
              <option value="">{tr`Apri un altro server…`}</option>
              {closed.map(s => (
                <option value={s.id}>{s.name}</option>
              ))}
            </select>
          )}
          {groups.length > 1 && (
            <p class="hint red-t">{tr`Stai scegliendo server di gruppi diversi: ${groups.join(', ')}`}</p>
          )}
        </div>
        <div>
          <div class="inline">
            <b class="grow">{tr`Comando`}</b>
            {cmd.trim() && <span class={'risk ' + risk}>{RISK()[risk]}</span>}
            {!!app!.snippets.length && (
              <select
                value=""
                onChange={e => {
                  const c = app!.snippets.find(x => x.id === e.currentTarget.value)
                  e.currentTarget.value = ''
                  if (c) {
                    setCmd(c.command)
                    setBak(false)
                  }
                }}
              >
                <option value="">{tr`Comandi salvati…`}</option>
                {app!.snippets.map(c => (
                  <option value={c.id}>{c.name}</option>
                ))}
              </select>
            )}
          </div>
          <textarea
            class="mono"
            autoFocus
            rows={4}
            spellcheck={false}
            value={cmd}
            placeholder="uptime"
            onInput={e => {
              setCmd(e.currentTarget.value)
              setBak(false)
            }}
          />
          <Backup risk={risk} on={bak} set={setBak} />
          {!!vars(cmd).length && (
            <p class="hint">
              {tr`Sostituisci prima`}{' '}
              {vars(cmd)
                .map(v => `{{${v}}}`)
                .join(', ')}
            </p>
          )}
        </div>
      </div>
      {run && (
        <div class="results">
          {open
            .filter(t => res[t.id])
            .map(t => {
              const r = res[t.id]
              return (
                <section key={t.id}>
                  <header>
                    <i class={'dot ' + (r.state === 'fatto' ? 'aperta' : r.state === 'errore' ? 'chiusa' : 'apre')} />
                    <b class="grow">{t.title}</b>
                    <small>
                      {r.state === 'corso'
                        ? tr`In corso…`
                        : r.state === 'lungo'
                          ? tr`Ancora in corso: guarda la scheda`
                          : r.state === 'errore'
                            ? tr`Non partito`
                            : tr`Finito`}
                    </small>
                  </header>
                  {r.state !== 'corso' && <pre>{r.output.trim() || tr`(nessun testo)`}</pre>}
                </section>
              )
            })}
        </div>
      )}
    </Modal>
  )
}
