import RFB from '@novnc/novnc'
import { createPortal } from 'preact/compat'
import { useEffect, useRef } from 'preact/hooks'
import { Bar, type Desk } from './desk'
import { call, on, patchTab, TabUi, useUi } from './lib'
import { tr } from '../shared/i18n'

/** Desktop VNC. Il collegamento vero lo apre il programma principale: qui arriva da un ponte locale con biglietto monouso. */
export function VncView({ tab, visible, full, refit, desk }: { tab: TabUi; visible: boolean; full: boolean; refit: () => void; desk?: Desk }) {
  const box = useRef<HTMLDivElement>(null), r = useRef<RFB | undefined>(undefined), { app } = useUi(), session = app!.sessions.find(s => s.id === tab.sessionId), id = tab.sessionId!
  useEffect(() => {
    let gone = false, detail = '', sent = ''; const off = on('vnc-error', m => { if (m.id === id) detail = m.message }), fail = (m: string) => { if (!gone) patchTab(tab.id, { state: 'chiusa', message: m }) }
    const paste = () => { void call<string | null>('vncPaste', id).then(t => { if (t && t !== sent && r.current) { sent = t; r.current.clipboardPasteFrom(t) } }).catch(() => { }) }
    void call('vnc', id).then(c => {
      if (gone) return; const v = r.current = new RFB(box.current!, c.url, { credentials: { username: c.user || undefined, password: c.password ?? undefined }, shared: true }); let asked = false
      v.background = '#000'; v.scaleViewport = true; v.resizeSession = true; v.showDotCursor = true
      v.addEventListener('connect', () => { patchTab(tab.id, { state: 'aperta' }); paste(); setTimeout(() => { if (!gone && document.activeElement === document.body) v.focus() }, 250) })
      v.addEventListener('credentialsrequired', (e: any) => { asked = true; void call('vncLogin', id, e.detail.types.includes('username')).then(a => v.sendCredentials({ username: a.username ?? c.user ?? '', password: a.password }), x => { detail = x.message; v.disconnect() }) })
      v.addEventListener('serververification', (e: any) => { void call('vncTrust', id, [...e.detail.publickey as Uint8Array].map(b => b.toString(16).padStart(2, '0')).join('')).then(y => { if (y) v.approveServer(); else { detail = tr`Identità del server non accettata`; v.disconnect() } }) })
      v.addEventListener('securityfailure', (e: any) => { detail = e.detail.reason && !/^authentication fail/i.test(e.detail.reason) ? tr`Il server VNC rifiuta: ${e.detail.reason}` : tr`Password VNC errata` })
      v.addEventListener('clipboard', (e: any) => { sent = e.detail.text; void call('vncCopy', id, sent).catch(() => { }) })
      v.addEventListener('disconnect', (e: any) => fail(detail || (e.detail.clean ? tr`Sessione terminata` : asked ? tr`Connessione interrotta` : tr`Il server VNC ha chiuso la connessione: può usare un tipo di sicurezza che Plancia non conosce`)))
    }, e => fail(e.message))
    addEventListener('focus', paste); box.current!.addEventListener('mouseenter', paste); return () => { gone = true; off(); removeEventListener('focus', paste); try { r.current?.disconnect() } catch { /* già chiusa */ } }
  }, [])
  const keys = { ctrlAltDel: () => r.current?.sendCtrlAltDel(), metaKey: () => r.current?.sendKey(0xffeb, 'MetaLeft') }
  const bar = <Bar tab={tab} full={full} session={session} ui={() => keys} refit={refit} desk={desk} fixed />
  return <div class="rdp"><div class="rdp-box vnc" ref={box} style={{ visibility: visible ? 'inherit' : 'hidden' }} />{desk ? (full ? tab.state === 'aperta' && bar : createPortal(bar, document.getElementById('desk-bar')!)) : tab.state === 'aperta' && bar}</div>
}
