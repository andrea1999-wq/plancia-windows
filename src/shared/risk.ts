import type { Risk } from './types'

/** A cautious classification: it helps whoever approves, it doesn't replace reading the command. */
export const DANGER: RegExp[] = [
  /\brm\b(?!dir)/,
  /\b(mkfs|wipefs|fdisk|sfdisk|sgdisk|parted|shred|blkdiscard)\b/,
  /\bdd\b.*\bof=/,
  />\s*\/dev\/(sd|nvme|vd|mapper)/,
  /\b(reboot|shutdown|poweroff|halt)\b|\binit\s+[06]\b/,
  /\b(lvremove|vgremove|pvremove|lvreduce|lvresize|zfs\s+(destroy|rollback)|zpool\s+(destroy|labelclear))\b/,
  /\b(qm|pct)\s+(destroy|rollback|stop|shutdown|reset|restore|migrate|resize|delsnapshot)\b/,
  /\bdocker\s+(system|volume|image|container|network|builder)\s+(prune|rm)\b/,
  /\bdocker\s+(rm|rmi|kill)\b/,
  /\bcompose\b.*\bdown\b/,
  /\b(apt|apt-get|dnf|yum|pacman|zypper|apk)\b.*\b(upgrade|dist-upgrade|full-upgrade|remove|purge|autoremove|update\s+-y|-Syu|del)\b/,
  /\bpveupgrade\b/,
  /\b(iptables|ip6tables|nft|ufw|firewall-cmd|pfctl)\b(?!.*(\s-(L|S|nvL|vnL)\b|\blist\b|\bstatus\b))/,
  /\b(ifdown|ifup|ifreload|netplan\s+apply|nmcli\s+.*(down|mod|delete))\b/,
  /\bip\s+(link|addr|address|route)\s+(set|add|del|delete|flush|replace)\b/,
  /\bsystemctl\s+(stop|disable|mask|isolate|restart)\b.*\b(ssh|sshd|network\w*|pve\w*|docker|firewalld)\b/,
  /\b(drop|truncate)\s+(table|database|schema)\b/i,
  /\bdelete\s+from\b/i,
  /\b(chmod|chown)\b.*\s-\w*R/,
  /\b(userdel|passwd|usermod|groupdel|crontab\s+-r)\b/,
  /\bfind\b.*(-delete|-exec\s+rm)/,
  /\brsync\b.*--delete/,
  /\bgit\s+(reset\s+--hard|clean\s+-\w*f|push\s+.*(--force|-f\b))/,
  /\b(curl|wget)\b.*\|\s*(sudo\s+)?(ba|z|da)?sh\b/,
  /\bkill(all)?\b|\bpkill\b/,
  /:\(\)\s*\{/,
  /\b(Remove-Item|Format-Volume|Clear-Disk|Stop-Computer|Restart-Computer|Remove-\w+|Uninstall-\w+)\b/i,
  /\b(del|rd|rmdir)\s+\/[sq]/i,
  /\b(eval|base64\s+(-d|--decode))\b/,
  // Windows: cmd and PowerShell's aliases, at the start of a command or after "cmd /c" and the like.
  /(^|[|;&\n({]|\s[/-][ck]\w*\s)\s*[@("']*(del|erase|rd|ri|clc|clear-content)(?=[\s\/."]|$)/i,
  /\brmdir\s+(\/[sq]|"?[a-z]:|\S*\\)/i,
  /::\s*delete\w*\b|\.delete\(/i,
  /\bformat(\.com)?\s+\w:|\bdiskpart\b|\bcipher\s+\/w|\brobocopy\b.*\/(mir|purge|move?)\b|\b(vssadmin|wbadmin|bcdedit|reg|wmic|sc|schtasks|net\s+user)\b.*[\s/]delete\b/i,
]
export const READ =
  /^(ls|ll|cat|head|tail|grep|egrep|zgrep|rg|df|du|free|uptime|uname|whoami|id|pwd|ps|stat|file|wc|sort|cut|tr|column|nl|echo|printf|which|type|dmesg|journalctl|lsblk|blkid|lscpu|lspci|lsusb|lsof|ss|netstat|ping|traceroute|dig|nslookup|host|last|w|who|find|jq|pveversion|sensors|date|pvesm (status|list)|smartctl|pct (list|config|status|listsnapshot)|qm (list|config|status|listsnapshot)|docker (ps|logs|images|inspect|stats|info|version)|docker compose (ps|logs|config)|systemctl (status|list-units|list-timers|is-active|is-enabled|cat|show)|zpool (status|list)|zfs list|git (status|log|diff|show)|apt list|apt-cache|dpkg -l|crontab -l|Get-\w+)(?=\s|$)|^(ip (-\w+ )*(a|addr|address|r|route|link|neigh)( show.*)?|env|hostname|hostnamectl( status)?|uniq( -\w+)*)$/
/** Options that turn a "read" program into one that writes. */
export const WRITES =
  /\s(-exec\w*|-ok\w*|-delete|-fprint\w*|-fls|--output\S*|--vacuum\S*|--rotate|--flush|--clear|--set\S*)(?=\s|$)|^sort\b.*\s-\w*o|^dmesg\b.*\s-\w*[cCDEn]|^date\b.*\s-\w*s|^date\s+\d|^smartctl\b.*\s-\w*[sotX]|^blkid\b.*\s-\w*g|^ss\b.*\s-\w*K|\s--(pre|compress-program|ext-diff|textconv)\b|^(dig|host|nslookup|ping|traceroute)\b.*\$|^Get-.*[({]|![^\s=("']/

/** Commands that usually show passwords or keys: even if they only read, the output goes to whoever provides the AI. */
const EXPOSES =
  /\bid_(rsa|dsa|ecdsa|ed25519)\b(?!\.pub)|\/etc\/(g?shadow|sudoers|krb5\.keytab|wireguard|openvpn|pve\/priv)|\.(pem|key|p12|pfx|jks|kdbx|ovpn)\b|\.env\b|\.(aws|kube|docker|gnupg)\/|\.(netrc|pgpass|git-credentials|\w*_history)\b|\bmy\.cnf\b|wp-config|\/proc\/\S*environ|(^|[|;&\n]\s*)(sudo\s+)?(env|printenv|export|set|history)\s*($|[|;&\n])|\bprintenv\s|\bdocker\s+inspect\b|\bcompose\b.*\bconfig\b|passw|secret|credential|token|kennwort/i
export const exposes = (command: string) => EXPOSES.test(command)

export function classify(command: string): Risk {
  const c = command.trim()
  // cmd ignores ^, PowerShell ignores ` and shells join quotes: d^el and r""m count as del and rm.
  const bare = c.replace(/[\^`"'\\]/g, '')
  if (DANGER.some(r => r.test(c) || r.test(bare))) return 'pericoloso'
  if (/\$\(|`|<\(/.test(c)) return 'modifica'
  const noNull = c.replace(/\d?>\s*\/dev\/null|\d>&\d|&>\s*\/dev\/null/g, '')
  if (/>/.test(noNull)) return 'modifica'
  const parts = noNull
    .split(/\|\||&&|[;|\n&]/)
    .map(s => s.trim().replace(/^sudo\s+(-n\s+)?/, ''))
    .filter(Boolean)
  return parts.length && parts.every(p => READ.test(p) && !WRITES.test(p)) ? 'lettura' : 'modifica'
}

/** Characters that could hide from whoever approves what really runs. */
export function hiddenChars(s: string): boolean {
  return /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/.test(s)
}

/**
 * Letters and signs of other alphabets that look like the normal ones (the Cyrillic "е", the long dash, curly quotes):
 * whoever approves must see them.
 */
export const lookalikes = (s: string) =>
  [
    ...new Set(
      s.match(
        /[\u0370-\u058f\u13a0-\u13ff\u1c80-\u1c8f\u1f00-\u1fff\u00a0\u2000-\u200a\u2010-\u201f\u2024\u2032-\u2036\u2039\u203a\u2044\u205f\u2100-\u214f\u2212\u2215\u2217\u2223\u2236\u223c\u2c60-\u2c7f\ua640-\ua69f\ua720-\ua7ff\u3000\uff00-\uffef]|[\u{1d400}-\u{1d7ff}]/gu,
      ) ?? [],
    ),
  ].slice(0, 8)

/** The Rust version uses these same rules too (scripts/rust-ui.mjs). */
export const SECRETS: [RegExp, string][] = [
  [/-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|$)/g, '[chiave privata nascosta]'],
  // The BEGIN line may have already scrolled out of the terminal: what remains before END is hidden.
  [/(?:\b[A-Za-z0-9+/=]{16,}\s+)*-----END [A-Z ]*PRIVATE KEY-----/g, '[chiave privata nascosta]'],
  [
    /\b([\w.-]*(?:password|passwd|passwort|kennwort|secret|token|api[_-]?key|access[_-]?key)[\w.-]*["']?\s*[=:]\s*)("[^"\n]*"|'[^'\n]*'|[^\s,;]+)/gi,
    '$1[nascosto]',
  ],
  [/\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{12,}/g, '$1 [nascosto]'],
  [/(\w+:\/\/[^\s:/@]+:)[^\s@/]+@/g, '$1[nascosto]@'],
  [
    /\b(sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|eyJ[\w-]{10,}\.[\w-]{10,}\.[\w-]+)/g,
    '[nascosto]',
  ],
]
/** Removes the most recognisable secrets before giving the text to the AI. It can't find them all. */
export const redact = (s: string) => SECRETS.reduce((t, [r, to]) => t.replace(r, to), s)
