import { useEffect, useState } from 'preact/hooks'
import type {
  AuditRow,
  HostCa,
  MultiResult,
  Proposal,
  PublicKey,
  PublicSession,
  PublicTunnel,
  PublicVpn,
  Session,
  Settings,
  Snippet,
  UpdateState,
  VaultEntry,
} from '../shared/types'
import type { Clash } from '../shared/clash'
import { kindOf, target } from './kinds'
import { folderColor } from '../shared/colors'
import { getLang, setLang, tr } from '../shared/i18n'
import { clear } from '../shared/names'
import type { SettingsTab } from './settings'

export interface AppState {
  status: 'nuovo' | 'bloccato' | 'aperto'
  sync: {
    state: 'off' | 'ok' | 'errore' | 'password' | /** The file holds another vault. */ 'estraneo'
    message?: string
  }
  settings: Settings
  platform: string
  /** Plancia can drag files out to Explorer. */ explorer?: boolean
  lang: string
  /** Unlocking with Windows Hello: "no" = it isn't there. */ hello?: 'no' | 'spento' | 'acceso' | 'scaduto'
  /** Starts together with the PC. */ autostart: boolean
  /** This time it started together with the PC, minimised. */ quiet: boolean
  /** The vaults of this PC, this one included. */ vaults: VaultEntry[]
  groups: string[]
  /** Colour of the groups that have one. */ colors: Record<string, string>
  version: string
  sessions: PublicSession[]
  keys: PublicKey[]
  hostCas: HostCa[]
  tunnels: PublicTunnel[]
  snippets: Snippet[]
  x11: boolean
  desks: string[]
  vpns: PublicVpn[]
  openvpn: boolean
  update: UpdateState
  /** Lines of the AI log the disk hasn't accepted yet. */ auditWaiting?: number
}
export interface AskQ {
  id: string
  title: string
  text?: string
  danger?: boolean
  fields?: { label: string; secret: boolean }[]
  ok: string
  /** From one vault to another, to be shown with their colours. */ vaults?: { name: string; color: string }[]
  /** A box to tick. */ check?: string
  /** A second way of doing it. */ other?: string
  /** Names that are already there. */ clash?: { at: string; list: Clash[] }
  /** The page itself is asking, and not the engine. */ reply?: (yes: boolean) => void
}
export interface TabUi {
  id: string
  kind: Session['kind'] | 'local'
  sessionId?: string
  title: string
  sub: string
  group: number
  state: 'apre' | 'aperta' | 'chiusa'
  message?: string
  ai: boolean
  files: boolean
  aiSeen?: number
  run: number
  what?: string
  /** The folder its files show: after connecting again one goes on from there. */ dir?: string
  /** The folders to go back to and forward to, the nearest one last. */ trail?: { back: string[]; ahead: string[] }
  job?: Job
  /**
   * A terminal that starts from a command, for example inside a container: it belongs to that server, but it isn't the
   * server.
   */ inside?: {
    run: string
    name: string
  }
}
/** What is under way in the files of a tab: one operation at a time. */
export interface Job {
  id: string
  name: string
  done: number
  total: number
  /** File `n` of `of`. */ n?: number
  of?: number
  stopping?: boolean
  /** The tab it reads from, if that is another one. */ from?: string
}
/** What came of an operation on several files. `skipped`: path and reason of what was left out. */
export interface Outcome {
  done: number
  /** The names that are now in the target folder. */ names: string[]
  skipped: [string, string][]
  /** How many the user wanted to leave as they are. */ left?: number
  /** Asked about a move, the user wanted a copy. */ copied?: boolean
  /** To be read before it goes away. */ note?: string
  /** Completes the good news. */ hint?: string
}
export interface Report extends Pick<Outcome, 'skipped'> {
  text: string
}
export interface MenuItem {
  icon: string
  label: string
  keys: string
  run: () => void
  off?: boolean
  /** Begins a new group. */ line?: boolean
}
export interface OpenMenu {
  x: number
  y: number
  items: MenuItem[]
  /** Opened from the keyboard: the first item is ready to be chosen. */ keyboard: boolean
  /** Who gets the keyboard back. */ back: HTMLElement
}
export interface Toast {
  id: number
  text: string
  bad: boolean
  slot?: string
}
interface Native {
  call(m: string, ...a: any[]): Promise<{ value?: any; error?: string }>
  on(f: (e: string, d: any) => void): void
  pathOf(f: File): string
  /** Rust only: a piece of a dragged file. */ piece?(id: string, b: Uint8Array): Promise<void>
  /** The text of a terminal about to open, straight from the engine. */ screen(
    id: string,
    draw: (text: string | Uint8Array) => void,
  ): Promise<void>
}
declare global {
  interface Window {
    plancia: Native
  }
}

export async function call<T = any>(m: string, ...a: any[]): Promise<T> {
  const r = await window.plancia.call(m, ...a)
  if (r.error !== undefined) throw new Error(r.error)
  return r.value
}
export const pathOf = (f: File) => window.plancia.pathOf(f)

const subs = new Map<string, Set<(d: any) => void>>()
export function on(e: string, f: (d: any) => void) {
  let s = subs.get(e)
  if (!s) subs.set(e, (s = new Set()))
  s.add(f)
  return () => {
    s!.delete(f)
  }
}
window.plancia.on((e, d) => subs.get(e)?.forEach(f => f(d)))

/** The interface's only state: a few fields, updated with set(). */
export const ui = {
  app: null as AppState | null,
  tabs: [] as TabUi[],
  groups: 1,
  full: null as string | null,
  active: [null, null, null, null] as (string | null)[],
  focus: 0,
  asks: [] as AskQ[],
  /** What has to be read before it goes away. */ reports: [] as Report[],
  menu: null as OpenMenu | null,
  proposals: [] as Proposal[],
  toasts: [] as Toast[],
  aiOpen: false,
  sidebar: true,
  /** Dashboard open: the tab to show, empty = the active one. */ dash: null as string | null,
  modal: null as
    | null
    | { type: 'session'; session?: Partial<PublicSession> }
    | { type: 'group'; path: string; parent?: string }
    | { type: 'settings'; tab?: SettingsTab }
    | { type: 'password' }
    | { type: 'info' }
    | { type: 'audit' }
    | { type: 'palette' }
    | { type: 'tunnels' }
    | { type: 'vpn' }
    | { type: 'hostca' }
    | { type: 'vault'; vault?: VaultEntry; gate?: boolean }
    | { type: 'snippets'; tabId?: string }
    | { type: 'multi'; command?: string }
    | { type: 'file'; tabId: string; path: string; text: string; mtime: number; dirty?: boolean },
}
/** A window or a question is on top: the keyboard belongs to it. */
export const covered = () => !!(ui.modal || ui.asks.length || ui.reports.length)
const listeners = new Set<() => void>()
export function set(p: Partial<typeof ui>) {
  Object.assign(ui, p)
  listeners.forEach(f => f())
}
/** Resolves as soon as it is true. */
export const when = (is: () => boolean) =>
  new Promise<void>(ok => {
    const look = () => {
      if (!is()) return
      listeners.delete(look)
      ok()
    }
    listeners.add(look)
    look()
  })
export function useUi() {
  const [, f] = useState(0)
  useEffect(() => {
    const g = () => f(n => n + 1)
    listeners.add(g)
    return () => {
      listeners.delete(g)
    }
  }, [])
  return ui
}

let toastId = 0
for (const e of ['error', 'unhandledrejection'] as const)
  addEventListener(
    e,
    (x: any) =>
      void call(
        'note',
        `${e}: ${x.message ?? x.reason?.message ?? x.reason} ${x.filename ?? ''}:${x.lineno ?? ''}`,
      ).catch(() => {}),
  )
export const saveLog = () =>
  attempt(async () => {
    if (await call('logExport')) toast(tr`Log salvato`)
  })
/** `slot`: where it comes from. What is said there next takes its place, because it has made it out of date. */
export function toast(message: string, bad = false, slot?: string) {
  const id = ++toastId,
    text = clear(message, 1000)
  /* the same notice isn't repeated in a column */ set({
    toasts: [
      ...ui.toasts.filter(t => t.text !== text && (!slot || t.slot !== slot)).slice(-3),
      { id, text, bad, slot },
    ],
  })
  setTimeout(() => set({ toasts: ui.toasts.filter(t => t.id !== id) }), bad ? 9000 : 4000)
}
/** What was said there is out of date. */
export const hush = (slot: string) => {
  if (ui.toasts.some(t => t.slot === slot)) set({ toasts: ui.toasts.filter(t => t.slot !== slot) })
}
/** What is running goes on while Plancia is locked, but nobody is in front of it. */
export const locked = () => ui.app?.status !== 'aperto'
/** Something the user must not miss, for example where a file has ended up: it waits until it has been read. */
export const report = (r: Report) => set({ reports: [...ui.reports, r] })
/** Runs and shows the error, if any. The user's "Annullato" (cancelled) aren't errors. */
export async function attempt<T>(
  f: () => Promise<T>,
  say: (text: string, bad: boolean) => void = toast,
): Promise<T | undefined> {
  try {
    return await f()
  } catch (e: any) {
    if (e.message !== tr`Annullato`) say(e.message, true)
  }
}
/**
 * The reason for a close arrives from the program by another road and may lose the race with the close itself: it is
 * given half a second.
 */
export async function reason(get: () => string) {
  for (let i = 0; i < 10 && !get(); i++) await new Promise(ok => setTimeout(ok, 50))
  return get()
}

/**
 * The language arrives with the state: it must be set also when it is the interface that asks for the state, or the
 * first screen stays in Italian.
 */
const withLanguage = <T extends AppState>(app: T) => {
  document.documentElement.lang = setLang(app.lang)
  return app
}
export const getState = () => call('state').then(withLanguage<any>)
on('state', (app: AppState) => set({ app: withLanguage(app) }))
on('ask', (q: AskQ) => set({ asks: [...ui.asks, q] }))
on('ask-clear', () => {
  for (const q of ui.asks) q.reply?.(false)
  set({ asks: [] })
})
/** A question of the page, for what the engine knows nothing about. */
const askHere = (q: Omit<AskQ, 'id' | 'reply'>) =>
  new Promise<boolean>(reply => set({ asks: [...ui.asks, { ...q, id: crypto.randomUUID(), reply }] }))
on('ask-gone', (id: string) => set({ asks: ui.asks.filter(q => q.id !== id) }))
/** Deleting thousands of small files brings an event for each of them: the last one before a frame is enough. */
const progress = new Map<string, Partial<Job>>()
on('transfer', ({ id, ...m }) => {
  if (!progress.size)
    requestAnimationFrame(() => {
      for (const [tab, now] of progress) {
        const job = jobOf(tab)
        if (job) patchTab(tab, { job: { ...job, ...now } })
      }
      progress.clear()
    })
  progress.set(id, m)
})
on('proposals', (proposals: Proposal[]) =>
  set({
    proposals,
    aiOpen: proposals.length ? true : ui.aiOpen,
    ...(proposals.length > ui.proposals.length && ui.modal?.type === 'settings' ? { modal: null } : {}),
  }),
)
on('closed', ({ id, message }) => patchTab(id, { state: 'chiusa', message, ai: false, files: false, job: undefined }))
on('notice', m => (m.keep ? report({ text: m.message, skipped: [] }) : toast(m.message, m.bad)))
on('ai', ({ id, on: ai }) => patchTab(id, { ai }))
on('ai-open', ({ session, tab }) => {
  const s = ui.app?.sessions.find(x => x.id === session)
  if (!s) return void call('close', tab)
  // Whoever has a window open is working in it, perhaps on a file that isn't saved: only their own clicks close it.
  const { modal } = ui
  addTab({ id: tab, kind: s.kind, sessionId: s.id, title: s.name, sub: target(s) })
  set({ modal })
})
on('ai-seen', id => patchTab(id, { aiSeen: Date.now() }))
export function patchTab(id: string, p: Partial<TabUi>) {
  set({ tabs: ui.tabs.map(t => (t.id === id ? { ...t, ...p } : t)) })
}
export const jobOf = (tab: string) => ui.tabs.find(t => t.id === tab)?.job

/**
 * `hand`: lock asked for by hand, whoever asked for it doesn't want to be offered the unlock straight away. `half`: the
 * password is being typed, and the rest of it must not end up elsewhere if something else unlocks.
 */
export const lock = { hand: false, first: true, half: false }
export const lockNow = () => {
  lock.hand = true
  void call('lock').catch(() => {})
}
/** Turns on a machine that is off. If there is a bridge server the signal leaves from there. */
export const wake = (s: PublicSession) =>
  attempt(async () => {
    await call('wake', s.id)
    toast(tr`Segnale di accensione mandato a ${s.name}: può metterci qualche minuto`)
  })
export function openSession(s: PublicSession) {
  const { as } = kindOf(s.kind)
  if (as === 'ext') {
    set({ modal: null })
    return void attempt(() => call('openExternal', s.id))
  }
  if (as === 'desk' && !ui.app!.settings.rdpTabs) {
    set({ modal: null })
    return void attempt(() => call('deskOpen', s.id))
  }
  addTab({ kind: s.kind, sessionId: s.id, title: s.name, sub: target(s) })
}
export function addTab(
  t: Pick<TabUi, 'kind' | 'title' | 'sub'> & {
    id?: string
    sessionId?: string
    what?: string
    inside?: TabUi['inside']
  },
) {
  const tab: TabUi = { id: crypto.randomUUID(), ...t, group: ui.focus, state: 'apre', ai: false, files: false, run: 0 }
  const active = [...ui.active]
  active[ui.focus] = tab.id
  set({ tabs: [...ui.tabs, tab], active, modal: null })
}
export async function closeTab(id: string) {
  if (ui.tabs.some(x => x.job && (x.id === id || x.job.from === id))) {
    const q = {
      title: tr`Chiudere la scheda?`,
      text: tr`Qui è ancora in corso un'operazione sui file. Se chiudi la scheda, si ferma.`,
      ok: tr`Chiudi scheda`,
    }
    if (!(await askHere(q))) return
  }
  const t = ui.tabs.find(t => t.id === id)
  if (!t) return
  void call('close', id).catch(() => {})
  const tabs = ui.tabs.filter(x => x.id !== id),
    active = [...ui.active]
  if (active[t.group] === id) active[t.group] = tabs.filter(x => x.group === t.group).at(-1)?.id ?? null
  if (ui.full === id) fullTab(null)
  set({ tabs, active })
  compact()
}
export function activate(id: string) {
  const t = ui.tabs.find(t => t.id === id)
  if (!t) return
  const active = [...ui.active]
  active[t.group] = id
  set({ active, focus: t.group })
}
export function moveTab(id: string, group: number) {
  const t = ui.tabs.find(t => t.id === id)
  if (!t || t.group === group) return
  const from = t.group,
    tabs = ui.tabs.map(x => (x.id === id ? { ...x, group } : x)),
    active = [...ui.active]
  active[group] = id
  if (active[from] === id) active[from] = tabs.filter(x => x.group === from).at(-1)?.id ?? null
  set({ tabs, active, focus: group })
  compact()
}
/**
 * Full screen remote desktop. The whole page goes full screen, so the bar, the questions and the notices stay visible.
 */
export function fullTab(id: string | null) {
  set({ full: id })
  if (!id) return void (document.fullscreenElement && document.exitFullscreen().catch(() => {}))
  document.documentElement.requestFullscreen().then(
    () => (navigator as any).keyboard?.lock?.(),
    () => set({ full: null }),
  )
}
document.addEventListener('fullscreenchange', () => {
  if (!document.fullscreenElement && ui.full) set({ full: null })
})
/** All the groups: those created and those born from the sessions, intermediate levels included. */
export function groupsOf(app: AppState) {
  const all = new Set<string>()
  for (const p of [...app.groups, ...app.sessions.map(s => s.folder)]) {
    const x = p.split('/').filter(Boolean)
    x.forEach((_p, i) => all.add(x.slice(0, i + 1).join('/')))
  }
  return [...all].sort((a, b) => a.localeCompare(b, getLang()))
}
/** The customer's colour to give to a tab or a window: that of its session's group. */
export const tint = (app: AppState, sessionId?: string) => {
  const s = app.sessions.find(x => x.id === sessionId)
  return s && folderColor(app.colors, s.folder)
}
export const tinted = (c?: string) => (c ? ({ '--g': c } as any) : undefined)
export const RDP_SIZES = ['1280x720', '1366x768', '1600x900', '1920x1080', '1920x1200', '2560x1440', '3840x2160']
/** Splits the screen: moves the active tab to a new pane (4 at most). */
export function split() {
  const id = ui.active[ui.focus]
  if (ui.groups >= 4 || !id) return
  if (ui.tabs.filter(t => t.group === ui.focus).length < 2) {
    set({ focus: ui.groups, groups: ui.groups + 1 })
    return
  }
  const g = ui.groups
  set({ groups: g + 1 })
  moveTab(id, g)
}
/** A pane left empty closes by itself. */
export function compact() {
  for (let g = ui.groups - 1; g >= 0 && ui.groups > 1; g--)
    if (!ui.tabs.some(t => t.group === g)) {
      const active = [...ui.active]
      active.splice(g, 1)
      active.push(null)
      set({
        groups: ui.groups - 1,
        active,
        tabs: ui.tabs.map(t => (t.group > g ? { ...t, group: t.group - 1 } : t)),
        focus: Math.min(ui.focus > g ? ui.focus - 1 : ui.focus, ui.groups - 2),
      })
    }
}
/** With the comma or the point of the language. Making a formatter is slow, so there is one for each. */
const figures = new Map<string, Intl.NumberFormat>()
const figure = (n: number, digits: number) => {
  const key = getLang() + digits
  let f = figures.get(key)
  if (!f) {
    f = new Intl.NumberFormat(getLang(), { minimumFractionDigits: digits, maximumFractionDigits: digits })
    figures.set(key, f)
  }
  return f.format(n)
}
export const size = (n: number) =>
  n < 1024
    ? `${n} B`
    : n < 1 << 20
      ? `${figure(n / 1024, 1)} KB`
      : n < 1 << 30
        ? `${figure(n / (1 << 20), 1)} MB`
        : `${figure(n / (1 << 30), 2)} GB`
export type { AuditRow, MultiResult, Proposal, PublicSession, PublicTunnel, PublicVpn, Settings, Snippet }
