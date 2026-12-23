import * as path from 'node:path'
import { BrowserWindow, Display, Rectangle, screen, shell } from 'electron'
import type { Session, Settings } from '../shared/types'

const win32 = process.platform === 'win32'
/** Uno schermo del PC in punti veri, come li vede il desktop remoto. */
export interface Monitor extends Rectangle { id: number; scale: number; primary: boolean }
interface Desk { win: BrowserWindow; session: string; normal?: Rectangle; full: number[] | null }
type Saved = NonNullable<Settings['desks']>[string]

const even = (n: number) => Math.round(n / 2) * 2
/** Misure dei monitor rispetto al principale, che per RDP sta sempre in 0,0. */
export function layoutOf(list: Monitor[]) {
  const p = list.find(m => m.primary) ?? [...list].sort((a, b) => a.x - b.x || a.y - b.y)[0]
  return list.map(m => ({ left: m.x - p.x, top: m.y - p.y, right: m.x - p.x + m.width - 1, bottom: m.y - p.y + m.height - 1, primary: m === p }))
}
export const union = (l: Rectangle[]): Rectangle => { const x = Math.min(...l.map(r => r.x)), y = Math.min(...l.map(r => r.y)); return { x, y, width: Math.max(...l.map(r => r.x + r.width)) - x, height: Math.max(...l.map(r => r.y + r.height)) - y } }

/** Ogni desktop remoto ha la sua finestra, che può occupare uno o più schermi. */
export class Desks {
  private list = new Map<string, Desk>()
  constructor(private o: { saved: (id: string) => Saved; save: (id: string, s: Saved) => void; color: () => string; changed: () => void; closed: (w: Electron.WebContents) => void; screens?: Monitor[] }) { }
  get ids() { return [...this.list.keys()] }
  get size() { return this.list.size }
  of(id: string) { return this.list.get(id)?.win.webContents }
  /** La sessione a cui appartiene una finestra: può chiedere solo quella. */
  owner(frame: Electron.WebFrameMain | null) { for (const d of this.list.values()) if (frame && !d.win.isDestroyed() && d.win.webContents.mainFrame === frame) return d.session }
  send(event: string, data?: unknown) { for (const d of this.list.values()) if (!d.win.isDestroyed()) d.win.webContents.send('event', event, data) }
  closeAll() { for (const d of [...this.list.values()]) d.win.destroy() }

  monitors(): Monitor[] {
    if (this.o.screens) return this.o.screens
    const main = screen.getPrimaryDisplay().id
    return screen.getAllDisplays().map((d: Display) => { const o = win32 ? screen.dipToScreenPoint({ x: d.bounds.x, y: d.bounds.y }) : { x: d.bounds.x * d.scaleFactor, y: d.bounds.y * d.scaleFactor }; return { id: d.id, x: Math.round(o.x), y: Math.round(o.y), width: even(d.bounds.width * d.scaleFactor), height: even(d.bounds.height * d.scaleFactor), scale: d.scaleFactor, primary: d.id === main } })
  }
  private here(d: Desk) { const c = screen.getDisplayMatching(d.win.getBounds()).id, l = this.monitors(); return (l.find(m => m.id === c) ?? l[0]).id }

  open(s: Session) {
    const old = this.list.get(s.id); if (old) { if (old.win.isMinimized()) old.win.restore(); old.win.focus(); return }
    const b = this.o.saved(s.id).bounds, seen = b && screen.getAllDisplays().some(d => b.x < d.workArea.x + d.workArea.width - 80 && b.x + b.width > d.workArea.x + 80 && b.y >= d.workArea.y - 20 && b.y < d.workArea.y + d.workArea.height - 80)
    const win = new BrowserWindow({
      width: 1300, height: 820, ...seen ? b : {}, minWidth: 640, minHeight: 420, show: false, frame: false, roundedCorners: false, backgroundColor: this.o.color(), title: `${s.name} – Plancia`, icon: path.join(__dirname, 'ui', 'icon.png'),
      webPreferences: { preload: path.join(__dirname, 'preload.js'), contextIsolation: true, sandbox: true, nodeIntegration: false, webviewTag: false, navigateOnDragDrop: false, spellcheck: false, disableHtmlFullscreenWindowResize: true, backgroundThrottling: false },
    })
    const d: Desk = { win, session: s.id, full: null }, wc = win.webContents; this.list.set(s.id, d)
    win.once('ready-to-show', () => win.show()); win.on('page-title-updated', e => e.preventDefault())
    wc.setWindowOpenHandler(({ url }) => { if (/^https?:\/\//.test(url)) void shell.openExternal(url); return { action: 'deny' } }); wc.on('will-navigate', e => e.preventDefault())
    // Su più schermi la finestra sta sopra la barra delle applicazioni solo mentre la usi.
    const top = () => { if (d.full && d.full.length > 1) win.setAlwaysOnTop(win.isFocused(), 'screen-saver') }
    win.on('focus', () => { top(); wc.focus() }); win.on('blur', top); win.on('maximize', () => wc.send('event', 'desk-max', true)); win.on('unmaximize', () => wc.send('event', 'desk-max', false))
    win.on('close', () => { this.o.save(s.id, { bounds: d.normal ?? win.getNormalBounds(), full: d.full }) })
    win.on('closed', () => { this.list.delete(s.id); this.o.closed(wc); this.o.changed() })
    void win.loadURL(`app://plancia/index.html#desktop=${encodeURIComponent(s.id)}`); this.o.changed()
  }
  info(id: string) { const d = this.list.get(id)!; return { monitors: this.monitors(), here: this.here(d), full: d.full, saved: this.o.saved(id).full ?? null } }
  command(id: string, c: string) { const w = this.list.get(id)!.win; if (c === 'riduci') w.minimize(); else if (c === 'ingrandisci') w.isMaximized() ? w.unmaximize() : w.maximize(); else if (c === 'chiudi') w.close() }

  /** Schermi da occupare (null = finestra). Restituisce i monitor da chiedere al server quando sono più di uno. */
  async full(id: string, want: number[] | null) {
    const d = this.list.get(id)!, { win } = d, all = this.monitors(), list = want && all.filter(m => want.includes(m.id))
    if (want && !list!.length) return { full: d.full, layout: null }
    if (!d.full && !win.isFullScreen()) d.normal = win.getNormalBounds()
    const wait = (ms: number) => new Promise(r => setTimeout(r, ms)), leave = async () => { if (win.isFullScreen()) { win.setFullScreen(false); await wait(350) } }
    if (!list) {
      d.full = null; await leave(); win.setAlwaysOnTop(false); if (d.normal) win.setBounds(d.normal); d.normal = undefined; return { full: null, layout: null }
    }
    await leave(); if (win.isMaximized()) win.unmaximize(); d.full = list.map(m => m.id); const box = union(list)
    // Con schermi a ingrandimento diverso Windows ritocca la misura dopo lo spostamento: si ripete finché torna.
    for (let i = 0; i < 4 && !win.isDestroyed(); i++) {
      win.setBounds(win32 ? screen.screenToDipRect(win, box) : { x: Math.round(box.x / list[0].scale), y: Math.round(box.y / list[0].scale), width: Math.round(box.width / list[0].scale), height: Math.round(box.height / list[0].scale) }); await wait(200)
      if (!win32) break; const now = screen.dipToScreenRect(win, win.getBounds()); if (Math.abs(now.x - box.x) < 3 && Math.abs(now.y - box.y) < 3 && Math.abs(now.width - box.width) < 3 && Math.abs(now.height - box.height) < 3) break
    }
    if (win.isDestroyed()) return { full: null, layout: null }
    if (list.length === 1) win.setFullScreen(true); else win.setAlwaysOnTop(true, 'screen-saver')
    // La pagina a schermo intero serve per ricevere anche Alt+Tab e il tasto Windows; la misura della finestra la decide questo file.
    await win.webContents.executeJavaScript('document.documentElement.requestFullscreen().then(() => navigator.keyboard?.lock?.()).catch(() => {})', true).catch(() => { })
    return { full: d.full, layout: list.length > 1 ? layoutOf(list) : null }
  }
}
