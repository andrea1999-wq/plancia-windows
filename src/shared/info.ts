import di from '../../engine/data/info.json'
import channel from './channel.json'
import { tr } from './i18n'
/**
 * Who Plancia belongs to: it is changed in `engine/data/info.json`, which applies to the phone too, and in
 * `src-tauri/tauri.conf.json` (copyright).
 */
export const OWNER = di.titolare,
  YEAR = di.anno
/** Page Plancia is downloaded from, empty if whoever built it doesn't have one. */
export const HOME: string = channel.pc
export const terms = () =>
  tr`Si usa e si modifica gratis, ma non per scopi commerciali (PolyForm Noncommercial 1.0.0). È fornita così com'è, senza garanzia.`
