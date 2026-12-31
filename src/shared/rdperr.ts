import { tr } from './i18n'
/** IronRDP's error codes, in words. */
export const rdpKind = (k: number) =>
  [
    '',
    tr`Password errata`,
    tr`Accesso rifiutato: controlla utente, password e dominio`,
    tr`L'utente non ha il permesso di collegarsi in Desktop remoto`,
    '',
    tr`Ponte RDP interno non raggiungibile`,
    tr`Il server non accetta il tipo di sicurezza proposto`,
  ][k]
