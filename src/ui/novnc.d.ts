declare module '@novnc/novnc' {
  export default class RFB extends EventTarget {
    constructor(
      target: HTMLElement,
      url: string,
      o?: { credentials?: { username?: string; password?: string }; shared?: boolean },
    )
    scaleViewport: boolean
    resizeSession: boolean
    showDotCursor: boolean
    background: string
    qualityLevel: number
    sendCredentials(c: { username?: string; password?: string }): void
    approveServer(): void
    sendCtrlAltDel(): void
    sendKey(keysym: number, code: string | null, down?: boolean): void
    clipboardPasteFrom(t: string): void
    disconnect(): void
    focus(): void
  }
}
