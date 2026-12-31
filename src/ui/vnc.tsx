import RFB from '@novnc/novnc'
import { createPortal } from 'preact/compat'
import { useEffect, useRef } from 'preact/hooks'
import { Bar, type Desk } from './desk'
import { attempt, call, on, patchTab, reason, TabUi, toast, useUi } from './lib'
import { tr } from '../shared/i18n'

/**
 * VNC desktop. The main program opens the real connection: here it arrives from a local bridge with a one-time ticket.
 */
export function VncView({
  tab,
  visible,
  full,
  refit,
  desk,
}: {
  tab: TabUi
  visible: boolean
  full: boolean
  refit: () => void
  desk?: Desk
}) {
  const box = useRef<HTMLDivElement>(null),
    r = useRef<RFB | undefined>(undefined),
    sent = useRef(''),
    { app } = useUi(),
    session = app!.sessions.find(s => s.id === tab.sessionId),
    id = tab.sessionId!
  useEffect(() => {
    let gone = false,
      touched = 0,
      detail = '',
      held: KeyboardEvent[] | null = null
    const off = on('vnc-error', m => {
        if (m.id === id) detail = m.message
      }),
      fail = (m: string) => {
        if (!gone) patchTab(tab.id, { state: 'chiusa', message: m })
      }
    // The clipboard leaves only when pasting: first the text, then the key. What is pressed in the meantime waits, so
    // the order stays right.
    const paste = async (e: KeyboardEvent) => {
      held = []
      const t = await call<string | null>('vncPaste', id).catch(() => null),
        v = r.current
      if (t && t !== sent.current && v) {
        sent.current = t
        v.clipboardPasteFrom(t)
        await new Promise(ok => setTimeout(ok, 80))
      }
      // On Windows the library holds Ctrl back for a tenth of a second, to recognise AltGr: here it must arrive before
      // the key.
      if (!gone && v) {
        if (e.ctrlKey) v.sendKey(0xffe3, 'ControlLeft', true)
        v.sendKey(e.code === 'Insert' ? 0xff63 : e.key.charCodeAt(0), e.code)
      }
      const l: KeyboardEvent[] = held
      held = null
      while (l.length && !held) {
        const x = l.shift()!
        x.target!.dispatchEvent(
          new KeyboardEvent(x.type, {
            bubbles: true,
            cancelable: true,
            key: x.key,
            code: x.code,
            location: x.location,
            repeat: x.repeat,
            ctrlKey: x.ctrlKey,
            shiftKey: x.shiftKey,
            altKey: x.altKey,
            metaKey: x.metaKey,
            modifierNumLock: x.getModifierState('NumLock'),
            modifierCapsLock: x.getModifierState('CapsLock'),
          }),
        )
      }
      if (held) (held as KeyboardEvent[]).push(...l)
    }
    const key = (e: KeyboardEvent) => {
      const own =
        e.type === 'keydown' &&
        !e.altKey &&
        !e.metaKey &&
        ((e.ctrlKey && e.key.toLowerCase() === 'v') || (e.shiftKey && !e.ctrlKey && e.code === 'Insert'))
      if (!held && !own) return
      e.preventDefault()
      e.stopImmediatePropagation()
      if (held) {
        if (!e.repeat) held.push(e)
      } else void paste(e)
    }
    void call('vnc', id).then(
      c => {
        if (gone) return
        const v = (r.current = new RFB(box.current!, c.url, { shared: true }))
        let asked = false
        v.background = '#000'
        v.scaleViewport = true
        v.resizeSession = true
        v.showDotCursor = true
        v.addEventListener('connect', () => {
          patchTab(tab.id, { state: 'aperta' })
          setTimeout(() => {
            if (!gone && document.activeElement === document.body) v.focus()
          }, 250)
        })
        v.addEventListener('credentialsrequired', (e: any) => {
          asked = true
          void call('vncLogin', id, e.detail.types.includes('username')).then(
            a => v.sendCredentials({ username: a.username ?? '', password: a.password }),
            x => {
              detail = x.message
              v.disconnect()
            },
          )
        })
        v.addEventListener('serververification', (e: any) => {
          void call(
            'vncTrust',
            id,
            [...(e.detail.publickey as Uint8Array)].map(b => b.toString(16).padStart(2, '0')).join(''),
          ).then(y => {
            if (y) v.approveServer()
            else {
              detail = tr`Identità del server non accettata`
              v.disconnect()
            }
          })
        })
        v.addEventListener('securityfailure', (e: any) => {
          detail =
            e.detail.reason && !/^authentication fail/i.test(e.detail.reason)
              ? tr`Il server VNC rifiuta: ${e.detail.reason}`
              : tr`Password VNC errata`
        })
        // This PC's clipboard changes only if something has just been copied here: a server must not be able to rewrite
        // it on the sly while one works elsewhere.
        v.addEventListener('clipboard', (e: any) => {
          if (!box.current?.contains(document.activeElement) || !document.hasFocus() || Date.now() - touched > 5000)
            return
          sent.current = e.detail.text
          void call('vncCopy', id, sent.current).catch(() => {})
        })
        v.addEventListener(
          'disconnect',
          (e: any) =>
            void reason(() => detail).then(why =>
              fail(
                why ||
                  (e.detail.clean
                    ? tr`Sessione terminata`
                    : asked
                      ? tr`Connessione interrotta`
                      : tr`Il server VNC ha chiuso la connessione: può usare un tipo di sicurezza che Plancia non conosce`),
              ),
            ),
        )
      },
      e => fail(e.message),
    )
    const el = box.current!
    const touch = () => {
      touched = Date.now()
    }
    for (const k of ['keydown', 'keyup', 'mousedown', 'mouseup'] as const) el.addEventListener(k, touch, true)
    for (const k of ['keydown', 'keyup'] as const) el.addEventListener(k, key, true)
    return () => {
      gone = true
      off()
      try {
        r.current?.disconnect()
      } catch {
        /* already closed */
      }
    }
  }, [])
  const keys = { ctrlAltDel: () => r.current?.sendCtrlAltDel(), metaKey: () => r.current?.sendKey(0xffeb, 'MetaLeft') }
  const clip = () =>
    void attempt(async () => {
      const t = await call<string | null>('vncPaste', id)
      if (t && r.current) {
        sent.current = t
        r.current.clipboardPasteFrom(t)
      }
      toast(t ? tr`Appunti inviati: ora puoi incollare` : tr`Negli appunti non c'è testo`, !t)
    })
  const bar = (
    <Bar
      tab={tab}
      full={full}
      session={session}
      ui={() => keys}
      refit={refit}
      desk={desk}
      fixed
      clip={session?.noClip ? undefined : clip}
    />
  )
  return (
    <div class="rdp">
      <div class="rdp-box vnc" ref={box} style={{ visibility: visible ? 'inherit' : 'hidden' }} />
      {desk
        ? full
          ? tab.state === 'aperta' && bar
          : createPortal(bar, document.getElementById('desk-bar')!)
        : tab.state === 'aperta' && bar}
    </div>
  )
}
