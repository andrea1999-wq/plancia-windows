import '@xterm/xterm/css/xterm.css'
import './style.css'
import { render } from 'preact'
import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { AskDialog, AuditView, InfoView, FileEditor, Gate, GroupEditor, LogButton, Palette, ProposalCard, SessionEditor, Settings } from './dialogs'
import { Files } from './files'
import { Icon, Logo } from './icons'
import { activate, addTab, attempt, call, closeTab, fullTab, getState, lockNow, moveTab, on, openSession, patchTab, PublicSession, set, split, TabUi, tint, tinted, toast, ui, useUi, wake } from './lib'
import { DeskView, DeskWindow } from './desk'
import { kindOf, target } from './kinds'
import { Dashboard, MonBar, useWatched, whole } from './mon'
import { TermView } from './term'
import { Multi, Snippets, Tunnels, VpnView } from './tools'
import { tinta } from '../shared/colors'
import { getLang, tr } from '../shared/i18n'

interface Node { name: string; path: string; dirs: Map<string, Node>; items: PublicSession[] }
function tree(list: PublicSession[], groups: string[]): Node {
  const root: Node = { name: '', path: '', dirs: new Map(), items: [] }
  const at = (folder: string) => { let n = root; for (const p of folder.split('/').filter(Boolean)) { let c = n.dirs.get(p); if (!c) n.dirs.set(p, c = { name: p, path: n.path + '/' + p, dirs: new Map(), items: [] }); n = c } return n }
  groups.forEach(at); for (const s of [...list].sort((a, b) => a.name.localeCompare(b.name, getLang(), { numeric: true }))) at(s.folder).items.push(s)
  return root
}
/** Trascinamento di un server su un gruppo. Fuori dai gruppi = senza gruppo. */
const DRAG = 'application/x-plancia-sessione', dropOn = (folder: string) => ({
  onDragOver: (e: DragEvent) => { if (e.dataTransfer?.types.includes(DRAG)) { e.preventDefault(); e.stopPropagation(); (e.currentTarget as HTMLElement).classList.add('drop-in') } }, onDragLeave: (e: DragEvent) => (e.currentTarget as HTMLElement).classList.remove('drop-in'),
  onDrop: (e: DragEvent) => { (e.currentTarget as HTMLElement).classList.remove('drop-in'); const id = e.dataTransfer?.getData(DRAG); if (id) { e.preventDefault(); e.stopPropagation(); void attempt(() => call('sessionMove', id, folder)) } },
})
const shut = new Set<string>(JSON.parse(localStorage.getItem('shut') ?? '[]'))
function Branch({ n, depth, force }: { n: Node; depth: number; force: boolean }) {
  const { tabs, app } = useUi(), [, r] = useState(0), isOpen = force || !shut.has(n.path)
  const pad = { paddingLeft: `${10 + depth * 14}px` }
  const folder = n.path.slice(1), hue = tinta(app!.colors, folder), ssh = n.items.filter(s => s.kind === 'ssh')
  return <>{n.name && <div class={'node dir' + (hue ? ' hue' : '')} style={{ ...pad, ...tinted(hue) }} {...dropOn(folder)}><button class="node-main" aria-expanded={isOpen} onClick={() => { shut.has(n.path) ? shut.delete(n.path) : shut.add(n.path); localStorage.setItem('shut', JSON.stringify([...shut])); r(x => x + 1) }}><span class={'chev' + (isOpen ? ' open' : '')}><Icon n="chevron" s={12} /></span><span class="grow">{n.name}</span></button>
    {ssh.length > 1 && <button class="ib" title={tr`Apri tutti i server SSH di ${n.name}`} onClick={() => ssh.forEach(openSession)}><Icon n="play" s={12} /></button>}<button class="ib" title={tr`Nuova sessione in ${n.name}`} onClick={() => set({ modal: { type: 'session', session: { folder } } })}><Icon n="plus" s={13} /></button><button class="ib" title={tr`Modifica gruppo` + ' ' + n.name} onClick={() => set({ modal: { type: 'group', path: folder } })}><Icon n="edit" s={13} /></button></div>}
    {isOpen && <>{[...n.dirs.values()].sort((a, b) => a.name.localeCompare(b.name, getLang())).map(d => <Branch key={d.path} n={d} depth={depth + (n.name ? 1 : 0)} force={force} />)}
      {n.items.map(s => { const on = app!.desks.includes(s.id) || tabs.some(t => t.sessionId === s.id && t.state === 'aperta'); return <div class={'node' + (hue ? ' hue' : '')} key={s.id} draggable onDragStart={e => { e.dataTransfer!.setData(DRAG, s.id); e.dataTransfer!.effectAllowed = 'move' }} {...dropOn(s.folder)} style={{ paddingLeft: `${10 + (depth + (n.name ? 1 : 0)) * 14}px`, ...tinted(hue) }}><button class="node-main" title={`${kindOf(s.kind).name()} · ${target(s, true)}${s.notes ? '\n' + s.notes : ''}`} onDblClick={() => openSession(s)} onKeyDown={e => { if (e.key === 'Enter') openSession(s) }}><i class={on ? 'live' : ''}><Icon n={kindOf(s.kind).icon} s={15} /></i><span>{s.name}</span></button>{s.mac && !on && <button class="ib" title={tr`Accendi ${s.name}`} onClick={() => void wake(s)}><Icon n="power" s={13} /></button>}<button class="ib" title={tr`Modifica ${s.name}`} onClick={() => set({ modal: { type: 'session', session: s } })}><Icon n="edit" s={13} /></button></div> })}{n.name && !n.items.length && !n.dirs.size && <p class="node-empty" style={{ paddingLeft: `${29 + depth * 14}px` }} {...dropOn(folder)}>{tr`Trascina qui i server`}</p>}</>}</>
}
function Sidebar() {
  const { app } = useUi(), [q, setQ] = useState(''), hits = useMemo(() => app!.sessions.filter(s => `${s.name} ${s.host} ${s.user} ${s.folder}`.toLowerCase().includes(q.toLowerCase())), [app, q])
  const moba = () => attempt(async () => { const r = await call('importMoba'); if (r) toast(tr`${r.done} sessioni importate${r.already ? tr`, ${r.already} c'erano già` : ''}${r.skipped ? tr`, ${r.skipped} di altro tipo saltate` : ''}${r.missingKeys ? tr`. ${r.missingKeys} chiavi da reimportare` : ''}. Le password vanno inserite di nuovo.`) })
  return <aside class="side"><div class="side-top"><div class="searchbox"><Icon n="search" s={14} /><input placeholder={tr`Filtra i server`} value={q} onInput={e => setQ(e.currentTarget.value)} /></div><button class="ib solid" title={tr`Nuova sessione (Ctrl+N)`} onClick={() => set({ modal: { type: 'session' } })}><Icon n="plus" /></button><button class="ib" title={tr`Nuovo gruppo`} onClick={() => set({ modal: { type: 'group', path: '' } })}><Icon n="folderPlus" /></button></div>
    <nav class="tree" {...dropOn('')}>{app!.sessions.length || app!.groups.length ? <Branch n={tree(hits, q ? [] : app!.groups)} depth={0} force={!!q} /> : <div class="side-empty"><p>{tr`Non hai ancora server.`}</p><button class="btn main" onClick={moba}>{tr`Importa da MobaXterm`}</button><button class="btn" onClick={() => set({ modal: { type: 'session' } })}>{tr`Aggiungi a mano`}</button></div>}{q && !hits.length && <p class="empty">{tr`Nessun server trovato`}</p>}</nav>
    <div class="side-foot"><button onClick={() => addTab({ kind: 'local', title: tr`Locale`, sub: tr`questo PC` })}><Icon n="terminal" s={15} />{tr`Terminale locale`}</button><button onClick={() => set({ modal: { type: 'vpn' } })}><Icon n="shield" s={15} />VPN{app!.vpns.some(v => v.live.state === 'accesa') && <b class="count">{app!.vpns.filter(v => v.live.state === 'accesa').length}</b>}</button><button onClick={() => set({ modal: { type: 'tunnels' } })}><Icon n="tunnel" s={15} />{tr`Tunnel`}{app!.tunnels.some(t => t.live.state === 'attivo') && <b class="count">{app!.tunnels.filter(t => t.live.state === 'attivo').length}</b>}</button><button onClick={() => set({ modal: { type: 'snippets' } })}><Icon n="code" s={15} />{tr`Comandi salvati`}</button><button onClick={() => set({ modal: { type: 'multi' } })}><Icon n="send" s={15} />{tr`Invia a più server`}</button><button onClick={moba}><Icon n="import" s={15} />{tr`Importa da MobaXterm`}</button><button onClick={() => set({ modal: { type: 'audit' } })}><Icon n="list" s={15} />{tr`Registro AI`}</button><button class="ver" title={tr`Versione, proprietario e licenze`} onClick={() => set({ modal: { type: 'info' } })}><Icon n="info" s={15} />Plancia {app!.version}</button></div></aside>
}

const cell = (g: number, n: number) => n === 1 ? [1, 1, 3, 1] : n === 2 ? [1, g + 1, 1, 1] : [Math.floor(g / 2) + 1, g % 2 + 1, 1, n === 3 && g === 2 ? 2 : 1]
function TabStrip({ g }: { g: number }) {
  const { tabs, active, groups, focus, app } = useUi(), [row, col, , span] = cell(g, groups), mine = tabs.filter(t => t.group === g), cur = mine.find(t => t.id === active[g])
  return <div class={'strip' + (focus === g && groups > 1 ? ' focus' : '')} style={{ gridRow: row * 2 - 1, gridColumn: `${col} / span ${span}` }} onMouseDown={() => set({ focus: g })} onDragOver={e => { if (e.dataTransfer?.types.includes('plancia/tab')) e.preventDefault() }} onDrop={e => { const id = e.dataTransfer?.getData('plancia/tab'); if (id) moveTab(id, g) }}>
    <div class="tabs" role="tablist">{mine.map(t => { const hue = tint(app!, t.sessionId); return <div key={t.id} style={tinted(hue)} ref={e => { if (t === cur) e?.scrollIntoView({ block: 'nearest', inline: 'nearest' }) }} role="tab" aria-selected={t === cur} class={'tab' + (t === cur ? ' on' : '') + (hue ? ' hue' : '')} title={t.sub} draggable onDragStart={e => e.dataTransfer!.setData('plancia/tab', t.id)} onMouseDown={e => { if (e.button === 1) { e.preventDefault(); closeTab(t.id) } else if (e.button === 0) activate(t.id) }}><i class={'dot ' + t.state} /><span>{t.title}</span>{t.ai && <b class="ai-dot" title={tr`AI accesa`}><Icon n="spark" s={12} /></b>}<button class="ib" title={tr`Chiudi ${t.title}`} onMouseDown={e => e.stopPropagation()} onClick={() => closeTab(t.id)}><Icon n="x" s={12} /></button></div> })}</div>
    {cur?.kind === 'ssh' && cur.state === 'aperta' && <>{!cur.inside && <button class={'chip' + (cur.files ? ' on' : '')} title={tr`File sul server (SFTP)`} onClick={() => patchTab(cur.id, { files: !cur.files })}><Icon n="folder" s={13} />{tr`File`}</button>}
      <button class="chip" title={tr`Comandi salvati`} onClick={() => set({ modal: { type: 'snippets', tabId: cur.id } })}><Icon n="code" s={13} />{tr`Comandi`}</button>
      <button class={'chip ai' + (cur.ai ? ' on' : '')} role="switch" aria-checked={cur.ai} title={cur.ai ? tr`L'AI può leggere questa sessione. Clic per spegnere.` : tr`L'AI non vede questa sessione. Clic per accendere.`} onClick={() => attempt(async () => { const v = await call<boolean>('ai', cur.id, !cur.ai); patchTab(cur.id, { ai: v }); if (v) set({ aiOpen: true }) })}><Icon n="spark" s={13} />{cur.ai ? tr`AI accesa` : tr`AI spenta`}</button></>}
    <button class="ib" title={tr`Dividi schermo (Ctrl+Maiusc+D)`} disabled={groups >= 4 || !mine.length} onClick={() => { set({ focus: g }); split() }}><Icon n="split" s={15} /></button>
  </div>
}
function TabBody({ t }: { t: TabUi }) {
  const { active, groups, app, focus, full: fs } = useUi(), full = fs === t.id, visible = active[t.group] === t.id, mon = useWatched(t), [row, col, , span] = cell(t.group, groups), [step, setStep] = useState(''), box = useRef<HTMLElement>(null)
  useEffect(() => on('progress', m => { if (m.id === t.id) setStep(m.text) }), [])
  const start = async (c: number, r: number) => {
    try { await (t.kind === 'local' ? call('openLocal', t.id, c, r, t.what) : kindOf(t.kind).as === 'file' ? call('openFiles', t.id, t.sessionId) : t.kind === 'ssh' ? call('openSsh', t.id, t.sessionId, c, r, t.inside) : call('openSession', t.id, t.sessionId, c, r)); if (!ui.tabs.some(x => x.id === t.id)) return void call('close', t.id); const now = (window as any).__terms?.[t.id]; if (now) void call('resize', t.id, now.cols, now.rows); if (ui.tabs.find(x => x.id === t.id)?.state === 'apre') patchTab(t.id, { state: 'aperta', /* I file si aprono da soli, ma non dove coprirebbero il terminale (stessa misura di style.css). */ files: whole(t) && (box.current?.offsetWidth ?? 0) > 640 }) }
    catch (e: any) { patchTab(t.id, { state: 'chiusa', message: e.message }) }
  }
  const files = t.kind !== 'local' && kindOf(t.kind).as === 'file', off = app!.sessions.find(s => s.id === t.sessionId && s.mac), again = () => { setStep(''); patchTab(t.id, { state: 'apre', message: undefined, run: t.run + 1 }) }
  return <section ref={box} class={'view' + (full ? ' full' : '') + (mon ? ' mon' : '')} style={{ gridRow: row * 2, gridColumn: `${col} / span ${span}`, visibility: visible ? 'visible' : 'hidden', zIndex: visible ? 1 : 0 }} onMouseDown={() => { if (ui.focus !== t.group) set({ focus: t.group }) }}>
    {files ? <FileTab key={t.run} t={t} start={() => void start(80, 24)} /> : t.kind !== 'local' && kindOf(t.kind).as === 'desk' ? <DeskView key={t.run} tab={t} visible={visible} full={full} refit={again} /> : <TermView key={t.run} id={t.id} visible={visible && t.state !== 'chiusa'} focused={focus === t.group} start={start} theme={app!.settings.theme} fontSize={app!.settings.fontSize} />}
    {t.files && t.state === 'aperta' && <Files tabId={t.id} />}{mon && <MonBar t={t} />}
    {t.state === 'apre' && t.kind !== 'local' && <div class="over"><div class="spin" /><b>{tr`Mi collego a`} {t.title}</b><small>{step || t.sub}</small></div>}
    {t.state === 'chiusa' && <div class="over end"><div class="over-card"><b>{t.message ?? tr`Disconnesso`}</b><small>{t.sub}</small><div class="inline">{t.message && t.kind !== 'local' && <LogButton />}{off && <button class="btn" onClick={() => void wake(off)}>{tr`Accendi`}</button>}<button class="btn" onClick={() => closeTab(t.id)}>{tr`Chiudi scheda`}</button><button class="btn main" autoFocus onClick={again}>{t.kind === 'local' ? tr`Riapri` : tr`Ricollega`}</button></div></div></div>}
  </section>
}
/** Sessione di soli file: SFTP, FTP o S3. */
function FileTab({ t, start }: { t: TabUi; start: () => void }) { useEffect(start, []); return t.state === 'aperta' ? <Files tabId={t.id} whole /> : <div class="term" /> }
function Welcome() {
  const { app } = useUi(), recent = app!.sessions.slice().sort((a, b) => a.name.localeCompare(b.name)).slice(0, 6)
  return <div class="welcome"><Logo s={48} /><h1>{tr`A quale server ti colleghi?`}</h1><button class="bigsearch" onClick={() => set({ modal: { type: 'palette' } })}><Icon n="search" />{tr`Cerca un server o un'azione`}<kbd>{tr`Ctrl K`}</kbd></button>
    {!!recent.length && <div class="cards">{recent.map(s => <button key={s.id} onClick={() => openSession(s)}><Icon n={kindOf(s.kind).icon} s={18} /><b>{s.name}</b><small>{target(s)}</small></button>)}</div>}</div>
}

function AgentTerm({ which, visible }: { which: 'claude' | 'codex'; visible: boolean }) {
  const { app } = useUi(), id = useMemo(() => `ai-${which}-${crypto.randomUUID()}`, []), [end, setEnd] = useState<string | null>(null), [run, setRun] = useState(0)
  useEffect(() => on('closed', m => { if (m.id === id) setEnd(m.message) }), []); useEffect(() => () => { void call('close', id).catch(() => { }) }, [])
  return <div class="agent" style={{ visibility: visible ? 'visible' : 'hidden' }}><TermView key={run} id={id} visible={visible && end === null} focused={false} theme={app!.settings.theme} fontSize={Math.max(11, app!.settings.fontSize - 1)} start={(c, r) => call('openAgent', id, which, c, r).catch(e => setEnd(e.message))} />
    {end !== null && <div class="over end"><div class="over-card"><b>{end}</b><button class="btn main" onClick={() => { setEnd(null); setRun(run + 1) }}>{tr`Avvia di nuovo`}</button></div></div>}</div>
}
function AiPane() {
  const { aiOpen, proposals, tabs } = useUi(), [which, setWhich] = useState<'claude' | 'codex' | null>(null), [started, setStarted] = useState<string[]>([]), [w, setW] = useState(Number(localStorage.getItem('aiw')) || 440)
  const pick = (k: 'claude' | 'codex') => { setWhich(k); if (!started.includes(k)) setStarted([...started, k]) }, lit = tabs.filter(t => t.ai)
  const drag = (e: PointerEvent) => { const x = e.clientX, w0 = w, el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId); const mv = (m: PointerEvent) => setW(Math.max(320, Math.min(innerWidth * .6, w0 + x - m.clientX))); el.addEventListener('pointermove', mv); el.addEventListener('pointerup', () => { el.removeEventListener('pointermove', mv); setW(v => { localStorage.setItem('aiw', String(v)); return v }) }, { once: true }) }
  return <aside class="aipane" style={{ width: w + 'px', display: aiOpen ? 'flex' : 'none' }}><div class="grip" onPointerDown={drag} />
    <div class="ai-top"><div class="seg sm">{(['claude', 'codex'] as const).map(k => <button class={which === k ? 'on' : ''} onClick={() => pick(k)}>{k === 'claude' ? 'Claude Code' : 'Codex'}</button>)}</div><span class="grow" /><button class="ib" title={tr`Chiudi pannello`} onClick={() => set({ aiOpen: false })}><Icon n="x" s={15} /></button></div>
    <p class="ai-sees">{lit.length ? <><Icon n="spark" s={13} />{tr`Vede:`} {lit.map(t => t.title).join(', ')}</> : tr`Non vede nessuna sessione. Accendi "AI" sopra il terminale che vuoi condividere.`}</p>
    {!!proposals.length && <div class="props">{proposals.map(p => <ProposalCard key={p.id} p={p} />)}</div>}
    <div class="agents">{!which && <div class="ai-hello"><Icon n="spark" s={28} /><b>{tr`Con chi vuoi lavorare?`}</b><p>{tr`Usa il tuo account. L'AI propone i comandi, tu decidi quali eseguire.`}</p><button class="btn" onClick={() => pick('claude')}>{tr`Avvia Claude Code`}</button><button class="btn" onClick={() => pick('codex')}>{tr`Avvia Codex`}</button></div>}{started.map(k => <AgentTerm key={k} which={k as any} visible={which === k && aiOpen} />)}</div></aside>
}

function App() {
  const u = useUi(), { app } = u, last = useRef(0)
  useEffect(() => {
    void getState().then(app => set({ app }))
    const act = () => { if (Date.now() - last.current > 10000) { last.current = Date.now(); void call('activity') } }
    const key = (e: KeyboardEvent) => {
      if (ui.app?.status !== 'aperto' || !e.ctrlKey || ui.asks.length) return
      const inTerm = (e.target as HTMLElement).closest?.('.xterm'), inRdp = (e.target as HTMLElement).closest?.('.rdp'); if (inRdp) return
      const k = e.code
      // Con una finestra aperta le scorciatoie non la buttano via: dentro può esserci un file non salvato.
      if (ui.modal && !(ui.modal.type === 'palette' && k === 'KeyK')) return
      if (k === 'KeyK' && (e.shiftKey || !inTerm)) { e.preventDefault(); set({ modal: ui.modal?.type === 'palette' ? null : { type: 'palette' } }) }
      else if (k === 'KeyN' && !inTerm && !e.shiftKey && !ui.modal) { e.preventDefault(); set({ modal: { type: 'session' } }) }
      else if (e.shiftKey && k === 'KeyD') { e.preventDefault(); split() }
      else if (e.shiftKey && k === 'KeyM') { e.preventDefault(); set({ modal: { type: 'multi' } }) }
      else if (e.shiftKey && k === 'KeyA') { e.preventDefault(); set({ aiOpen: !ui.aiOpen }) }
      else if (e.shiftKey && k === 'KeyW') { e.preventDefault(); const id = ui.active[ui.focus]; if (id) closeTab(id) }
      else if (k === 'Tab') { const m = ui.tabs.filter(t => t.group === ui.focus), i = m.findIndex(t => t.id === ui.active[ui.focus]); if (m.length > 1) { e.preventDefault(); activate(m[(i + (e.shiftKey ? -1 : 1) + m.length) % m.length].id) } }
    }
    for (const e of ['keydown', 'pointerdown', 'wheel']) addEventListener(e, act, { capture: true, passive: true }); addEventListener('keydown', key, true)
  }, [])
  useEffect(() => { if (app) document.documentElement.dataset.theme = app.settings.theme }, [app?.settings.theme])
  useEffect(() => { if (app?.status !== 'aperto') { (document.activeElement as HTMLElement)?.blur(); if (ui.full) fullTab(null) } }, [app?.status])
  if (!app) return null
  const isOpen = app.status === 'aperto', everOpen = isOpen || u.tabs.length > 0, n = u.groups, s = app.sync.state
  return <><div class={'shell plat-' + app.platform} inert={!isOpen}>
    <header class="bar"><button class="ib" title={tr`Mostra o nascondi i server`} onClick={() => set({ sidebar: !u.sidebar })}><Icon n="sidebar" /></button><Logo s={22} /><b class="brand">Plancia</b>{isOpen && <button class={'chip gaugeb' + (u.dash !== null ? ' on' : '')} aria-pressed={u.dash !== null} title={tr`Processore, memoria, temperature e dischi dei server aperti`} onClick={() => set({ dash: u.dash !== null ? null : u.active[u.focus] ?? '' })}><Icon n="gauge" s={14} />{tr`Dashboard`}</button>}<span class="grow drag" />
      {isOpen && <button class="omni" onClick={() => set({ modal: { type: 'palette' } })}><Icon n="search" s={14} /><span>{tr`Cerca un server o un'azione`}</span><kbd>{tr`Ctrl K`}</kbd></button>}<span class="grow drag" />
      {isOpen && (app.update.state === 'disponibile' || app.update.state === 'scarica') && <button class="chip on" onClick={() => set({ modal: { type: 'settings' } })}><Icon n="download" s={13} />{app.update.state === 'scarica' ? tr`Scarico ${app.update.percent}%` : tr`Aggiorna alla ${app.update.version}`}</button>}
      {isOpen && !!app.auditWaiting && <button class="chip on" title={tr`Il disco non accetta le ultime righe del registro AI: per ora sono solo in memoria`} onClick={() => set({ modal: { type: 'audit' } })}><Icon n="warn" s={13} />{tr`Registro AI non salvato`}</button>}
      {isOpen && <><button class={'ib sync ' + s} title={s === 'ok' ? tr`Archivio sincronizzato` : s === 'off' ? tr`Sincronizzazione spenta` : app.sync.message} onClick={() => s === 'ok' ? attempt(async () => { await call('syncNow'); toast(tr`Sincronizzato`) }) : set({ modal: { type: 'settings' } })}><Icon n={s === 'ok' ? 'cloud' : 'cloudOff'} /></button><button class={'ib' + (u.aiOpen ? ' on' : '')} title={tr`Pannello AI (Ctrl+Maiusc+A)`} onClick={() => set({ aiOpen: !u.aiOpen })}><Icon n="spark" /></button><button class="ib" title={tr`Impostazioni`} onClick={() => set({ modal: { type: 'settings' } })}><Icon n="gear" /></button><button class="ib" title={tr`Blocca`} onClick={lockNow}><Icon n="lock" /></button></>}</header>
    {everOpen && <main>{u.sidebar && isOpen && <Sidebar />}
      <div class={'stage n' + n} style={{ gridTemplateColumns: n > 1 ? '1fr 1fr' : '1fr', gridTemplateRows: n > 2 ? '42px minmax(0,1fr) 42px minmax(0,1fr)' : '42px minmax(0,1fr)' }}>
        {u.tabs.length ? Array.from({ length: n }, (_, g) => <TabStrip key={g} g={g} />) : null}{u.tabs.map(t => <TabBody key={t.id} t={t} />)}
        {Array.from({ length: n }, (_, g) => { if (u.tabs.some(t => t.group === g)) return null; const [row, col, , span] = cell(g, n); return <div key={'e' + g} class={'view blank' + (u.focus === g ? ' focus' : '')} style={u.tabs.length ? { gridRow: row * 2, gridColumn: `${col} / span ${span}` } : { gridRow: '1 / -1', gridColumn: '1 / -1' }} onMouseDown={() => set({ focus: g })}><Welcome /></div> })}{u.dash !== null && isOpen && <Dashboard />}
      </div><AiPane /></main>}
    {isOpen && u.modal?.type === 'session' && <SessionEditor session={u.modal.session} />}{isOpen && u.modal?.type === 'group' && <GroupEditor path={u.modal.path} parent={u.modal.parent} />}{isOpen && u.modal?.type === 'settings' && <Settings />}{isOpen && u.modal?.type === 'info' && <InfoView />}{isOpen && u.modal?.type === 'audit' && <AuditView />}{isOpen && u.modal?.type === 'tunnels' && <Tunnels />}{isOpen && u.modal?.type === 'vpn' && <VpnView />}{isOpen && u.modal?.type === 'snippets' && <Snippets tabId={u.modal.tabId} />}{isOpen && u.modal?.type === 'multi' && <Multi command={u.modal.command} />}{isOpen && u.modal?.type === 'palette' && <Palette />}{isOpen && u.modal?.type === 'file' && <FileEditor m={u.modal} />}
    {isOpen && u.asks[0] && <AskDialog key={u.asks[0].id} q={u.asks[0]} />}
  </div>{!isOpen && <Gate />}<div class="toasts" role="status">{u.toasts.map(t => <div key={t.id} class={t.bad ? 'bad' : ''}><Icon n={t.bad ? 'warn' : 'check'} s={15} />{t.text}</div>)}</div></>
}
const desk = /^#desktop=(.+)$/.exec(location.hash)
const root = document.getElementById('app')!
render(desk ? <DeskWindow id={decodeURIComponent(desk[1])} /> : <App />, root)
