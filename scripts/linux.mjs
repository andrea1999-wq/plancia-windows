// Pacchetti per Linux: AppImage (ogni distribuzione) e deb (Debian, Ubuntu, Mint). Versione Electron 0.4.0. Uso: npm run vecchio:linux
import { Arch, build, Platform } from 'electron-builder'
import { controlla } from './controlla.mjs'
import { existsSync } from 'node:fs'
import path from 'node:path'
for (const f of ['node/node', 'wireproxy/wireproxy']) if (!existsSync('build/linux/' + f)) throw new Error('Manca build/linux/' + f + ': prima "npm run strumenti -- linux"')
// fpm usa "ar". Se il sistema non ce l'ha basta quello di Debian estratto in build/strumenti/ar (vedi README).
if (existsSync('build/strumenti/ar/ar')) process.env.PATH += ':' + path.resolve('build/strumenti/ar')
await build({ targets: Platform.LINUX.createTarget(['AppImage', 'deb'], Arch.x64), publish: 'never' })
controlla('uscita/linux-unpacked')
