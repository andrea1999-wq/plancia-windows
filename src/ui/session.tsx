/** The windows to create and change a session or a group. */
import { useEffect, useState } from 'preact/hooks'
import { COLORS, folderColor, tintOf } from '../shared/colors'
import { tr } from '../shared/i18n'
import { close, Field, Modal } from './dialogs'
import { Icon } from './icons'
import { available, type Kind, kindOf } from './kinds'
import { addTab, attempt, call, groupsOf, openSession, PublicSession, RDP_SIZES, tinted, toast, useUi } from './lib'
import { StepCaEditor } from './stepca'
import { importVpn, VPN_KIND } from './vpn'

export function SessionEditor({ session: s = {} }: { session?: Partial<PublicSession> }) {
  const { app } = useUi(),
    [f, setF] = useState<any>({
      kind: 'ssh',
      auth: 'password',
      port: 22,
      name: '',
      folder: '',
      host: '',
      user: '',
      ...s,
    }),
    [err, setErr] = useState(''),
    [ports, setPorts] = useState<string[]>([]),
    [distros, setDistros] = useState<string[]>([]),
    // Which step-ca entry is being changed: '' = a new one.
    [stepCa, setStepCa] = useState<string | null>(null)
  const up = (p: any) => setF({ ...f, ...p }),
    txt = (k: string) => ({ value: f[k] ?? '', onInput: (e: any) => up({ [k]: e.currentTarget.value }) }),
    kind = f.kind as Kind,
    is = (...k: Kind[]) => k.includes(kind),
    rdp = is('rdp'),
    ssh = is('ssh', 'sftp', 'mosh'),
    folders = groupsOf(app!),
    key = f.auth === 'key' && ssh ? app!.keys.find(k => k.id === f.keyId) : undefined,
    certFile = key && app!.settings.certFiles?.[key.id],
    [more, setMore] = useState(!!(s.legacy || s.x11 || s.noClip || s.tmux || s.mac || key?.stepCa)),
    K = kindOf(kind)
  const all = available(app!.platform),
    secret = is('s3') ? tr`Chiave segreta` : tr`Password`,
    open = K.clear || (is('ftp') && f.tls === 'none') || (is('s3') && f.tls === 'none')
  useEffect(() => {
    if (kind === 'seriale') void call('serialPorts').then(setPorts, () => {})
    if (kind === 'wsl') void call('wslList').then(setDistros, () => {})
  }, [kind])
  const save = async (connect: boolean) => {
    try {
      const id = await call<string>('sessionSave', f)
      close()
      if (connect) {
        const n = (await call('state')).sessions.find((x: PublicSession) => x.id === id)
        if (n) openSession(n)
      }
    } catch (e: any) {
      setErr(e.message)
    }
  }
  const pick = (k: Kind) =>
    up({
      kind: k,
      port: kindOf(k).port,
      auth: 'password',
      tls: undefined,
      host: k === 'seriale' || kind === 'seriale' || k === 'wsl' || kind === 'wsl' ? '' : f.host,
    })
  const setup = (what: string, name: string) => (
    <button
      type="button"
      class="link u"
      onClick={() => {
        addTab({ kind: 'local', title: tr`Installa ${name}`, sub: app!.platform === 'win32' ? 'winget' : 'sudo', what })
      }}
    >{tr`Installalo`}</button>
  )
  if (stepCa !== null) {
    // A connection uses the VPN of the first bridge server, if it has one: only there may the CA answer.
    let first = f
    for (let i = 0; i < 5 && first.jumpId; i++) first = app!.sessions.find(x => x.id === first.jumpId) ?? {}
    return (
      <StepCaEditor
        ca={app!.keys.find(k => k.id === stepCa)}
        vpnId={first.vpnId || f.vpnId}
        done={id => {
          setStepCa(null)
          if (id !== undefined) up(id ? { auth: 'key', keyId: id } : { auth: 'password', keyId: '' })
        }}
      />
    )
  }
  return (
    <Modal
      title={s.id ? tr`Modifica sessione` : tr`Nuova sessione`}
      icon={K.icon}
      foot={
        <>
          {s.id && (
            <button
              class="btn ghost red-t"
              onClick={() =>
                attempt(async () => {
                  await call('sessionDelete', s.id)
                  close()
                  toast(tr`Sessione eliminata`)
                })
              }
            >{tr`Elimina`}</button>
          )}
          <span class="grow" />
          <button class="btn" onClick={() => save(false)}>{tr`Salva`}</button>
          <button class="btn main" onClick={() => save(true)}>{tr`Salva e collega`}</button>
        </>
      }
    >
      <div class="kinds" role="radiogroup" aria-label={tr`Tipo di sessione`}>
        {all.map(k => (
          <button
            role="radio"
            aria-checked={kind === k}
            class={kind === k ? 'on' : ''}
            onClick={() => {
              if (k !== kind) pick(k)
            }}
          >
            <Icon n={kindOf(k).icon} s={16} />
            {kindOf(k).name()}
          </button>
        ))}
      </div>
      {is('browser') ? (
        <Field label={tr`Indirizzo della pagina`}>
          <input autoFocus placeholder="https://192.168.1.10:8006" {...txt('url')} />
        </Field>
      ) : is('wsl') ? (
        <Field label={tr`Distribuzione`}>
          <select value={f.host === 'wsl' ? '' : f.host} onChange={e => up({ host: e.currentTarget.value })}>
            <option value="">{tr`Predefinita`}</option>
            {[...new Set([...distros, f.host])]
              .filter(d => d && d !== 'wsl')
              .map(d => (
                <option value={d}>{d}</option>
              ))}
          </select>
        </Field>
      ) : is('seriale') ? (
        <>
          <div class="cols">
            <Field
              label={tr`Porta seriale`}
              hint={ports.length ? undefined : tr`Nessuna porta trovata: collega il cavo o scrivi il nome`}
            >
              <input
                autoFocus
                list="seriali"
                placeholder={app!.platform === 'win32' ? 'COM3' : '/dev/ttyUSB0'}
                {...txt('host')}
              />
              <datalist id="seriali">
                {ports.map(p => (
                  <option value={p} />
                ))}
              </datalist>
            </Field>
            <Field label={tr`Velocità`}>
              <input
                list="baud"
                inputMode="numeric"
                value={f.baud ?? 115200}
                onInput={e => up({ baud: e.currentTarget.value })}
              />
              <datalist id="baud">
                {[9600, 19200, 38400, 57600, 115200].map(b => (
                  <option value={b} />
                ))}
              </datalist>
            </Field>
          </div>
          <div class="cols">
            <Field label={tr`Formato`}>
              <select value={f.line ?? '8N1'} onChange={e => up({ line: e.currentTarget.value })}>
                {[...new Set(['8N1', '7E1', '7O1', '8E1', '8O1', '8N2', f.line ?? '8N1'])].map(l => (
                  <option value={l}>{l}</option>
                ))}
              </select>
            </Field>
            <Field label={tr`Controllo di flusso`}>
              <select value={f.flow ?? ''} onChange={e => up({ flow: e.currentTarget.value })}>
                <option value="">{tr`Nessuno`}</option>
                <option value="rts">RTS/CTS</option>
                <option value="xon">XON/XOFF</option>
              </select>
            </Field>
          </div>
        </>
      ) : (
        <div class="cols c3">
          <Field label={tr`Server`}>
            <input
              autoFocus
              placeholder={is('s3') ? 's3.eu-central-1.amazonaws.com' : tr`192.168.1.10 o nome`}
              {...txt('host')}
            />
          </Field>
          <Field label={tr`Porta`}>
            <input inputMode="numeric" {...txt('port')} />
          </Field>
        </div>
      )}
      <div class="cols">
        <Field label={tr`Nome`}>
          <input placeholder={tr`Come lo vuoi chiamare`} {...txt('name')} />
        </Field>
        <Field label={tr`Gruppo`} hint={tr`Usa / per i sottogruppi`}>
          <input list="dirs" placeholder={tr`es. Lavoro, Casa, Italia`} {...txt('folder')} />
          <datalist id="dirs">
            {folders.map(x => (
              <option value={x} />
            ))}
          </datalist>
        </Field>
      </div>
      {!is('xdmcp', 'browser', 'seriale') && (
        <div class="cols">
          <Field
            label={is('s3') ? tr`Chiave di accesso` : is('vnc', 'wsl') ? tr`Utente (facoltativo)` : tr`Utente`}
            hint={is('ftp') && !f.user ? tr`Vuoto = accesso anonimo` : undefined}
          >
            <input {...txt('user')} />
          </Field>
          {rdp && (
            <Field label={tr`Dominio (facoltativo)`}>
              <input {...txt('domain')} />
            </Field>
          )}
          {ssh && (
            <Field label={tr`Accesso con`}>
              <select value={f.auth} onChange={e => up({ auth: e.currentTarget.value })}>
                <option value="password">{tr`Password`}</option>
                <option value="key">{tr`Chiave SSH`}</option>
                <option value="agent">{app!.platform === 'win32' ? tr`Agente SSH di Windows` : tr`Agente SSH`}</option>
              </select>
            </Field>
          )}
          {is('ftp') && (
            <Field label={tr`Cifratura`}>
              <select
                value={f.tls ?? ''}
                onChange={e => {
                  const v = e.currentTarget.value
                  up({
                    tls: v,
                    port:
                      v === 'implicit' && Number(f.port) === 21
                        ? 990
                        : v !== 'implicit' && Number(f.port) === 990
                          ? 21
                          : f.port,
                  })
                }}
              >
                <option value="">{tr`Automatica (FTPS)`}</option>
                <option value="implicit">{tr`FTPS implicito`}</option>
                <option value="none">{tr`Nessuna`}</option>
              </select>
            </Field>
          )}
          {is('s3') && (
            <Field label={tr`Cifratura`}>
              <select
                value={f.tls ?? ''}
                onChange={e => {
                  const v = e.currentTarget.value
                  up({ tls: v, port: v && Number(f.port) === 443 ? 80 : !v && Number(f.port) === 80 ? 443 : f.port })
                }}
              >
                <option value="">HTTPS</option>
                <option value="none">{tr`Nessuna`} (HTTP)</option>
              </select>
            </Field>
          )}
        </div>
      )}
      {is('s3') && (
        <div class="cols">
          <Field label={tr`Regione (facoltativa)`}>
            <input placeholder="eu-central-1" {...txt('region')} />
          </Field>
          <Field label={tr`Bucket (facoltativo)`} hint={tr`Vuoto = li mostra tutti`}>
            <input {...txt('bucket')} />
          </Field>
        </div>
      )}
      {f.auth === 'key' && ssh && (
        <Field label={tr`Chiave`}>
          <div class="inline">
            <select value={f.keyId ?? ''} onChange={e => up({ keyId: e.currentTarget.value })}>
              <option value="">{tr`Scegli…`}</option>
              {app!.keys.map(k => (
                <option value={k.id}>{k.name}</option>
              ))}
            </select>
            <button
              class="btn"
              onClick={() =>
                attempt(async () => {
                  const id = await call('keyImport')
                  if (id) up({ keyId: id })
                })
              }
            >{tr`Importa…`}</button>
          </div>
        </Field>
      )}
      {key && !key.stepCa && (
        <Field
          label={tr`Certificato (facoltativo)`}
          hint={
            key.certificate && !certFile
              ? tr`Qui c'è solo la copia salvata. Se il certificato viene rinnovato su questo PC, scegli il file.`
              : tr`Il file -cert.pub firmato dalla tua CA. Plancia lo rilegge a ogni connessione.`
          }
        >
          <div class="inline">
            <input
              readOnly
              placeholder={tr`Nessuno`}
              title={certFile}
              value={certFile ? certFile.split(/[\\/]/).at(-1) : key.certificate ? tr`Copia nell'archivio` : ''}
            />
            <button
              class="btn"
              onClick={() => attempt(() => call('keyCertificate', key.id, false))}
            >{tr`Scegli…`}</button>
            {(certFile || key.certificate) && (
              <button
                class="btn"
                onClick={() => attempt(() => call('keyCertificate', key.id, true))}
              >{tr`Togli`}</button>
            )}
          </div>
        </Field>
      )}
      {f.auth !== 'agent' &&
        (!key?.stepCa || s.hasPassword || f.password) &&
        !is('rsh', 'wsl', 'xdmcp', 'browser', 'seriale') && (
          <Field
            label={secret}
            hint={
              s.hasPassword && f.password === undefined
                ? tr`Già salvata. Scrivi per cambiarla.`
                : tr`Vuota = te la chiede ogni volta`
            }
          >
            <div class="inline">
              <input
                type="password"
                placeholder={s.hasPassword && f.password === undefined ? '••••••••' : ''}
                {...txt('password')}
              />
              {s.hasPassword && f.password !== '' && (
                <button class="btn" onClick={() => up({ password: '' })}>{tr`Dimentica`}</button>
              )}
            </div>
          </Field>
        )}
      {rdp && (
        <Field label={tr`Risoluzione`}>
          <select value={f.size ?? ''} onChange={e => up({ size: e.currentTarget.value })}>
            <option value="">{tr`Automatica, segue la finestra`}</option>
            {RDP_SIZES.map(v => (
              <option value={v}>{v.replace('x', ' × ')}</option>
            ))}
          </select>
        </Field>
      )}
      {open && !f.jumpId && !f.vpnId && (
        <p class="hint">{tr`Viaggia senza cifratura: fuori da una rete fidata usa una VPN o un server ponte.`}</p>
      )}
      {is('mosh') && (
        <p class="hint">
          {app!.platform === 'win32' ? (
            tr`Serve mosh sul server e dentro WSL.`
          ) : (
            <>
              {tr`Serve mosh sul server e su questo PC.`} {setup('mosh', 'Mosh')}
            </>
          )}
        </p>
      )}
      {is('xdmcp') && app!.platform !== 'win32' && (
        <p class="hint">
          {tr`Usa Xephyr.`} {setup('xephyr', 'Xephyr')}
        </p>
      )}
      {!is('wsl', 'seriale') && (
        <Field label="VPN" hint={f.vpnId ? tr`Plancia l'accende solo se serve e la spegne da sola` : undefined}>
          <div class="inline">
            <select value={f.vpnId ?? ''} onChange={e => up({ vpnId: e.currentTarget.value })}>
              <option value="">{tr`Nessuna`}</option>
              {app!.vpns.map(v => (
                <option value={v.id}>
                  {v.name} ({VPN_KIND[v.kind]})
                </option>
              ))}
            </select>
            <button
              class="btn"
              onClick={() =>
                attempt(async () => {
                  const id = await importVpn()
                  if (id) up({ vpnId: id })
                })
              }
            >{tr`Importa…`}</button>
          </div>
        </Field>
      )}
      {!is('wsl', 'seriale', 'mosh', 'xdmcp') && (
        <Field
          label={tr`Passa prima da un altro server SSH`}
          hint={tr`Solo se questo server si raggiunge unicamente da un altro (server ponte)`}
        >
          <select value={f.jumpId ?? ''} onChange={e => up({ jumpId: e.currentTarget.value })}>
            <option value="">{tr`No, collegati direttamente`}</option>
            {app!.sessions
              .filter(x => x.kind === 'ssh' && x.id !== s.id)
              .map(x => (
                <option value={x.id}>
                  {x.name} ({x.host})
                </option>
              ))}
          </select>
        </Field>
      )}
      {(ssh || rdp || is('vnc')) && (
        <details class="more" open={more}>
          <summary>{tr`Altre opzioni`}</summary>
          {is('ssh') && (
            <>
              <label class="check">
                <input type="checkbox" checked={!!f.x11} onChange={e => up({ x11: e.currentTarget.checked })} />
                {tr`Mostra le finestre grafiche del server (X11)`}
              </label>
              {f.x11 && app!.platform !== 'win32' && (
                <p class="hint">
                  {app!.x11
                    ? tr`Solo per server di cui ti fidi: potrà vedere le altre finestre X11 e gli appunti di questo PC`
                    : tr`Su questo PC non trovo uno schermo X11 (DISPLAY).`}
                </p>
              )}
              {f.x11 && app!.platform === 'win32' && (
                <label class="check sub">
                  <input
                    type="checkbox"
                    checked={!!f.x11Clipboard}
                    onChange={e => up({ x11Clipboard: e.currentTarget.checked })}
                  />
                  {tr`Condividi gli appunti con quelle finestre`}
                  <small>{tr`Il server potrà leggere quello che copi, password comprese`}</small>
                </label>
              )}
              {f.x11 && app!.platform === 'win32' && !app!.x11 && (
                <p class="hint">
                  {tr`Serve VcXsrv, gratuito.`} {setup('vcxsrv', 'VcXsrv')}
                </p>
              )}
            </>
          )}
          {is('ssh') && (
            <label class="check">
              <input type="checkbox" checked={!!f.tmux} onChange={e => up({ tmux: e.currentTarget.checked })} />
              {tr`Riprendi se cade la linea`}
              <small>{tr`Usa tmux sul server: se la linea cade o chiudi la scheda, i programmi restano accesi e li ritrovi quando riapri. Per finire davvero scrivi exit. Per selezionare con il mouse tieni premuto Maiusc. Lì dentro l'AI non può dare comandi.`}</small>
            </label>
          )}
          {!ssh && (
            <label class="check">
              <input type="checkbox" checked={!f.noClip} onChange={e => up({ noClip: !e.currentTarget.checked })} />
              {tr`Condividi gli appunti`}
              <small>
                {rdp
                  ? tr`Il server potrà leggere quello che copi, password comprese`
                  : tr`Quello che copi qui parte solo quando incolli nel desktop remoto`}
              </small>
            </label>
          )}
          {!is('vnc') && (
            <label class="check">
              <input type="checkbox" checked={!!f.legacy} onChange={e => up({ legacy: e.currentTarget.checked })} />
              {tr`Permetti cifrature vecchie`}
              <small class="hint">
                {rdp
                  ? tr`Solo per Windows fino a 8.1 / Server 2012 R2, sconsigliato`
                  : tr`Solo per switch e apparati datati (SHA-1, CBC), sconsigliato`}
              </small>
            </label>
          )}
          {ssh && (
            <Field
              label={tr`Certificato da step-ca`}
              hint={tr`Plancia chiede alla tua CA un certificato di breve durata ogni volta che serve.`}
            >
              <div class="inline">
                <select
                  value={key?.stepCa ? key.id : ''}
                  onChange={e => {
                    const id = e.currentTarget.value
                    up({ auth: id ? 'key' : 'password', keyId: id })
                  }}
                >
                  <option value="">{tr`No`}</option>
                  {app!.keys
                    .filter(k => k.stepCa)
                    .map(k => (
                      <option value={k.id}>
                        {k.name} · {k.stepCa!.url.replace('https://', '')}
                      </option>
                    ))}
                </select>
                <button
                  class="btn"
                  onClick={() => {
                    setMore(true)
                    setStepCa(key?.stepCa ? key.id : '')
                  }}
                >
                  {key?.stepCa ? tr`Modifica` : tr`Configura…`}
                </button>
              </div>
            </Field>
          )}
          <Field
            label={tr`Indirizzo MAC, per accenderlo da spento`}
            hint={tr`Wake-on-LAN: va attivato nel BIOS. Il segnale parte da questo PC, o dal server ponte se ce n'è uno.`}
          >
            <input placeholder="aa:bb:cc:dd:ee:ff" {...txt('mac')} />
          </Field>
        </details>
      )}
      <Field label={tr`Note`}>
        <textarea rows={2} {...txt('notes')} />
      </Field>
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}

const hueName = (c: string) =>
  (
    ({
      rosso: tr`Rosso`,
      arancio: tr`Arancio`,
      giallo: tr`Giallo`,
      verde: tr`Verde`,
      acqua: tr`Acqua`,
      blu: tr`Blu`,
      viola: tr`Viola`,
      rosa: tr`Rosa`,
    }) as Record<string, string>
  )[c]
/** The colours to choose from. `above`: the one it has without choosing. */
export function Hues({ value, above, onPick }: { value: string; above?: string; onPick: (c: string) => void }) {
  const own = value.startsWith('#')
  return (
    <div class="hues" role="radiogroup" aria-label={tr`Colore`}>
      {['', ...Object.keys(COLORS)].map(c => (
        <button
          type="button"
          role="radio"
          aria-checked={value === c}
          title={c ? hueName(c) : above ? tr`Come il gruppo che lo contiene` : tr`Nessuno`}
          class={c ? '' : 'none'}
          style={tinted(tintOf(c) ?? above)}
          onClick={() => onPick(c)}
        />
      ))}
      {/* The system's own colour chooser. */}
      <label class={own ? 'own on' : 'own'} title={tr`Un colore a scelta`} style={tinted(own ? value : undefined)}>
        <input
          type="color"
          aria-label={tr`Un colore a scelta`}
          value={tintOf(value) ?? above ?? '#3e7bfa'}
          onInput={e => onPick(e.currentTarget.value)}
          // Chosen again, the same colour is no change.
          onClick={e => {
            if (!own) onPick(e.currentTarget.value)
          }}
        />
        {!own && <Icon n="plus" s={13} />}
      </label>
    </div>
  )
}
export function GroupEditor({ path, parent = '' }: { path: string; parent?: string }) {
  const { app } = useUi(),
    up = (p: string) => p.split('/').slice(0, -1).join('/'),
    [name, setName] = useState(path.split('/').at(-1)!),
    [into, setInto] = useState(path ? up(path) : parent),
    [err, setErr] = useState(''),
    [color, setColor] = useState(app!.colors[path] ?? ''),
    above = folderColor(app!.colors, into)
  const save = () =>
    call('groupSave', path, name.trim() && `${into}/${name}`, color || (path ? '' : null)).then(close, e =>
      setErr(e.message),
    )
  return (
    <Modal
      title={path ? tr`Modifica gruppo` : tr`Nuovo gruppo`}
      icon="folder"
      foot={
        <>
          {path && (
            <button
              class="btn ghost red-t"
              onClick={() =>
                attempt(async () => {
                  if (await call('groupDelete', path)) close()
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
        <input
          autoFocus
          placeholder={tr`es. Lavoro, Casa, Italia`}
          value={name}
          onInput={e => setName(e.currentTarget.value)}
          onKeyDown={e => {
            if (e.key === 'Enter') void save()
          }}
        />
      </Field>
      <Field label={tr`Dentro il gruppo`}>
        <select value={into} onChange={e => setInto(e.currentTarget.value)}>
          <option value="">{tr`Nessuno, sta in cima`}</option>
          {groupsOf(app!)
            .filter(g => !path || (g !== path && !g.startsWith(path + '/')))
            .map(g => (
              <option value={g}>{g.replaceAll('/', ' / ')}</option>
            ))}
        </select>
      </Field>
      <div class="field">
        <span>{tr`Colore`}</span>
        <Hues value={color} above={above} onPick={setColor} />
        <small>{tr`Si vede nell'elenco, sulle schede e nelle finestre dei suoi server`}</small>
      </div>
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
