import { randomBytes, randomUUID } from 'node:crypto'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { app, BrowserWindow, clipboard, dialog, ipcMain, Menu, powerMonitor, protocol, session, shell } from 'electron'
import { utils } from 'ssh2'
import type { Group, Item, MultiResult, PublicKey, PublicSession, Seal, Session, Settings, Snippet, SshKey, PublicVpn, Tunnel, Vpn } from '../shared/types'
import { parseMoba } from '../shared/moba'
import { classify, hiddenChars, redact } from '../shared/risk'
import { AiBridge } from './ai'
import { Desks } from './desk'
import { Audit } from './audit'
import { RdpBridge } from './rdp'
import * as sftp from './sftp'
import { Ask, SshLink } from './ssh'
import { Store } from './store'
import { Pipe, sshPipe, Tab } from './term'
import { Tunnels } from './tunnels'
import { Updater } from './update'
import { openvpn, Vpns } from './vpn'
import { cleanOvpn, parseWg } from './vpnconf'
import { localDisplay, X11, xserver } from './x11'
import { getLang, setLang, tr } from '../shared/i18n'

type Pty = typeof import('node-pty')
const loadPty = (): Pty => process.platform === 'linux' ? require('@lydell/node-pty') : require('node-pty')
const win32 = process.platform === 'win32', testing = !app.isPackaged && !!process.env.PLANCIA_TEST
// Con la porta di debug un altro programma potrebbe comandare la finestra: nell'app installata non si apre.
if (app.isPackaged && ['remote-debugging-port', 'remote-debugging-pipe', 'inspect', 'load-extension'].some(x => app.commandLine.hasSwitch(x))) app.exit(1)
if (process.env.PLANCIA_DATA) app.setPath('userData', process.env.PLANCIA_DATA)
protocol.registerSchemesAsPrivileged([{ scheme: 'app', privileges: { standard: true, secure: true, supportFetchAPI: true } }])

const DIR = app.getPath('userData'); fs.mkdirSync(DIR, { recursive: true })
const SETTINGS = path.join(DIR, 'impostazioni.json')
const defaults: Settings = { lang: 'auto', syncFile: '', lockMinutes: 15, theme: 'scuro', fontSize: 14, claudeCmd: 'claude', codexCmd: 'codex', aiDir: '', shell: win32 ? 'powershell.exe' : process.env.SHELL || '/bin/bash', backupOnEdit: true, rdpTabs: false }
let settings: Settings = defaults
try { settings = { ...defaults, ...JSON.parse(fs.readFileSync(SETTINGS, 'utf8')) } } catch { /* primo avvio */ }
/** Prima di "ready" la lingua del sistema non è ancora nota: si ricalcola all'avvio. */
const applyLang = () => setLang(settings.lang !== 'auto' ? settings.lang : testing && process.env.PLANCIA_LANG || app.getPreferredSystemLanguages()[0] || app.getLocale() || 'en')
const saveSettings = () => fs.writeFileSync(SETTINGS, JSON.stringify(settings, null, 2))
for (const f of fs.readdirSync(DIR)) if (/^x11-[0-9a-f]{12}$|^claude-mcp-\d+\.json$/.test(f)) fs.rmSync(path.join(DIR, f), { force: true })
const pcFile = path.join(DIR, 'pc-id'); if (!fs.existsSync(pcFile)) fs.writeFileSync(pcFile, randomUUID())
const SEAL = `sigillo:${fs.readFileSync(pcFile, 'utf8').trim()}`

let win: BrowserWindow | null = null
const send = (event: string, data?: unknown) => { if (win && !win.isDestroyed()) win.webContents.send('event', event, data) }

/** La domanda appare nella finestra che l'ha provocata; se quella si chiude, vale come annullata. */
const asks = new Map<string, { ok: (a: string[] | null) => void; to?: Electron.WebContents }>()
const askIn = (to?: Electron.WebContents): Ask => q => new Promise(ok => { const id = randomUUID(); asks.set(id, { ok, to }); if (to) to.send('event', 'ask', { id, ...q }); else send('ask', { id, ...q }) })
const ask = askIn()
const confirm = async (title: string, text: string, ok: string, danger = false) => !!await ask({ title, text, ok, danger })

const store = new Store(DIR, () => settings.syncFile)
let sealTimer: NodeJS.Timeout | undefined
const audit = new Audit(DIR, () => { sealTimer ??= setTimeout(() => { sealTimer = undefined; void sealAudit() }, 60000) })
/** Tiene nell'archivio cifrato la chiave del registro e il punto a cui è arrivato. */
async function sealAudit() {
  if (store.status !== 'aperto') return
  const old = store.get<Seal>(SEAL); if (old) audit.seal(old.key, { count: old.count, last: old.last })
  const h = audit.head; if (old && (old.last === h.last || audit.verify() >= 0)) return
  const s: Seal = { id: SEAL, type: 'sigillo', updatedAt: 0, key: old?.key ?? randomBytes(32).toString('hex'), ...h }
  audit.seal(s.key, h); await store.put(s)
}
const tabs = new Map<string, Tab>()
const ai = new AiBridge({ tabs, audit, locked: () => store.status !== 'aperto', changed: l => send('proposals', l), seen: id => send('ai-seen', id) })
const vpns = SshLink.vpns = new Vpns({ dir: DIR, store, changed: () => push(), wireproxy: testing && process.env.WIREPROXY || path.join(app.isPackaged ? process.resourcesPath : path.join(__dirname, '..', 'build'), 'wireproxy', win32 ? 'wireproxy.exe' : 'wireproxy') })
Vpns.clean(DIR)
const tunnels = new Tunnels(store, ask, () => push())
const desks = new Desks({
  saved: id => settings.desks?.[id] ?? {}, save: (id, d) => { settings.desks = { ...settings.desks, [id]: d }; saveSettings() }, color: () => colors().color, changed: () => push(),
  closed: wc => { for (const [k, a] of asks) if (a.to === wc) { asks.delete(k); a.ok(null) } }, screens: testing && process.env.PLANCIA_SCHERMI ? JSON.parse(process.env.PLANCIA_SCHERMI) : undefined,
})
const rdp = new RdpBridge(store, id => askIn(desks.of(id)), (id, message) => { send('rdp-error', { id, message }); desks.of(id)?.send('event', 'rdp-error', { id, message }) })

const updater = new Updater({ dir: DIR, version: app.getVersion(), changed: () => push(), ...testing && process.env.PLANCIA_UPDATE ? { ...JSON.parse(process.env.PLANCIA_UPDATE), hosts: /^http:\/\/localhost:\d+$/ } : {} })
const expected = updater.outcome(); let updating = false
const publicSession = ({ password, ...s }: Session): PublicSession => ({ ...s, hasPassword: password !== undefined })
const snapshot = () => ({
  status: store.status, sync: store.sync, groups: store.items<Group>('gruppo').map(g => g.path), settings, platform: process.platform, lang: getLang(), version: app.getVersion(),
  sessions: store.items<Session>('session').map(publicSession),
  keys: store.items<SshKey>('key').map(({ id, name }): PublicKey => ({ id, name })),
  tunnels: store.items<Tunnel>('tunnel').map(t => ({ ...t, live: tunnels.state(t.id) })), snippets: store.items<Snippet>('snippet'), x11: !!(xserver() ?? localDisplay()), vpns: store.items<Vpn>('vpn').map(({ config, password, ...v }): PublicVpn => ({ ...v, hasPassword: !!password, live: vpns.state(v.id) })), openvpn: !!openvpn(), desks: desks.ids, update: store.status === 'aperto' ? updater.state : { state: 'spento' },
})
const push = () => { const s = snapshot(); send('state', s); desks.send('state', s) }
store.on('change', push); store.on('sync', push)

let lastActivity = Date.now()
function lock() { if (store.status !== 'aperto') return; store.lock(); for (const [k, a] of asks) { asks.delete(k); a.ok(null) } send('ask-clear'); desks.send('ask-clear'); push() }
setInterval(() => { if (settings.lockMinutes > 0 && Date.now() - lastActivity > settings.lockMinutes * 60000) lock() }, 5000)

// ---------- terminali ----------
/** Raggruppa l'output a piccoli blocchi: con log veloci la finestra resta fluida. */
function output(tab: Tab) {
  let buf = '', timer: NodeJS.Timeout | undefined
  const flush = () => { timer = undefined; send('data', { id: tab.id, data: buf }); buf = '' }
  return (d: string) => { tab.feed(d); buf += d; if (buf.length > 65536) { clearTimeout(timer); flush() } else timer ??= setTimeout(flush, 6) }
}
function ended(t: Tab, message: string) { if (!t.alive) return; t.alive = false; t.ai = false; if (tabs.get(t.id) !== t) return; ai.dropTab(t.id); setTimeout(() => send('closed', { id: t.id, message }), 20) }

async function openSsh(id: string, sessionId: string, cols: number, rows: number) {
  const s = store.get<Session>(sessionId); if (!s) throw new Error(tr`Sessione non trovata`)
  const link = await SshLink.open(store, ask, s, t => send('progress', { id, text: t }))
  try {
    let x: X11 | undefined, ch
    if (s.x11) {
      x = new X11(DIR, !!s.x11Clipboard, message => send('notice', { message, bad: true })); x.attach(link.client); link.client.on('close', () => x!.close())
      try { ch = await link.shell(cols, rows, x.option) } catch (e: any) { if (!/X11/.test(e.message)) throw e; send('notice', { message: tr`${s.name} non permette le finestre grafiche: serve X11Forwarding acceso e xauth installato sul server`, bad: true }) }
    }
    ch ??= await link.shell(cols, rows)
    const tab = new Tab(id, s.name, `${s.user || '?'}@${s.host}`, 'ssh', sshPipe(ch), cols, rows, link)
    tabs.set(id, tab); const out = output(tab), dec = new TextDecoder(), dec2 = new TextDecoder()
    ch.on('data', (d: Buffer) => out(dec.decode(d, { stream: true }))); ch.stderr.on('data', (d: Buffer) => out(dec2.decode(d, { stream: true })))
    ch.on('close', () => { ended(tab, tr`Sessione terminata`); link.close() }); link.client.on('close', () => ended(tab, tr`Connessione interrotta`))
    link.client.on('error', (e: Error) => ended(tab, /Keepalive/i.test(e.message) ? tr`Il server non risponde più` : e.message))
  } catch (e) { link.close(); throw e }
}
function find(cmd: string): string | null {
  if (path.isAbsolute(cmd)) return fs.existsSync(cmd) ? cmd : null
  const ext = win32 ? (process.env.PATHEXT || '.EXE;.CMD;.BAT').split(';') : ['']
  const dirs = [...(process.env.PATH || '').split(path.delimiter), path.join(os.homedir(), '.local', 'bin'), ...(win32 && process.env.APPDATA ? [path.join(process.env.APPDATA, 'npm')] : [])]
  for (const d of dirs) for (const e of ext) { const f = path.join(d, cmd + (path.extname(cmd) && win32 ? '' : e)); if (d && fs.existsSync(f)) return f }
  return null
}
function openPty(id: string, name: string, kind: 'local' | 'agent', file: string, args: string[], cwd: string, env: Record<string, string>, cols: number, rows: number, onEnd?: () => void) {
  const clean = Object.fromEntries(Object.entries(process.env).filter(([k, v]) => v !== undefined && !/^(ELECTRON_|CHROME_|PLANCIA_)/.test(k))) as Record<string, string>
  let line: string[] | string = args
  if (win32 && /\.(cmd|bat)$/i.test(file)) {
    // cmd /s /c toglie solo le virgolette esterne: ogni parte resta protetta, anche con spazi nel percorso.
    const all = [file, ...args]; if (all.some(a => /["%\r\n]/.test(a))) throw new Error(tr`Percorso o comando con caratteri non ammessi (" oppure %)`)
    line = `/d /s /c "${all.map(a => `"${a}"`).join(' ')}"`; file = process.env.ComSpec || 'cmd.exe'
  }
  const p = loadPty().spawn(file, line, { name: 'xterm-256color', cols, rows, cwd, env: { ...clean, TERM: 'xterm-256color', COLORTERM: 'truecolor', ...env }, ...(win32 ? { useConptyDll: true } : {}) })
  let dead = false
  const pipe: Pipe = { write: d => { if (!dead) p.write(d) }, resize: (c, r) => { if (!dead) try { p.resize(c, r) } catch { /* appena chiuso */ } }, close: () => { if (!dead) p.kill() } }
  const tab = new Tab(id, name, tr`questo PC`, kind, pipe, cols, rows); tabs.set(id, tab)
  const out = output(tab); p.onData(out); p.onExit(({ exitCode }) => { dead = true; onEnd?.(); ended(tab, exitCode ? tr`Terminato (codice ${exitCode})` : tr`Terminato`) })
}
const AI_TOOLS = ['list_sessions', 'read_terminal', 'propose_command', 'wait_command'].map(t => `mcp__plancia__${t}`).join(',')
async function openAgent(id: string, which: 'claude' | 'codex', cols: number, rows: number) {
  const [cmd, ...extra] = (which === 'claude' ? settings.claudeCmd : settings.codexCmd).trim().split(/\s+/)
  const file = find(cmd)
  if (!file) throw new Error(which === 'claude' ? tr`Claude Code non è installato su questo PC (o non è nel PATH). Installalo da claude.com/claude-code e riprova.` : tr`Codex non è installato su questo PC (o non è nel PATH). Installalo con "npm i -g @openai/codex" e riprova.`)
  await ai.start()
  const name = which === 'claude' ? 'Claude Code' : 'Codex', token = ai.register(name), url = `http://127.0.0.1:${ai.port}/mcp`
  const cwd = settings.aiDir && fs.existsSync(settings.aiDir) ? settings.aiDir : path.join(DIR, 'lavoro-ai'); fs.mkdirSync(cwd, { recursive: true })
  let args: string[]
  if (which === 'claude') {
    // Il gettone resta nell'ambiente del processo: su disco finisce solo il suo nome.
    const cfg = path.join(DIR, `claude-mcp-${ai.port}.json`)
    fs.writeFileSync(cfg, JSON.stringify({ mcpServers: { plancia: { type: 'http', url, headers: { Authorization: 'Bearer ${PLANCIA_TOKEN}' } } } }))
    args = ['--mcp-config', cfg, '--allowedTools', AI_TOOLS]
  } else args = ['-c', `mcp_servers.plancia.url=${url}`, '-c', 'mcp_servers.plancia.bearer_token_env_var=PLANCIA_TOKEN', '-c', 'mcp_servers.plancia.tool_timeout_sec=120', '-c', 'mcp_servers.plancia.default_tools_approval_mode=approve']
  openPty(id, name, 'agent', file, [...extra, ...args], cwd, { PLANCIA_TOKEN: token }, cols, rows, () => ai.revoke(token))
}

// ---------- chiavi e import ----------
function readKey(file: string): Omit<SshKey, 'id' | 'updatedAt'> {
  if (fs.statSync(file).size > 65536) throw new Error(tr`Il file non sembra una chiave SSH`)
  const text = fs.readFileSync(file, 'utf8')
  if (/^PuTTY-User-Key-File-3/.test(text)) throw new Error(tr`Formato PPK 3 non supportato: in PuTTYgen usa Conversions → Export OpenSSH key`)
  const k: any = utils.parseKey(text)
  if (k instanceof Error && !/encrypted|passphrase/i.test(k.message)) throw new Error(tr`Il file non è una chiave privata SSH riconosciuta`)
  if (!(k instanceof Error) && !(Array.isArray(k) ? k[0] : k).isPrivateKey()) throw new Error(tr`Questa è la chiave pubblica: serve quella privata`)
  return { type: 'key', name: path.basename(file), privateKey: text }
}
async function importMoba() {
  const r = await dialog.showOpenDialog(win!, { title: tr`Scegli l'export di MobaXterm`, properties: ['openFile'], filters: [{ name: 'MobaXterm', extensions: ['mxtsessions', 'ini', 'moba'] }] })
  if (r.canceled) return null
  return importMobaFile(r.filePaths[0])
}
async function importMobaFile(file: string) {
  const raw = fs.readFileSync(file); let text = raw.toString('utf8'); if (text.includes('�')) text = new TextDecoder('windows-1252').decode(raw)
  const { sessions, skipped } = parseMoba(text), have = store.items<Session>('session'), add: Item[] = []
  const known = (kind: string, host: string, port: number, user: string) => [...have, ...add as Session[]].find(s => s.type === 'session' && s.kind === kind && s.host === host && s.port === port && s.user === user)
  const home = os.homedir(), keyIds = new Map<string, string>(); let done = 0, missingKeys = 0
  for (const s of sessions) {
    if ([...have, ...add as Session[]].some(x => x.type === 'session' && x.name === s.name && x.folder === s.folder && x.host === s.host && x.kind === s.kind && x.user === s.user)) continue
    let keyId: string | undefined, notes: string | undefined
    if (s.keyPath) {
      const p = s.keyPath.replace('_ProfileDir_', home).replace('_DocumentsDir_', path.join(home, 'Documents')).replace('_DesktopDir_', path.join(home, 'Desktop')).replace(/^_CurrentDrive_:?/, 'C:')
      keyId = keyIds.get(p)
      if (!keyId) try { const k = { ...readKey(p), id: randomUUID(), updatedAt: 0 } as SshKey; add.push(k); keyIds.set(p, keyId = k.id) } catch { missingKeys++; notes = tr`Chiave da reimportare: ${s.keyPath}` }
    }
    let jumpId: string | undefined
    for (const g of s.gateways) {
      const e = known('ssh', g.host, g.port, g.user)
      if (e) jumpId = e.id
      else { const j: Session = { id: randomUUID(), type: 'session', updatedAt: 0, kind: 'ssh', name: tr`Ponte ${g.host}`, folder: s.folder, host: g.host, port: g.port, user: g.user, auth: 'password', jumpId }; add.push(j); jumpId = j.id }
    }
    add.push({ id: randomUUID(), type: 'session', updatedAt: 0, kind: s.kind, name: s.name, folder: s.folder, host: s.host, port: s.port, user: s.user, auth: keyId ? 'key' : 'password', keyId, jumpId, notes } as Session); done++
  }
  if (add.length) await store.put(...add)
  return { done, skipped: skipped.length, already: sessions.length - done, missingKeys }
}

// ---------- comandi dell'interfaccia ----------
const sf = (id: string) => { const t = tabs.get(id); if (!t?.link || !t.alive) throw new Error(tr`Sessione disconnessa`); return t.link.sftp() }
const progress = (id: string) => { let last = 0; return (name: string, done: number, total: number) => { if (Date.now() - last > 100 || done === total) { last = Date.now(); send('transfer', { id, name, done, total }) } } }
/** Legge un profilo: WireGuard si riconosce da [Interface]. I file citati da un .ovpn si prendono solo dalla sua cartella. */
async function importVpn(file: string) {
  const small = (f: string) => { if (fs.statSync(f).size > 512 << 10) throw new Error(tr`File troppo grande per un profilo VPN`); return fs.readFileSync(f) }
  const text = small(file).toString('utf8'), base = { id: randomUUID(), type: 'vpn' as const, updatedAt: 0, name: path.basename(file).replace(/\.(conf|ovpn)$/i, '') }, dir = path.dirname(file); let removed: string[] = []
  if (/^\s*\[Interface\]/im.test(text)) { const w = parseWg(text); await store.put({ ...base, kind: 'wireguard', server: w.peers.find(p => p.endpoint)!.endpoint!, config: text.split(/\r?\n/).filter(l => !/^\s*(Pre|Post)(Up|Down)\s*=/i.test(l)).join('\n') } as Vpn) }
  else {
    const o = cleanOvpn(text, n => { const f = path.resolve(dir, n); if (path.dirname(f) !== dir) throw new Error(tr`Il profilo usa un file di un'altra cartella: ${n}. Copialo accanto al profilo`); if (!fs.existsSync(f)) throw new Error(tr`Manca il file ${path.basename(f)}: mettilo accanto al profilo`); return small(f) })
    removed = o.removed; await store.put({ ...base, kind: 'openvpn', server: o.server, config: o.config, login: o.login || undefined, user: o.user, password: o.password } as Vpn)
  }
  return { id: base.id, removed }
}
/** "Lavoro / Italia/" → "Lavoro/Italia" */
const groupPath = (v: unknown) => str(v ?? '').split('/').map(x => x.trim()).filter(Boolean).join('/')
const group = (p: string): Group => ({ id: `gruppo:${p}`, type: 'gruppo', updatedAt: 0, path: p })
const groupItems = (...paths: string[]) => [...new Set(paths)].filter(p => p && !store.get(`gruppo:${p}`)).map(group)
const inside = (p: string, g: string) => p === g || p.startsWith(g + '/')
/** Sposta tutto ciò che sta in un gruppo: serve per rinominarlo e per eliminarlo (i server non si cancellano mai). */
async function regroup(from: string, to: string, keep: boolean) {
  const move = (p: string) => (to + p.slice(from.length)).replace(/^\//, ''), old = store.items<Group>('gruppo').filter(g => inside(g.path, from))
  const now = store.items<Session>('session').filter(s => inside(s.folder, from)).map(s => ({ ...s, folder: move(s.folder) }))
  const next = new Set([...old.map(g => move(g.path)), ...now.map(s => s.folder), ...keep ? [to] : []]), add = [...now, ...groupItems(...next)]
  if (add.length) await store.put(...add); for (const g of old) if (!next.has(g.path)) await store.remove(g.id)
}
const goodSize = (v: unknown) => typeof v === 'string' && /^[1-9]\d{2,3}x[1-9]\d{2,3}$/.test(v) ? v : undefined
const str = (v: unknown, max = 500) => { if (typeof v !== 'string' || v.length > max) throw new Error(tr`Valore non valido`); return v }

const opened = async () => { lastActivity = Date.now(); push(); await sealAudit(); tunnels.autostart(); void updater.check(true) }
if (expected) setTimeout(() => send('notice', expected === app.getVersion() ? { message: tr`Plancia aggiornata alla ${expected}` } : { message: tr`Aggiornamento alla ${expected} non riuscito: sei ancora alla ${app.getVersion()}`, bad: true }), 4000)
setInterval(() => { if (store.status === 'aperto') void updater.check(true) }, 6 * 3600000)
const open: Record<string, (...a: any[]) => any> = {
  state: snapshot,
  create: async (pw: string) => { await store.create(pw); await opened() },
  unlock: async (pw: string) => { await store.unlock(pw); await opened() },
  adopt: async (pw: string) => {
    const r = await dialog.showOpenDialog(win!, { title: tr`Scegli il file Plancia su kDrive`, properties: ['openFile'], filters: [{ name: tr`Archivio Plancia`, extensions: ['plancia'] }] }); if (r.canceled) return
    settings.syncFile = r.filePaths[0]
    try { await store.adopt(r.filePaths[0], pw) } catch (e) { settings.syncFile = ''; throw e }
    saveSettings(); await opened()
  },
  activity: () => { lastActivity = Date.now() },
}
const api: Record<string, (...a: any[]) => any> = {
  lock,
  password: (a: string, b: string) => store.changePassword(a, b),
  answer: (id: string, v: string[] | null) => { const a = asks.get(id); asks.delete(id); a?.ok(v) },
  settings: (s: Partial<Settings>) => { for (const k of Object.keys(defaults) as (keyof Settings)[]) if (k !== 'syncFile' && k in s && typeof s[k] === typeof defaults[k]) (settings as any)[k] = s[k]; saveSettings(); applyLang(); overlay(); push() },
  syncPick: async () => {
    const r = await dialog.showOpenDialog(win!, { title: tr`Scegli una cartella dentro kDrive`, properties: ['openDirectory', 'createDirectory'] }); if (r.canceled) return
    settings.syncFile = path.join(r.filePaths[0], 'archivio.plancia'); saveSettings(); await store.syncNow(); push()
  },
  syncOff: () => { settings.syncFile = ''; saveSettings(); void store.syncNow(); push() },
  syncNow: () => store.syncNow(),
  updateCheck: () => updater.check(),
  updateInstall: async () => {
    if (!updater.kind) throw new Error(tr`Questa copia non si aggiorna da sola: scarica la versione nuova dalla pagina di Plancia`)
    const n = [...tabs.values()].filter(t => t.alive).length + rdp.active, m = tunnels.active
    if ((n || m) && !await confirm(tr`Aggiornare adesso?`, tr`Plancia si chiude e si riapre da sola. Sono ancora aperti: ${[n && `${n} ${n === 1 ? 'sessione' : 'sessioni'}`, m && tr`${m} tunnel`].filter(Boolean).join(' e ')}.`, tr`Aggiorna`)) return
    const file = await updater.download(); fs.copyFileSync(path.join(DIR, 'archivio.plancia'), path.join(DIR, 'archivio.prima-dell-aggiornamento.plancia'))
    await updater.install(file); updating = true; if (!win32) app.relaunch(process.env.APPIMAGE ? { execPath: process.env.APPIMAGE, args: [] } : { args: [] }); app.quit()
  },
  aiDirPick: async () => { const r = await dialog.showOpenDialog(win!, { properties: ['openDirectory'] }); if (!r.canceled) { settings.aiDir = r.filePaths[0]; saveSettings(); push() } },

  sessionSave: async (s: any) => {
    const old = store.get<Session>(s.id), port = Number(s.port)
    if (!str(s.host).trim() || /[\s/]/.test(s.host.trim())) throw new Error(tr`Indirizzo del server non valido`)
    if (!(port > 0 && port < 65536)) throw new Error(tr`Porta non valida`)
    const n: Session = {
      id: old?.id ?? randomUUID(), type: 'session', updatedAt: 0, kind: s.kind === 'rdp' ? 'rdp' : 'ssh', name: str(s.name).trim() || s.host.trim(), folder: groupPath(s.folder),
      host: s.host.trim(), port, user: str(s.user ?? '').trim(), domain: s.domain ? str(s.domain).trim() : undefined, auth: ['password', 'key', 'agent'].includes(s.auth) ? s.auth : 'password',
      keyId: s.keyId || undefined, jumpId: s.jumpId && s.jumpId !== old?.id ? s.jumpId : undefined, vpnId: s.vpnId && store.get<Vpn>(s.vpnId)?.type === 'vpn' ? s.vpnId : undefined, notes: s.notes ? str(s.notes, 5000) : undefined,
      password: s.password === undefined ? old?.password : s.password === '' ? undefined : str(s.password),
      legacy: !!s.legacy || undefined, x11: s.kind !== 'rdp' && !!s.x11 || undefined, x11Clipboard: s.kind !== 'rdp' && !!s.x11 && !!s.x11Clipboard || undefined,
      size: s.kind === 'rdp' ? goodSize(s.size) : undefined,
    }
    await store.put(n, ...groupItems(n.folder)); return n.id
  },
  sessionMove: async (id: string, folder: string) => { const s = store.get<Session>(id); if (s?.type !== 'session') throw new Error(tr`Sessione non trovata`); const to = groupPath(folder); if (s.folder !== to) await store.put({ ...s, folder: to }, ...groupItems(to, s.folder)) },
  /** from vuoto = gruppo nuovo. */
  groupSave: async (from: string, to: string) => {
    from = groupPath(from); to = groupPath(to); if (!to) throw new Error(tr`Scrivi il nome del gruppo`); if (from === to) return
    if (from && inside(to, from)) throw new Error(tr`Un gruppo non può stare dentro se stesso`)
    if (from) await regroup(from, to, true); else { const n = groupItems(to); if (n.length) await store.put(...n) }
  },
  groupDelete: async (p: string) => { p = groupPath(p); if (!p || !await confirm(tr`Eliminare il gruppo ${p}?`, tr`I server non si cancellano: passano al gruppo superiore.`, tr`Elimina`, true)) return false; await regroup(p, p.split('/').slice(0, -1).join('/'), false); return true },
  deskOpen: (id: string) => { const s = store.get<Session>(id); if (s?.kind !== 'rdp') throw new Error(tr`Sessione non trovata`); desks.open(s) },
  deskInfo: (id: string) => desks.info(id), deskFull: (id: string, want: number[] | null) => desks.full(id, want), deskCommand: (id: string, c: string) => desks.command(id, c),
  rdpSize: async (id: string, size?: string) => { const s = store.get<Session>(id); if (s?.kind === 'rdp') await store.put({ ...s, size: goodSize(size) }) },
  sessionDelete: async (id: string) => {
    const t = store.items<Tunnel>('tunnel').filter(t => t.sessionId === id); if (t.length) throw new Error(tr`Usata dal tunnel "${t[0].name}": elimina prima quello`)
    await store.remove(str(id))
  },
  tunnelSave: async (t: any) => {
    const port = (v: unknown, what: string) => { const n = Number(v); if (!(Number.isInteger(n) && n > 0 && n < 65536)) throw new Error(tr`${what} non valida`); return n }, old = store.get<Tunnel>(t.id), dyn = t.kind === 'dinamico'
    if (!['locale', 'remoto', 'dinamico'].includes(t.kind)) throw new Error(tr`Tipo di tunnel non valido`)
    if (store.get<Session>(t.sessionId)?.kind !== 'ssh') throw new Error(tr`Scegli il server SSH da cui passare`)
    const host = dyn ? '' : str(t.host).trim(); if (!dyn && (!host || /[\s/]/.test(host))) throw new Error(tr`Indirizzo di destinazione non valido`)
    const n: Tunnel = { id: old?.id ?? randomUUID(), type: 'tunnel', updatedAt: 0, kind: t.kind, sessionId: t.sessionId, listenPort: port(t.listenPort, dyn || t.kind === 'locale' ? tr`Porta su questo PC` : tr`Porta sul server`), host, port: dyn ? 0 : port(t.port, tr`Porta di destinazione`), name: str(t.name ?? '').trim() || (dyn ? tr`Proxy` : `${host}:${t.port}`), auto: !!t.auto }
    tunnels.stop(n.id); await store.put(n); return n.id
  },
  tunnelDelete: async (id: string) => { tunnels.stop(str(id)); await store.remove(id) },
  tunnelStart: (id: string) => tunnels.start(str(id)), tunnelStop: (id: string) => tunnels.stop(str(id)),
  tunnelOpen: (id: string) => { const t = store.get<Tunnel>(id); if (t?.kind === 'locale') void shell.openExternal(`${/^(443|8006|8443|9443|10443|4443)$/.test(String(t.port)) ? 'https' : 'http'}://127.0.0.1:${t.listenPort}/`) },
  vpnImport: async () => {
    const r = await dialog.showOpenDialog(win!, { title: tr`Scegli il profilo VPN`, properties: ['openFile'], filters: [{ name: tr`WireGuard o OpenVPN`, extensions: ['conf', 'ovpn'] }] }); return r.canceled ? null : importVpn(r.filePaths[0])
  },
  vpnSave: async (v: any) => {
    const old = store.get<Vpn>(str(v.id)); if (old?.type !== 'vpn') throw new Error(tr`VPN non trovata`)
    const n: Vpn = { ...old, name: str(v.name).trim() || old.name, user: old.login ? str(v.user ?? '').trim() || undefined : undefined, password: v.password === undefined ? old.password : str(v.password) || undefined, split: old.kind === 'openvpn' && !!v.split || undefined }
    if (n.user !== old.user || n.password !== old.password || n.split !== old.split) vpns.stop(n.id); await store.put(n)
  },
  vpnDelete: async (id: string) => { const s = store.items<Session>('session').find(s => s.vpnId === id); if (s) throw new Error(tr`Usata dalla sessione "${s.name}": toglila prima da lì`); vpns.stop(str(id)); await store.remove(id) },
  vpnStart: (id: string) => vpns.start(str(id), ask), vpnStop: (id: string) => vpns.stop(str(id)),
  snippetSave: async (c: any) => {
    const command = str(c.command, 8000).replace(/\r\n?/g, '\n').trim(); if (!command) throw new Error(tr`Scrivi il comando`); if (hiddenChars(command)) throw new Error(tr`Il comando contiene caratteri invisibili`)
    const n: Snippet = { id: store.get<Snippet>(c.id)?.id ?? randomUUID(), type: 'snippet', updatedAt: 0, name: str(c.name ?? '').trim() || command.split('\n')[0].slice(0, 60), folder: str(c.folder ?? '').trim(), command }
    await store.put(n); return n.id
  },
  snippetDelete: (id: string) => store.remove(str(id)),
  /** Stesso comando su più sessioni aperte. Parte solo dove il terminale è fermo a un prompt vuoto. */
  multi: (ids: string[], command: string, backup: boolean) => {
    command = str(command, 8000).trim(); if (!command || hiddenChars(command)) throw new Error(tr`Il comando è vuoto o contiene caratteri invisibili`)
    const risk = classify(command); if (risk === 'pericoloso' && !backup) throw new Error(tr`Comando rischioso: conferma prima di avere un backup o uno snapshot`)
    const list = [...new Set(ids)].map(i => tabs.get(i)).filter((t): t is Tab => !!t && t.alive && t.kind === 'ssh'); if (!list.length) throw new Error(tr`Scegli almeno un server`)
    const run = randomUUID(), tell = (r: Omit<MultiResult, 'run'>) => send('multi', { run, ...r })
    for (const t of list) {
      audit.add({ client: 'utente', host: t.host, action: `invio a ${list.length} server`, command: redact(command), risk })
      tell({ tabId: t.id, state: 'corso', output: '' })
      t.run(command, 300000).then(r => tell({ tabId: t.id, state: r.finished ? 'fatto' : 'lungo', output: r.output.split('\n').slice(1).join('\n').slice(-20000) }), e => tell({ tabId: t.id, state: 'errore', output: e.message }))
    }
    return run
  },
  keyImport: async () => {
    const r = await dialog.showOpenDialog(win!, { title: tr`Scegli la chiave privata`, properties: ['openFile', 'showHiddenFiles'] }); if (r.canceled) return null
    const k = { ...readKey(r.filePaths[0]), id: randomUUID(), updatedAt: 0 } as SshKey; await store.put(k); return k.id
  },
  keyDelete: async (id: string) => { if (store.items<Session>('session').some(s => s.keyId === id && s.auth === 'key')) throw new Error(tr`La chiave è usata da almeno una sessione`); await store.remove(id) },
  importMoba,

  openSsh, openLocal: (id: string, c: number, r: number, what?: string) => {
    if (what === 'vcxsrv') { if (!win32) throw new Error(tr`VcXsrv serve solo su Windows`); return openPty(id, tr`Installazione VcXsrv`, 'local', process.env.ComSpec || 'cmd.exe', ['/d', '/c', 'winget', 'install', '--id', 'marha.VcXsrv', '--exact', '--source', 'winget'], os.homedir(), {}, c, r, () => setTimeout(push, 500)) }
    if (what === 'openvpn' && !win32) {
      const how = ([['apt', 'apt install openvpn'], ['dnf', 'dnf install openvpn'], ['zypper', 'zypper install openvpn'], ['pacman', 'pacman -S openvpn']] as const).find(([p]) => find(p)); if (!how) throw new Error(tr`Non so installare programmi su questa distribuzione: installa il pacchetto "openvpn"`)
      return openPty(id, tr`Installazione OpenVPN`, 'local', '/bin/sh', ['-c', `echo '$ sudo ${how[1]}'; exec sudo ${how[1]}`], os.homedir(), {}, c, r, () => setTimeout(push, 500))
    }
    if (what === 'openvpn') { return openPty(id, tr`Installazione OpenVPN`, 'local', process.env.ComSpec || 'cmd.exe', ['/d', '/c', 'winget', 'install', '--id', 'OpenVPNTechnologies.OpenVPN', '--exact', '--source', 'winget'], os.homedir(), {}, c, r, () => setTimeout(push, 500)) }
    const [f, ...a] = settings.shell.trim().split(/\s+/); openPty(id, tr`Terminale locale`, 'local', f, a, os.homedir(), {}, c, r)
  },
  openAgent,
  write: (id: string, d: string) => { tabs.get(id)?.write(str(d, 5 << 20)) },
  resize: (id: string, c: number, r: number) => { tabs.get(id)?.resize(c | 0, r | 0) },
  close: (id: string) => { const t = tabs.get(id); if (!t) return; ai.dropTab(id); tabs.delete(id); t.close() },
  ai: async (id: string, on: boolean) => {
    const t = tabs.get(id); if (!t || t.kind !== 'ssh') return false
    if (on && !t.ai) {
      if (!await confirm(tr`Accendere l'AI su ${t.name}?`, tr`L'AI (Claude Code, Codex o un programma collegato con MCP) potrà leggere questo terminale, compreso quello che è già scritto sopra. Il testo letto viene inviato a chi fornisce l'AI, per esempio Anthropic o OpenAI.\n\nOgni comando dovrai comunque approvarlo tu.`, tr`Accendi AI`)) return false
      audit.add({ client: 'utente', host: t.host, action: 'AI accesa' })
    } else if (!on && t.ai) { audit.add({ client: 'utente', host: t.host, action: 'AI spenta' }); ai.dropTab(id) }
    return t.ai = on
  },
  decide: (id: string, d: any) => ai.decide(id, d),
  audit: () => ({ rows: audit.rows().slice(-1000).reverse(), broken: audit.verify() }),
  auditExport: async () => { const r = await dialog.showSaveDialog(win!, { defaultPath: `registro-ai-${new Date().toISOString().slice(0, 10)}.csv` }); if (r.filePath) fs.writeFileSync(r.filePath, audit.csv()); return !!r.filePath },

  rdp: async (id: string) => {
    const s = store.get<Session>(id); if (!s || s.kind !== 'rdp') throw new Error(tr`Sessione non trovata`)
    let user = s.user, domain = s.domain ?? '', password = s.password
    const m = /^([^\\]+)\\(.+)$/.exec(user); if (m) { domain ||= m[1] === '.' ? '' : m[1]; user = m[2] }
    if (!user || password === undefined) {
      const a = await askIn(desks.of(id))({ title: tr`Accesso a ${s.name}`, fields: [...(user ? [] : [{ label: tr`Utente`, secret: false }]), { label: tr`Password`, secret: true }], ok: tr`Collegati` }); if (!a) throw new Error(tr`Annullato`)
      if (!user) user = a.shift()!; password = a[0]
    }
    return { ...await rdp.ticket(s), user, domain, password, host: `${s.host}:${s.port}` }
  },

  sftpHome: async (id: string) => sftp.real(await sf(id), '.'),
  sftpList: async (id: string, d: string) => sftp.list(await sf(id), d),
  sftpRead: async (id: string, f: string) => sftp.readText(await sf(id), f),
  sftpWrite: async (id: string, f: string, t: string, m: number) => sftp.writeText(await sf(id), f, t, m, settings.backupOnEdit),
  sftpMkdir: async (id: string, d: string) => { await sftp.mkdir(await sf(id), d) },
  sftpRename: async (id: string, a: string, b: string) => sftp.rename(await sf(id), a, b),
  sftpRemove: async (id: string, f: string, dir: boolean) => { if (!await confirm(tr`Eliminare ${path.posix.basename(f)}?`, tr`${f}\n\nSul server non c'è un cestino.`, tr`Elimina`, true)) return false; await sftp.remove(await sf(id), f, dir); return true },
  sftpUpload: async (id: string, dir: string, files?: string[]) => {
    if (!files) { const r = await dialog.showOpenDialog(win!, { properties: ['openFile', 'multiSelections'] }); if (r.canceled) return 0; files = r.filePaths }
    return sftp.upload(await sf(id), files, dir, n => confirm(tr`Sovrascrivere?`, tr`Esistono già sul server:\n${n.slice(0, 15).join('\n')}`, tr`Sovrascrivi`, true), progress(id))
  },
  sftpDownload: async (id: string, f: string) => {
    const r = await dialog.showSaveDialog(win!, { defaultPath: path.join(app.getPath('downloads'), sftp.safeName(path.posix.basename(f))) }); if (!r.filePath) return 0
    const n = await sftp.download(await sf(id), f, r.filePath, progress(id)); if (n) shell.showItemInFolder(r.filePath); return n
  },
  copy: (t: string) => clipboard.writeText(str(t, 5 << 20)),
  /** Testo da incollare senza caratteri di controllo. Più righe in una shell che le eseguirebbe subito: prima si chiede. */
  paste: async (bracketed: boolean) => {
    const t = (await clipboard.readText()).replace(/\r\n?/g, '\n').replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, ''), lines = t.trimEnd().split('\n')
    if (!bracketed && (lines.length > 1 || t.endsWith('\n')) && !await confirm(lines.length > 1 ? tr`Incollare ${lines.length} righe?` : tr`Incollare anche l'Invio?`, tr`Il server le eseguirà subito.\n\n${lines.slice(0, 12).join('\n').slice(0, 1200)}${lines.length > 12 ? tr`\n… altre ${lines.length - 12} righe` : ''}`, tr`Incolla`)) return ''
    return t
  },
}
if (testing) { api.testImport = importMobaFile; api.testVpn = importVpn; api.testSync = async (f: string) => { settings.syncFile = f; saveSettings(); await store.syncNow() } }

ipcMain.handle('call', async (e, method: string, ...args: unknown[]) => {
  const desk = desks.owner(e.senderFrame)
  if (e.senderFrame !== win?.webContents.mainFrame && desk === undefined || !e.senderFrame?.url.startsWith('app://plancia/')) return { error: tr`Non consentito` }
  // La finestra di un desktop remoto può solo sbloccare Plancia e occuparsi della propria sessione.
  if (desk !== undefined && !['state', 'unlock', 'activity', 'answer'].includes(method) && !(['rdp', 'rdpSize', 'deskInfo', 'deskFull', 'deskCommand'].includes(method) && args[0] === desk)) return { error: tr`Non consentito` }
  try {
    const f = Object.hasOwn(open, method) ? open[method] : store.status === 'aperto' && Object.hasOwn(api, method) ? api[method] : null
    if (!f) return { error: store.status === 'aperto' ? tr`Comando sconosciuto` : tr`Plancia è bloccata` }
    return { value: await f(...args) }
  } catch (err: any) { return { error: err?.message ?? String(err) } }
})

// ---------- finestra ----------
const colors = () => settings.theme === 'chiaro' ? { color: '#f4f5f8', symbolColor: '#3b4252' } : { color: '#0c0e14', symbolColor: '#aab2c5' }
const overlay = () => { if (win && process.platform !== 'darwin') try { win.setTitleBarOverlay({ ...colors(), height: 44 }) } catch { /* non supportato */ } win?.setBackgroundColor(colors().color) }
function createWindow() {
  win = new BrowserWindow({
    width: 1440, height: 900, minWidth: 820, minHeight: 520, show: false, backgroundColor: colors().color, title: 'Plancia',
    titleBarStyle: 'hidden', titleBarOverlay: { ...colors(), height: 44 }, icon: path.join(__dirname, 'ui', 'icon.png'),
    webPreferences: { preload: path.join(__dirname, 'preload.js'), contextIsolation: true, sandbox: true, nodeIntegration: false, webviewTag: false, navigateOnDragDrop: false, spellcheck: false },
  })
  win.once('ready-to-show', () => win?.show())
  // Se la finestra si apre in secondo piano, attivandola la tastiera resterebbe fuori dalla pagina.
  win.on('focus', () => win?.webContents.focus())
  win.webContents.setWindowOpenHandler(({ url }) => { if (/^https?:\/\//.test(url)) void shell.openExternal(url); return { action: 'deny' } })
  win.webContents.on('will-navigate', e => e.preventDefault())
  win.on('close', e => {
    const n = [...tabs.values()].filter(t => t.alive && t.kind === 'ssh').length, m = tunnels.active, k = desks.size, what = [n && (n === 1 ? tr`1 sessione SSH` : tr`${n} sessioni SSH`), k && (k === 1 ? tr`1 desktop remoto` : tr`${k} desktop remoti`), m && tr`${m} tunnel`].filter(Boolean).join(', ')
    if (what && !testing && !updating && dialog.showMessageBoxSync(win!, { type: 'question', message: tr`Ancora aperti: ${what}. Chiudere Plancia?`, buttons: [tr`Chiudi Plancia`, tr`Annulla`], defaultId: 1, cancelId: 1 })) e.preventDefault()
  })
  win.on('closed', () => { win = null; desks.closeAll() })
  void win.loadURL('app://plancia/index.html')
}
if (!app.requestSingleInstanceLock()) app.quit()
else {
  app.on('second-instance', () => { if (win?.isMinimized()) win.restore(); win?.focus() })
  void app.whenReady().then(() => {
    applyLang()
    Menu.setApplicationMenu(null)
    const root = path.join(__dirname, 'ui'), MIME: Record<string, string> = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8', '.png': 'image/png' }
    protocol.handle('app', q => {
      const f = path.normalize(path.join(root, decodeURIComponent(new URL(q.url).pathname)))
      return f.startsWith(root + path.sep) ? fs.promises.readFile(f).then(b => new Response(b, { headers: { 'Content-Type': MIME[path.extname(f)] ?? 'application/octet-stream', 'X-Content-Type-Options': 'nosniff' } }), () => new Response(null, { status: 404 })) : new Response(null, { status: 403 })
    })
    const mine = (u?: string) => !!u?.startsWith('app://plancia')
    session.defaultSession.setPermissionRequestHandler((wc, perm, cb) => cb(mine(wc?.getURL()) && ['clipboard-read', 'clipboard-sanitized-write', 'keyboardLock', 'fullscreen', 'pointerLock'].includes(perm)))
    session.defaultSession.setPermissionCheckHandler((_w, perm, origin) => mine(origin) && ['clipboard-read', 'clipboard-sanitized-write', 'keyboardLock', 'fullscreen', 'pointerLock'].includes(perm))
    powerMonitor.on('lock-screen', lock); powerMonitor.on('suspend', lock)
    createWindow()
  })
  app.on('window-all-closed', () => { for (const t of tabs.values()) t.close(); tunnels.stopAll(); vpns.stopAll(); ai.stop(); rdp.close(); app.quit() })
}
