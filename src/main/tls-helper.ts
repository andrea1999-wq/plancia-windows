// Gira con Node ufficiale (OpenSSL). Electron usa BoringSSL, che rifiuta i certificati RDP autofirmati di Windows
// perché non dichiarano "digitalSignature". Parla solo con Plancia, su 127.0.0.1 e con un gettone monouso.
import * as net from 'node:net'
import * as tls from 'node:tls'
const { PLANCIA_PORT, PLANCIA_TICKET, PLANCIA_HOST = '', PLANCIA_LEGACY } = process.env
const link = (kind: string) => new Promise<net.Socket>((ok, no) => { const s = net.connect({ host: '127.0.0.1', port: Number(PLANCIA_PORT), noDelay: true }, () => { s.write(kind + PLANCIA_TICKET); ok(s) }); s.once('error', no) })
void (async () => {
  const [raw, plain] = [await link('R'), await link('P')], bye = () => process.exit(0)
  const head = (o: object) => { const b = Buffer.from(JSON.stringify(o)), n = Buffer.alloc(4); n.writeUInt32BE(b.length); return Buffer.concat([n, b]) }
  plain.on('close', bye); plain.on('error', bye)
  const t = tls.connect({ socket: raw, rejectUnauthorized: false, minVersion: PLANCIA_LEGACY ? 'TLSv1' : 'TLSv1.2', ciphers: `DEFAULT@SECLEVEL=${PLANCIA_LEGACY ? 0 : 1}`, servername: !PLANCIA_HOST || net.isIP(PLANCIA_HOST) ? undefined : PLANCIA_HOST })
  t.once('error', e => plain.end(head({ error: e.message })))
  t.once('secureConnect', () => {
    const chain: string[] = []
    for (let c: any = t.getPeerCertificate(true); c?.raw && chain.length < 8; c = c.issuerCertificate) { const b = c.raw.toString('base64'); if (chain.includes(b)) break; chain.push(b) }
    plain.write(head({ chain })); t.on('close', () => plain.end()); t.pipe(plain); plain.pipe(t)
  })
})().catch(() => process.exit(1))
