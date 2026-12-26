import '@xterm/xterm/css/xterm.css'
import { terms } from '../shared/info'
import './style.css'
import { FitAddon } from '@xterm/addon-fit'
import { Terminal } from '@xterm/xterm'
import { render } from 'preact'
import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import type { Session, Snippet, SshKey, Vpn } from '../shared/types'
import { getLang, LANGS, tr } from '../shared/i18n'
import { classify } from '../shared/risk'
import { ask, accepted, far, hopOf, hue, language, lookalike, N, on, shellRoute, speak, vault, wake } from './core'
import { ownId } from '../shared/identita'
import { Icon, Logo } from '../ui/icons'
import { Kind, kindOf, target } from '../ui/kinds'
import { DeskTab, DeskView, start as startDesk, typed } from './desk'
import { FilesView, FileTab, start as startFiles } from './files'
import { apiOf, panelsOf, StatPage, type Tools, whole } from './stato'
import { mac } from '../shared/pannelli'
import { SnapFirst } from '../ui/prima'

/** Tipi che si aprono dal telefono. Gli altri (seriale, WSL, XDMCP, RSH) hanno bisogno del PC. */
const HERE: Kind[] = ['ssh', 'rdp', 'vnc', 'telnet', 'sftp', 'ftp', 's3', 'browser']

interface Tab { id: string; s: Session; /** Terminale che parte da un comando, per esempio dentro un container. */ inside?: { run: string; name: string }; /** Cambia a ogni collegamento. */ run: number; state: 'apre' | 'aperta' | 'chiusa'; why?: string; via?: string; term: Terminal; fit: FitAddon; el: HTMLDivElement }
interface Q { ask: string; /** Domanda nata nella pagina: la risposta non va all'app. */ here?: boolean; title: string; text?: string; danger?: boolean; fields?: { label: string; secret: boolean; value?: string }[]; ok: string; yes?: (v: string[]) => void; no?: () => void }
const S = { dash: null as string | null, files: [] as FileTab[], file: null as string | null, desks: [] as DeskTab[], desk: null as string | null, cmds: null as string | null, tabs: [] as Tab[], cur: null as string | null, qs: [] as Q[], edit: null as Session | null, toast: '', mods: { ctrl: false, alt: false }, menu: false, prefs: false, size: Number(localStorage.getItem('size')) || 13 }
let bump = () => { }
const set = (p: Partial<typeof S>) => { Object.assign(S, p); bump() }
let tt = 0; const toast = (m: string) => { set({ toast: m }); clearTimeout(tt); tt = window.setTimeout(() => set({ toast: '' }), 5000) }
vault.changed = () => bump()

const tab = (id: string) => S.tabs.find(t => t.id === id), cur = () => S.tabs.find(t => t.id === S.cur)
const desk = () => S.desks.find(t => t.id === S.desk), file = () => S.files.find(t => t.id === S.file)
const prompt = (title: string, fields: Q['fields'], ok: string, more: Partial<Q> = {}) => new Promise<string[] | null>(r => set({ toast: '', qs: [...S.qs, { ask: crypto.randomUUID(), here: true, title, fields, ok, yes: r, no: () => r(null), ...more }] }))
const upd = (id: string, p: Partial<Tab>) => { const t = tab(id); if (t) { Object.assign(t, p); bump() } }
/** Tutto quello che si digita passa di qui: Ctrl e Alt della barra valgono per il tasto successivo. */
function type(raw: string) {
  const k = desk(); if (k) return k.state === 'aperta' ? typed(k, raw, bump) : undefined
  let d = raw; const t = cur(); if (!t || t.state !== 'aperta') return
  if (S.mods.ctrl && d.length === 1) { const c = d.toLowerCase().charCodeAt(0); if (c >= 97 && c <= 122) d = String.fromCharCode(c - 96); else if ('@[\\]^_ '.includes(d)) d = String.fromCharCode(d === ' ' ? 0 : d.charCodeAt(0) & 31) }
  if (S.mods.alt) d = '\x1b' + d
  if (S.mods.ctrl || S.mods.alt) set({ mods: { ctrl: false, alt: false } })
  N.write(t.id, d)
}
function start(t: Tab) {
  upd(t.id, { state: 'apre', why: undefined, via: undefined, run: t.run + 1 })
  try { N.connect(t.id, JSON.stringify(shellRoute(t.s, t.id, t.inside?.run)), t.term.cols, t.term.rows) } catch (e: any) { upd(t.id, { state: 'chiusa', why: e.message }) }
}
function openFiles(s: Session) {
  const t: FileTab = { id: crypto.randomUUID(), s, state: 'apre', dir: '', items: [] }; set({ files: [...S.files, t], file: t.id, menu: false }); void againFiles(t)
}
const updFile = (t: FileTab) => (p: Partial<FileTab>) => { Object.assign(t, p); bump() }
async function againFiles(t: FileTab) {
  const { s } = t, s3 = s.kind === 's3', user = s.user || t.user, need = [...(!user && s3 ? [{ label: tr`Chiave di accesso`, secret: false }] : []), ...((s3 || s.kind === 'ftp' && user) && s.password === undefined ? [{ label: s3 ? tr`Chiave segreta` : tr`Password`, secret: true }] : [])]
  if (need.length) { const v = await prompt(tr`Accesso a ${s.name}`, need, tr`Collegati`); if (!v) return shutFiles(t.id); t.password = s.password ?? v.at(-1); t.user = user || v[0] }
  await startFiles(t, updFile(t))
}
function shutFiles(id: string) { N.filesClose(id); set({ files: S.files.filter(x => x.id !== id), file: S.file === id ? null : S.file }) }
function open(s: Session) {
  if (s.kind === 'browser') { if (!N.openUrl(s.url ?? '')) toast(tr`Indirizzo non valido`); else if (s.vpnId || s.jumpId) toast(tr`Il browser del telefono non passa dalla VPN o dal server ponte di Plancia`); return }
  if (s.kind === 'mosh') toast(tr`Dal telefono si apre come SSH normale`); else if (!HERE.includes(s.kind)) return toast(tr`${kindOf(s.kind).name()} funziona solo dal PC`)
  if (kindOf(s.kind).as === 'file') return openFiles(s)
  if (kindOf(s.kind).as === 'desk') {
    const go = (user: string, password?: string) => { const t: DeskTab = { id: crypto.randomUUID(), s, state: 'apre', user, password, canvas: document.createElement('canvas'), run: 0 }; set({ desks: [...S.desks, t], desk: t.id }) }
    if (s.kind === 'vnc' || s.user && s.password !== undefined) return go(s.user ?? '', s.password)
    return void prompt(tr`Accesso a ${s.name}`, [...(s.user ? [] : [{ label: tr`Utente`, secret: false }]), { label: tr`Password`, secret: true }], tr`Collegati`).then(v => { if (v) go(s.user || v[0], v.at(-1)!) })
  }
  openTerm(s)
}
function openTerm(s: Session, inside?: Tab['inside']) {
  const term = new Terminal({ fontFamily: '"Roboto Mono","Droid Sans Mono",monospace', fontSize: S.size, lineHeight: 1.15, scrollback: 5000, cursorBlink: true, theme: { background: '#0c0e14', foreground: '#d7dce8', cursor: '#7cc4ff', selectionBackground: '#2f4a6b', red: '#ff7a85', green: '#7fd99a', yellow: '#f0c674', blue: '#7cb7ff', magenta: '#cba6f7', cyan: '#6fdcd2', brightBlack: '#6b7489' } })
  const fit = new FitAddon(), el = document.createElement('div'); el.className = 'xt'; term.loadAddon(fit); document.getElementById('terms')!.append(el); term.open(el)
  const t: Tab = { id: crypto.randomUUID(), s, inside, run: 0, state: 'apre', term, fit, el }; term.onData(type); el.addEventListener('paste', e => { e.preventDefault(); e.stopPropagation(); void paste(t, e.clipboardData?.getData('text/plain') ?? '') }, true); term.onResize(z => N.resize(t.id, z.cols, z.rows))
  set({ tabs: [...S.tabs, t], cur: t.id, dash: null }); requestAnimationFrame(() => { fit.fit(); start(t) })
}
const deskAsks = {
  login: async (t: DeskTab, user: boolean) => { const v = await prompt(tr`Accesso a ${t.s.name}`, [...(user && !t.user ? [{ label: tr`Utente`, secret: false }] : []), { label: tr`Password`, secret: true }], tr`Collegati`); return v && { username: t.user || (v.length > 1 ? v[0] : ''), password: v.at(-1)! } },
  trust: async (s: Session, now: string) => { const known = accepted(s); if (known === now) return true; const v = await prompt(...identity(s, known, now)); if (v) keep(s, now); return !!v },
}
const againDesk = (t: DeskTab, box: HTMLElement) => { const go = () => startDesk(t, box, p => { Object.assign(t, p); bump() }, deskAsks); if (t.run && t.s.kind === 'rdp' && t.s.password === undefined) void prompt(tr`Accesso a ${t.s.name}`, [{ label: tr`Password`, secret: true }], tr`Collegati`).then(v => { if (v) { t.password = v[0]; go() } }); else go() }
function shutDesk(id: string) { const t = S.desks.find(x => x.id === id); if (!t) return; t.run++; t.desk?.close(); t.stop?.(); N.keyboard(false); set({ desks: S.desks.filter(x => x !== t), desk: S.desk === id ? null : S.desk }) }
function shut(id: string) { const t = tab(id); if (!t) return; N.close(id); t.term.dispose(); t.el.remove(); const tabs = S.tabs.filter(x => x.id !== id); set({ tabs, cur: S.cur === id ? null : S.cur, dash: S.dash === id ? null : S.dash, menu: false }); if (!S.cur) N.keyboard(false) }

on('type', type); on('open', id => { upd(id, { state: 'aperta' }); const t = tab(id); if (t) N.resize(id, t.term.cols, t.term.rows) })
on('data', d => tab(d.id)?.term.write(d.text)); on('closed', d => upd(d.id, { state: 'chiusa', why: d.why }))
/** Domanda sull'identità di un server: titolo, campi, pulsante e testo. */
/** Dagli appunti passa solo testo: un comando nascosto non può uscire dall'incolla protetto, e più righe in un server che le esegue subito si vedono prima. */
async function paste(t: Tab | undefined, raw: string) {
  const x = raw.replace(/\r\n?/g, '\n').replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f]/g, ''); if (!t || !x) return
  if (!t.term.modes.bracketedPasteMode && x.includes('\n')) { const l = x.trimEnd().split('\n'), n = l.length; if (!await prompt(n > 1 ? tr`Incollare ${n} righe?` : tr`Incollare anche l'Invio?`, [], tr`Incolla`, { text: tr`Il server le eseguirà subito.\n\n${l.slice(0, 12).join('\n').slice(0, 1200)}${n > 12 ? tr`\n… altre ${n - 12} righe` : ''}` })) return }
  t.term.paste(x)
}
function identity(s: Session, known: string | undefined, now: string): [string, undefined, string, Partial<Q>] {
  const { kind } = s, label = `${s.host}:${s.port}`, other = lookalike(s, now), what = kind === 'rdp' ? tr`Il certificato RDP` : kind === 'ftp' ? tr`Il certificato FTPS` : kind === 'vnc' ? tr`La chiave del server VNC` : tr`La chiave SSH`
  return [known ? tr`ATTENZIONE: l'identità di ${label} è cambiata` : tr`Prima connessione a ${label}`, undefined, known ? tr`Accetta la nuova` : tr`Mi fido`, { danger: !!(known || other), text: (other ? tr`ATTENZIONE: sta rispondendo il server già salvato come "${other}". Se "${s.name}" è un altro server, annulla: sei nella rete sbagliata.` + '\n\n' : '') + (known ? tr`Prima: ${known}\nAdesso: ${now}\n\nÈ normale se il server è stato reinstallato. Altrimenti annulla e controlla.` : tr`${what}:\n${now}\n\nSe puoi, confrontala con quella del server.`) }]
}
const keep = (s: Session, fingerprint: string) => { if (vault.state === 'aperto') void vault.put({ id: ownId(s), type: 'hostkey', updatedAt: 0, fingerprint }).catch(e => toast(e.message)) }
on('trust', d => { const of = (tab(d.tab) ?? S.desks.find(x => x.id === d.tab) ?? S.files.find(x => x.id === d.tab))?.s ?? far.get(d.tab); if (!of) return N.answer(d.ask, ''); const s = hopOf(of, d.label), [title, , ok, more] = identity(s, d.known ?? undefined, d.now); set({ qs: [...S.qs, { ask: d.ask, title, ok, ...more, yes: () => keep(s, d.now) }] }) })
on('via', d => { const t = tab(d.id) ?? S.desks.find(x => x.id === d.id) ?? S.files.find(x => x.id === d.id); if (t) { t.via = d.vpn; bump() } }); on('notice', toast)
on('ask', d => set({ qs: [...S.qs, { ask: d.ask, title: d.title, text: d.text, fields: d.fields, ok: d.fields?.length ? tr`Accedi` : tr`Continua` }] }))
let away = 0
on('pause', () => { away = Date.now() }); on('expire', () => vault.lock()); on('resume', () => { if (away && Date.now() - away > N.lockMinutes() * 60000) vault.lock(); else { vault.look(); if (vault.state === 'aperto') void vault.syncNow() } away = 0; bump() })
on('back', () => { if (S.qs.length) return answer(S.qs[0], null); if (S.cmds) return set({ cmds: null }); if (S.menu) return set({ menu: false }); if (S.dash) return set({ dash: null }); if (S.desk) return set({ desk: null }); if (S.file) return set({ file: null }); if (S.edit) return set({ edit: null }); if (S.cur) { N.keyboard(false); return set({ cur: null }) } if (S.prefs) return set({ prefs: false }); N.leave() })
function answer(q: Q, v: string[] | null) { set({ qs: S.qs.filter(x => x !== q) }); if (q.ask && !q.here) N.answer(q.ask, v ? JSON.stringify(v) : ''); v ? q.yes?.(v) : q.no?.() }

function Ask({ q }: { q: Q }) {
  const [v, setV] = useState((q.fields ?? []).map(f => f.value ?? ''))
  return <div class="veil"><form class={'sheet' + (q.danger ? ' danger' : '')} onSubmit={e => { e.preventDefault(); answer(q, v) }}><h2>{q.title}</h2>{q.text && <p class="pre">{q.text}</p>}
    {q.fields?.map((f, i) => <label><span>{f.label}</span><input {...{ type: f.secret ? 'password' : 'text' } as any} autoFocus={!i} autocapitalize="off" autocomplete="off" value={v[i]} onInput={(e: any) => { const n = [...v]; n[i] = e.currentTarget.value; setV(n) }} /></label>)}
    <div class="acts"><button type="button" class="btn" onClick={() => answer(q, null)}>{tr`Annulla`}</button><button class={'btn ' + (q.danger ? 'red' : 'main')}>{q.ok}</button></div></form></div>
}
function Edit({ s }: { s: Session }) {
  const isNew = !vault.get(s.id), [f, setF] = useState<any>({ ...s, password: undefined }), [err, setErr] = useState(''), [del, setDel] = useState(false), keys = vault.items<SshKey>('key'), vpns = vault.items<Vpn>('vpn'), up = (p: any) => setF({ ...f, ...p }), t = (k: string) => ({ value: f[k] ?? '', onInput: (e: any) => up({ [k]: e.currentTarget.value }), autocapitalize: 'off', autocomplete: 'off', spellcheck: false })
  const kind = f.kind as Kind, is = (...k: Kind[]) => k.includes(kind), ssh = is('ssh', 'sftp', 'mosh'), pc = !HERE.includes(kind) && kind !== 'mosh', web = is('browser')
  const save = async () => {
    const port = Number(f.port), host = String(f.host ?? '').trim(), url = String(f.url ?? '').trim(); let o: any = { ...f, name: f.name.trim() || host, folder: f.folder.trim().replace(/^\/+|\/+$/g, '') }
    if (web) { let u: URL; try { u = new URL(/^https?:\/\//i.test(url) ? url : 'https://' + url); if (!/^https?:$/.test(u.protocol) || u.username) throw 0 } catch { return setErr(tr`Indirizzo non valido`) } o = { ...o, url: u.href, host: u.hostname, port: Number(u.port) || (u.protocol === 'http:' ? 80 : 443), name: f.name.trim() || u.hostname } }
    // Quello che si apre solo dal PC qui cambia soltanto nome e cartella.
    else if (!pc) { const m = String(f.mac ?? '').trim(); if (m && !mac(m)) return setErr(tr`Indirizzo MAC non valido`); o.mac = mac(m) || undefined; o.tmux = is('ssh') && f.tmux || undefined; if (!host || /[\s/]/.test(host)) return setErr(tr`Indirizzo non valido`); if (!(Number.isInteger(port) && port > 0 && port < 65536)) return setErr(tr`Porta non valida`); if (ssh && f.auth === 'key' && !f.keyId) return setErr(tr`Scegli una chiave`); o = { ...o, host, port, user: (f.user ?? '').trim() } }
    await vault.put({ ...o, password: f.password === undefined ? s.password : f.password || undefined }); set({ edit: null })
  }
  return <div class="page"><header><button class="ib" aria-label={tr`Indietro`} onClick={() => set({ edit: null })}><Icon n="x" s={20} /></button><h1>{isNew ? tr`Nuova sessione` : tr`Modifica`}</h1><button class="btn main" onClick={() => void save().catch(e => setErr(e.message))}>{tr`Salva`}</button></header><div class="form">
    {err && <p class="err">{err}</p>}{isNew && <label><span>{tr`Tipo di sessione`}</span><select value={kind} onChange={e => { const k = e.currentTarget.value as Kind; up({ kind: k, port: kindOf(k).port, auth: 'password', tls: undefined }) }}>{HERE.map(k => <option value={k}>{k === 'rdp' ? tr`Desktop remoto` + ' (RDP)' : kindOf(k).name()}</option>)}</select></label>}
    {pc && <p class="pre">{tr`${kindOf(kind).name()} funziona solo dal PC`}</p>}
    <label><span>{tr`Nome`}</span><input {...t('name') as any} /></label>{web ? <label><span>{tr`Indirizzo della pagina`}</span><input inputMode="url" placeholder="https://192.168.1.10:8006" {...t('url') as any} /></label> : !pc && <div class="two"><label><span>{tr`Server`}</span><input inputMode="url" {...t('host') as any} /></label><label><span>{tr`Porta`}</span><input inputMode="numeric" {...t('port') as any} /></label></div>}
    <label><span>{tr`Gruppo`}</span><input placeholder={tr`Usa / per i sottogruppi`} {...t('folder') as any} /></label>{!web && !pc && <label><span>{is('s3') ? tr`Chiave di accesso` : is('vnc') ? tr`Utente (facoltativo)` : tr`Utente`}</span><input placeholder={is('ftp') ? tr`Vuoto = accesso anonimo` : ''} {...t('user') as any} /></label>}
    {ssh && <><label><span>{tr`Accesso con`}</span><select value={f.auth} onChange={e => up({ auth: e.currentTarget.value })}><option value="password">{tr`Password`}</option><option value="key">{tr`Chiave SSH`}</option>{f.auth === 'agent' && <option value="agent">{tr`Agente SSH (solo PC)`}</option>}</select></label>{f.auth === 'key' && <label><span>{tr`Chiave (si importa dal PC)`}</span><select value={f.keyId ?? ''} onChange={e => up({ keyId: e.currentTarget.value })}><option value="">{tr`Scegli…`}</option>{keys.map(k => <option value={k.id}>{k.name}</option>)}</select></label>}</>}
    {is('ftp') && <label><span>{tr`Cifratura`}</span><select value={f.tls ?? ''} onChange={e => { const v = e.currentTarget.value; up({ tls: v || undefined, port: v === 'implicit' && Number(f.port) === 21 ? 990 : v !== 'implicit' && Number(f.port) === 990 ? 21 : f.port }) }}><option value="">{tr`Automatica (FTPS)`}</option><option value="implicit">{tr`FTPS implicito`}</option><option value="none">{tr`Nessuna`}</option></select></label>}
    {is('s3') && <><label><span>{tr`Cifratura`}</span><select value={f.tls ?? ''} onChange={e => { const v = e.currentTarget.value; up({ tls: v || undefined, port: v && Number(f.port) === 443 ? 80 : !v && Number(f.port) === 80 ? 443 : f.port }) }}><option value="">HTTPS</option><option value="none">{tr`Nessuna`} (HTTP)</option></select></label><label><span>{tr`Regione (facoltativa)`}</span><input placeholder="eu-central-1" {...t('region') as any} /></label><label><span>{tr`Bucket (facoltativo)`}</span><input placeholder={tr`Vuoto = li mostra tutti`} {...t('bucket') as any} /></label></>}
    {!web && !pc && <label><span>{is('s3') ? tr`Chiave segreta` : tr`Password`}</span><input type="password" placeholder={s.password ? tr`Già salvata` : tr`Vuota = la chiede ogni volta`} {...t('password') as any} /></label>}
    {is('rdp') && <label><span>{tr`Dominio (facoltativo)`}</span><input {...t('domain') as any} /></label>}
    {!web && !pc && <><label><span>VPN</span><select value={f.vpnId ?? ''} onChange={e => up({ vpnId: e.currentTarget.value || undefined })}><option value="">{vpns.length ? tr`Nessuna` : tr`Nessuna (si importano dal PC)`}</option>{vpns.map(v => <option value={v.id}>{v.name} ({v.kind === 'wireguard' ? 'WireGuard' : 'OpenVPN'})</option>)}</select>{f.vpnId && <small>{ssh || is('rdp') ? tr`Plancia l'accende solo se serve e la spegne da sola` : tr`Plancia l'accende e la spegne da sola`}</small>}</label>
    <label><span>{tr`Server ponte`}</span><select value={f.jumpId ?? ''} onChange={e => up({ jumpId: e.currentTarget.value || undefined })}><option value="">{tr`Nessuno`}</option>{vault.items<Session>('session').filter(x => x.kind === 'ssh' && x.id !== s.id).map(x => <option value={x.id}>{x.name}</option>)}</select></label></>}
    {(ssh || is('rdp')) && <label class="check"><input type="checkbox" checked={!!f.legacy} onChange={e => up({ legacy: e.currentTarget.checked || undefined })} /><span>{tr`Permetti cifrature vecchie (solo per apparati datati)`}</span></label>}
    {is('ssh') && <label class="check"><input type="checkbox" checked={!!f.tmux} onChange={e => up({ tmux: e.currentTarget.checked || undefined })} /><span>{tr`Riprendi se cade la linea`}<small>{tr`Usa tmux sul server: i programmi restano accesi e li ritrovi quando riapri. Per finire davvero scrivi exit.`}</small></span></label>}
    {(ssh || is('rdp', 'vnc')) && <label><span>{tr`Indirizzo MAC, per accenderlo da spento`}</span><input placeholder="aa:bb:cc:dd:ee:ff" {...t('mac') as any} /><small>{tr`Wake-on-LAN: va attivato nel BIOS. Il segnale parte dal telefono, che deve stare nella stessa rete, o dal server ponte se ce n'è uno.`}</small></label>}
    {(kindOf(kind).clear || f.tls === 'none') && !f.vpnId && !f.jumpId && !pc && <p class="pre">{tr`Viaggia senza cifratura: fuori da una rete fidata usa una VPN o un server ponte.`}</p>}
    {!isNew && (del ? <div class="acts"><button class="btn" onClick={() => setDel(false)}>{tr`Annulla`}</button><button class="btn red" onClick={() => { void vault.remove(s.id).catch(e => toast(e.message)); set({ edit: null }) }}>{tr`Elimina davvero`}</button></div> : <button class="btn redt" onClick={() => setDel(true)}>{tr`Elimina sessione`}</button>)}</div></div>
}
function Gate() {
  const fresh = vault.state === 'nuovo', [pw, setPw] = useState(''), [err, setErr] = useState(''), [busy, setBusy] = useState(false)
  const run = async (f: () => Promise<unknown>) => { setBusy(true); setErr(''); try { await f(); setPw('') } catch (x: any) { setErr(x.message) } setBusy(false) }, go = (e: Event) => { e.preventDefault(); void run(() => fresh ? vault.adopt(pw) : vault.unlock(pw)) }, touch = () => run(() => vault.unlockFinger())
  const f = vault.finger, now = f === 'acceso' && vault.offer && !away; useEffect(() => { if (now) { vault.offer = false; void touch() } }, [now])
  return <div class="gate"><form onSubmit={go}><Logo s={64} /><h1>{fresh ? tr`I tuoi server, anche qui` : tr`Plancia è bloccata`}</h1><p>{fresh ? tr`Scrivi la password principale del PC, poi scegli kDrive e il file archivio.plancia.` : S.tabs.length + S.desks.length + S.files.length ? tr`Le sessioni aperte sono ancora collegate.` : tr`Scrivi la password principale.`}</p><input type="password" placeholder={tr`Password principale`} aria-label={tr`Password principale`} value={pw} onInput={e => setPw(e.currentTarget.value)} />{err && <p class="err">{err}</p>}<button class="btn main big" disabled={!pw || busy}>{busy ? tr`Un momento…` : fresh ? tr`Scegli il file su kDrive` : tr`Sblocca`}</button>{f === 'acceso' && <button type="button" class="btn big fing" disabled={busy} onClick={() => void touch()}><Icon n="finger" s={20} />{tr`Usa l'impronta`}</button>}{(f === 'scaduto' || f === 'vecchio') && <p>{f === 'scaduto' ? tr`Questa volta serve la password: te la chiedo ogni 30 giorni, così non la dimentichi` : tr`La password principale è cambiata: scrivi quella nuova, poi torna l'impronta.`}</p>}</form></div>
}
function List() {
  const [q, setQ] = useState(''), all = vault.items<Session>('session'), groups = useMemo(() => { const m = new Map<string, Session[]>(); for (const s of all.filter(s => `${s.name} ${s.host} ${s.folder} ${s.user ?? ''} ${s.url ?? ''}`.toLowerCase().includes(q.toLowerCase())).sort((a, b) => a.name.localeCompare(b.name, getLang(), { numeric: true }))) m.set(s.folder, [...m.get(s.folder) ?? [], s]); return [...m].sort((a, b) => a[0].localeCompare(b[0], getLang())) }, [vault.doc, q, getLang()])
  const [pw, setPw] = useState('')
  return <div class="page"><header><Logo s={28} /><h1>Plancia</h1><button class={'ib sync ' + vault.sync} aria-label={tr`Sincronizza`} onClick={() => void vault.syncNow().then(() => toast(vault.sync === 'ok' ? tr`Sincronizzato con kDrive` : vault.message))}><Icon n={vault.sync === 'ok' || vault.sync === 'lavoro' ? 'cloud' : 'cloudOff'} s={20} /></button><button class="ib" aria-label={tr`Impostazioni`} onClick={() => { vault.look(); set({ prefs: true }) }}><Icon n="gear" s={20} /></button><button class="ib" aria-label={tr`Blocca`} onClick={() => vault.lock(true)}><Icon n="lock" s={20} /></button></header>
    {vault.sync === 'password' && <form class="notice" onSubmit={e => { e.preventDefault(); void vault.relink(pw).then(() => { setPw(''); toast(tr`Password aggiornata`) }, x => toast(x.message)) }}><p>{vault.message} {tr`Scrivi quella nuova:`}</p><div class="acts"><input type="password" value={pw} onInput={e => setPw(e.currentTarget.value)} /><button class="btn main">{tr`Aggiorna`}</button></div></form>}
    {vault.sync === 'errore' && <div class="notice"><p>{tr`kDrive non raggiungibile: uso la copia sul telefono.`} {vault.message}</p><button class="btn" onClick={() => void vault.repick().catch(e => toast(e.message))}>{tr`Scegli di nuovo il file`}</button></div>}
    <div class="search"><Icon n="search" s={18} /><input placeholder={tr`Cerca un server`} value={q} onInput={e => setQ(e.currentTarget.value)} autocapitalize="off" /></div>
    <div class="list">{!!(S.tabs.length + S.desks.length + S.files.length) && !q && <section><h2>{tr`Aperte`}</h2>{S.files.map(t => <button class="item" onClick={() => set({ file: t.id })}><i class={'dot ' + t.state} /><div><b>{t.s.name}</b><small>{t.state === 'chiusa' ? t.why : t.state === 'apre' ? tr`Collegamento…` : t.dir}</small></div></button>)}{S.desks.map(t => <button class="item" onClick={() => set({ desk: t.id })}><i class={'dot ' + t.state} /><div><b>{t.s.name}</b><small>{t.state === 'chiusa' ? t.why : t.state === 'apre' ? tr`Collegamento…` : t.s.host}</small></div></button>)}{S.tabs.map(t => <button class="item" onClick={() => show(t.id)}><i class={'dot ' + t.state} /><div><b>{t.inside ? `${t.s.name} › ${t.inside.name}` : t.s.name}</b><small>{t.state === 'chiusa' ? t.why : t.state === 'apre' ? tr`Collegamento…` : t.s.host}</small></div></button>)}</section>}
      {groups.map(([g, l]) => <section><h2>{hue({ folder: g }) && <i class="blob" style={hue({ folder: g })} />}{g ? g.replaceAll('/', ' / ') : tr`Senza gruppo`}</h2>{l.map(s => <div class="item"><button class="hit" onClick={() => open(s)}><Icon n={kindOf(s.kind).icon} s={20} /><div><b>{s.name}</b><small>{s.kind === 'ssh' ? '' : kindOf(s.kind).name() + ' · '}{target(s)}</small></div></button>{s.mac && <button class="ib" aria-label={tr`Accendi ${s.name}`} onClick={() => void turnOn(s)}><Icon n="power" s={17} /></button>}<button class="ib" aria-label={tr`Modifica ${s.name}`} onClick={() => set({ edit: s })}><Icon n="edit" s={17} /></button></div>)}</section>)}{!groups.length && <p class="none">{q ? tr`Nessun server trovato` : tr`Nessun server: aggiungine uno qui o sul PC.`}</p>}</div>
    <button class="fab" aria-label={tr`Nuova sessione`} onClick={() => set({ edit: { id: crypto.randomUUID(), type: 'session', updatedAt: 0, kind: 'ssh', name: '', folder: '', host: '', port: 22, user: '', auth: 'password' } })}><Icon n="plus" s={26} /></button></div>
}
const zoom = (d: number) => { S.size = Math.max(8, Math.min(24, S.size + d)); localStorage.setItem('size', String(S.size)); S.tabs.forEach(x => { x.term.options.fontSize = S.size }); cur()?.fit.fit(); bump() }
/** Quello che si regola su questo telefono. Il resto arriva dal PC con l'archivio. */
function Prefs() {
  const [shots, setShots] = useState(N.screenshotsOn()), [min, setMin] = useState(N.lockMinutes()), f = vault.finger, why = f === 'no' ? N.fingerWhy() : '', name = N.syncName()
  const about = () => void fetch('/licenze.txt').then(r => r.text()).then(text => set({ qs: [...S.qs, { ask: crypto.randomUUID(), here: true, title: tr`Informazioni`, text: text.replace('@@', terms()), ok: tr`Chiudi`, yes: () => { } }] }))
  return <div class="page"><header><button class="ib" aria-label={tr`Elenco server`} onClick={() => set({ prefs: false })}><span class="back"><Icon n="chevron" s={20} /></span></button><h1>{tr`Impostazioni`}</h1></header><div class="form prefs">
    <h2>{tr`Sicurezza`}</h2>
    <label class="check"><input type="checkbox" disabled={f === 'no'} checked={f === 'acceso'} onChange={e => { const box = e.currentTarget; void finger(box.checked).then(() => { box.checked = vault.finger === 'acceso' }) }} /><span>{tr`Sblocca con l'impronta`}<small>{f !== 'no' ? tr`Sul telefono resta la chiave dell'archivio, protetta dal chip di sicurezza. La password serve ancora ogni 30 giorni.` : why === 'nessuna' ? tr`Su questo telefono non c'è ancora un'impronta registrata. Il viso non basta: Android non lo considera abbastanza sicuro.` : why === 'manca' ? tr`Questo telefono non ha un lettore di impronte adatto.` : why === 'vecchio' ? tr`Serve Android 11 o più recente.` : tr`Android dice che il lettore di impronte adesso non è disponibile. Riavvia il telefono e riprova.`}</small></span></label>
    {why === 'nessuna' && <button class="btn" onClick={() => N.fingerAdd()}>{tr`Registra un'impronta`}</button>}
    <label><span>{tr`Blocco automatico`}</span><select value={min} onChange={e => { const n = Number(e.currentTarget.value); N.lockMinutesSet(n); setMin(n) }}>{[2, 5, 15, 30, 60].map(m => <option value={m}>{tr`Dopo ${m} minuti`}</option>)}</select><small>{tr`Conta da quando esci da Plancia. Le sessioni aperte restano collegate.`}</small></label>
    <label class="check"><input type="checkbox" checked={shots} onChange={e => { const on = e.currentTarget.checked; N.screenshots(on); setShots(on) }} /><span>{tr`Permetti le schermate`}<small>{tr`Se è spento, server e password non finiscono in schermate, registrazioni e app recenti.`}</small></span></label>
    <h2>{tr`Sincronizzazione`}</h2>
    <p class="row"><Icon n={vault.sync === 'ok' || vault.sync === 'lavoro' ? 'cloud' : 'cloudOff'} s={20} /><span>{vault.sync === 'ok' ? tr`Sincronizzato con kDrive` : vault.sync === 'lavoro' ? tr`Sincronizzo…` : vault.message}{name && <small>{name}</small>}</span></p>
    <div class="acts"><button class="btn" onClick={() => void vault.repick().catch(e => toast(e.message))}>{tr`Scegli di nuovo il file`}</button><button class="btn" onClick={() => void vault.syncNow().then(() => toast(vault.sync === 'ok' ? tr`Sincronizzato con kDrive` : vault.message))}>{tr`Sincronizza`}</button></div>
    <h2>{tr`Aspetto`}</h2>
    <label><span>{tr`Lingua`}</span><select value={language()} onChange={e => { speak(e.currentTarget.value); bump() }}><option value="auto">{tr`Come il telefono`}</option>{LANGS.map(([k, n]) => <option value={k}>{n}</option>)}</select></label>
    <div class="row"><span>{tr`Testo del terminale`}<small class="mono" style={{ fontSize: S.size }}>root@server:~#</small></span><button class="btn" aria-label={tr`Testo più piccolo`} disabled={S.size <= 8} onClick={() => zoom(-1)}>A−</button><button class="btn" aria-label={tr`Testo più grande`} disabled={S.size >= 24} onClick={() => zoom(1)}>A+</button></div>
    <h2>{tr`Informazioni`}</h2>
    <p class="row"><span>{tr`Versione`}</span><b>{N.version()}</b></p>{N.updates() && <button class="btn" onClick={() => void update()}>{tr`Cerca aggiornamenti`}</button>}<button class="btn" onClick={about}>{tr`Informazioni e licenze`}</button></div></div>
}
/** `quiet`: da sola, al massimo ogni 6 ore; la stessa versione non si propone due volte e gli errori non si mostrano. */
async function update(quiet = false) {
  if (quiet && Date.now() - Number(localStorage.getItem('cercato') ?? 0) < 6 * 36e5) return
  if (!quiet) toast(tr`Cerco…`)
  try {
    const u = await ask<{ version: string; notes: string } | null>(r => N.updateLook(r)); localStorage.setItem('cercato', String(Date.now()))
    if (!u) return quiet ? undefined : toast(tr`Hai l'ultima versione.`)
    if (quiet && localStorage.getItem('proposta') === u.version) return
    localStorage.setItem('proposta', u.version); if (!await prompt(tr`È pronta la ${u.version}.`, undefined, tr`Aggiorna`, { text: u.notes })) return
    toast(tr`Scarico la ${u.version}…`); await ask(r => N.updateRun(r))
  } catch (e: any) { if (!quiet) toast(e.message) }
}
/** Per accendere lo sblocco con l'impronta si scrive di nuovo la password: la chiave in chiaro non resta mai in memoria. */
async function finger(yes: boolean) {
  if (!yes) { vault.fingerOff(); return toast(tr`Sblocco con l'impronta spento`) }
  const v = await prompt(tr`Sblocca con l'impronta`, [{ label: tr`Password principale`, secret: true }], tr`Continua`); if (!v) return
  try { await vault.fingerOn(v[0]); if (vault.finger === 'acceso') toast(tr`Fatto: da adesso Plancia si sblocca con l'impronta`) } catch (e: any) { toast(e.message) }
}
async function turnOn(s: Session) {
  try { await wake(s); toast(tr`Segnale di accensione mandato a ${s.name}: può metterci qualche minuto` + (s.jumpId ? '' : '. ' + tr`Funziona solo se il telefono è nella sua rete.`)) } catch (e: any) { toast(e.message) }
}
const tools: Tools = { toast, sure: async (title, text, ok, danger) => !!await prompt(title, undefined, ok, { text, danger }), shell: openTerm }
/** I Proxmox collegati adesso, per lo snapshot prima di un comando. */
const pves = async () => (await Promise.all(S.tabs.filter(t => t.state === 'aperta' && whole(t)).map(async t => (await panelsOf(t)).includes('pve') ? [apiOf(t, tools)] : []))).flat()
/** La riga dove sta il cursore: di solito è il prompt, con il nome della macchina. */
const line = (t?: Tab) => { const b = t?.term.buffer.active; return b?.getLine(b.baseY + b.cursorY)?.translateToString(true) ?? '' }
function show(id: string) { set({ cur: id }); requestAnimationFrame(() => tab(id)?.fit.fit()) }
function Term() {
  const t = S.file || S.dash ? undefined : cur(), box = useRef<HTMLDivElement>(null)
  useEffect(() => { let k = 0; const ro = new ResizeObserver(() => { clearTimeout(k); k = window.setTimeout(() => { const c = cur(); if (c && box.current?.offsetWidth) { c.fit.fit(); c.term.scrollToBottom() } }, 60) }); ro.observe(box.current!); return () => ro.disconnect() }, [])
  useEffect(() => { for (const x of S.tabs) x.el.style.display = x.id === S.cur ? '' : 'none'; if (S.desk || S.file || S.dash) return; const free = !!t && !S.qs.length && !S.cmds && !S.edit && vault.state === 'aperto'; N.typing(free); if (free) t.term.focus() })
  const key = (d: string) => () => { const app = t?.term.modes.applicationCursorKeysMode; type(app && /^\x1b\[[A-DHF]$/.test(d) ? d.replace('[', 'O') : d) }, mod = (m: 'ctrl' | 'alt') => () => set({ mods: { ...S.mods, [m]: !S.mods[m] } })
  // preventDefault sul tocco: la barra non toglie il fuoco al terminale e la tastiera resta aperta.
  const K = ({ l, f, on: o, a }: { l: any; f: () => void; on?: boolean; a?: string }) => <button class={o ? 'on' : ''} aria-label={a} onPointerDown={e => e.preventDefault()} onMouseDown={e => e.preventDefault()} onClick={f}>{l}</button>
  return <div class="page termp" style={{ display: t ? '' : 'none' }}><header><button class="ib" aria-label={tr`Elenco server`} onClick={() => { N.keyboard(false); set({ cur: null }) }}><span class="back"><Icon n="chevron" s={20} /></span></button><h1>{t && hue(t.s) && <i class="blob" style={hue(t.s)} />}{t?.inside ? t.inside.name : t?.s.name}<small>{t?.state === 'aperta' ? (t.via ? `VPN ${t.via} · ` : '') + (t.inside ? t.s.name : t.s.host) : t?.state === 'apre' ? tr`Collegamento…` : tr`Disconnesso`}</small></h1>{t && whole(t) && <button class="ib" aria-label={tr`Stato del server`} onClick={() => { N.keyboard(false); set({ dash: t.id, menu: false }) }}><Icon n="gauge" s={20} /></button>}<button class="ib" aria-label={tr`Altro`} onClick={() => set({ menu: !S.menu })}><Icon n="list" s={20} /></button></header>
    {S.menu && t && <div class="menu"><button onClick={() => set({ menu: false, cmds: t.id })}>{tr`Comandi salvati`}</button>{(t.s.kind === 'ssh' || t.s.kind === 'mosh') && !t.inside && <button onClick={() => openFiles({ ...t.s, kind: 'sftp' })}>{tr`File`}</button>}<button onClick={() => zoom(1)}>{tr`Testo più grande`}</button><button onClick={() => zoom(-1)}>{tr`Testo più piccolo`}</button><button onClick={() => { const b = t.term.buffer.active, o = []; for (let y = Math.max(0, b.baseY + t.term.rows - 200); y < b.baseY + t.term.rows; y++) o.push(b.getLine(y)?.translateToString(true) ?? ''); N.copy(o.join('\n').trimEnd()); set({ menu: false }); toast(tr`Ultime righe copiate`) }}>{tr`Copia le ultime righe`}</button><button class="redt" onClick={() => shut(t.id)}>{tr`Chiudi sessione`}</button></div>}
    <div id="terms" ref={box} onClick={() => { if (S.menu) set({ menu: false }); const c = cur(); if (c?.state === 'aperta') { c.term.focus(); N.keyboard(true) } }} />
    {t?.state === 'chiusa' && <div class="ended"><b>{t.why}</b><div class="acts"><button class="btn" onClick={() => shut(t.id)}>{tr`Chiudi`}</button>{t.s.mac && !t.inside && <button class="btn" onClick={() => void turnOn(t.s)}>{tr`Accendi`}</button>}<button class="btn main" onClick={() => start(t)}>{tr`Ricollega`}</button></div></div>}
    <div class="keys"><K l="Esc" f={key('\x1b')} /><K l="Tab" f={key('\t')} /><K l="Ctrl" on={S.mods.ctrl} f={mod('ctrl')} /><K l="Alt" on={S.mods.alt} f={mod('alt')} /><K l="←" a={tr`Sinistra`} f={key('\x1b[D')} /><K l="↑" a={tr`Su`} f={key('\x1b[A')} /><K l="↓" a={tr`Giù`} f={key('\x1b[B')} /><K l="→" a={tr`Destra`} f={key('\x1b[C')} /><K l="^C" f={key('\x03')} /><K l={tr`Incolla`} f={() => { void paste(t, N.paste()) }} />{['/', '-', '|', '~', '_', '*', '$', '"'].map(c => <K l={c} f={key(c)} />)}<K l={tr`Inizio`} f={key('\x1b[H')} /><K l={tr`Fine`} f={key('\x1b[F')} /><K l={tr`Pag↑`} f={key('\x1b[5~')} /><K l={tr`Pag↓`} f={key('\x1b[6~')} /></div></div>
}
const VAR = /\{\{\s*([^{}\n]{1,40}?)\s*\}\}/g
function Commands() {
  const all = vault.items<Snippet>('snippet').sort((a, b) => a.name.localeCompare(b.name, getLang())), [c, setC] = useState<Snippet | null>(null), [v, setV] = useState<Record<string, string>>({}), [bak, setBak] = useState(false)
  const names = c ? [...new Set([...c.command.matchAll(VAR)].map(m => m[1]))] : [], cmd = c ? c.command.replace(VAR, (_m, k) => v[k] ?? '') : '', risk = classify(cmd), danger = risk === 'pericoloso', full = names.every(n => v[n]?.trim())
  const send = (run: boolean) => { const t = tab(S.cmds!); set({ cmds: null }); if (t?.state === 'aperta') run ? N.write(t.id, cmd.replace(/\n/g, '\r') + '\r') : t.term.paste(cmd) }
  return <div class="veil"><div class="sheet"><h2>{c ? c.name : tr`Comandi salvati`}</h2>
    {!c && <div class="cmds">{all.map(x => <button class="item" onClick={() => { setC(x); setV({}); setBak(false) }}><div><b>{x.name}</b><small>{x.command.split('\n')[0]}</small></div></button>)}{!all.length && <p class="none">{tr`I comandi si salvano sul PC e arrivano qui da soli.`}</p>}</div>}
    {c && <>{names.map(n => <label><span>{n}</span><input autocapitalize="off" autocomplete="off" value={v[n] ?? ''} onInput={e => setV({ ...v, [n]: e.currentTarget.value })} /></label>)}<p class="pre mono">{cmd}</p>{danger && <label class="check"><input type="checkbox" checked={bak} onChange={e => setBak(e.currentTarget.checked)} /><span>{tr`Comando rischioso: ho un backup o uno snapshot`}</span></label>}{risk !== 'lettura' && !bak && <SnapFirst pves={pves} tabId={S.cmds!} place={line(tab(S.cmds!))} done={() => setBak(true)} />}</>}
    <div class="acts"><button class="btn" onClick={() => c ? setC(null) : set({ cmds: null })}>{c ? tr`Indietro` : tr`Chiudi`}</button>{c && <><button class="btn" disabled={!full} onClick={() => send(false)}>{tr`Solo scrivi`}</button><button class={'btn ' + (danger ? 'red' : 'main')} disabled={!full || danger && !bak} onClick={() => send(true)}>{tr`Esegui`}</button></>}</div></div></div>
}
function App() {
  const [, f] = useState(0); useEffect(() => { bump = () => f(n => n + 1); void vault.init().catch(e => toast(e.message)) }, [])
  const isOpen = vault.state === 'aperto'; useEffect(() => { if (isOpen && N.updates()) void update(true) }, [isOpen])
  if (vault.state === 'carica') return null
  const d = desk(), fl = file(), st = S.tabs.find(t => t.id === S.dash)
  return <><div style={{ display: isOpen ? 'contents' : 'none' }}>{isOpen && !S.cur && !S.desk && !S.file && !S.edit && (S.prefs ? <Prefs /> : <List />)}{fl && isOpen && !d && <FilesView key={fl.id} t={fl} set={updFile(fl)} back={() => set({ file: null })} shut={() => shutFiles(fl.id)} again={() => void againFiles(fl)} tools={{ toast, prompt: async (title, label, ok, value) => (await prompt(title, [{ label, secret: false, value }], ok))?.[0].trim() || null, sure: async (title, text, ok) => !!await prompt(title, undefined, ok, { text, danger: true }) }} />}{d && isOpen && <DeskView key={d.id} t={d} free={!S.qs.length} bump={() => bump()} back={() => set({ desk: null })} shut={() => shutDesk(d.id)} again={b => againDesk(d, b)} />}{st && isOpen && !d && !fl && <StatPage key={st.id} t={st} tools={tools} back={() => set({ dash: null })} term={() => set({ dash: null })} />}{S.cmds && isOpen && <Commands />}{S.edit && isOpen && <Edit key={S.edit.id} s={S.edit} />}<Term />{S.qs[0] && isOpen && <Ask key={S.qs[0].ask} q={S.qs[0]} />}</div>{!isOpen && <Gate />}{S.toast && <div class="toast" role="status">{S.toast}</div>}</>
}
render(<App />, document.getElementById('app')!)
