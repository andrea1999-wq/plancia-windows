import { useEffect } from 'preact/hooks'
import { getLang, LANGS, tr } from '../../shared/i18n'
import { attempt, call, getState, set, useUi } from '../lib'
import { Choice, Group, Row, Switch } from './rows'

export function General() {
  const { app } = useUi()
  // Starting with the PC can be changed outside Plancia, for example from Task Manager.
  useEffect(() => {
    void getState().then(
      app => set({ app }),
      () => {},
    )
  }, [])
  return (
    <>
      <Group title={tr`Aspetto`} scope="all">
        <Choice k="lang" label={tr`Lingua`} options={[['auto', tr`Automatica`], ...LANGS]} />
        <Choice
          k="theme"
          label={tr`Tema`}
          options={[
            ['scuro', tr`Scuro`],
            ['chiaro', tr`Chiaro`],
          ]}
        />
      </Group>
      <Group title={tr`Avvio e aggiornamenti`} scope="all">
        <Switch
          label={app!.platform === 'win32' ? tr`Avvia all'avvio di Windows` : tr`Avvia all'accensione del PC`}
          hint={tr`Plancia parte da sola quando accedi al PC, ridotta a icona e bloccata.`}
          on={app!.autostart}
          flip={on => attempt(() => call('autostartSet', on))}
        />
        <Updates />
      </Group>
    </>
  )
}
function Updates() {
  const a = useUi().app!.update
  const says = () => {
    switch (a.state) {
      case 'cerca':
        return tr`Cerco…`
      case 'aggiornata':
        return a.day
          ? tr`Hai l'ultima versione, uscita il ${new Date(a.day).toLocaleDateString(getLang())}.`
          : tr`Hai l'ultima versione.`
      case 'disponibile':
        return tr`È pronta la ${a.version}.`
      case 'scarica':
        return tr`Scarico la ${a.version}: ${a.percent}%. Poi Plancia si chiude e si riapre da sola.`
      case 'errore':
        return ''
      default:
        return tr`Cerca versioni nuove su GitHub ogni 6 ore.`
    }
  }
  return (
    <>
      <Row label={`Plancia ${useUi().app!.version}`} hint={says()} err={a.message}>
        {a.state === 'disponibile' ? (
          <button class="btn main" onClick={() => attempt(() => call('updateInstall'))}>{tr`Aggiorna`}</button>
        ) : (
          <button
            class="btn"
            disabled={a.state === 'cerca' || a.state === 'scarica'}
            onClick={() => attempt(() => call('updateCheck'))}
          >{tr`Cerca ora`}</button>
        )}
      </Row>
      {a.state === 'disponibile' && a.notes && <p class="pre muted notes">{a.notes}</p>}
    </>
  )
}
