import { useState } from 'preact/hooks'
import { tr } from '../../shared/i18n'
import { Field, Modal } from '../dialogs'
import { attempt, call, set, toast, useUi } from '../lib'
import { Choice, Group, Row, Switch, Toggle } from './rows'

export function Security() {
  const { app } = useUi()
  return (
    <>
      <Group title={tr`Blocco`} scope="vault">
        <Choice
          k="lockMinutes"
          label={tr`Blocco automatico`}
          hint={
            app!.platform === 'win32'
              ? tr`Si blocca anche quando blocchi Windows. Le sessioni aperte restano collegate.`
              : tr`Si blocca anche quando sospendi il PC. Le sessioni aperte restano collegate.`
          }
          options={[...[5, 15, 30, 60, 240].map(m => [m, tr`Dopo ${m} minuti`] as const), [0, tr`Mai`]]}
        />
        {!!app!.hello && app!.hello !== 'no' && (
          <Switch
            label="Windows Hello"
            hint={tr`Sblocca con il viso, l'impronta o il PIN di Windows: chi conosce quel PIN potrà aprire Plancia. La password resta, e te la chiedo ogni 30 giorni.`}
            on={app!.hello !== 'spento'}
            flip={on => attempt(() => call('helloSet', on))}
          />
        )}
        <Row label={tr`Password principale`} hint={tr`Vale anche sul telefono e sugli altri PC.`}>
          <button class="btn" onClick={() => set({ modal: { type: 'password' } })}>{tr`Cambia`}</button>
        </Row>
      </Group>
      <Group title={tr`Chiavi e server`} scope="vault">
        <Row
          label={tr`Chiavi SSH`}
          hint={app!.keys.length ? app!.keys.map(k => k.name).join(', ') : tr`Nessuna chiave salvata`}
        >
          <button
            class="btn"
            onClick={() =>
              attempt(async () => {
                if (await call('keyImport')) toast(tr`Chiave importata`)
              })
            }
          >{tr`Importa chiave`}</button>
        </Row>
        <Row
          label={tr`CA dei server`}
          hint={
            app!.hostCas.length
              ? app!.hostCas.map(c => c.name).join(', ')
              : tr`Nessuna CA salvata: Plancia chiede conferma per ogni server`
          }
        >
          <button class="btn" onClick={() => set({ modal: { type: 'hostca' } })}>{tr`Gestisci`}</button>
        </Row>
        <Toggle
          k="pqc"
          label={tr`Metodi post-quantistici sperimentali`}
          hint={tr`Plancia usa già da sola quelli consolidati, se il server li conosce. Qui si aggiungono i più nuovi: TLS 1.3 per FTPS e altre combinazioni per SSH e desktop remoti. Spegnilo se un server non si collega più.`}
        />
      </Group>
    </>
  )
}
export function PasswordEditor() {
  const [pw, setPw] = useState(['', '', '']),
    [err, setErr] = useState(''),
    [busy, setBusy] = useState(false),
    back = () => set({ modal: { type: 'settings', tab: 'security' } }),
    ready = !busy && !!pw[0] && pw[1].length >= 10 && pw[1] === pw[2]
  const go = async () => {
    if (!ready) return
    setBusy(true)
    setErr('')
    try {
      await call('password', pw[0], pw[1])
      toast(tr`Password cambiata. Usala anche sul telefono.`)
      back()
    } catch (e: any) {
      setErr(e.message)
      setBusy(false)
    }
  }
  return (
    <Modal
      title={tr`Cambia password principale`}
      icon="lock"
      onClose={back}
      foot={
        <>
          <span class="grow" />
          <button class="btn main" disabled={!ready} onClick={go}>
            {busy ? tr`Un momento…` : tr`Cambia`}
          </button>
        </>
      }
    >
      {[tr`Attuale`, tr`Nuova`, tr`Ripeti nuova`].map((l, i) => (
        <Field key={i} label={l} hint={i === 1 ? tr`Almeno 10 caratteri` : undefined}>
          <input
            type="password"
            autoFocus={!i}
            value={pw[i]}
            onInput={e => setPw(pw.with(i, e.currentTarget.value))}
            onKeyDown={e => {
              if (e.key === 'Enter') void go()
            }}
          />
        </Field>
      ))}
      {!!pw[2] && pw[2].length >= pw[1].length && pw[1] !== pw[2] && (
        <p class="err">{tr`Le due password non coincidono`}</p>
      )}
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
