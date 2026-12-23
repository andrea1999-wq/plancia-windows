import casa from '../../casa/server.json'
import { tr } from './i18n'
/** Di chi è Plancia. Cambia qui, in `scripts/android.mjs` legge da questo file; il nome sta anche in `src-tauri/tauri.conf.json` (copyright). */
export const OWNER = 'andrea1999-wq', YEAR = 2026
/** Pagina da cui si scarica Plancia, vuota se chi l'ha compilata non ne ha una. */
export const HOME: string = casa.pagina
export const terms = () => tr`Si usa e si modifica gratis, anche per lavoro. Non si può rivendere. È fornita così com'è, senza garanzia.`
