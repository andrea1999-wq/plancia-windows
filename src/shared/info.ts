import di from '../../motore/dati/info.json'
import canale from './canale.json'
import { tr } from './i18n'
/** Di chi è Plancia: si cambia in `motore/dati/info.json`, che vale anche per il telefono, e in `src-tauri/tauri.conf.json` (copyright). */
export const OWNER = di.titolare, YEAR = di.anno
/** Pagina da cui si scarica Plancia, vuota se chi l'ha compilata non ne ha una. */
export const HOME: string = canale.pc
export const terms = () => tr`Si usa e si modifica gratis, anche per lavoro. Non si può rivendere. È fornita così com'è, senza garanzia.`
