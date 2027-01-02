/** The settings, the updates and the assistants outside Plancia. */
import { useEffect, useRef, useState } from 'preact/hooks'
import { getLang, LANGS, tr } from '../shared/i18n'
import { Field, Modal } from './dialogs'
import { useDrives } from './gate'
import { attempt, call, getState, set, toast, useUi } from './lib'
import { VaultSettings } from './vaults'

function Updates() {
  const { app } = useUi(),
    a = app!.update
  const text =
    a.state === 'cerca'
      ? tr`Cerco…`
      : a.state === 'aggiornata'
        ? a.day
          ? tr`Hai l'ultima versione, uscita il ${new Date(a.day).toLocaleDateString(getLang())}.`
          : tr`Hai l'ultima versione.`
        : a.state === 'disponibile'
          ? tr`È pronta la ${a.version}.`
          : a.state === 'scarica'
            ? tr`Scarico la ${a.version}: ${a.percent}%. Poi Plancia si chiude e si riapre da sola.`
            : a.state === 'errore'
              ? ''
              : tr`Cerca versioni nuove su GitHub ogni 6 ore.`
  return (
    <>
      <h3>{tr`Aggiornamenti`}</h3>
      <div class="set">
        <div>
          <b>Plancia {app!.version}</b>
          <p>{text}</p>
          {a.message && <p class="err">{a.message}</p>}
        </div>
        <div class="inline">
          {a.state === 'disponibile' ? (
            <button class="btn main" onClick={() => attempt(() => call('updateInstall'))}>{tr`Aggiorna`}</button>
          ) : (
            <button
              class="btn"
              disabled={a.state === 'cerca' || a.state === 'scarica'}
              onClick={() => attempt(() => call('updateCheck'))}
            >{tr`Cerca ora`}</button>
          )}
        </div>
      </div>
      {a.state === 'disponibile' && a.notes && <p class="pre muted notes">{a.notes}</p>}
    </>
  )
}
/** Connects the AI programs that are outside Plancia. */
function Mcp() {
  const { app } = useUi(),
    on = !!app!.settings.mcp,
    [t, setT] = useState<{ claude: string; codex: string; json: string } | null>(null)
  useEffect(() => {
    if (on) void call('mcpSetup').then(setT, () => {})
  }, [on])
  const row = (name: string, how: string, text: string) => (
    <div class="set">
      <div class="mcp">
        <b>{name}</b>
        <p>{how}</p>
        <pre>{text}</pre>
      </div>
      <button
        class="btn"
        onClick={() =>
          attempt(async () => {
            await call('copy', text)
            toast(tr`Copiato`)
          })
        }
      >{tr`Copia`}</button>
    </div>
  )
  const permissions = app!.settings.mcpPermissions
  const permission = (key: 'list' | 'terminal' | 'status', label: string, checked: boolean) => (
    <label class="inline">
      <input
        type="checkbox"
        checked={checked}
        onChange={e => {
          const input = e.currentTarget,
            value = input.checked
          input.disabled = true
          void attempt(async () => {
            try {
              await call('mcpPermission', key, value)
            } catch (error) {
              input.checked = checked
              throw error
            } finally {
              input.disabled = false
            }
          })
        }}
      />
      {label}
    </label>
  )
  return (
    <>
      <div class="set">
        <div>
          <b>{tr`Altri programmi (MCP)`}</b>
          <p>
            {on
              ? tr`Acceso: i programmi collegati usano direttamente le operazioni che abiliti qui.`
              : tr`Spento: puoi scegliere i permessi prima di attivare MCP.`}
          </p>
        </div>
        <button class={on ? 'btn' : 'btn main'} onClick={() => attempt(() => call('mcpSet', !on))}>
          {on ? tr`Spegni` : tr`Accendi`}
        </button>
      </div>
      <div class="set col">
        <b>{tr`Permessi MCP`}</b>
        {permission('list', tr`Elencare le sessioni condivise`, permissions?.list ?? true)}
        {permission('terminal', tr`Leggere il terminale condiviso`, permissions?.terminal ?? true)}
        {permission(
          'status',
          tr`Leggere le metriche già raccolte (CPU, memoria, uptime)`,
          permissions?.status ?? false,
        )}
        <p>{tr`Nessuna approvazione per le singole letture. I permessi valgono solo per le sessioni SSH con AI attiva.`}</p>
      </div>
      {on && t && (
        <>
          {row('Claude Code', tr`Incolla nel terminale`, t.claude)}
          {row('Claude Desktop', tr`Aggiungi a ${'claude_desktop_config.json'}`, t.json)}
          {row('Codex', tr`Aggiungi a ${'~/.codex/config.toml'}`, t.codex)}
        </>
      )}
    </>
  )
}
export function Settings({ vaults }: { vaults?: boolean }) {
  const { app } = useUi(),
    s = app!.settings,
    save = (p: any) => attempt(() => call('settings', p)),
    [pw, setPw] = useState(['', '', ''])
  const [joining, setJoining] = useState(false),
    /** One at a time: reading the file takes a moment, and there may be a question. */
    join = async (...a: [string, string?]) => {
      pressed.current = document.activeElement as HTMLElement | null
      setJoining(true)
      await attempt(() => call(...a))
      setJoining(false)
    },
    pressed = useRef<HTMLElement | null>(null)
  // A button that is off loses the keyboard, and then Esc no longer closes the settings.
  useEffect(() => {
    if (joining || !pressed.current || (document.activeElement ?? document.body) !== document.body) return
    ;(pressed.current.isConnected ? pressed.current : document.querySelector<HTMLElement>('.modal'))?.focus()
  }, [joining])
  const drives = useDrives(),
    where = app!.vaults.length > 1 || !!s.syncNo?.length || new Set(drives.map(d => d.name)).size < drives.length
  const habits =
    s.terminalKeys === 'windows'
      ? tr`Ctrl+C copia la selezione, Ctrl+V incolla. Il tasto destro copia la selezione o, se non c'è, incolla.`
      : s.terminalKeys === 'linux'
        ? tr`Il tasto destro apre un menu, quello centrale incolla l'ultima selezione.`
        : tr`Selezionare copia subito, il tasto destro incolla.`
  // Starting with the PC can be changed outside Plancia, for example from Task Manager.
  useEffect(() => {
    void getState().then(
      app => set({ app }),
      () => {},
    )
  }, [])
  return (
    <Modal title={tr`Impostazioni`} icon="gear" wide>
      <Updates />
      <h3>{tr`Avvio`}</h3>
      <div class="set">
        <div>
          <b>{app!.platform === 'win32' ? tr`Avvia all'avvio di Windows` : tr`Avvia all'accensione del PC`}</b>
          <p>{tr`Plancia parte da sola quando accedi al PC, ridotta a icona e bloccata.`}</p>
        </div>
        <button
          class={app!.autostart ? 'btn' : 'btn main'}
          onClick={() => attempt(() => call('autostartSet', !app!.autostart))}
        >
          {app!.autostart ? tr`Spegni` : tr`Accendi`}
        </button>
      </div>
      <VaultSettings first={vaults} />
      <h3>{tr`Sincronizzazione`}</h3>
      <div class="set">
        <div>
          <b>{tr`File condiviso sul drive`}</b>
          <p>
            {s.syncFile ||
              tr`Spento. Va bene la cartella di qualsiasi drive: Google Drive, OneDrive, Dropbox, Nextcloud, kDrive e altri. Ci metto un solo file cifrato, lo stesso che apre l'app Android.`}
          </p>
          {app!.sync.message && <p class="err">{app!.sync.message}</p>}
        </div>
        <div class="inline">
          {s.syncFile && <button class="btn" disabled={joining} onClick={() => join('syncOff')}>{tr`Spegni`}</button>}
          <button
            class={drives.length && !s.syncFile ? 'btn' : 'btn main'}
            disabled={joining}
            onClick={() => join('syncPick')}
          >
            {s.syncFile ? tr`Cambia` : drives.length ? tr`Altra cartella` : tr`Scegli cartella`}
          </button>
        </div>
      </div>
      {drives.some(d => d.file !== s.syncFile) && (
        <div class="inline drives">
          {drives
            .filter(d => d.file !== s.syncFile)
            .map(d => (
              <div>
                <button
                  class="btn"
                  title={d.file}
                  disabled={joining}
                  onClick={() => join('syncDrive', d.file)}
                >{tr`Usa ${d.name}`}</button>
                {/* With several vaults, or two drives of the same kind, the name alone doesn't say where it leads. */}
                {where && <small>{d.file.replace(/[\\/][^\\/]*$/, '')}</small>}
              </div>
            ))}
        </div>
      )}
      <h3>{tr`Sicurezza`}</h3>
      <div class="set">
        <div>
          <b>{tr`Blocco automatico`}</b>
          <p>
            {app!.platform === 'win32'
              ? tr`Si blocca anche quando blocchi Windows. Le sessioni aperte restano collegate.`
              : tr`Si blocca anche quando sospendi il PC. Le sessioni aperte restano collegate.`}
          </p>
        </div>
        <select value={s.lockMinutes} onChange={e => save({ lockMinutes: Number(e.currentTarget.value) })}>
          {[5, 15, 30, 60, 240].map(m => (
            <option value={m}>{tr`Dopo ${m} minuti`}</option>
          ))}
          <option value={0}>{tr`Mai`}</option>
        </select>
      </div>
      {!!app!.hello && app!.hello !== 'no' && (
        <div class="set">
          <div>
            <b>Windows Hello</b>
            <p>{tr`Sblocca con il viso, l'impronta o il PIN di Windows: chi conosce quel PIN potrà aprire Plancia. La password resta, e te la chiedo ogni 30 giorni.`}</p>
          </div>
          <button
            class={app!.hello === 'spento' ? 'btn main' : 'btn'}
            onClick={() => attempt(() => call('helloSet', app!.hello === 'spento'))}
          >
            {app!.hello === 'spento' ? tr`Accendi` : tr`Spegni`}
          </button>
        </div>
      )}
      <div class="set col">
        <b>{tr`Cambia password principale`}</b>
        <div class="cols c4">
          {[tr`Attuale`, tr`Nuova`, tr`Ripeti nuova`].map((l, i) => (
            <input
              type="password"
              placeholder={l}
              aria-label={l}
              value={pw[i]}
              onInput={e => {
                const n = [...pw]
                n[i] = e.currentTarget.value
                setPw(n)
              }}
            />
          ))}
          <button
            class="btn"
            disabled={!pw[0] || pw[1].length < 10 || pw[1] !== pw[2]}
            onClick={() =>
              attempt(async () => {
                await call('password', pw[0], pw[1])
                setPw(['', '', ''])
                toast(tr`Password cambiata. Usala anche sul telefono.`)
              })
            }
          >{tr`Cambia`}</button>
        </div>
      </div>
      <div class="set">
        <div>
          <b>{tr`Chiavi SSH`}</b>
          <p>{app!.keys.length ? app!.keys.map(k => k.name).join(', ') : tr`Nessuna chiave salvata`}</p>
        </div>
        <button
          class="btn"
          onClick={() =>
            attempt(async () => {
              if (await call('keyImport')) toast(tr`Chiave importata`)
            })
          }
        >{tr`Importa chiave`}</button>
      </div>
      <div class="set">
        <div>
          <b>{tr`CA dei server`}</b>
          <p>
            {app!.hostCas.length
              ? app!.hostCas.map(c => c.name).join(', ')
              : tr`Nessuna CA salvata: Plancia chiede conferma per ogni server`}
          </p>
        </div>
        <button class="btn" onClick={() => set({ modal: { type: 'hostca' } })}>{tr`Gestisci`}</button>
      </div>
      <h3>{tr`AI`}</h3>
      <div class="set">
        <div>
          <b>{tr`Cartella di lavoro`}</b>
          <p>
            {s.aiDir ||
              tr`Cartella vuota dedicata. Se scegli quella del tuo Second Brain, l'AI legge anche le sue istruzioni.`}
          </p>
        </div>
        <button class="btn" onClick={() => attempt(() => call('aiDirPick'))}>{tr`Scegli`}</button>
      </div>
      <div class="cols">
        <Field label={tr`Comando Claude Code`}>
          <input value={s.claudeCmd} onChange={e => save({ claudeCmd: e.currentTarget.value.trim() || 'claude' })} />
        </Field>
        <Field label={tr`Comando Codex`}>
          <input value={s.codexCmd} onChange={e => save({ codexCmd: e.currentTarget.value.trim() || 'codex' })} />
        </Field>
      </div>
      <Mcp />
      <h3>{tr`Aspetto e file`}</h3>
      <div class="cols">
        <Field label={tr`Lingua`}>
          <select value={s.lang} onChange={e => save({ lang: e.currentTarget.value })}>
            <option value="auto">{tr`Automatica`}</option>
            {LANGS.map(([k, n]) => (
              <option value={k}>{n}</option>
            ))}
          </select>
        </Field>
        <Field label={tr`Tema`}>
          <select value={s.theme} onChange={e => save({ theme: e.currentTarget.value })}>
            <option value="scuro">{tr`Scuro`}</option>
            <option value="chiaro">{tr`Chiaro`}</option>
          </select>
        </Field>
        <Field label={tr`Carattere del terminale`}>
          <select value={s.fontSize} onChange={e => save({ fontSize: Number(e.currentTarget.value) })}>
            {[11, 12, 13, 14, 15, 16, 18, 20].map(n => (
              <option value={n}>{n} px</option>
            ))}
          </select>
        </Field>
        <Field label={tr`Desktop remoti`}>
          <select value={s.rdpTabs ? '1' : ''} onChange={e => save({ rdpTabs: !!e.currentTarget.value })}>
            <option value="">{tr`In una finestra propria`}</option>
            <option value="1">{tr`In una scheda`}</option>
          </select>
        </Field>
        <Field label={tr`Terminale locale`}>
          <input value={s.shell} onChange={e => save({ shell: e.currentTarget.value.trim() })} />
        </Field>
      </div>
      <label class="set">
        <div>
          <b>{tr`Copia e incolla nel terminale`}</b>
          <p>
            {habits} {tr`Ctrl+Maiusc+C e V valgono sempre.`}
          </p>
        </div>
        <select
          value={s.terminalKeys}
          onChange={e => save({ terminalKeys: e.currentTarget.value as typeof s.terminalKeys })}
        >
          <option value="mobaxterm">{tr`Come MobaXterm`}</option>
          <option value="windows">{tr`Come Windows`}</option>
          <option value="linux">{tr`Come Linux`}</option>
        </select>
      </label>
      <label class="check">
        <input
          type="checkbox"
          checked={s.monitor !== false}
          onChange={e => save({ monitor: e.currentTarget.checked })}
        />
        {tr`Mostra sotto al terminale lo stato del server: processore, memoria, temperatura, dischi e rete`}
      </label>
      <label class="check">
        <input
          type="checkbox"
          checked={s.backupOnEdit}
          onChange={e => save({ backupOnEdit: e.currentTarget.checked })}
        />
        {tr`Quando modifico un file sul server, lascia accanto una copia .bak`}
      </label>
      {app!.vaults.length > 1 && (
        <label class="check">
          <input
            type="checkbox"
            checked={!s.pasteFromVaults}
            onChange={e => save({ pasteFromVaults: !e.currentTarget.checked })}
          />
          {tr`Chiedi prima di incollare qui file copiati in un altro archivio`}
        </label>
      )}
      <h3>{tr`Avanzate`}</h3>
      <div class="set">
        <div>
          <b>{tr`Metodi post-quantistici sperimentali`}</b>
          <p>{tr`Plancia usa già da sola quelli consolidati, se il server li conosce. Qui si aggiungono i più nuovi: TLS 1.3 per FTPS e altre combinazioni per SSH e desktop remoti. Spegnilo se un server non si collega più.`}</p>
        </div>
        <button class="btn" onClick={() => save({ pqc: !s.pqc })}>
          {s.pqc ? tr`Spegni` : tr`Accendi`}
        </button>
      </div>
    </Modal>
  )
}
