import di from '../../engine/data/info.json'
import canale from './channel.json'
import { tr } from './i18n'
/** Di chi è Plancia: si cambia in `engine/data/info.json`, che vale anche per il telefono, e in `src-tauri/tauri.conf.json` (copyright). */
export const OWNER = di.titolare, YEAR = di.anno
/** Pagina da cui si scarica Plancia, vuota se chi l'ha compilata non ne ha una. */
export const HOME: string = canale.pc
export const terms = () => tr`Si usa e si modifica gratis, ma non per scopi commerciali (PolyForm Noncommercial 1.0.0). È fornita così com'è, senza garanzia.`
