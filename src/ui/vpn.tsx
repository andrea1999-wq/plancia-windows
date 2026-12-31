/** The VPNs: the list, a new Headscale network, the window to change one. */
import { useState } from 'preact/hooks'
import { getLang, tr } from '../shared/i18n'
import { Field, Modal } from './dialogs'
import { Icon } from './icons'
import { addTab, attempt, call, on, PublicVpn, toast, useUi } from './lib'

export const importVpn = async () => {
  const r = await call('vpnImport')
  if (r)
    toast(
      r.removed.length
        ? tr`VPN importata. Tolte le parti che eseguono programmi o non servono: ${r.removed.join(', ')}`
        : 'VPN importata',
    )
  return r?.id as string | undefined
}
export const VPN_KIND = { wireguard: 'WireGuard', openvpn: 'OpenVPN', headscale: 'Headscale' }
export function VpnView() {
  const { app } = useUi(),
    [edit, setEdit] = useState<PublicVpn | null>(null),
    [add, setAdd] = useState(false),
    T = { spenta: tr`Spenta`, apre: tr`Mi collego…`, accesa: tr`Accesa`, errore: tr`Errore` }
  if (edit) return <VpnEditor v={edit} done={() => setEdit(null)} />
  if (add) return <HeadscaleNew done={() => setAdd(false)} />
  return (
    <Modal
      title="VPN"
      icon="shield"
      wide
      foot={
        <>
          <span class="muted grow">{tr`Si accendono da sole con le sessioni che le usano.`}</span>
          <button class="btn" onClick={() => setAdd(true)}>{tr`Aggiungi Headscale`}</button>
          <button class="btn main" onClick={() => attempt(importVpn)}>{tr`Importa profilo`}</button>
        </>
      }
    >
      {app!.vpns.length ? (
        <div class="rows">
          {[...app!.vpns]
            .sort((a, b) => a.name.localeCompare(b.name, getLang()))
            .map(v => {
              const s = v.live,
                on = s.state === 'accesa' || s.state === 'apre',
                n = app!.sessions.filter(x => x.vpnId === v.id).length
              return (
                <div class="trow" key={v.id}>
                  <button
                    class={'switch' + (on ? ' on' : '')}
                    role="switch"
                    aria-checked={on}
                    aria-label={`${on ? tr`Spegni` : tr`Accendi`} ${v.name}`}
                    onClick={() => attempt(() => call(on ? 'vpnStop' : 'vpnStart', v.id))}
                  >
                    <i />
                  </button>
                  <div class="grow">
                    <b>{v.name}</b>
                    <small>
                      {v.kind === 'wireguard'
                        ? tr`WireGuard, solo per Plancia`
                        : v.kind === 'headscale'
                          ? tr`Headscale, solo per Plancia`
                          : tr`OpenVPN, per tutto il PC`}{' '}
                      · {v.server}
                      {n ? ` · ${n === 1 ? tr`1 sessione` : tr`${n} sessioni`}` : ''}
                    </small>
                    {s.message && <small class={s.state === 'apre' ? '' : 'red-t'}>{s.message}</small>}
                  </div>
                  <span class={'tag ' + { accesa: 'attivo', apre: 'apre', errore: 'errore', spenta: '' }[s.state]}>
                    {T[s.state]}
                    {s.state === 'accesa' && s.uses ? tr` · ${s.uses} in uso` : ''}
                  </span>
                  <button class="ib" title={tr`Modifica ${v.name}`} onClick={() => setEdit(v)}>
                    <Icon n="edit" s={14} />
                  </button>
                </div>
              )
            })}
        </div>
      ) : (
        <p class="empty">{tr`Importa il file .conf di WireGuard o .ovpn di OpenVPN, oppure aggiungi il tuo Headscale. Poi scegli la VPN nella sessione.`}</p>
      )}
      {app!.vpns.some(v => v.kind === 'openvpn') && !app!.openvpn && (
        <p class="hint">
          {tr`Per le VPN OpenVPN serve il programma ufficiale, gratuito.`}{' '}
          <button
            type="button"
            class="link u"
            onClick={() =>
              addTab({
                kind: 'local',
                title: tr`Installa OpenVPN`,
                sub: app!.platform === 'win32' ? 'winget' : 'sudo',
                what: 'openvpn',
              })
            }
          >{tr`Installalo`}</button>
        </p>
      )}
    </Modal>
  )
}
const KEY_HINT = () =>
  tr`Con una chiave riutilizzabile ogni tuo dispositivo entra da solo. Senza, la prima volta si apre una pagina per approvarlo.`
function HeadscaleNew({ done }: { done: () => void }) {
  const [f, setF] = useState<any>({ server: '', password: '', name: '' }),
    [err, setErr] = useState(''),
    txt = (k: string) => ({ value: f[k], onInput: (e: any) => setF({ ...f, [k]: e.currentTarget.value }) })
  const save = async () => {
    try {
      const id = await call<string>('vpnHeadscale', f)
      done()
      attempt(() => call('vpnStart', id))
    } catch (e: any) {
      setErr(e.message)
    }
  }
  return (
    <Modal
      title={tr`Aggiungi Headscale`}
      icon="shield"
      onClose={done}
      foot={
        <>
          <span class="grow" />
          <button class="btn main" disabled={!f.server.trim()} onClick={save}>{tr`Collegati`}</button>
        </>
      }
    >
      <p class="muted">{tr`Plancia entra da sola nella tua rete Headscale. Vale solo per Plancia: non serve installare altro e il resto del PC non cambia.`}</p>
      <Field label={tr`Indirizzo del server`}>
        <input autoFocus placeholder="vpn.example.com" {...txt('server')} />
      </Field>
      <Field label={tr`Chiave di accesso (facoltativa)`} hint={KEY_HINT()}>
        <input type="password" {...txt('password')} />
      </Field>
      <Field label={tr`Nome`}>
        <input placeholder={tr`Facoltativo`} {...txt('name')} />
      </Field>
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
function VpnEditor({ v, done }: { v: PublicVpn; done: () => void }) {
  const [f, setF] = useState<any>({ ...v }),
    [err, setErr] = useState(''),
    txt = (k: string) => ({ value: f[k] ?? '', onInput: (e: any) => setF({ ...f, [k]: e.currentTarget.value }) })
  return (
    <Modal
      title={tr`Modifica VPN`}
      icon="shield"
      onClose={done}
      foot={
        <>
          <button
            class="btn ghost red-t"
            onClick={() =>
              attempt(async () => {
                await call('vpnDelete', v.id)
                done()
              })
            }
          >{tr`Elimina`}</button>
          <span class="grow" />
          <button
            class="btn main"
            onClick={() => call('vpnSave', f).then(done, e => setErr(e.message))}
          >{tr`Salva`}</button>
        </>
      }
    >
      <Field label={tr`Nome`}>
        <input {...txt('name')} />
      </Field>
      <p class="muted">
        {VPN_KIND[v.kind]} {tr`verso`} {v.server}
      </p>
      {v.login && (
        <div class="cols">
          <Field label={tr`Utente`} hint={tr`Vuoto = te lo chiede`}>
            <input {...txt('user')} />
          </Field>
          <Field
            label={tr`Password`}
            hint={
              v.hasPassword && f.password === undefined
                ? tr`Già salvata. Scrivi per cambiarla.`
                : tr`Vuota = te la chiede ogni volta`
            }
          >
            <input
              type="password"
              placeholder={v.hasPassword && f.password === undefined ? '••••••••' : ''}
              {...txt('password')}
            />
          </Field>
        </div>
      )}
      {v.kind === 'headscale' && (
        <Field
          label={tr`Chiave di accesso (facoltativa)`}
          hint={v.hasPassword && f.password === undefined ? tr`Già salvata. Scrivi per cambiarla.` : KEY_HINT()}
        >
          <input
            type="password"
            placeholder={v.hasPassword && f.password === undefined ? '••••••••' : ''}
            {...txt('password')}
          />
        </Field>
      )}
      {v.kind === 'openvpn' && (
        <label class="check">
          <input type="checkbox" checked={!!f.split} onChange={e => setF({ ...f, split: e.currentTarget.checked })} />
          {tr`Lascia internet fuori dalla VPN`}
          <small>{tr`Passano solo le reti del cliente, anche se il server vorrebbe tutto`}</small>
        </label>
      )}
      <label class="check">
        <input type="checkbox" checked={!!f.always} onChange={e => setF({ ...f, always: e.currentTarget.checked })} />
        {tr`Usa sempre la VPN`}
        <small>{tr`Di norma SSH e desktop remoto la saltano se il server risponde già, per esempio a casa, e la sua identità è quella salvata`}</small>
      </label>
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
