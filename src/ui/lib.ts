import { useEffect, useState } from 'preact/hooks'
import type { AuditRow, MultiResult, Proposal, PublicKey, PublicSession, PublicTunnel, PublicVpn, Session, Settings, Snippet, UpdateState } from '../shared/types'
import { kindOf, target } from './kinds'
import { tinta } from '../shared/colors'
import { getLang, setLang, tr } from '../shared/i18n'

export interface AppState { status: 'nuovo' | 'bloccato' | 'aperto'; sync: { state: 'off' | 'ok' | 'errore' | 'password'; message?: string }; settings: Settings; platform: string; lang: string; /** Sblocco con Windows Hello: "no" = non c'è. */ hello?: 'no' | 'spento' | 'acceso' | 'scaduto'; /** Parte insieme al PC. */ autostart: boolean; /** Questa volta è partita insieme al PC, ridotta a icona. */ quiet: boolean; groups: string[]; /** Colore dei gruppi che ne hanno uno. */ colors: Record<string, string>; version: string; sessions: PublicSession[]; keys: PublicKey[]; tunnels: PublicTunnel[]; snippets: Snippet[]; x11: boolean; desks: string[]; vpns: PublicVpn[]; openvpn: boolean; update: UpdateState; /** Righe del registro AI che il disco non ha ancora accettato. */ auditWaiting?: number }
export interface AskQ { id: string; title: string; text?: string; danger?: boolean; fields?: { label: string; secret: boolean }[]; ok: string }
export interface TabUi { id: string; kind: Session['kind'] | 'local'; sessionId?: string; title: string; sub: string; group: number; state: 'apre' | 'aperta' | 'chiusa'; message?: string; ai: boolean; files: boolean; aiSeen?: number; run: number; what?: string; /** Terminale che parte da un comando, per esempio dentro un container: è di quel server, ma non è il server. */ inside?: { run: string; name: string } }
export interface Toast { id: number; text: string; bad: boolean }
interface Native { call(m: string, ...a: any[]): Promise<{ value?: any; error?: string }>; on(f: (e: string, d: any) => void): void; pathOf(f: File): string; /** Solo in Rust: un pezzo di un file trascinato. */ piece?(id: string, b: Uint8Array): Promise<void> }
declare global { interface Window { plancia: Native } }

export async function call<T = any>(m: string, ...a: any[]): Promise<T> { const r = await window.plancia.call(m, ...a); if (r.error !== undefined) throw new Error(r.error); return r.value }
export const pathOf = (f: File) => window.plancia.pathOf(f)

const subs = new Map<string, Set<(d: any) => void>>()
export function on(e: string, f: (d: any) => void) { let s = subs.get(e); if (!s) subs.set(e, s = new Set()); s.add(f); return () => { s!.delete(f) } }
window.plancia.on((e, d) => subs.get(e)?.forEach(f => f(d)))

/** Stato unico dell'interfaccia: pochi campi, aggiornati con set(). */
export const ui = {
  app: null as AppState | null, tabs: [] as TabUi[], groups: 1, full: null as string | null, active: [null, null, null, null] as (string | null)[], focus: 0,
  asks: [] as AskQ[], proposals: [] as Proposal[], toasts: [] as Toast[],
  aiOpen: false, sidebar: true, /** Dashboard aperta: la scheda da mostrare, vuoto = quella attiva. */ dash: null as string | null, modal: null as null | { type: 'session'; session?: Partial<PublicSession> } | { type: 'group'; path: string; parent?: string } | { type: 'settings' } | { type: 'info' } | { type: 'audit' } | { type: 'palette' } | { type: 'tunnels' } | { type: 'vpn' } | { type: 'snippets'; tabId?: string } | { type: 'multi'; command?: string } | { type: 'file'; tabId: string; path: string; text: string; mtime: number },
}
const listeners = new Set<() => void>()
export function set(p: Partial<typeof ui>) { Object.assign(ui, p); listeners.forEach(f => f()) }
export function useUi() { const [, f] = useState(0); useEffect(() => { const g = () => f(n => n + 1); listeners.add(g); return () => { listeners.delete(g) } }, []); return ui }

let toastId = 0
for (const e of ['error', 'unhandledrejection'] as const) addEventListener(e, (x: any) => void call('note', `${e}: ${x.message ?? x.reason?.message ?? x.reason} ${x.filename ?? ''}:${x.lineno ?? ''}`).catch(() => { }))
export const saveLog = () => attempt(async () => { if (await call('logExport')) toast(tr`Log salvato`) })
export function toast(text: string, bad = false) { const id = ++toastId; /* lo stesso avviso non si ripete in colonna */ set({ toasts: [...ui.toasts.filter(t => t.text !== text).slice(-3), { id, text, bad }] }); setTimeout(() => set({ toasts: ui.toasts.filter(t => t.id !== id) }), bad ? 9000 : 4000) }
/** Esegue e mostra l'eventuale errore. Gli "Annullato" dell'utente non sono errori. */
export async function attempt<T>(f: () => Promise<T>): Promise<T | undefined> { try { return await f() } catch (e: any) { if (e.message !== tr`Annullato`) toast(e.message, true) } }
/** Il motivo di una chiusura arriva dal programma su un'altra strada e può perdere la corsa con la chiusura stessa: gli si lascia mezzo secondo. */
export async function reason(get: () => string) { for (let i = 0; i < 10 && !get(); i++) await new Promise(ok => setTimeout(ok, 50)); return get() }

/** La lingua arriva con lo stato: va impostata anche quando è l'interfaccia a chiederlo, altrimenti la prima schermata resta in italiano. */
const inLingua = <T extends AppState>(app: T) => { document.documentElement.lang = setLang(app.lang); return app }
export const getState = () => call('state').then(inLingua<any>)
on('state', (app: AppState) => set({ app: inLingua(app) })); on('ask', (q: AskQ) => set({ asks: [...ui.asks, q] })); on('ask-clear', () => set({ asks: [] })); on('ask-gone', (id: string) => set({ asks: ui.asks.filter(q => q.id !== id) }))
on('proposals', (proposals: Proposal[]) => set({ proposals, aiOpen: proposals.length ? true : ui.aiOpen, ...proposals.length > ui.proposals.length && ui.modal?.type === 'settings' ? { modal: null } : {} }))
on('closed', ({ id, message }) => patchTab(id, { state: 'chiusa', message, ai: false, files: false }))
on('notice', m => toast(m.message, m.bad))
on('ai', ({ id, on: ai }) => patchTab(id, { ai }))
on('ai-open', ({ session, tab }) => { const s = ui.app?.sessions.find(x => x.id === session); if (s) addTab({ id: tab, kind: s.kind, sessionId: s.id, title: s.name, sub: target(s) }); else void call('close', tab) })
on('ai-seen', id => patchTab(id, { aiSeen: Date.now() }))
export function patchTab(id: string, p: Partial<TabUi>) { set({ tabs: ui.tabs.map(t => t.id === id ? { ...t, ...p } : t) }) }

/** Blocco chiesto a mano: chi l'ha chiesto non vuole vedersi proporre subito lo sblocco. */
export const lock = { hand: false, first: true }
export const lockNow = () => { lock.hand = true; void call('lock').catch(() => { }) }
/** Accende una macchina spenta. Se c'è un server ponte il segnale parte da lì. */
export const wake = (s: PublicSession) => attempt(async () => { await call('wake', s.id); toast(tr`Segnale di accensione mandato a ${s.name}: può metterci qualche minuto`) })
export function openSession(s: PublicSession) {
  const { as } = kindOf(s.kind); if (as === 'ext') { set({ modal: null }); return void attempt(() => call('openExternal', s.id)) }
  if (as === 'desk' && !ui.app!.settings.rdpTabs) { set({ modal: null }); return void attempt(() => call('deskOpen', s.id)) }
  addTab({ kind: s.kind, sessionId: s.id, title: s.name, sub: target(s) })
}
export function addTab(t: Pick<TabUi, 'kind' | 'title' | 'sub'> & { id?: string; sessionId?: string; what?: string; inside?: TabUi['inside'] }) {
  const tab: TabUi = { id: crypto.randomUUID(), ...t, group: ui.focus, state: 'apre', ai: false, files: false, run: 0 }
  const active = [...ui.active]; active[ui.focus] = tab.id; set({ tabs: [...ui.tabs, tab], active, modal: null })
}
export function closeTab(id: string) {
  const t = ui.tabs.find(t => t.id === id); if (!t) return
  void call('close', id).catch(() => { }); const tabs = ui.tabs.filter(x => x.id !== id), active = [...ui.active]
  if (active[t.group] === id) active[t.group] = tabs.filter(x => x.group === t.group).at(-1)?.id ?? null
  if (ui.full === id) fullTab(null); set({ tabs, active }); compact()
}
export function activate(id: string) { const t = ui.tabs.find(t => t.id === id); if (!t) return; const active = [...ui.active]; active[t.group] = id; set({ active, focus: t.group }) }
export function moveTab(id: string, group: number) {
  const t = ui.tabs.find(t => t.id === id); if (!t || t.group === group) return
  const from = t.group, tabs = ui.tabs.map(x => x.id === id ? { ...x, group } : x), active = [...ui.active]
  active[group] = id; if (active[from] === id) active[from] = tabs.filter(x => x.group === from).at(-1)?.id ?? null
  set({ tabs, active, focus: group }); compact()
}
/** Desktop remoto a schermo intero. A tutto schermo va la pagina, così barra, domande e avvisi restano visibili. */
export function fullTab(id: string | null) {
  set({ full: id }); if (!id) return void (document.fullscreenElement && document.exitFullscreen().catch(() => { }))
  document.documentElement.requestFullscreen().then(() => (navigator as any).keyboard?.lock?.(), () => set({ full: null }))
}
document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement && ui.full) set({ full: null }) })
/** Tutti i gruppi: quelli creati e quelli nati dalle sessioni, compresi i livelli intermedi. */
export function groupsOf(app: AppState) { const all = new Set<string>(); for (const p of [...app.groups, ...app.sessions.map(s => s.folder)]) { const x = p.split('/').filter(Boolean); x.forEach((_p, i) => all.add(x.slice(0, i + 1).join('/'))) } return [...all].sort((a, b) => a.localeCompare(b, getLang())) }
/** Colore del cliente da dare a una scheda o a una finestra: quello del gruppo della sua sessione. */
export const tint = (app: AppState, sessionId?: string) => { const s = app.sessions.find(x => x.id === sessionId); return s && tinta(app.colors, s.folder) }
export const tinted = (c?: string) => c ? { '--g': c } as any : undefined
export const RDP_SIZES = ['1280x720', '1366x768', '1600x900', '1920x1080', '1920x1200', '2560x1440', '3840x2160']
/** Divide lo schermo: sposta la scheda attiva in un riquadro nuovo (massimo 4). */
export function split() {
  const id = ui.active[ui.focus]; if (ui.groups >= 4 || !id) return
  if (ui.tabs.filter(t => t.group === ui.focus).length < 2) { set({ focus: ui.groups, groups: ui.groups + 1 }); return }
  const g = ui.groups; set({ groups: g + 1 }); moveTab(id, g)
}
/** Un riquadro rimasto vuoto si chiude da solo. */
export function compact() {
  for (let g = ui.groups - 1; g >= 0 && ui.groups > 1; g--) if (!ui.tabs.some(t => t.group === g)) {
    const active = [...ui.active]; active.splice(g, 1); active.push(null)
    set({ groups: ui.groups - 1, active, tabs: ui.tabs.map(t => t.group > g ? { ...t, group: t.group - 1 } : t), focus: Math.min(ui.focus > g ? ui.focus - 1 : ui.focus, ui.groups - 2) })
  }
}
export const size = (n: number) => n < 1024 ? `${n} B` : n < 1 << 20 ? `${(n / 1024).toFixed(1)} KB` : n < 1 << 30 ? `${(n / (1 << 20)).toFixed(1)} MB` : `${(n / (1 << 30)).toFixed(2)} GB`
export type { AuditRow, MultiResult, Proposal, PublicSession, PublicTunnel, PublicVpn, Settings, Snippet }
