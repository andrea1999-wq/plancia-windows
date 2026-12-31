/** The tunnels: the list and the window to change one. */
import { useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import { Field, Modal } from './dialogs'
import { Icon } from './icons'
import { attempt, call, on, PublicTunnel, useUi } from './lib'

const KINDS = () => ({
  locale: [
    tr`Da qui al server`,
    tr`Apri su questo PC un servizio che vede solo il server (es. una pagina web interna).`,
  ],
  dinamico: [tr`Proxy`, tr`Fai passare il browser dal server: proxy SOCKS5 su questo PC.`],
  remoto: [tr`Dal server a qui`, tr`Il server raggiunge un servizio di questo PC o della tua rete.`],
})
function route(t: PublicTunnel, name: string) {
  return t.kind === 'dinamico'
    ? tr`127.0.0.1:${t.listenPort} → ${name} → ovunque`
    : t.kind === 'locale'
      ? `127.0.0.1:${t.listenPort} → ${name} → ${t.host}:${t.port}`
      : tr`${name}:${t.listenPort} → questo PC → ${t.host}:${t.port}`
}
export function Tunnels() {
  const { app } = useUi(),
    [edit, setEdit] = useState<any>(null),
    name = (id: string) => app!.sessions.find(s => s.id === id)?.name ?? '?'
  if (edit) return <TunnelEditor t={edit} done={() => setEdit(null)} />
  return (
    <Modal
      title={tr`Tunnel`}
      icon="tunnel"
      wide
      foot={
        <>
          <span class="muted grow">{tr`Ascoltano solo su questo PC, non sulla rete.`}</span>
          <button class="btn main" onClick={() => setEdit({ kind: 'locale' })}>{tr`Nuovo tunnel`}</button>
        </>
      }
    >
      {app!.tunnels.length ? (
        <div class="rows">
          {[...app!.tunnels]
            .sort((a, b) => a.name.localeCompare(b.name, getLang()))
            .map(t => {
              const on = t.live.state === 'attivo' || t.live.state === 'apre'
              return (
                <div class="trow" key={t.id}>
                  <button
                    class={'switch' + (on ? ' on' : '')}
                    role="switch"
                    aria-checked={on}
                    aria-label={`${on ? tr`Spegni` : tr`Accendi`} ${t.name}`}
                    onClick={() => attempt(() => call(on ? 'tunnelStop' : 'tunnelStart', t.id))}
                  >
                    <i />
                  </button>
                  <div class="grow">
                    <b>{t.name}</b>
                    <small>{route(t, name(t.sessionId))}</small>
                    {t.live.message && <small class={t.live.state === 'errore' ? 'red-t' : ''}>{t.live.message}</small>}
                  </div>
                  <span class={'tag ' + t.live.state}>
                    {t.live.state === 'attivo'
                      ? t.live.connections
                        ? tr`Attivo · ${t.live.connections} in uso`
                        : tr`Attivo`
                      : t.live.state === 'apre'
                        ? tr`Mi collego…`
                        : t.live.state === 'errore'
                          ? tr`Errore`
                          : tr`Spento`}
                  </span>
                  {t.kind === 'locale' && t.live.state === 'attivo' && (
                    <button class="ib" title={tr`Apri nel browser`} onClick={() => call('tunnelOpen', t.id)}>
                      <Icon n="globe" s={15} />
                    </button>
                  )}
                  <button class="ib" title={tr`Modifica ${t.name}`} onClick={() => setEdit(t)}>
                    <Icon n="edit" s={14} />
                  </button>
                </div>
              )
            })}
        </div>
      ) : (
        <p class="empty">{tr`Un tunnel ti porta a un servizio che vedi solo dal server, per esempio la pagina di una stampante dal cliente.`}</p>
      )}
    </Modal>
  )
}
function TunnelEditor({ t, done }: { t: any; done: () => void }) {
  const { app } = useUi(),
    [f, setF] = useState<any>({
      kind: 'locale',
      name: '',
      sessionId: '',
      listenPort: '',
      host: '',
      port: '',
      auto: false,
      ...t,
    }),
    [err, setErr] = useState(''),
    up = (p: any) => setF({ ...f, ...p }),
    txt = (k: string) => ({ value: f[k] ?? '', onInput: (e: any) => up({ [k]: e.currentTarget.value }) }),
    kind = f.kind as keyof ReturnType<typeof KINDS>
  const save = async (start: boolean) => {
    try {
      const id = await call<string>('tunnelSave', f)
      done()
      if (start) await attempt(() => call('tunnelStart', id))
    } catch (e: any) {
      setErr(e.message)
    }
  }
  return (
    <Modal
      title={t.id ? tr`Modifica tunnel` : tr`Nuovo tunnel`}
      icon="tunnel"
      onClose={done}
      foot={
        <>
          {t.id && (
            <button
              class="btn ghost red-t"
              onClick={() =>
                attempt(async () => {
                  await call('tunnelDelete', t.id)
                  done()
                })
              }
            >{tr`Elimina`}</button>
          )}
          <span class="grow" />
          <button class="btn" onClick={() => save(false)}>{tr`Salva`}</button>
          <button class="btn main" onClick={() => save(true)}>{tr`Salva e accendi`}</button>
        </>
      }
    >
      <div class="seg">
        {(Object.keys(KINDS) as (keyof ReturnType<typeof KINDS>)[]).map(k => (
          <button
            class={kind === k ? 'on' : ''}
            onClick={() => up({ kind: k, listenPort: k === 'dinamico' && !f.listenPort ? 1080 : f.listenPort })}
          >
            {KINDS()[k][0]}
          </button>
        ))}
      </div>
      <p class="muted">{KINDS()[kind][1]}</p>
      <Field label={tr`Passa dal server`}>
        <select value={f.sessionId} onChange={e => up({ sessionId: e.currentTarget.value })}>
          <option value="">{tr`Scegli…`}</option>
          {app!.sessions
            .filter(s => s.kind === 'ssh')
            .sort((a, b) => a.name.localeCompare(b.name, getLang()))
            .map(s => (
              <option value={s.id}>
                {s.name} ({s.host})
              </option>
            ))}
        </select>
      </Field>
      {kind !== 'dinamico' && (
        <div class="cols c3">
          <Field label={kind === 'locale' ? tr`Destinazione vista dal server` : tr`Destinazione vista da questo PC`}>
            <input placeholder={kind === 'locale' ? '192.168.1.50 o localhost' : 'localhost'} {...txt('host')} />
          </Field>
          <Field label={tr`Porta`}>
            <input inputMode="numeric" placeholder="443" {...txt('port')} />
          </Field>
        </div>
      )}
      <div class="cols">
        <Field
          label={kind === 'remoto' ? tr`Porta da aprire sul server` : tr`Porta su questo PC`}
          hint={kind === 'dinamico' ? tr`Nel browser: proxy SOCKS5, 127.0.0.1 e questa porta` : undefined}
        >
          <input inputMode="numeric" placeholder="8443" {...txt('listenPort')} />
        </Field>
        <Field label={tr`Nome`}>
          <input placeholder={tr`Facoltativo`} {...txt('name')} />
        </Field>
      </div>
      <label class="check">
        <input type="checkbox" checked={f.auto} onChange={e => up({ auto: e.currentTarget.checked })} />
        {tr`Accendi da solo quando sblocco Plancia`}
      </label>
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
