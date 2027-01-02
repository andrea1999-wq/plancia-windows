const P: Record<string, string> = {
  plug: 'M7 4v5M17 4v5M5 9h14v3a7 7 0 01-14 0zM12 19v3',
  terminal: 'M4 17l6-5-6-5M12 19h8',
  sliders: 'M4 7h10M18 7h2M4 17h2M10 17h10M14 4v6M6 14v6',
  monitor: 'M3 4h18v12H3zM8 20h8M12 16v4',
  folder: 'M3 6a1 1 0 011-1h5l2 3h9a1 1 0 011 1v9a1 1 0 01-1 1H4a1 1 0 01-1-1z',
  folderPlus: 'M3 6a1 1 0 011-1h5l2 3h9a1 1 0 011 1v9a1 1 0 01-1 1H4a1 1 0 01-1-1zM12 11v5M9.500 13.500h5',
  file: 'M6 3h8l4 4v14H6zM14 3v4h4',
  plus: 'M12 5v14M5 12h14',
  info: 'M12 3a9 9 0 100 18 9 9 0 000-18zM12 11v5M12 7.500v.5',
  gauge: 'M4 17a8.500 8.500 0 1116 0M12 15.500l4-5M4 17h2M18 17h2M12 7V5.500',
  x: 'M6 6l12 12M18 6L6 18',
  search: 'M11 4a7 7 0 100 14 7 7 0 000-14zM20 20l-4-4',
  lock: 'M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 017 0v3',
  gear: 'M10.2 5.5L10.4 2.9L13.6 2.9L13.8 5.5L15.3 6.2L17.3 4.5L19.5 6.7L17.8 8.7L18.5 10.2L21.1 10.4L21.1 13.6L18.5 13.8L17.8 15.3L19.5 17.3L17.3 19.5L15.3 17.8L13.8 18.5L13.6 21.1L10.4 21.1L10.2 18.5L8.7 17.8L6.7 19.5L4.5 17.3L6.2 15.3L5.5 13.8L2.9 13.6L2.9 10.4L5.5 10.2L6.2 8.7L4.5 6.7L6.7 4.5L8.7 6.2zM12 9a3 3 0 100 6 3 3 0 000-6z',
  split: 'M4 5h16v14H4zM12 5v14',
  spark: 'M12 3l1.9 5.6L19.5 10.5l-5.6 1.9L12 18l-1.9-5.6L4.500 10.500l5.600-1.900zM19 16v4M17 18h4',
  chevron: 'M9 6l6 6-6 6',
  back: 'M15 6l-6 6 6 6',
  cloud: 'M7 18a4 4 0 01-.5-8 6 6 0 0111.300 1.500A3.300 3.300 0 0117.500 18z',
  cloudOff: 'M7 18a4 4 0 01-.5-8 6 6 0 0111.300 1.500A3.300 3.300 0 0117.500 18zM4 4l16 16',
  list: 'M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01',
  up: 'M12 19V6M6 11l6-6 6 6',
  down: 'M12 5v13M6 13l6 6 6-6',
  refresh: 'M20 11a8 8 0 10-2 6M20 5v6h-6',
  edit: 'M4 20h4L19 9l-4-4L4 16z',
  copy: 'M9 9h11v11H9zM5 15H4V4h11v1',
  right: 'M5 12h14M13 6l6 6-6 6',
  cut: 'M6 4l9 12M18 4L9 16M7 15.500a2.500 2.500 0 100 5 2.500 2.500 0 000-5zM17 15.500a2.500 2.500 0 100 5 2.500 2.500 0 000-5z',
  paste: 'M9 5H6v15h12V5h-3M9 3.500h6v3H9zM9 11h6M9 15h6',
  trash: 'M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13',
  import: 'M12 4v11M7 11l5 5 5-5M5 20h14',
  tunnel: 'M4 8h11M11 4l4 4-4 4M20 16H9M13 12l-4 4 4 4',
  code: 'M9 7l-5 5 5 5M15 7l5 5-5 5',
  send: 'M4 6h9M4 12h9M4 18h9M16 8l4 4-4 4',
  play: 'M7 5l12 7-12 7z',
  globe: 'M12 3a9 9 0 100 18 9 9 0 000-18zM3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18',
  eye: 'M2 12s4-7 10-7 10 7 10 7-4 7-10 7-10-7-10-7zM12 9a3 3 0 100 6 3 3 0 000-6z',
  eyeOff: 'M2 12s4-7 10-7 10 7 10 7-4 7-10 7-10-7-10-7zM12 9a3 3 0 100 6 3 3 0 000-6zM4 4l16 16',
  power: 'M12 4v8M7.500 7a7 7 0 109 0',
  camera: 'M4 8h3.500l1.500-3h6l1.500 3H20v11H4zM12 10a3.300 3.300 0 100 6.600 3.300 3.300 0 000-6.600z',
  finger:
    'M7 18c-1.500-2-2-4-2-6a7 7 0 0114 0c0 2-.2 3.500-.6 5M9 20c-1-2.500-1.300-5-1.300-8a4.300 4.300 0 018.600 0c0 3-.3 5-.9 7M12 12c0 3.500.2 6 1 8.500',
  box: 'M4 8l8-4 8 4v8l-8 4-8-4zM4 8l8 4 8-4M12 12v8',
  check: 'M5 12.500l4.500 4.500L19 7.500',
  sidebar: 'M4 5h16v14H4zM9 5v14',
  warn: 'M12 4l9 16H3zM12 10v4M12 17h.01',
  key: 'M8 11a4 4 0 100 8 4 4 0 000-8zM11 12l9-9M16 7l3 3',
  expand: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5',
  min: 'M5 12h14',
  max: 'M5 5h14v14H5z',
  download: 'M12 4v11M7 10l5 5 5-5M5 20h14',
  shrink: 'M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5',
  shield: 'M12 3l7 3v6c0 4.500-3 7.500-7 9-4-1.500-7-4.500-7-9V6z',
}
export const Icon = ({ n, s = 16 }: { n: string; s?: number }) => (
  <svg
    class="ico"
    width={s}
    height={s}
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.8"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <path d={P[n]} />
  </svg>
)
export const Logo = ({ s = 22 }: { s?: number }) => (
  <svg width={s} height={s} viewBox="0 0 64 64" aria-hidden="true">
    <rect width="64" height="64" rx="16" fill="var(--accent)" />
    <path
      d="M17 21l12 11-12 11"
      fill="none"
      stroke="#08131f"
      stroke-width="6.500"
      stroke-linecap="round"
      stroke-linejoin="round"
    />
    <path d="M35 43h13" stroke="#08131f" stroke-width="6.500" stroke-linecap="round" />
  </svg>
)
