import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { classify } from '../shared/risk'
import type { Risk } from '../shared/types'
import { Field, Modal } from './dialogs'
import { Icon } from './icons'
import { activate, addTab, attempt, call, MultiResult, on, openSession, PublicTunnel, PublicVpn, set, Snippet, tint, tinted, toast, ui, useUi } from './lib'
import { getLang, tr } from '../shared/i18n'
import { pves } from './mon'
import { SnapFirst } from './snapshot'

const close = () => set({ modal: null })
export const activeSsh = () => ui.tabs.find(t => t.id === ui.active[ui.focus] && t.kind === 'ssh' && t.state === 'aperta')
export const RISK = () => ({ lettura: tr`Solo lettura`, modifica: tr`Fa modifiche`, pericoloso: tr`Rischioso` })

// ---------- tunnel ----------
const KINDS = () => ({
  locale: [tr`Da qui al server`, tr`Apri su questo PC un servizio che vede solo il server (es. una pagina web interna).`],
  dinamico: [tr`Proxy`, tr`Fai passare il browser dal server: proxy SOCKS5 su questo PC.`],
  remoto: [tr`Dal server a qui`, tr`Il server raggiunge un servizio di questo PC o della tua rete.`],
})
function route(t: PublicTunnel, name: string) {
  return t.kind === 'dinamico' ? tr`127.0.0.1:${t.listenPort} → ${name} → ovunque` : t.kind === 'locale' ? `127.0.0.1:${t.listenPort} → ${name} → ${t.host}:${t.port}` : tr`${name}:${t.listenPort} → questo PC → ${t.host}:${t.port}`
}
export function Tunnels() {
  const { app } = useUi(), [edit, setEdit] = useState<any>(null), name = (id: string) => app!.sessions.find(s => s.id === id)?.name ?? '?'
  if (edit) return <TunnelEditor t={edit} done={() => setEdit(null)} />
  return <Modal title={tr`Tunnel`} icon="tunnel" wide foot={<><span class="muted grow">{tr`Ascoltano solo su questo PC, non sulla rete.`}</span><button class="btn main" onClick={() => setEdit({ kind: 'locale' })}>{tr`Nuovo tunnel`}</button></>}>
    {app!.tunnels.length ? <div class="rows">{[...app!.tunnels].sort((a, b) => a.name.localeCompare(b.name, getLang())).map(t => { const on = t.live.state === 'attivo' || t.live.state === 'apre'; return <div class="trow" key={t.id}>
      <button class={'switch' + (on ? ' on' : '')} role="switch" aria-checked={on} aria-label={`${on ? tr`Spegni` : tr`Accendi`} ${t.name}`} onClick={() => attempt(() => call(on ? 'tunnelStop' : 'tunnelStart', t.id))}><i /></button>
      <div class="grow"><b>{t.name}</b><small>{route(t, name(t.sessionId))}</small>{t.live.message && <small class={t.live.state === 'errore' ? 'red-t' : ''}>{t.live.message}</small>}</div>
      <span class={'tag ' + t.live.state}>{t.live.state === 'attivo' ? (t.live.connections ? tr`Attivo · ${t.live.connections} in uso` : tr`Attivo`) : t.live.state === 'apre' ? tr`Mi collego…` : t.live.state === 'errore' ? tr`Errore` : tr`Spento`}</span>
      {t.kind === 'locale' && t.live.state === 'attivo' && <button class="ib" title={tr`Apri nel browser`} onClick={() => call('tunnelOpen', t.id)}><Icon n="globe" s={15} /></button>}
      <button class="ib" title={tr`Modifica ${t.name}`} onClick={() => setEdit(t)}><Icon n="edit" s={14} /></button></div> })}</div> : <p class="empty">{tr`Un tunnel ti porta a un servizio che vedi solo dal server, per esempio la pagina di una stampante dal cliente.`}</p>}
  </Modal>
}
function TunnelEditor({ t, done }: { t: any; done: () => void }) {
  const { app } = useUi(), [f, setF] = useState<any>({ kind: 'locale', name: '', sessionId: '', listenPort: '', host: '', port: '', auto: false, ...t }), [err, setErr] = useState(''), up = (p: any) => setF({ ...f, ...p }), txt = (k: string) => ({ value: f[k] ?? '', onInput: (e: any) => up({ [k]: e.currentTarget.value }) }), kind = f.kind as keyof ReturnType<typeof KINDS>
  const save = async (start: boolean) => { try { const id = await call<string>('tunnelSave', f); done(); if (start) await attempt(() => call('tunnelStart', id)) } catch (e: any) { setErr(e.message) } }
  return <Modal title={t.id ? tr`Modifica tunnel` : tr`Nuovo tunnel`} icon="tunnel" onClose={done} foot={<>{t.id && <button class="btn ghost red-t" onClick={() => attempt(async () => { await call('tunnelDelete', t.id); done() })}>{tr`Elimina`}</button>}<span class="grow" /><button class="btn" onClick={() => save(false)}>{tr`Salva`}</button><button class="btn main" onClick={() => save(true)}>{tr`Salva e accendi`}</button></>}>
    <div class="seg">{(Object.keys(KINDS) as (keyof ReturnType<typeof KINDS>)[]).map(k => <button class={kind === k ? 'on' : ''} onClick={() => up({ kind: k, listenPort: k === 'dinamico' && !f.listenPort ? 1080 : f.listenPort })}>{KINDS()[k][0]}</button>)}</div><p class="muted">{KINDS()[kind][1]}</p>
    <Field label={tr`Passa dal server`}><select value={f.sessionId} onChange={e => up({ sessionId: e.currentTarget.value })}><option value="">{tr`Scegli…`}</option>{app!.sessions.filter(s => s.kind === 'ssh').sort((a, b) => a.name.localeCompare(b.name, getLang())).map(s => <option value={s.id}>{s.name} ({s.host})</option>)}</select></Field>
    {kind !== 'dinamico' && <div class="cols c3"><Field label={kind === 'locale' ? tr`Destinazione vista dal server` : tr`Destinazione vista da questo PC`}><input placeholder={kind === 'locale' ? '192.168.1.50 o localhost' : 'localhost'} {...txt('host')} /></Field><Field label={tr`Porta`}><input inputMode="numeric" placeholder="443" {...txt('port')} /></Field></div>}
    <div class="cols"><Field label={kind === 'remoto' ? tr`Porta da aprire sul server` : tr`Porta su questo PC`} hint={kind === 'dinamico' ? tr`Nel browser: proxy SOCKS5, 127.0.0.1 e questa porta` : undefined}><input inputMode="numeric" placeholder="8443" {...txt('listenPort')} /></Field><Field label={tr`Nome`}><input placeholder={tr`Facoltativo`} {...txt('name')} /></Field></div>
    <label class="check"><input type="checkbox" checked={f.auto} onChange={e => up({ auto: e.currentTarget.checked })} />{tr`Accendi da solo quando sblocco Plancia`}</label>{err && <p class="err">{err}</p>}
  </Modal>
}

// ---------- VPN ----------
export const importVpn = async () => { const r = await call('vpnImport'); if (r) toast(r.removed.length ? tr`VPN importata. Tolte le parti che eseguono programmi o non servono: ${r.removed.join(', ')}` : 'VPN importata'); return r?.id as string | undefined }
export const VPN_KIND = { wireguard: 'WireGuard', openvpn: 'OpenVPN', headscale: 'Headscale' }
export function VpnView() {
  const { app } = useUi(), [edit, setEdit] = useState<PublicVpn | null>(null), [add, setAdd] = useState(false), T = { spenta: tr`Spenta`, apre: tr`Mi collego…`, accesa: tr`Accesa`, errore: tr`Errore` }
  if (edit) return <VpnEditor v={edit} done={() => setEdit(null)} />
  if (add) return <HeadscaleNew done={() => setAdd(false)} />
  return <Modal title="VPN" icon="shield" wide foot={<><span class="muted grow">{tr`Si accendono da sole con le sessioni che le usano.`}</span><button class="btn" onClick={() => setAdd(true)}>{tr`Aggiungi Headscale`}</button><button class="btn main" onClick={() => attempt(importVpn)}>{tr`Importa profilo`}</button></>}>
    {app!.vpns.length ? <div class="rows">{[...app!.vpns].sort((a, b) => a.name.localeCompare(b.name, getLang())).map(v => { const s = v.live, on = s.state === 'accesa' || s.state === 'apre', n = app!.sessions.filter(x => x.vpnId === v.id).length; return <div class="trow" key={v.id}>
      <button class={'switch' + (on ? ' on' : '')} role="switch" aria-checked={on} aria-label={`${on ? tr`Spegni` : tr`Accendi`} ${v.name}`} onClick={() => attempt(() => call(on ? 'vpnStop' : 'vpnStart', v.id))}><i /></button>
      <div class="grow"><b>{v.name}</b><small>{v.kind === 'wireguard' ? tr`WireGuard, solo per Plancia` : v.kind === 'headscale' ? tr`Headscale, solo per Plancia` : tr`OpenVPN, per tutto il PC`} · {v.server}{n ? ` · ${n === 1 ? tr`1 sessione` : tr`${n} sessioni`}` : ''}</small>{s.message && <small class={s.state === 'apre' ? '' : 'red-t'}>{s.message}</small>}</div>
      <span class={'tag ' + ({ accesa: 'attivo', apre: 'apre', errore: 'errore', spenta: '' })[s.state]}>{T[s.state]}{s.state === 'accesa' && s.uses ? tr` · ${s.uses} in uso` : ''}</span>
      <button class="ib" title={tr`Modifica ${v.name}`} onClick={() => setEdit(v)}><Icon n="edit" s={14} /></button></div> })}</div> : <p class="empty">{tr`Importa il file .conf di WireGuard o .ovpn di OpenVPN, oppure aggiungi il tuo Headscale. Poi scegli la VPN nella sessione.`}</p>}
    {app!.vpns.some(v => v.kind === 'openvpn') && !app!.openvpn && <p class="hint">{tr`Per le VPN OpenVPN serve il programma ufficiale, gratuito.`} <button type="button" class="link u" onClick={() => addTab({ kind: 'local', title: tr`Installa OpenVPN`, sub: app!.platform === 'win32' ? 'winget' : 'sudo', what: 'openvpn' })}>{tr`Installalo`}</button></p>}
  </Modal>
}
const KEY_HINT = () => tr`Con una chiave riutilizzabile ogni tuo dispositivo entra da solo. Senza, la prima volta si apre una pagina per approvarlo.`
function HeadscaleNew({ done }: { done: () => void }) {
  const [f, setF] = useState<any>({ server: '', password: '', name: '' }), [err, setErr] = useState(''), txt = (k: string) => ({ value: f[k], onInput: (e: any) => setF({ ...f, [k]: e.currentTarget.value }) })
  const save = async () => { try { const id = await call<string>('vpnHeadscale', f); done(); attempt(() => call('vpnStart', id)) } catch (e: any) { setErr(e.message) } }
  return <Modal title={tr`Aggiungi Headscale`} icon="shield" onClose={done} foot={<><span class="grow" /><button class="btn main" disabled={!f.server.trim()} onClick={save}>{tr`Collegati`}</button></>}>
    <p class="muted">{tr`Plancia entra da sola nella tua rete Headscale. Vale solo per Plancia: non serve installare altro e il resto del PC non cambia.`}</p>
    <Field label={tr`Indirizzo del server`}><input autoFocus placeholder="vpn.example.com" {...txt('server')} /></Field>
    <Field label={tr`Chiave di accesso (facoltativa)`} hint={KEY_HINT()}><input type="password" {...txt('password')} /></Field>
    <Field label={tr`Nome`}><input placeholder={tr`Facoltativo`} {...txt('name')} /></Field>{err && <p class="err">{err}</p>}
  </Modal>
}
function VpnEditor({ v, done }: { v: PublicVpn; done: () => void }) {
  const [f, setF] = useState<any>({ ...v }), [err, setErr] = useState(''), txt = (k: string) => ({ value: f[k] ?? '', onInput: (e: any) => setF({ ...f, [k]: e.currentTarget.value }) })
  return <Modal title={tr`Modifica VPN`} icon="shield" onClose={done} foot={<><button class="btn ghost red-t" onClick={() => attempt(async () => { await call('vpnDelete', v.id); done() })}>{tr`Elimina`}</button><span class="grow" /><button class="btn main" onClick={() => call('vpnSave', f).then(done, e => setErr(e.message))}>{tr`Salva`}</button></>}>
    <Field label={tr`Nome`}><input {...txt('name')} /></Field><p class="muted">{VPN_KIND[v.kind]} {tr`verso`} {v.server}</p>
    {v.login && <div class="cols"><Field label={tr`Utente`} hint={tr`Vuoto = te lo chiede`}><input {...txt('user')} /></Field><Field label={tr`Password`} hint={v.hasPassword && f.password === undefined ? tr`Già salvata. Scrivi per cambiarla.` : tr`Vuota = te la chiede ogni volta`}><input type="password" placeholder={v.hasPassword && f.password === undefined ? '••••••••' : ''} {...txt('password')} /></Field></div>}
    {v.kind === 'headscale' && <Field label={tr`Chiave di accesso (facoltativa)`} hint={v.hasPassword && f.password === undefined ? tr`Già salvata. Scrivi per cambiarla.` : KEY_HINT()}><input type="password" placeholder={v.hasPassword && f.password === undefined ? '••••••••' : ''} {...txt('password')} /></Field>}
    {v.kind === 'openvpn' && <label class="check"><input type="checkbox" checked={!!f.split} onChange={e => setF({ ...f, split: e.currentTarget.checked })} />{tr`Lascia internet fuori dalla VPN`}<small>{tr`Passano solo le reti del cliente, anche se il server vorrebbe tutto`}</small></label>}
    <label class="check"><input type="checkbox" checked={!!f.always} onChange={e => setF({ ...f, always: e.currentTarget.checked })} />{tr`Usa sempre la VPN`}<small>{tr`Di norma SSH e desktop remoto la saltano se il server risponde già, per esempio a casa, e la sua identità è quella salvata`}</small></label>{err && <p class="err">{err}</p>}
  </Modal>
}

// ---------- comandi salvati ----------
/** {{nome}} nel comando = valore da chiedere ogni volta. */
const vars = (c: string) => [...new Set([...c.matchAll(/\{\{\s*([^{}\n]{1,40}?)\s*\}\}/g)].map(m => m[1]))]
const fill = (c: string, v: Record<string, string>) => c.replace(/\{\{\s*([^{}\n]{1,40}?)\s*\}\}/g, (_m, k) => v[k] ?? '')
export function Snippets({ tabId }: { tabId?: string }) {
  const { app, tabs } = useUi(), tab = tabs.find(t => t.id === tabId && t.state === 'aperta'), [q, setQ] = useState(''), [edit, setEdit] = useState<any>(null), [use, setUse] = useState<Snippet | null>(null)
  const list = useMemo(() => { const m = new Map<string, Snippet[]>(); for (const c of app!.snippets.filter(c => `${c.name} ${c.folder} ${c.command}`.toLowerCase().includes(q.toLowerCase())).sort((a, b) => a.name.localeCompare(b.name, getLang()))) m.set(c.folder, [...m.get(c.folder) ?? [], c]); return [...m].sort((a, b) => a[0].localeCompare(b[0], getLang())) }, [app, q])
  if (edit) return <SnippetEditor c={edit} done={() => setEdit(null)} />
  if (use) return <UseSnippet c={use} tabId={tab?.id} back={() => setUse(null)} />
  return <Modal title={tr`Comandi salvati`} icon="code" wide foot={<><span class="muted grow">{tab ? tr`Da usare su ${tab.title}` : tr`Apri un server per usarli`}</span><button class="btn main" onClick={() => setEdit({})}>{tr`Nuovo comando`}</button></>}>
    {!!app!.snippets.length && <input class="filter" placeholder={tr`Cerca un comando`} value={q} onInput={e => setQ(e.currentTarget.value)} />}
    <div class="rows">{list.map(([g, l]) => <>{g && <h3>{g}</h3>}{l.map(c => <div class="trow" key={c.id}><button class="hit" onClick={() => setUse(c)}><b>{c.name}</b><code>{c.command.split('\n').slice(0, 2).join(' ⏎ ')}</code></button><button class="ib" title={tr`Modifica ${c.name}`} onClick={() => setEdit(c)}><Icon n="edit" s={14} /></button></div>)}</>)}</div>
    {!list.length && <p class="empty">{q ? tr`Nessun comando trovato` : tr`Salva i comandi che scrivi spesso. Con {{nome}} lasci uno spazio da riempire ogni volta.`}</p>}
  </Modal>
}
function SnippetEditor({ c, done }: { c: any; done: () => void }) {
  const { app } = useUi(), [f, setF] = useState<any>({ name: '', folder: '', command: '', ...c }), [err, setErr] = useState(''), txt = (k: string) => ({ value: f[k], onInput: (e: any) => setF({ ...f, [k]: e.currentTarget.value }) })
  return <Modal title={c.id ? tr`Modifica comando` : tr`Nuovo comando`} icon="code" onClose={done} foot={<>{c.id && <button class="btn ghost red-t" onClick={() => attempt(async () => { await call('snippetDelete', c.id); done() })}>{tr`Elimina`}</button>}<span class="grow" /><button class="btn main" onClick={() => call('snippetSave', f).then(done, e => setErr(e.message))}>{tr`Salva`}</button></>}>
    <Field label={tr`Comando`} hint={tr`{{nome}} = valore da chiedere ogni volta. Non scriverci password.`}><textarea class="mono" rows={4} spellcheck={false} placeholder={tr`systemctl status {{servizio}}`} {...txt('command')} /></Field>
    <div class="cols"><Field label={tr`Nome`}><input placeholder={tr`Stato di un servizio`} {...txt('name')} /></Field><Field label={tr`Gruppo`}><input list="grp" {...txt('folder')} /><datalist id="grp">{[...new Set(app!.snippets.map(x => x.folder).filter(Boolean))].map(x => <option value={x} />)}</datalist></Field></div>{err && <p class="err">{err}</p>}
  </Modal>
}
function UseSnippet({ c, tabId, back }: { c: Snippet; tabId?: string; back: () => void }) {
  const names = vars(c.command), [v, setV] = useState<Record<string, string>>({}), [bak, setBak] = useState(false), cmd = fill(c.command, v), risk = classify(cmd), full = names.every(n => v[n]?.trim())
  const send = (run: boolean) => attempt(async () => { const t = (window as any).__terms[tabId!]; if (run) await call('write', tabId, cmd.replace(/\n/g, '\r') + '\r'); else t.paste(cmd); close(); activate(tabId!); t.focus() })
  return <Modal title={c.name} icon="code" onClose={back} foot={<><button class="btn" disabled={!full} onClick={() => set({ modal: { type: 'multi', command: cmd } })}>{tr`Su più server…`}</button><span class="grow" />{tabId && <><button class="btn" disabled={!full} onClick={() => send(false)}>{tr`Solo scrivi`}</button><button class={'btn ' + (risk === 'pericoloso' ? 'red' : 'main')} disabled={!full || risk === 'pericoloso' && !bak} onClick={() => send(true)}>{tr`Esegui`}</button></>}</>}>
    {names.map((n, i) => <Field label={n}><input autoFocus={!i} value={v[n] ?? ''} onInput={e => setV({ ...v, [n]: e.currentTarget.value })} /></Field>)}
    <pre class="cmd">{cmd}</pre><Backup risk={risk} on={bak} set={setBak} />{tabId && risk !== 'lettura' && !bak && <SnapFirst pves={pves} tabId={tabId} place={ui.tabs.find(t => t.id === tabId)?.sub} done={() => setBak(true)} />}{!tabId && <p class="muted">{tr`Per usarlo qui, apri prima un server.`}</p>}
  </Modal>
}
const Backup = ({ risk, on, set }: { risk: Risk; on: boolean; set: (v: boolean) => void }) => risk === 'pericoloso' ? <label class="check"><input type="checkbox" checked={on} onChange={e => set(e.currentTarget.checked)} />{tr`Comando rischioso: ho un backup o uno snapshot`}</label> : null

// ---------- più server ----------
export function Multi({ command = '' }: { command?: string }) {
  const { app, tabs } = useUi(), open = tabs.filter(t => t.kind === 'ssh' && !t.inside && t.state === 'aperta'), [sel, pick] = useState<string[]>(() => { const t = activeSsh(); return t ? [t.id] : [] }), [cmd, setCmd] = useState(command), [bak, setBak] = useState(false), [res, setRes] = useState<Record<string, MultiResult>>({}), [run, setRun] = useState(''), now = useRef(''), setSel = (l: string[]) => { pick(l); setBak(false) }
  useEffect(() => on('multi', (m: MultiResult) => m.run === now.current && setRes(r => ({ ...r, [m.tabId]: m }))), [])
  const risk = classify(cmd), chosen = sel.filter(id => open.some(t => t.id === id)), busy = Object.values(res).some(r => r.state === 'corso'), closed = app!.sessions.filter(s => s.kind === 'ssh' && !open.some(t => t.sessionId === s.id))
  const of = (id: string) => { const s = app!.sessions.find(s => s.id === tabs.find(t => t.id === id)?.sessionId); return s && { folder: s.folder, at: `${s.host}:${s.port}` } }, twin = (id: string) => open.find(t => t.id !== id && of(t.id)?.at === of(id)?.at)
  const groups = [...new Set(chosen.map(id => of(id)?.folder || tr`senza gruppo`))]
  // Il nome dell'invio nasce qui: i primi risultati arrivano prima della risposta, e quelli di un invio vecchio non vanno mescolati.
  const go = () => attempt(async () => { const id = now.current = crypto.randomUUID(); setRes({}); setRun(id); setBak(false); try { await call('multi', chosen, cmd, bak, id) } catch (e) { setRun(''); throw e } })
  return <Modal title={tr`Invia a più server`} icon="send" wide foot={<><span class="muted grow">{busy ? tr`In corso…` : run ? tr`Finito su ${Object.values(res).filter(r => r.state === 'fatto').length} di ${Object.keys(res).length}` : tr`Parte solo dove il terminale è libero`}</span><button class={'btn ' + (risk === 'pericoloso' ? 'red' : 'main')} disabled={busy || !cmd.trim() || !!vars(cmd).length || !chosen.length || risk === 'pericoloso' && !bak} onClick={go}>{tr`Esegui su ${chosen.length} server`}</button></>}>
    <div class="cols multi"><div><div class="inline"><b class="grow">{tr`Server aperti`}</b>{open.length > 1 && <button class="link" onClick={() => setSel(chosen.length === open.length ? [] : open.map(t => t.id))}>{chosen.length === open.length ? tr`Nessuno` : tr`Tutti`}</button>}</div>
      <div class="picks">{open.map(t => <label class="check"><input type="checkbox" checked={sel.includes(t.id)} onChange={e => setSel(e.currentTarget.checked ? [...sel, t.id] : sel.filter(x => x !== t.id))} /><span>{tint(app!, t.sessionId) && <i class="blob" style={tinted(tint(app!, t.sessionId))} />}{t.title}<small>{[t.sub, of(t.id)?.folder].filter(Boolean).join(' · ')}</small>{twin(t.id) && <small class="red-t">{tr`Stesso indirizzo di ${twin(t.id)!.title}`}</small>}</span></label>)}{!open.length && <p class="muted">{tr`Nessun server SSH aperto.`}</p>}</div>
      {!!closed.length && <select value="" onChange={e => { const s = closed.find(x => x.id === e.currentTarget.value); e.currentTarget.value = ''; if (s) { openSession(s); toast(tr`Quando è collegato, riapri "Invia a più server"`) } }}><option value="">{tr`Apri un altro server…`}</option>{closed.map(s => <option value={s.id}>{s.name}</option>)}</select>}{groups.length > 1 && <p class="hint red-t">{tr`Stai scegliendo server di gruppi diversi: ${groups.join(', ')}`}</p>}</div>
      <div><div class="inline"><b class="grow">{tr`Comando`}</b>{cmd.trim() && <span class={'risk ' + risk}>{RISK()[risk]}</span>}{!!app!.snippets.length && <select value="" onChange={e => { const c = app!.snippets.find(x => x.id === e.currentTarget.value); e.currentTarget.value = ''; if (c) { setCmd(c.command); setBak(false) } }}><option value="">{tr`Comandi salvati…`}</option>{app!.snippets.map(c => <option value={c.id}>{c.name}</option>)}</select>}</div>
        <textarea class="mono" autoFocus rows={4} spellcheck={false} value={cmd} placeholder="uptime" onInput={e => { setCmd(e.currentTarget.value); setBak(false) }} /><Backup risk={risk} on={bak} set={setBak} />{!!vars(cmd).length && <p class="hint">{tr`Sostituisci prima`} {vars(cmd).map(v => `{{${v}}}`).join(', ')}</p>}</div></div>
    {run && <div class="results">{open.filter(t => res[t.id]).map(t => { const r = res[t.id]; return <section key={t.id}><header><i class={'dot ' + (r.state === 'fatto' ? 'aperta' : r.state === 'errore' ? 'chiusa' : 'apre')} /><b class="grow">{t.title}</b><small>{r.state === 'corso' ? tr`In corso…` : r.state === 'lungo' ? tr`Ancora in corso: guarda la scheda` : r.state === 'errore' ? tr`Non partito` : tr`Finito`}</small></header>{r.state !== 'corso' && <pre>{r.output.trim() || tr`(nessun testo)`}</pre>}</section> })}</div>}
  </Modal>
}
