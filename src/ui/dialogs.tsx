import { EditorState } from '@codemirror/state'
import { HOME, OWNER, terms, YEAR } from '../shared/info'
import { oneDark } from '@codemirror/theme-one-dark'
import { basicSetup, EditorView } from 'codemirror'
import { ComponentChildren } from 'preact'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'preact/hooks'
import { classify, lookalikes, exposes } from '../shared/risk'
import { addTab, AskQ, attempt, AuditRow, call, getState, groupsOf, lock, lockNow, openSession, Proposal, PublicSession, RDP_SIZES, saveLog, set, split, tinted, toast, ui, useUi, wake } from './lib'
import { Icon, Logo } from './icons'
import { available, type Kind, kindOf, target } from './kinds'
import { activeSsh, importVpn, RISK, VPN_KIND } from './tools'
import { pves } from './mon'
import { SnapFirst } from './snapshot'
import { getLang, LANGS, tr, trs } from '../shared/i18n'
import type { Risk } from '../shared/types'
import { type Colore, COLORI, tinta } from '../shared/colors'

const close = () => set({ modal: null })
export function Modal({ title, icon, wide, onClose = close, children, foot }: { title: string; icon?: string; wide?: boolean; onClose?: () => void; children: ComponentChildren; foot?: ComponentChildren }) {
  const r = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => { const el = r.current!; if (!el.contains(document.activeElement)) (el.querySelector<HTMLElement>('[autofocus],input,select,textarea') ?? el).focus() }, [title])
  return <div class="veil" onMouseDown={e => { if (e.target === e.currentTarget) onClose() }} onKeyDown={e => { if (e.key === 'Escape') { e.stopPropagation(); onClose() } }}>
    <div class={'modal' + (wide ? ' wide' : '')} role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} ref={r}>
      <header>{icon && <Icon n={icon} s={18} />}<h2>{title}</h2><button class="ib" title={tr`Chiudi`} onClick={onClose}><Icon n="x" /></button></header>
      <div class="body">{children}</div>{foot && <footer>{foot}</footer>}
    </div>
  </div>
}
export const Field = ({ label, hint, children }: { label: string; hint?: ComponentChildren; children: ComponentChildren }) => <label class="field"><span>{label}</span>{children}{hint && <small>{hint}</small>}</label>

export function AskDialog({ q }: { q: AskQ }) {
  const [v, setV] = useState((q.fields ?? []).map(() => ''))
  const done = (a: string[] | null) => { set({ asks: ui.asks.filter(x => x.id !== q.id) }); void call('answer', q.id, a).catch(() => { }) }
  return <div class="veil top"><form {...{ role: 'alertdialog' } as any} class={'modal ask' + (q.danger ? ' danger' : '')} aria-label={q.title} onSubmit={e => { e.preventDefault(); done(v) }} onKeyDown={e => { if (e.key === 'Escape') done(null) }}>
    <header><Icon n={q.danger ? 'warn' : q.fields ? 'key' : 'shield'} s={18} /><h2>{q.title}</h2></header>
    <div class="body">{q.text && <p class="pre">{q.text}</p>}{q.fields?.map((f, i) => <Field label={f.label}><input {...{ type: f.secret ? 'password' : 'text' } as any} autoFocus={!i} value={v[i]} onInput={(e: any) => { const n = [...v]; n[i] = e.currentTarget.value; setV(n) }} /></Field>)}</div>
    <footer><button type="button" class="btn" autoFocus={!q.fields} onClick={() => done(null)}>{tr`Annulla`}</button><button class={'btn ' + (q.danger ? 'red' : 'main')}>{q.ok}</button></footer>
  </form></div>
}

export function SessionEditor({ session: s = {} }: { session?: Partial<PublicSession> }) {
  const { app } = useUi(), [f, setF] = useState<any>({ kind: 'ssh', auth: 'password', port: 22, name: '', folder: '', host: '', user: '', ...s }), [err, setErr] = useState(''), [ports, setPorts] = useState<string[]>([]), [distros, setDistros] = useState<string[]>([])
  const up = (p: any) => setF({ ...f, ...p }), txt = (k: string) => ({ value: f[k] ?? '', onInput: (e: any) => up({ [k]: e.currentTarget.value }) }), kind = f.kind as Kind, is = (...k: Kind[]) => k.includes(kind), rdp = is('rdp'), ssh = is('ssh', 'sftp', 'mosh'), folders = groupsOf(app!), K = kindOf(kind)
  const all = available(app!.platform), secret = is('s3') ? tr`Chiave segreta` : tr`Password`, open = K.clear || is('ftp') && f.tls === 'none' || is('s3') && f.tls === 'none'
  useEffect(() => { if (kind === 'seriale') void call('serialPorts').then(setPorts, () => { }); if (kind === 'wsl') void call('wslList').then(setDistros, () => { }) }, [kind])
  const save = async (connect: boolean) => { try { const id = await call<string>('sessionSave', f); close(); if (connect) { const n = (await call('state')).sessions.find((x: PublicSession) => x.id === id); if (n) openSession(n) } } catch (e: any) { setErr(e.message) } }
  const pick = (k: Kind) => up({ kind: k, port: kindOf(k).port, auth: 'password', tls: undefined, host: k === 'seriale' || kind === 'seriale' || k === 'wsl' || kind === 'wsl' ? '' : f.host })
  const setup = (what: string, name: string) => <button type="button" class="link u" onClick={() => { addTab({ kind: 'local', title: tr`Installa ${name}`, sub: app!.platform === 'win32' ? 'winget' : 'sudo', what }) }}>{tr`Installalo`}</button>
  return <Modal title={s.id ? tr`Modifica sessione` : tr`Nuova sessione`} icon={K.icon} foot={<>
    {s.id && <button class="btn ghost red-t" onClick={() => attempt(async () => { await call('sessionDelete', s.id); close(); toast(tr`Sessione eliminata`) })}>{tr`Elimina`}</button>}<span class="grow" /><button class="btn" onClick={() => save(false)}>{tr`Salva`}</button><button class="btn main" onClick={() => save(true)}>{tr`Salva e collega`}</button></>}>
    <div class="kinds" role="radiogroup" aria-label={tr`Tipo di sessione`}>{all.map(k => <button role="radio" aria-checked={kind === k} class={kind === k ? 'on' : ''} onClick={() => { if (k !== kind) pick(k) }}><Icon n={kindOf(k).icon} s={16} />{kindOf(k).name()}</button>)}</div>
    {is('browser') ? <Field label={tr`Indirizzo della pagina`}><input autoFocus placeholder="https://192.168.1.10:8006" {...txt('url')} /></Field>
      : is('wsl') ? <Field label={tr`Distribuzione`}><select value={f.host === 'wsl' ? '' : f.host} onChange={e => up({ host: e.currentTarget.value })}><option value="">{tr`Predefinita`}</option>{[...new Set([...distros, f.host])].filter(d => d && d !== 'wsl').map(d => <option value={d}>{d}</option>)}</select></Field>
      : is('seriale') ? <><div class="cols"><Field label={tr`Porta seriale`} hint={ports.length ? undefined : tr`Nessuna porta trovata: collega il cavo o scrivi il nome`}><input autoFocus list="seriali" placeholder={app!.platform === 'win32' ? 'COM3' : '/dev/ttyUSB0'} {...txt('host')} /><datalist id="seriali">{ports.map(p => <option value={p} />)}</datalist></Field><Field label={tr`Velocità`}><input list="baud" inputMode="numeric" value={f.baud ?? 115200} onInput={e => up({ baud: e.currentTarget.value })} /><datalist id="baud">{[9600, 19200, 38400, 57600, 115200].map(b => <option value={b} />)}</datalist></Field></div>
        <div class="cols"><Field label={tr`Formato`}><select value={f.line ?? '8N1'} onChange={e => up({ line: e.currentTarget.value })}>{[...new Set(['8N1', '7E1', '7O1', '8E1', '8O1', '8N2', f.line ?? '8N1'])].map(l => <option value={l}>{l}</option>)}</select></Field><Field label={tr`Controllo di flusso`}><select value={f.flow ?? ''} onChange={e => up({ flow: e.currentTarget.value })}><option value="">{tr`Nessuno`}</option><option value="rts">RTS/CTS</option><option value="xon">XON/XOFF</option></select></Field></div></>
      : <div class="cols c3"><Field label={tr`Server`}><input autoFocus placeholder={is('s3') ? 's3.eu-central-1.amazonaws.com' : tr`192.168.1.10 o nome`} {...txt('host')} /></Field><Field label={tr`Porta`}><input inputMode="numeric" {...txt('port')} /></Field></div>}
    <div class="cols"><Field label={tr`Nome`}><input placeholder={tr`Come lo vuoi chiamare`} {...txt('name')} /></Field><Field label={tr`Gruppo`} hint={tr`Usa / per i sottogruppi`}><input list="dirs" placeholder={tr`es. Lavoro, Casa, Italia`} {...txt('folder')} /><datalist id="dirs">{folders.map(x => <option value={x} />)}</datalist></Field></div>
    {!is('xdmcp', 'browser', 'seriale') && <div class="cols"><Field label={is('s3') ? tr`Chiave di accesso` : is('vnc', 'wsl') ? tr`Utente (facoltativo)` : tr`Utente`} hint={is('ftp') && !f.user ? tr`Vuoto = accesso anonimo` : undefined}><input {...txt('user')} /></Field>
      {rdp && <Field label={tr`Dominio (facoltativo)`}><input {...txt('domain')} /></Field>}
      {ssh && <Field label={tr`Accesso con`}><select value={f.auth} onChange={e => up({ auth: e.currentTarget.value })}><option value="password">{tr`Password`}</option><option value="key">{tr`Chiave SSH`}</option><option value="agent">{app!.platform === 'win32' ? tr`Agente SSH di Windows` : tr`Agente SSH`}</option></select></Field>}
      {is('ftp') && <Field label={tr`Cifratura`}><select value={f.tls ?? ''} onChange={e => { const v = e.currentTarget.value; up({ tls: v, port: v === 'implicit' && Number(f.port) === 21 ? 990 : v !== 'implicit' && Number(f.port) === 990 ? 21 : f.port }) }}><option value="">{tr`Automatica (FTPS)`}</option><option value="implicit">{tr`FTPS implicito`}</option><option value="none">{tr`Nessuna`}</option></select></Field>}
      {is('s3') && <Field label={tr`Cifratura`}><select value={f.tls ?? ''} onChange={e => { const v = e.currentTarget.value; up({ tls: v, port: v && Number(f.port) === 443 ? 80 : !v && Number(f.port) === 80 ? 443 : f.port }) }}><option value="">HTTPS</option><option value="none">{tr`Nessuna`} (HTTP)</option></select></Field>}</div>}
    {is('s3') && <div class="cols"><Field label={tr`Regione (facoltativa)`}><input placeholder="eu-central-1" {...txt('region')} /></Field><Field label={tr`Bucket (facoltativo)`} hint={tr`Vuoto = li mostra tutti`}><input {...txt('bucket')} /></Field></div>}
    {f.auth === 'key' && ssh && <Field label={tr`Chiave`}><div class="inline"><select value={f.keyId ?? ''} onChange={e => up({ keyId: e.currentTarget.value })}><option value="">{tr`Scegli…`}</option>{app!.keys.map(k => <option value={k.id}>{k.name}</option>)}</select><button class="btn" onClick={() => attempt(async () => { const id = await call('keyImport'); if (id) up({ keyId: id }) })}>{tr`Importa…`}</button></div></Field>}
    {f.auth !== 'agent' && !is('rsh', 'wsl', 'xdmcp', 'browser', 'seriale') && <Field label={secret} hint={s.hasPassword && f.password === undefined ? tr`Già salvata. Scrivi per cambiarla.` : tr`Vuota = te la chiede ogni volta`}><div class="inline"><input type="password" placeholder={s.hasPassword && f.password === undefined ? '••••••••' : ''} {...txt('password')} />{s.hasPassword && f.password !== '' && <button class="btn" onClick={() => up({ password: '' })}>{tr`Dimentica`}</button>}</div></Field>}
    {rdp && <Field label={tr`Risoluzione`}><select value={f.size ?? ''} onChange={e => up({ size: e.currentTarget.value })}><option value="">{tr`Automatica, segue la finestra`}</option>{RDP_SIZES.map(v => <option value={v}>{v.replace('x', ' × ')}</option>)}</select></Field>}
    {open && !f.jumpId && !f.vpnId && <p class="hint">{tr`Viaggia senza cifratura: fuori da una rete fidata usa una VPN o un server ponte.`}</p>}
    {is('mosh') && <p class="hint">{app!.platform === 'win32' ? tr`Serve mosh sul server e dentro WSL.` : <>{tr`Serve mosh sul server e su questo PC.`} {setup('mosh', 'Mosh')}</>}</p>}{is('xdmcp') && app!.platform !== 'win32' && <p class="hint">{tr`Usa Xephyr.`} {setup('xephyr', 'Xephyr')}</p>}
    {!is('wsl', 'seriale') && <Field label="VPN" hint={f.vpnId ? tr`Plancia l'accende solo se serve e la spegne da sola` : undefined}><div class="inline"><select value={f.vpnId ?? ''} onChange={e => up({ vpnId: e.currentTarget.value })}><option value="">{tr`Nessuna`}</option>{app!.vpns.map(v => <option value={v.id}>{v.name} ({VPN_KIND[v.kind]})</option>)}</select><button class="btn" onClick={() => attempt(async () => { const id = await importVpn(); if (id) up({ vpnId: id }) })}>{tr`Importa…`}</button></div></Field>}
    {!is('wsl', 'seriale', 'mosh', 'xdmcp') && <Field label={tr`Passa prima da un altro server SSH`} hint={tr`Solo se questo server si raggiunge unicamente da un altro (server ponte)`}><select value={f.jumpId ?? ''} onChange={e => up({ jumpId: e.currentTarget.value })}><option value="">{tr`No, collegati direttamente`}</option>{app!.sessions.filter(x => x.kind === 'ssh' && x.id !== s.id).map(x => <option value={x.id}>{x.name} ({x.host})</option>)}</select></Field>}
    {(ssh || rdp || is('vnc')) && <details class="more" open={!!(s.legacy || s.x11 || s.noClip || s.tmux || s.mac)}><summary>{tr`Altre opzioni`}</summary>
      {is('ssh') && <><label class="check"><input type="checkbox" checked={!!f.x11} onChange={e => up({ x11: e.currentTarget.checked })} />{tr`Mostra le finestre grafiche del server (X11)`}</label>
        {f.x11 && app!.platform !== 'win32' && <p class="hint">{app!.x11 ? tr`Solo per server di cui ti fidi: potrà vedere le altre finestre X11 e gli appunti di questo PC` : tr`Su questo PC non trovo uno schermo X11 (DISPLAY).`}</p>}
        {f.x11 && app!.platform === 'win32' && <label class="check sub"><input type="checkbox" checked={!!f.x11Clipboard} onChange={e => up({ x11Clipboard: e.currentTarget.checked })} />{tr`Condividi gli appunti con quelle finestre`}<small>{tr`Il server potrà leggere quello che copi, password comprese`}</small></label>}
        {f.x11 && app!.platform === 'win32' && !app!.x11 && <p class="hint">{tr`Serve VcXsrv, gratuito.`} {setup('vcxsrv', 'VcXsrv')}</p>}</>}
      {is('ssh') && <label class="check"><input type="checkbox" checked={!!f.tmux} onChange={e => up({ tmux: e.currentTarget.checked })} />{tr`Riprendi se cade la linea`}<small>{tr`Usa tmux sul server: se la linea cade o chiudi la scheda, i programmi restano accesi e li ritrovi quando riapri. Per finire davvero scrivi exit. Per selezionare con il mouse tieni premuto Maiusc. Lì dentro l'AI non può dare comandi.`}</small></label>}
      {!ssh && <label class="check"><input type="checkbox" checked={!f.noClip} onChange={e => up({ noClip: !e.currentTarget.checked })} />{tr`Condividi gli appunti`}<small>{rdp ? tr`Il server potrà leggere quello che copi, password comprese` : tr`Quello che copi qui parte solo quando incolli nel desktop remoto`}</small></label>}
      {!is('vnc') && <label class="check"><input type="checkbox" checked={!!f.legacy} onChange={e => up({ legacy: e.currentTarget.checked })} />{tr`Permetti cifrature vecchie`}<small>{rdp ? tr`Solo per Windows fino al 2008 R2 (TLS 1.0)` : tr`Solo per switch e apparati datati (SHA-1, CBC)`}</small></label>}
      <Field label={tr`Indirizzo MAC, per accenderlo da spento`} hint={tr`Wake-on-LAN: va attivato nel BIOS. Il segnale parte da questo PC, o dal server ponte se ce n'è uno.`}><input placeholder="aa:bb:cc:dd:ee:ff" {...txt('mac')} /></Field></details>}
    <Field label={tr`Note`}><textarea rows={2} {...txt('notes')} /></Field>{err && <p class="err">{err}</p>}
  </Modal>
}

const hueName = (c: string) => ({ rosso: tr`Rosso`, arancio: tr`Arancio`, giallo: tr`Giallo`, verde: tr`Verde`, acqua: tr`Acqua`, blu: tr`Blu`, viola: tr`Viola`, rosa: tr`Rosa` } as Record<string, string>)[c]
export function GroupEditor({ path, parent = '' }: { path: string; parent?: string }) {
  const { app } = useUi(), up = (p: string) => p.split('/').slice(0, -1).join('/'), [name, setName] = useState(path.split('/').at(-1)!), [into, setInto] = useState(path ? up(path) : parent), [err, setErr] = useState(''), [color, setColor] = useState(app!.colors[path] ?? ''), above = tinta(app!.colors, into)
  const save = () => call('groupSave', path, name.trim() && `${into}/${name}`, color || (path ? '' : null)).then(close, e => setErr(e.message))
  return <Modal title={path ? tr`Modifica gruppo` : tr`Nuovo gruppo`} icon="folder" foot={<>{path && <button class="btn ghost red-t" onClick={() => attempt(async () => { if (await call('groupDelete', path)) close() })}>{tr`Elimina`}</button>}<span class="grow" /><button class="btn main" onClick={save}>{tr`Salva`}</button></>}>
    <Field label={tr`Nome`}><input autoFocus placeholder={tr`es. Lavoro, Casa, Italia`} value={name} onInput={e => setName(e.currentTarget.value)} onKeyDown={e => { if (e.key === 'Enter') void save() }} /></Field>
    <Field label={tr`Dentro il gruppo`}><select value={into} onChange={e => setInto(e.currentTarget.value)}><option value="">{tr`Nessuno, sta in cima`}</option>{groupsOf(app!).filter(g => !path || g !== path && !g.startsWith(path + '/')).map(g => <option value={g}>{g.replaceAll('/', ' / ')}</option>)}</select></Field>
    <div class="field"><span>{tr`Colore`}</span><div class="hues" role="radiogroup" aria-label={tr`Colore`}>{['', ...Object.keys(COLORI)].map(c => <button type="button" role="radio" aria-checked={color === c} title={c ? hueName(c) : above ? tr`Come il gruppo che lo contiene` : tr`Nessuno`} class={c ? '' : 'none'} style={tinted(c ? COLORI[c as Colore] : above)} onClick={() => setColor(c)} />)}</div><small>{tr`Si vede nell'elenco, sulle schede e nelle finestre dei suoi server`}</small></div>{err && <p class="err">{err}</p>}
  </Modal>
}
function Updates() {
  const { app } = useUi(), a = app!.update
  const text = a.state === 'cerca' ? tr`Cerco…` : a.state === 'aggiornata' ? a.day ? tr`Hai l'ultima versione, uscita il ${new Date(a.day).toLocaleDateString(getLang())}.` : tr`Hai l'ultima versione.` : a.state === 'disponibile' ? tr`È pronta la ${a.version}.` : a.state === 'scarica' ? tr`Scarico la ${a.version}: ${a.percent}%. Poi Plancia si chiude e si riapre da sola.` : a.state === 'errore' ? '' : tr`Cerca versioni nuove su GitHub ogni 6 ore.`
  return <><h3>{tr`Aggiornamenti`}</h3><div class="set"><div><b>Plancia {app!.version}</b><p>{text}</p>{a.message && <p class="err">{a.message}</p>}</div>
    <div class="inline">{a.state === 'disponibile' ? <button class="btn main" onClick={() => attempt(() => call('updateInstall'))}>{tr`Aggiorna`}</button> : <button class="btn" disabled={a.state === 'cerca' || a.state === 'scarica'} onClick={() => attempt(() => call('updateCheck'))}>{tr`Cerca ora`}</button>}</div></div>
    {a.state === 'disponibile' && a.notes && <p class="pre muted notes">{a.notes}</p>}
  </>
}
/** Collega i programmi AI che stanno fuori da Plancia. */
function Mcp() {
  const { app } = useUi(), on = !!app!.settings.mcp, [t, setT] = useState<{ claude: string; codex: string; json: string } | null>(null)
  useEffect(() => { if (on) void call('mcpSetup').then(setT, () => { }) }, [on])
  const row = (name: string, how: string, text: string) => <div class="set"><div class="mcp"><b>{name}</b><p>{how}</p><pre>{text}</pre></div><button class="btn" onClick={() => attempt(async () => { await call('copy', text); toast(tr`Copiato`) })}>{tr`Copia`}</button></div>
  const permissions = app!.settings.mcpPermissions
  const permission = (key: 'list' | 'terminal' | 'status', label: string, checked: boolean) => <label class="inline"><input type="checkbox" checked={checked} onChange={(e) => {
    const input = e.currentTarget, value = input.checked
    input.disabled = true
    void attempt(async () => { try { await call('mcpPermission', key, value) } catch (error) { input.checked = checked; throw error } finally { input.disabled = false } })
  }} />{label}</label>
  return <><div class="set"><div><b>{tr`Altri programmi (MCP)`}</b><p>{on ? tr`Acceso: i programmi collegati usano direttamente le operazioni che abiliti qui.` : tr`Spento: puoi scegliere i permessi prima di attivare MCP.`}</p></div><button class={on ? 'btn' : 'btn main'} onClick={() => attempt(() => call('mcpSet', !on))}>{on ? tr`Spegni` : tr`Accendi`}</button></div>
    <div class="set col"><b>{tr`Permessi MCP`}</b>
      {permission('list', tr`Elencare le sessioni condivise`, permissions?.list ?? true)}
      {permission('terminal', tr`Leggere il terminale condiviso`, permissions?.terminal ?? true)}
      {permission('status', tr`Leggere le metriche già raccolte (CPU, memoria, uptime)`, permissions?.status ?? false)}
      <p>{tr`Nessuna approvazione per le singole letture. I permessi valgono solo per le sessioni SSH con AI attiva.`}</p>
    </div>
    {on && t && <>{row('Claude Code', tr`Incolla nel terminale`, t.claude)}{row('Claude Desktop', tr`Aggiungi a ${'claude_desktop_config.json'}`, t.json)}{row('Codex', tr`Aggiungi a ${'~/.codex/config.toml'}`, t.codex)}</>}</>
}
export function Settings() {
  const { app } = useUi(), s = app!.settings, save = (p: any) => attempt(() => call('settings', p)), [pw, setPw] = useState(['', '', ''])
  const drives = useDrives()
  // L'avvio con il PC può essere cambiato fuori da Plancia, per esempio da Gestione attività.
  useEffect(() => { void getState().then(app => set({ app }), () => { }) }, [])
  return <Modal title={tr`Impostazioni`} icon="gear" wide>
    <Updates />
    <h3>{tr`Avvio`}</h3>
    <div class="set"><div><b>{app!.platform === 'win32' ? tr`Avvia all'avvio di Windows` : tr`Avvia all'accensione del PC`}</b><p>{tr`Plancia parte da sola quando accedi al PC, ridotta a icona e bloccata.`}</p></div><button class={app!.autostart ? 'btn' : 'btn main'} onClick={() => attempt(() => call('autostartSet', !app!.autostart))}>{app!.autostart ? tr`Spegni` : tr`Accendi`}</button></div>
    <h3>{tr`Sincronizzazione`}</h3>
    <div class="set"><div><b>{tr`File condiviso sul drive`}</b><p>{s.syncFile || tr`Spento. Va bene la cartella di qualsiasi drive: Google Drive, OneDrive, Dropbox, Nextcloud, kDrive e altri. Ci metto un solo file cifrato, lo stesso che apre l'app Android.`}</p>{app!.sync.message && <p class="err">{app!.sync.message}</p>}</div><div class="inline">{s.syncFile && <button class="btn" onClick={() => attempt(() => call('syncOff'))}>{tr`Spegni`}</button>}<button class={drives.length && !s.syncFile ? 'btn' : 'btn main'} onClick={() => attempt(() => call('syncPick'))}>{s.syncFile ? tr`Cambia` : drives.length ? tr`Altra cartella` : tr`Scegli cartella`}</button></div></div>
    {drives.some(d => d.file !== s.syncFile) && <div class="inline drives">{drives.filter(d => d.file !== s.syncFile).map(d => <button class="btn" title={d.file} onClick={() => attempt(() => call('syncDrive', d.file))}>{tr`Usa ${d.name}`}</button>)}</div>}
    <h3>{tr`Sicurezza`}</h3>
    <div class="set"><div><b>{tr`Blocco automatico`}</b><p>{app!.platform === 'win32' ? tr`Si blocca anche quando blocchi Windows. Le sessioni aperte restano collegate.` : tr`Si blocca anche quando sospendi il PC. Le sessioni aperte restano collegate.`}</p></div><select value={s.lockMinutes} onChange={e => save({ lockMinutes: Number(e.currentTarget.value) })}>{[5, 15, 30, 60, 240].map(m => <option value={m}>{tr`Dopo ${m} minuti`}</option>)}<option value={0}>{tr`Mai`}</option></select></div>
    {!!app!.hello && app!.hello !== 'no' && <div class="set"><div><b>Windows Hello</b><p>{tr`Sblocca con il viso, l'impronta o il PIN di Windows: chi conosce quel PIN potrà aprire Plancia. La password resta, e te la chiedo ogni 30 giorni.`}</p></div><button class={app!.hello === 'spento' ? 'btn main' : 'btn'} onClick={() => attempt(() => call('helloSet', app!.hello === 'spento'))}>{app!.hello === 'spento' ? tr`Accendi` : tr`Spegni`}</button></div>}
    <div class="set col"><b>{tr`Cambia password principale`}</b><div class="cols c4">{[tr`Attuale`, tr`Nuova`, tr`Ripeti nuova`].map((l, i) => <input type="password" placeholder={l} aria-label={l} value={pw[i]} onInput={e => { const n = [...pw]; n[i] = e.currentTarget.value; setPw(n) }} />)}<button class="btn" disabled={!pw[0] || pw[1].length < 10 || pw[1] !== pw[2]} onClick={() => attempt(async () => { await call('password', pw[0], pw[1]); setPw(['', '', '']); toast(tr`Password cambiata. Usala anche sul telefono.`) })}>{tr`Cambia`}</button></div></div>
    <div class="set"><div><b>{tr`Chiavi SSH`}</b><p>{app!.keys.length ? app!.keys.map(k => k.name).join(', ') : tr`Nessuna chiave salvata`}</p></div><button class="btn" onClick={() => attempt(async () => { if (await call('keyImport')) toast(tr`Chiave importata`) })}>{tr`Importa chiave`}</button></div>
    <h3>{tr`AI`}</h3>
    <div class="set"><div><b>{tr`Cartella di lavoro`}</b><p>{s.aiDir || tr`Cartella vuota dedicata. Se scegli quella del tuo Second Brain, l'AI legge anche le sue istruzioni.`}</p></div><button class="btn" onClick={() => attempt(() => call('aiDirPick'))}>{tr`Scegli`}</button></div>
    <div class="cols"><Field label={tr`Comando Claude Code`}><input value={s.claudeCmd} onChange={e => save({ claudeCmd: e.currentTarget.value.trim() || 'claude' })} /></Field><Field label={tr`Comando Codex`}><input value={s.codexCmd} onChange={e => save({ codexCmd: e.currentTarget.value.trim() || 'codex' })} /></Field></div>
    <Mcp />
    <h3>{tr`Aspetto e file`}</h3>
    <div class="cols"><Field label={tr`Lingua`}><select value={s.lang} onChange={e => save({ lang: e.currentTarget.value })}><option value="auto">{tr`Come il sistema`}</option>{LANGS.map(([k, n]) => <option value={k}>{n}</option>)}</select></Field><Field label={tr`Tema`}><select value={s.theme} onChange={e => save({ theme: e.currentTarget.value })}><option value="scuro">{tr`Scuro`}</option><option value="chiaro">{tr`Chiaro`}</option></select></Field><Field label={tr`Carattere del terminale`}><select value={s.fontSize} onChange={e => save({ fontSize: Number(e.currentTarget.value) })}>{[11, 12, 13, 14, 15, 16, 18, 20].map(n => <option value={n}>{n} px</option>)}</select></Field><Field label={tr`Desktop remoti`}><select value={s.rdpTabs ? '1' : ''} onChange={e => save({ rdpTabs: !!e.currentTarget.value })}><option value="">{tr`In una finestra propria`}</option><option value="1">{tr`In una scheda`}</option></select></Field><Field label={tr`Terminale locale`}><input value={s.shell} onChange={e => save({ shell: e.currentTarget.value.trim() })} /></Field></div>
    <label class="check"><input type="checkbox" checked={s.monitor !== false} onChange={e => save({ monitor: e.currentTarget.checked })} />{tr`Mostra sotto al terminale lo stato del server: processore, memoria, temperatura, dischi e rete`}</label>
    <label class="check"><input type="checkbox" checked={s.backupOnEdit} onChange={e => save({ backupOnEdit: e.currentTarget.checked })} />{tr`Quando modifico un file sul server, lascia accanto una copia .bak`}</label>
  </Modal>
}

/** Il registro resta scritto in italiano: si traduce solo a schermo. */
const logged = (s: string) => { const n = /^(?:invio a )?(\d+) (server|righe)$/.exec(s), perse = /^(\d+) righe non verificabili$/.exec(s); return perse ? tr`${perse[1]} righe non verificabili` : n ? n[2] === 'server' ? tr`invio a ${n[1]} server` : tr`${n[1]} righe` : trs(s) }
/** Salva in un file quello che serve per capire un guasto. */
export const LogButton = () => <button class="btn" onClick={saveLog}>{tr`Raccogli log`}</button>
export function InfoView() {
  const { app } = useUi(), [lic, setLic] = useState<string | null>(null), a = app!
  return <Modal title={tr`Informazioni`} icon="info" foot={<><span class="muted grow">{tr`Se qualcosa non va: il file contiene nomi e indirizzi dei server, non le password.`}</span><LogButton /></>}>
    <dl class="info"><dt>{tr`Versione`}</dt><dd><b>Plancia {a.version}</b> · {a.platform === 'win32' ? 'Windows' : 'Linux'}{a.update.state === 'aggiornata' ? ' · ' + tr`è l'ultima` : a.update.state === 'disponibile' ? ' · ' + tr`è pronta la ${a.update.version}` : ''}</dd>
      <dt>{tr`Proprietario`}</dt><dd>© {YEAR} {OWNER}. {tr`Tutti i diritti riservati.`}</dd><dt>{tr`Licenza`}</dt><dd>{terms()}</dd>
      {HOME && <><dt>{tr`Sito`}</dt><dd><a href={HOME} onClick={e => { e.preventDefault(); void attempt(() => call('openUrl', HOME)) }}>{HOME.replace('https://', '')}</a></dd></>}
      <dt>{tr`Componenti di altri`}</dt><dd>{tr`Plancia contiene programmi liberi di altri autori, ognuno con la sua licenza.`} {lic === null && <button class="btn sm" onClick={() => attempt(async () => setLic(await call('licenses')))}>{tr`Mostra le licenze`}</button>}</dd></dl>
    {lic !== null && <pre class="lic-text" tabIndex={0}>{lic}</pre>}
  </Modal>
}

export function AuditView() {
  const [d, setD] = useState<{ rows: AuditRow[]; broken: number; lost: number; waiting: number } | null>(null), [q, setQ] = useState('')
  useEffect(() => { void attempt(async () => setD(await call('audit'))) }, [])
  const rows = d?.rows.filter(r => !q || JSON.stringify(r).toLowerCase().includes(q.toLowerCase()))
  return <Modal title={tr`Registro AI`} icon="list" wide foot={<><span class={'muted' + (d && d.broken >= 0 ? ' red-t' : '')}>{!d ? '' : d.broken < 0 ? tr`Registro integro` : tr`Registro alterato dalla riga ${d.broken + 1}`}</span>{!!d?.lost && <span class="red-t">{tr`Le prime ${d.lost} righe non sono verificabili: il loro sigillo è sparito`}</span>}{!!d?.waiting && <span class="red-t">{tr`${d.waiting} righe solo in memoria: il disco non le accetta`}</span>}<span class="grow" /><button class="btn" onClick={() => attempt(async () => { if (await call('auditExport')) toast(tr`Registro esportato`) })}>{tr`Esporta per Excel`}</button></>}>
    <input class="filter" placeholder={tr`Filtra per server, comando, data…`} value={q} onInput={e => setQ(e.currentTarget.value)} />
    <div class="audit">{rows?.map(r => <div class="arow" key={r.hash}><time>{new Date(r.at).toLocaleString(getLang(), { dateStyle: 'short', timeStyle: 'medium' })}</time><div><p><b>{logged(r.action)}</b> · {trs(r.client)} · {r.host}{r.risk && <span class={'risk ' + r.risk}>{RISK()[r.risk as Risk] ?? r.risk}</span>}</p>{r.command && <code>{r.command}</code>}{(r.reason || r.outcome) && <small>{[r.reason, r.outcome && logged(r.outcome)].filter(Boolean).join(' · ')}</small>}</div></div>)}{rows && !rows.length && <p class="empty">{tr`Ancora nessuna attività dell'AI.`}</p>}</div>
  </Modal>
}

export function FileEditor({ m }: { m: { tabId: string; path: string; text: string; mtime: number } }) {
  const { app } = useUi(), box = useRef<HTMLDivElement>(null), v = useRef<EditorView | undefined>(undefined), [dirty, setDirty] = useState(false), [mtime, setM] = useState(m.mtime), [busy, setBusy] = useState(false), [ask, setAsk] = useState(false)
  const saveRef = useRef<() => void>(() => { })
  useEffect(() => {
    v.current = new EditorView({ parent: box.current!, state: EditorState.create({ doc: m.text, extensions: [basicSetup, ...(app!.settings.theme === 'scuro' ? [oneDark] : []), EditorState.lineSeparator.of(m.text.includes('\r\n') ? '\r\n' : '\n'), EditorView.updateListener.of(u => { if (u.docChanged) setDirty(true) }), EditorView.domEventHandlers({ keydown: e => { if (e.ctrlKey && e.key === 's') { e.preventDefault(); saveRef.current(); return true } return false } })] }) })
    v.current.focus(); return () => v.current?.destroy()
  }, [])
  const save = async () => { if (busy || !dirty) return; setBusy(true); await attempt(async () => { const r = await call('sftpWrite', m.tabId, m.path, v.current!.state.sliceDoc(), mtime); setM(r.mtime); setDirty(false); toast(r.backup ? tr`Salvato. Copia di prima: ${r.backup.split('/').pop()}` : tr`Salvato`) }); setBusy(false) }
  saveRef.current = save
  return <Modal title={m.path} icon="file" wide onClose={() => dirty ? setAsk(true) : close()} foot={ask ? <><span class="grow">{tr`Hai modifiche non salvate.`}</span><button class="btn red" onClick={close}>{tr`Chiudi senza salvare`}</button><button class="btn main" onClick={() => { setAsk(false); void save() }}>{tr`Salva`}</button></>
    : <><span class="muted grow">{app!.settings.backupOnEdit ? tr`Prima di salvare lascio una copia .bak accanto al file` : ''}</span><button class="btn main" disabled={!dirty || busy} onClick={save}>{busy ? tr`Salvo…` : tr`Salva (Ctrl+S)`}</button></>}><div class="cm" ref={box} /></Modal>
}

export function Palette() {
  const { app } = useUi(), [q, setQ] = useState(''), [i, setI] = useState(0)
  const all = useMemo(() => [
    ...app!.sessions.map(s => ({ hue: tinta(app!.colors, s.folder), icon: kindOf(s.kind).icon, label: s.name, sub: `${s.folder ? s.folder + ' · ' : ''}${target(s)}`, run: () => openSession(s) })),
    { icon: 'plus', label: tr`Nuova sessione`, sub: tr`Ctrl+N`, run: () => set({ modal: { type: 'session' } }) }, { icon: 'folderPlus', label: tr`Nuovo gruppo`, sub: '', run: () => set({ modal: { type: 'group', path: '' } }) }, { icon: 'terminal', label: tr`Terminale locale`, sub: tr`Questo PC`, run: () => addTab({ kind: 'local', title: tr`Locale`, sub: tr`questo PC` }) },
    { icon: 'gauge', label: tr`Dashboard`, sub: tr`stato dei server`, run: () => set({ modal: null, dash: activeSsh()?.id ?? '' }) }, { icon: 'split', label: tr`Dividi schermo`, sub: tr`Ctrl+Maiusc+D`, run: () => { close(); split() } }, { icon: 'spark', label: tr`Pannello AI`, sub: tr`Ctrl+Maiusc+A`, run: () => set({ modal: null, aiOpen: true }) }, { icon: 'tunnel', label: tr`Tunnel`, sub: '', run: () => set({ modal: { type: 'tunnels' } }) }, { icon: 'shield', label: 'VPN', sub: '', run: () => set({ modal: { type: 'vpn' } }) }, { icon: 'code', label: tr`Comandi salvati`, sub: '', run: () => set({ modal: { type: 'snippets', tabId: activeSsh()?.id } }) }, { icon: 'send', label: tr`Invia a più server`, sub: tr`Ctrl+Maiusc+M`, run: () => set({ modal: { type: 'multi' } }) },
    ...app!.snippets.map(c => ({ icon: 'code', label: c.name, sub: c.command.split('\n')[0], run: () => set({ modal: { type: 'snippets', tabId: activeSsh()?.id } }) })), { icon: 'list', label: tr`Registro AI`, sub: '', run: () => set({ modal: { type: 'audit' } }) }, { icon: 'info', label: tr`Informazioni`, sub: tr`Versione, proprietario e licenze`, run: () => set({ modal: { type: 'info' } }) }, { icon: 'gear', label: tr`Impostazioni`, sub: '', run: () => set({ modal: { type: 'settings' } }) }, { icon: 'lock', label: tr`Blocca Plancia`, sub: '', run: () => { close(); lockNow() } },
    ...app!.sessions.filter(s => s.mac).map(s => ({ icon: 'power', label: tr`Accendi ${s.name}`, sub: 'Wake-on-LAN', run: () => { close(); void wake(s) } })),
  ], [app])
  const words = q.toLowerCase().split(/\s+/).filter(Boolean), hits = all.filter(a => words.every(w => `${a.label} ${a.sub}`.toLowerCase().includes(w))).slice(0, 50), n = Math.min(i, hits.length - 1)
  return <div class="veil pal" onMouseDown={e => { if (e.target === e.currentTarget) close() }}><div class="palette" role="dialog" aria-label={tr`Ricerca rapida`}>
    <div class="pal-in"><Icon n="search" s={18} /><input autoFocus ref={e => { if (!q) e?.focus() }} placeholder={tr`Cerca un server o un'azione`} value={q} onInput={e => { setQ(e.currentTarget.value); setI(0) }} onKeyDown={e => { if (e.key === 'ArrowDown') { e.preventDefault(); setI(Math.min(n + 1, hits.length - 1)) } if (e.key === 'ArrowUp') { e.preventDefault(); setI(Math.max(n - 1, 0)) } if (e.key === 'Enter') hits[n]?.run(); if (e.key === 'Escape') close() }} /></div>
    <div class="pal-list">{hits.map((h, k) => <button key={k} ref={e => { if (k === n) e?.scrollIntoView({ block: 'nearest' }) }} class={k === n ? 'on' : ''} style={tinted((h as any).hue)} onMouseMove={() => setI(k)} onClick={h.run}><Icon n={h.icon} /><b>{h.label}</b>{(h as any).hue && <i class="blob" />}<small>{h.sub}</small></button>)}{!hits.length && <p class="empty">{tr`Nessun risultato`}</p>}</div>
  </div></div>
}

export function ProposalCard({ p }: { p: Proposal }) {
  const [cmd, setCmd] = useState(p.command), [edit, setEdit] = useState(false), [bak, setBak] = useState(false), [note, setNote] = useState<string | null>(null), [busy, setBusy] = useState(false), [armed, setArmed] = useState(false)
  // Se l'elenco si muove mentre stai cliccando, il clic non deve approvare la proposta sbagliata.
  const all = useUi().proposals.map(x => x.id + x.place).join(); useEffect(() => { setArmed(false); const t = setTimeout(() => setArmed(true), 800); return () => clearTimeout(t) }, [all])
  const deny = <>{note !== null && <input class="note" autoFocus placeholder={tr`Perché no? (facoltativo, Invio per rifiutare)`} value={note} onInput={e => setNote(e.currentTarget.value)} onKeyDown={e => { if (e.key === 'Enter') void send({ approve: false, note }) }} />}</>, no = <button class="btn" disabled={busy} onClick={() => note === null ? setNote('') : send({ approve: false, note })}>{tr`Rifiuta`}</button>
  const rows = cmd.trim().split('\n').length, strange = lookalikes(cmd), leaks = exposes(cmd), risk = classify(cmd), send = async (d: any) => { setBusy(true); await attempt(() => call('decide', p.id, { ...d, place: p.place })); setBusy(false) }
  if (p.open) return <div class="prop"><div class="prop-top"><span class="risk modifica">{tr`Apre un server`}</span><span class="grow">{p.client}</span></div><p>{p.reason}</p><pre>{p.tabName}{'\n'}{p.place}</pre>
    <p class="back">{tr`Si apre una scheda nuova con l'AI accesa: leggerà quello che ci compare. Ogni comando lo approvi comunque tu.`}</p>{deny}<div class="prop-act">{no}<span class="grow" /><button class="btn main" disabled={busy || !armed} onClick={() => send({ approve: true })}>{tr`Apri per l'AI`}</button></div></div>
  const look = leaks && risk === 'lettura' ? 'modifica' : risk
  return <div class={'prop ' + look}>
    <div class="prop-top"><span class={'risk ' + look}>{leaks && risk !== 'pericoloso' ? tr`Può mostrare segreti` : RISK()[risk]}</span><span class="grow">{p.client} {tr`su`} <b>{p.tabName}</b></span></div>
    <p>{p.reason}</p>
    {edit ? <textarea autoFocus rows={Math.min(8, cmd.split('\n').length + 1)} value={cmd} spellcheck={false} onInput={e => { setCmd(e.currentTarget.value); setBak(false) }} /> : <pre>{cmd}</pre>}{rows > 1 && <p class="back"><b>{tr`${rows} righe`}</b> · {tr`leggile tutte: partono insieme`}</p>}{!!strange.length && <p class="err">{tr`Contiene caratteri che possono sembrare altri: ${strange.join(' ')}`}</p>}
    <p class="back"><b>{tr`Parte qui:`}</b> <code>{p.place || '?'}</code></p>
    {leaks && <p class="err">{tr`Può mostrare password o chiavi: l'uscita va a chi fornisce l'AI. Plancia nasconde solo i segreti che riconosce.`}</p>}
    {p.rollback && <p class="back"><b>{tr`Per tornare indietro:`}</b> {p.rollback}</p>}
    {risk === 'pericoloso' && <label class="check"><input type="checkbox" checked={bak} onChange={e => setBak(e.currentTarget.checked)} />{tr`Ho un backup o uno snapshot`}</label>}{risk !== 'lettura' && !bak && <SnapFirst pves={pves} tabId={p.tabId} place={p.place} done={() => setBak(true)} />}
    {deny}
    <div class="prop-act">{no}{!edit && <button class="btn" disabled={busy} onClick={() => setEdit(true)}>{tr`Modifica`}</button>}<span class="grow" /><button class={'btn ' + (risk === 'pericoloso' ? 'red' : 'main')} disabled={busy || !armed || !cmd.trim() || (risk === 'pericoloso' && !bak)} onClick={() => send({ approve: true, command: cmd, backup: bak })}>{tr`Esegui`}</button></div>
  </div>
}

/** I drive installati su questo PC, con il posto dell'archivio di Plancia e se c'è già. */
interface Drive { name: string; file: string; here: boolean }
function useDrives() { const [l, setL] = useState<Drive[]>([]); useEffect(() => { void call<Drive[]>('drives').then(setL, () => { }) }, []); return l }

export function Gate() {
  const { app } = useUi(), fresh = app!.status === 'nuovo', [mode, setMode] = useState<'crea' | 'apri'>('crea'), [a, setA] = useState(''), [b, setB] = useState(''), [err, setErr] = useState(''), [busy, setBusy] = useState(false)
  const drives = useDrives().filter(d => d.here), creating = fresh && mode === 'crea', first = useRef<HTMLInputElement>(null)
  // Appena la finestra è davanti si può già scrivere la password.
  useEffect(() => { const f = () => { if (!document.activeElement || document.activeElement === document.body) first.current?.focus() }; f(); window.addEventListener('focus', f); return () => window.removeEventListener('focus', f) }, [])
  const hello = !fresh && app!.hello === 'acceso', tried = useRef(false), byHello = async () => { tried.current = true; setErr(''); setBusy(true); try { await call('helloUnlock') } catch (x: any) { if (x.message !== tr`Annullato`) setErr(x.message) } setBusy(false) }
  // All'avvio la richiesta di Windows parte da sola, ma se Plancia è partita con il PC aspetta che la si apra. Dopo un blocco aspetta che qualcuno torni davanti al PC; dopo un blocco a mano la chiede solo il pulsante.
  useEffect(() => { if (!hello || location.hash) return; const f = () => { if (!tried.current) void byHello() }; if (lock.first && !app!.quiet) return f(); if (lock.hand) return; const l = ['focus', 'pointermove']; l.forEach(e => window.addEventListener(e, f)); return () => l.forEach(e => window.removeEventListener(e, f)) }, [hello])
  useEffect(() => () => { lock.first = lock.hand = false }, [])
  const go = async (e: Event, file = '') => { e.preventDefault(); setErr(''); if (creating && a !== b) return setErr(tr`Le due password non coincidono`); setBusy(true); try { await call(!fresh ? 'unlock' : mode === 'crea' ? 'create' : 'adopt', a, file) } catch (x: any) { setErr(x.message) } setBusy(false) }
  return <div class="gate"><form onSubmit={go}><Logo s={56} /><h1>{fresh ? tr`Benvenuto in Plancia` : tr`Plancia è bloccata`}</h1>
    <p>{creating ? tr`Scegli la password principale. Protegge server, password e chiavi. Se la perdi non posso recuperarli.` : fresh ? tr`Scrivi la password principale che usi già, poi scegli il file archivio.plancia nel tuo drive.` : tr`Le sessioni aperte sono ancora collegate.`}</p>
    <input type="password" ref={first} placeholder={tr`Password principale`} aria-label={tr`Password principale`} value={a} onInput={e => setA(e.currentTarget.value)} />{creating && <input type="password" placeholder={tr`Ripeti la password`} aria-label={tr`Ripeti la password`} value={b} onInput={e => setB(e.currentTarget.value)} />}
    {err && <p class="err">{err}</p>}<button class="btn main big" disabled={busy || !a || (creating && a.length < 10)}>{busy ? tr`Un momento…` : creating ? tr`Crea archivio` : fresh ? tr`Scegli il file e apri` : tr`Sblocca`}</button>{hello && <button type="button" class="btn big" disabled={busy} onClick={() => void byHello()}><Icon n="finger" />{tr`Usa Windows Hello`}</button>}{app!.hello === 'scaduto' && !fresh && <small>{tr`Questa volta serve la password: te la chiedo ogni 30 giorni, così non la dimentichi`}</small>}
    {fresh && !creating && drives.map(d => <button type="button" class="btn big" title={d.file} disabled={busy || !a} onClick={e => void go(e, d.file)}><Icon n="cloud" />{tr`Apri da ${d.name}`}</button>)}
    {creating && a.length > 0 && a.length < 10 && <small>{tr`Almeno 10 caratteri`}</small>}{fresh && <button type="button" class="link" onClick={() => { setMode(mode === 'crea' ? 'apri' : 'crea'); setErr('') }}>{mode === 'crea' ? tr`Ho già un archivio` : tr`Crea un archivio nuovo`}</button>}
    {!location.hash && <label class="gate-lang" ><Icon n="globe" s={15} />{tr`Lingua`}<select aria-label={tr`Lingua`} value={app!.settings.lang} onChange={e => { const l = e.currentTarget.value; void attempt(() => call('lang', l)) }}><option value="auto">{tr`Come il sistema`}</option>{LANGS.map(([k, n]) => <option value={k}>{n}</option>)}</select></label>}
  </form></div>
}
