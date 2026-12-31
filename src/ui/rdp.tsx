import '@devolutions/iron-remote-desktop'
import type { UserInteraction } from '@devolutions/iron-remote-desktop'
import {
  Backend,
  clientName,
  colorDepth,
  credentialsCallback,
  desktopScaleFactor,
  displayControl,
  displayUpdates,
  init,
  keyboardLayout,
  monitorLayout,
} from '@devolutions/iron-remote-desktop-rdp'
import { createPortal } from 'preact/compat'
import { useEffect, useRef, useState } from 'preact/hooks'
import { Bar, type Desk } from './desk'
import { gated, nativeClipboard } from './clip'
import { call, on, patchTab, reason, TabUi, ui as store, useUi } from './lib'
import { rdpKind } from '../shared/rdperr'
import { tr } from '../shared/i18n'

let ready: Promise<void> | undefined
// Only if the PC can't say which keyboard it is using.
const LAYOUTS: Record<string, number> = { it: 0x410, de: 0x407, en: 0x409, fr: 0x40c, es: 0x40a }

/** When a tab last reconnected by itself. */
const redone = new Map<string, number>()
export function RdpView({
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
  const host = useRef<HTMLDivElement>(null),
    u = useRef<UserInteraction | undefined>(undefined),
    live = useRef(false),
    adapt = useRef(() => {}),
    draw = useRef(() => {}),
    low = useRef(false),
    [stuck, setStuck] = useState(false),
    [real, setReal] = useState('')
  const { app, focus } = useUi(),
    clip = useRef(() => {}),
    session = app!.sessions.find(s => s.id === tab.sessionId),
    fixed = useRef(session?.size)
  fixed.current = session?.size
  const shownRef = useRef(visible)
  shownRef.current = visible
  const multi = useRef(desk?.layout)
  multi.current = desk?.layout
  useEffect(() => {
    let gone = false,
      detail = '',
      timer = 0
    const fail = (m: string) => {
      live.current = false
      if (!gone) patchTab(tab.id, { state: 'chiusa', message: m })
    }
    const off = on('rdp-error', m => {
      if (m.id === tab.sessionId) detail = m.message
    })
    const box = host.current!,
      zoom = () => Math.min(window.devicePixelRatio || 1, 2),
      scale = () => (fixed.current ? 100 : Math.max(100, Math.round(zoom() * 100)))
    const dims = () => {
      const f = fixed.current?.split('x').map(Number)
      return f
        ? { width: f[0], height: f[1] }
        : {
            width: Math.max(640, Math.floor(box.getBoundingClientRect().width * zoom() + 0.01)) & ~3,
            height: Math.max(480, Math.floor(box.getBoundingClientRect().height * zoom() + 0.01)) & ~1,
          }
    }
    const share = !session?.noClip
    if (share) nativeClipboard(tab.sessionId!)
    const el = document.createElement('iron-remote-desktop') as any,
      canvas = () => (el.shadowRoot ?? el).querySelector('canvas') as HTMLCanvasElement | null
    /**
     * A pixel of the remote desktop = a pixel of the screen when the sizes match, otherwise it fills the pane in
     * proportion.
     */
    const layout = () => {
      const c = canvas()
      if (!c || !box.clientWidth) return
      const z = zoom(),
        r = box.getBoundingClientRect(),
        W = r.width * z,
        H = r.height * z,
        exact = (!fixed.current || multi.current) && Math.abs(W - c.width) < 8 && Math.abs(H - c.height) < 8,
        k = exact ? 1 : Math.min(W / c.width, H / c.height),
        w = c.width * k,
        h = c.height * k
      Object.assign(el.style, {
        position: 'absolute',
        width: `${w / z}px`,
        height: `${h / z}px`,
        left: `${Math.max(0, Math.floor((W - w) / 2)) / z}px`,
        top: `${Math.max(0, Math.floor((H - h) / 2)) / z}px`,
      })
      u.current?.setScale(1 /* Fit */)
      if (live.current) setReal(`${c.width} × ${c.height}`)
    }
    // One request at a time: if the second arrives before the first is on the screen, xrdp 0.9 loses the memory it
    // shares with the desktop and closes the session. It usually takes little more than a second; a struggling server
    // takes much longer, and then the wait grows in proportion.
    let sent = -1e6,
      shown = -1e6,
      took = 0,
      pending = false
    const patience = () => Math.max(4000, took * 3)
    const calm = () => {
      const t = performance.now()
      return pending && t - sent < patience()
        ? patience() - (t - sent)
        : Math.max(300, Math.max(700, took / 2) - (t - shown))
    }
    // The server may ignore the request while it is still signing in: it is repeated, then reconnecting is suggested.
    const ask = (left: number) => {
      clearTimeout(timer)
      const c = canvas()
      if (gone || !live.current || !c || !box.clientWidth) return
      if (multi.current) {
        setStuck(false)
        return layout()
      }
      const d = dims(),
        was = `${c.width}x${c.height}`,
        want = `${d.width}x${d.height}`
      if (was === want) {
        setStuck(false)
        return layout()
      }
      if (!left) {
        setStuck(true)
        return layout()
      }
      sent = performance.now()
      pending = true
      try {
        u.current?.resize(d.width, d.height, scale())
      } catch {
        /* server without resizing */
      }
      layout()
      timer = window.setTimeout(() => {
        const n = canvas()
        if (n && `${n.width}x${n.height}` !== was) {
          setStuck(false)
          layout()
        } else ask(left - 1)
      }, patience())
    }
    adapt.current = () => {
      layout()
      clearTimeout(timer)
      timer = window.setTimeout(() => ask(3), calm())
    }
    // When the desktop isn't visible (tab behind, window minimised) the server stops sending images; when it comes back
    // to the front it redraws everything.
    let drawing = true
    draw.current = () => {
      const want = shownRef.current && !document.hidden && !low.current
      if (!live.current || want === drawing) return
      drawing = want
      box.dataset.paused = String(!want)
      try {
        u.current?.invokeExtension(displayUpdates(want))
      } catch {
        /* server that can't do it */
      }
    }
    el.setAttribute('scale', 'fit')
    el.setAttribute('flexcenter', 'true')
    el.setAttribute('verbose', 'false')
    const seen = new MutationObserver(() => {
      layout()
      if (pending) {
        pending = false
        shown = performance.now()
        took = Math.min(shown - sent, 10000)
        setStuck(false)
        adapt.current()
      }
    })
    el.addEventListener('ready', async (e: any) => {
      const ui: UserInteraction = (u.current = e.detail.irgUserInteraction)
      seen.observe(canvas()!, { attributes: true, attributeFilter: ['width', 'height'] })
      try {
        const c = await call('rdp', tab.sessionId)
        if (gone) return
        const cfg = ui
          .configBuilder()
          .withDestination(c.host)
          .withProxyAddress(c.url)
          .withAuthToken(c.token)
          .withDesktopSize(dims())
          .withExtension(
            credentialsCallback(() => ({ username: c.user, password: c.password, domain: c.domain || undefined })),
          )
          .withExtension(displayControl(true))
          .withExtension(colorDepth(32))
          .withExtension(clientName('Plancia'))
          .withExtension(desktopScaleFactor(scale()))
          .withExtension(keyboardLayout(c.layout || (LAYOUTS[navigator.language.slice(0, 2)] ?? 0)))
        if (multi.current) cfg.withExtension(monitorLayout(multi.current))
        ui.setEnableClipboard(share)
        const s = await ui.connect(cfg.build())
        if (gone) return ui.shutdown()
        live.current = true
        ui.setVisibility(true)
        patchTab(tab.id, { state: 'aperta' })
        adapt.current()
        draw.current()
        setTimeout(() => {
          if (!gone && shownRef.current && document.activeElement === document.body)
            canvas()?.focus({ preventScroll: true })
        }, 250) // before that it is still hidden
        const end = await s.run()
        fail(end.reason() || tr`Sessione terminata`)
      } catch (x: any) {
        // A struggling xrdp may close just while it changes size. The session on the other side stays open: it
        // reconnects only once, already with the right size.
        const t = performance.now(),
          size = live.current && (pending || t - shown < 3000) && t - (redone.get(tab.id) ?? -1e6) > 60000
        await reason(() => detail)
        if (gone) return
        if (size && !detail) {
          redone.set(tab.id, t)
          void call('note', `RDP ${tab.title}: chiuso durante il cambio di misura, mi ricollego`).catch(() => {})
          return refit()
        }
        const k = typeof x?.kind === 'function' ? x.kind() : -1
        if (typeof x?.backtrace === 'function') console.warn('RDP', k, x.backtrace())
        void call(
          'note',
          `RDP ${tab.title}: ${k} ${detail} ${typeof x?.backtrace === 'function' ? x.backtrace() : x?.message}`,
        ).catch(() => {})
        fail(
          detail ||
            rdpKind(k) ||
            (typeof x?.backtrace === 'function' ? tr`Connessione RDP non riuscita` : x?.message) ||
            tr`Connessione RDP non riuscita`,
        )
      }
    })
    ;(ready ??= init('WARN')).then(
      () => {
        if (!gone) {
          const g = gated(
            Backend,
            () => shownRef.current && (!!desk || store.tabs.find(t => t.id === tab.id)?.group === store.focus),
          )
          clip.current = g.flush
          el.module = g.module
          box.append(el)
        }
      },
      e => fail(tr`Modulo RDP non caricato: ${e.message}`),
    )
    const ro = new ResizeObserver(() => adapt.current())
    ro.observe(box)
    return () => {
      gone = true
      off()
      ro.disconnect()
      seen.disconnect()
      clearTimeout(timer)
      try {
        u.current?.shutdown()
      } catch {
        /* already closed */
      }
      el.remove()
    }
  }, [])
  useEffect(() => {
    if (live.current) u.current?.setVisibility(visible)
    draw.current()
  }, [visible])
  useEffect(() => {
    const f = () => draw.current(),
      off = on('lowered', v => {
        low.current = v
        f()
      })
    document.addEventListener('visibilitychange', f)
    return () => {
      off()
      document.removeEventListener('visibilitychange', f)
    }
  }, [])
  useEffect(() => clip.current(), [visible, focus])
  useEffect(() => adapt.current(), [session?.size])
  const bar = (
    <Bar
      tab={tab}
      full={full}
      stuck={stuck}
      real={real}
      session={session}
      ui={() => u.current}
      refit={refit}
      desk={desk}
    />
  )
  return (
    <div class="rdp">
      <div class="rdp-box" ref={host} />
      {desk
        ? full
          ? tab.state === 'aperta' && bar
          : createPortal(bar, document.getElementById('desk-bar')!)
        : tab.state === 'aperta' && bar}
    </div>
  )
}
