/** The window to add or change a step-ca: address, fingerprint and which provisioner signs the certificates. */
import { useState } from 'preact/hooks'
import { tr } from '../shared/i18n'
import type { PublicKey } from '../shared/types'
import { Field, Modal } from './dialogs'
import { attempt, call } from './lib'

interface Provisioner {
  name: string
  type: 'JWK' | 'OIDC'
}
/** `done` gets the id of the key to use, null if it was deleted, nothing if nothing changes. */
export function StepCaEditor({
  ca,
  vpnId,
  done,
}: {
  ca?: PublicKey
  vpnId?: string
  done: (id?: string | null) => void
}) {
  const [f, setF] = useState({
      name: ca?.name ?? '',
      url: '',
      fingerprint: '',
      provisioner: '',
      // Missing = the saved one stays.
      password: undefined as string | undefined,
      ...ca?.stepCa,
    }),
    [list, setList] = useState<Provisioner[] | null>(null),
    [busy, setBusy] = useState(false),
    [err, setErr] = useState(''),
    saved = ca?.hasPassword && f.password === undefined,
    byPassword = list?.find(p => p.name === f.provisioner)?.type === 'JWK',
    txt = (k: 'name' | 'url' | 'fingerprint' | 'password') => ({
      value: f[k] ?? '',
      onInput: (e: any) => {
        setF({ ...f, [k]: e.currentTarget.value })
        // Another address may have other provisioners.
        if (k === 'url' || k === 'fingerprint') setList(null)
      },
    })
  const next = async () => {
    setBusy(true)
    setErr('')
    try {
      if (list)
        return done(await call<string>('stepCaSave', { ...f, password: byPassword ? f.password : '', id: ca?.id }))
      const l = await call<Provisioner[]>('stepCaList', { url: f.url, fingerprint: f.fingerprint, vpnId })
      setList(l)
      if (!l.some(p => p.name === f.provisioner)) setF({ ...f, provisioner: l[0].name })
    } catch (e: any) {
      setErr(e.message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal
      title={tr`Certificato da step-ca`}
      icon="key"
      onClose={() => done()}
      foot={
        <>
          {ca && (
            <button
              class="btn ghost red-t"
              onClick={() =>
                attempt(async () => {
                  await call('keyDelete', ca.id)
                  done(null)
                })
              }
            >{tr`Elimina`}</button>
          )}
          <span class="grow" />
          <button class="btn main" disabled={busy} onClick={next}>
            {list ? tr`Salva` : tr`Continua`}
          </button>
        </>
      }
    >
      <Field
        label={tr`Indirizzo della CA`}
        hint={tr`Scrivi l'indirizzo come nella configurazione della CA, senza alias.`}
      >
        <input autoFocus disabled={busy} placeholder="https://ca.example.com:9000" {...txt('url')} />
      </Field>
      <Field
        label={tr`Impronta della CA radice`}
        hint={tr`Lo dice chi gestisce la CA: step certificate fingerprint root_ca.crt. Vuota solo se l'indirizzo ha un certificato valido per i browser.`}
      >
        <input disabled={busy} {...txt('fingerprint')} />
      </Field>
      {list && (
        <>
          <Field
            label={tr`Provisioner`}
            hint={tr`Il certificato vale per l'utente della sessione, se il provisioner non decide diversamente.`}
          >
            <select value={f.provisioner} onChange={e => setF({ ...f, provisioner: e.currentTarget.value })}>
              {list.map(p => (
                <option value={p.name}>{p.type === 'JWK' ? tr`${p.name} (password)` : tr`${p.name} (browser)`}</option>
              ))}
            </select>
          </Field>
          {byPassword && (
            <Field
              label={tr`Password del provisioner (facoltativa)`}
              hint={
                saved
                  ? tr`Già salvata. Scrivi per cambiarla.`
                  : tr`Se la scrivi, resta nell'archivio. Vuota = te la chiede una volta, finché Plancia non si blocca.`
              }
            >
              <div class="inline">
                <input type="password" placeholder={saved ? '••••••••' : ''} {...txt('password')} />
                {saved && <button class="btn" onClick={() => setF({ ...f, password: '' })}>{tr`Dimentica`}</button>}
              </div>
            </Field>
          )}
          <Field label={tr`Nome`}>
            <input placeholder={f.provisioner} {...txt('name')} />
          </Field>
        </>
      )}
      {err && <p class="err">{err}</p>}
    </Modal>
  )
}
