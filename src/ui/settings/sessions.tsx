import { tr } from '../../shared/i18n'
import { useUi } from '../lib'
import { Choice, Group, save, Switch, Text, Toggle, useSettings } from './rows'

export function Sessions() {
  const s = useSettings(),
    several = useUi().app!.vaults.length > 1
  const habits = {
    mobaxterm: tr`Selezionare copia subito, il tasto destro incolla.`,
    windows: tr`Ctrl+C copia la selezione, Ctrl+V incolla. Il tasto destro copia la selezione o, se non c'è, incolla.`,
    linux: tr`Il tasto destro apre un menu, quello centrale incolla l'ultima selezione.`,
  }
  return (
    <>
      <Group title={tr`Terminale`} scope="all">
        <Choice
          k="terminalKeys"
          label={tr`Copia e incolla`}
          hint={`${habits[s.terminalKeys]} ${tr`Ctrl+Maiusc+C e V valgono sempre.`}`}
          options={[
            ['mobaxterm', tr`Come MobaXterm`],
            ['windows', tr`Come Windows`],
            ['linux', tr`Come Linux`],
          ]}
        />
        <Choice
          k="fontSize"
          label={tr`Dimensione del carattere`}
          options={[11, 12, 13, 14, 15, 16, 18, 20].map(n => [n, `${n} px`])}
        />
      </Group>
      <Group title={tr`Sessioni`} scope="vault">
        <Text k="shell" label={tr`Terminale locale`} />
        <Toggle
          k="monitor"
          label={tr`Stato del server sotto al terminale`}
          hint={tr`Processore, memoria, temperatura, dischi e rete.`}
        />
        <Choice
          k="rdpTabs"
          label={tr`Desktop remoti`}
          options={[
            [false, tr`In una finestra propria`],
            [true, tr`In una scheda`],
          ]}
        />
      </Group>
      <Group title={tr`File`} scope="vault">
        <Toggle
          k="backupOnEdit"
          label={tr`Copia .bak quando modifico un file`}
          hint={tr`Lascia la versione di prima accanto al file, sul server.`}
        />
        {several && (
          <Switch
            label={tr`Chiedi prima di incollare qui file copiati in un altro archivio`}
            on={!s.pasteFromVaults}
            flip={on => save({ pasteFromVaults: !on })}
          />
        )}
      </Group>
    </>
  )
}
