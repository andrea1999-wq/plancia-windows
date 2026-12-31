// Shared parts of the Rust tests: starts Plancia and drives it from the window.
const { spawn, execFileSync } = require('child_process'),
  fs = require('fs'),
  os = require('os'),
  path = require('path'),
  assert = require('assert/strict'),
  { Server, utils } = require('ssh2')
const T = fs.mkdtempSync(path.join(os.homedir(), '.plancia-rust-')),
  SHOTS = process.env.SHOTS || T + '/shots',
  D = process.env.SCHERMO || ':97',
  sleep = ms => new Promise(r => setTimeout(r, ms)),
  ok = m => console.log('  ok  ' + m),
  WIN = process.platform === 'win32',
  kids = []
fs.mkdirSync(SHOTS, { recursive: true })
const run = (c, a, o = {}) => {
    const k = spawn(c, a, { stdio: 'ignore', ...o })
    kids.push(k)
    return k
  },
  x = (...a) => execFileSync('xdotool', a, { env: { ...process.env, DISPLAY: D }, encoding: 'utf8' }).trim(),
  shot = n => {
    try {
      if (!WIN) execFileSync('scrot', ['-o', path.join(SHOTS, n + '.png')], { env: { ...process.env, DISPLAY: D } })
      else
        execFileSync('powershell', [
          '-NoProfile',
          '-NonInteractive',
          '-Command',
          `Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object Drawing.Bitmap $b.Width,$b.Height; [Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save('${path.resolve(SHOTS, n + '.png')}')`,
        ])
    } catch {}
  }
const until = async (f, w, ms = 20000) => {
  const t = Date.now()
  let e
  while (Date.now() - t < ms) {
    try {
      const v = await f()
      if (v) return v
    } catch (x) {
      e = x
    }
    await sleep(120)
  }
  throw new Error('Tempo scaduto: ' + w + (e ? ' – ' + e.message : ''))
}
async function launch(extra = {}, args = []) {
  if (!WIN) {
    run('Xvfb', [D, '-screen', '0', '1500x960x24'])
    await sleep(800)
    run('xfwm4', [], { env: { ...process.env, DISPLAY: D } })
  }
  const env = {
    ...process.env,
    PLANCIA_DATA: path.join(T, 'dati'),
    PLANCIA_TEST: '1',
    PLANCIA_LANG: 'it',
    ...extra,
    ...(WIN ? {} : { DISPLAY: D, GDK_BACKEND: 'x11' }),
  }
  delete env.WAYLAND_DISPLAY
  const t0 = Date.now(),
    app = spawn(
      process.env.APP || path.join(__dirname, '../src-tauri/target/debug/plancia' + (WIN ? '.exe' : '')),
      args,
      { env, stdio: ['pipe', 'pipe', process.env.DEBUG ? 'inherit' : 'ignore'] },
    )
  kids.push(app)
  let gone = false
  app.on('exit', () => (gone = true))
  const wait = new Map()
  let n = 0,
    buf = ''
  app.stdout.on('data', d => {
    buf += d
    let i
    while ((i = buf.indexOf('\n')) >= 0) {
      const l = buf.slice(0, i)
      buf = buf.slice(i + 1)
      if (l.startsWith('@@')) {
        const [id, r] = JSON.parse(l.slice(2))
        wait.get(id)?.(JSON.parse(r))
        wait.delete(id)
      }
    }
  })
  const ev = (f, args = [], win = 'main') =>
    new Promise((yes, no) => {
      const id = String(++n),
        t = setTimeout(() => no(new Error('nessuna risposta dalla finestra')), 4000)
      wait.set(id, r => {
        clearTimeout(t)
        r.e !== undefined ? no(new Error(r.e)) : yes(r.v)
      })
      app.stdin.write(
        JSON.stringify({
          win,
          id,
          js: `(async()=>{let r;try{r={v:await(${f})(...${JSON.stringify(args)})}}catch(e){r={e:String(e?.message??e)}}window.plancia.call('testOut',${JSON.stringify(id)},JSON.stringify(r))})()`,
        }) + '\n',
      )
    })
  const val = (m, ...a) =>
      ev(
        'async (m, a) => { const r = await window.plancia.call(m, ...a); if (r.error !== undefined) throw new Error(r.error); return r.value }',
        [m, a],
      ),
    err = (m, ...a) =>
      val(m, ...a).then(
        () => '',
        e => e.message,
      )
  const has = (t, win) => ev('t => document.body.innerText.includes(t)', [t], win),
    click = (t, win) =>
      until(
        () =>
          ev(
            't => { const b = [...document.querySelectorAll("button,.srv,[role=treeitem]")].find(b => (b.innerText.trim() === t || b.title === t) && !b.disabled && !b.closest("[inert]")); b?.click(); return !!b }',
            [t],
            win,
          ),
        'pulsante ' + t,
      )
  const fill = (l, v, win) =>
    until(
      () =>
        ev(
          '(l, v) => { const i = [...document.querySelectorAll("label")].filter(x => x.innerText.trim().startsWith(l)).map(x => x.querySelector("input")).find(Boolean) ?? document.querySelector(`input[aria-label="${l}"]`); if (!i) return false; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, v); i.dispatchEvent(new Event("input", { bubbles: true })); return true }',
          [l, v],
          win,
        ),
      'campo ' + l,
    )
  const open = name =>
    until(
      () =>
        ev(
          'n => { const b = [...document.querySelectorAll(".node-main")].find(e => e.innerText.trim().split("\\n")[0] === n); b?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true })); return !!b }',
          [name],
        ),
      'server ' + name,
    )
  const screen = () =>
    ev(
      '() => Object.values(window.__terms).map(t => { const b = t.buffer.active, o = []; for (let y = 0; y < b.length; y++) o.push(b.getLine(y).translateToString(true)); return o.join("\\n").trimEnd() }).join("\\n====\\n")',
    )
  return {
    app,
    get gone() {
      return gone
    },
    t0,
    ev,
    val,
    err,
    has,
    click,
    fill,
    open,
    screen,
  }
}
module.exports = {
  launch,
  T,
  SHOTS,
  D,
  WIN,
  kids,
  sleep,
  ok,
  run,
  x,
  shot,
  until,
  spawn,
  execFileSync,
  fs,
  os,
  path,
  assert,
  Server,
  utils,
}
