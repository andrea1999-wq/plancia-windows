import { contextBridge, ipcRenderer, webUtils } from 'electron'
contextBridge.exposeInMainWorld('plancia', {
  call: (method: string, ...args: unknown[]) => ipcRenderer.invoke('call', method, ...args),
  on: (f: (event: string, data: any) => void) => { ipcRenderer.on('event', (_e, n, d) => f(n, d)) },
  pathOf: (f: File) => webUtils.getPathForFile(f),
})
