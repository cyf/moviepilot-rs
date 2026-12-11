/** Allowlisted CSS properties and safe token values for declarative plugin UI. */

const PROPERTIES = new Set([
  'color',
  'background',
  'background-color',
  'opacity',
  'width',
  'height',
  'max-width',
  'max-height',
  'min-width',
  'min-height',
  'margin',
  'margin-top',
  'margin-right',
  'margin-bottom',
  'margin-left',
  'padding',
  'padding-top',
  'padding-right',
  'padding-bottom',
  'padding-left',
  'gap',
  'row-gap',
  'column-gap',
  'font-size',
  'font-weight',
  'text-align',
  'display',
  'flex',
  'flex-direction',
  'flex-wrap',
  'align-items',
  'justify-content',
  'border',
  'border-radius',
  'border-color',
  'border-width',
  'overflow',
  'overflow-x',
  'overflow-y',
  'grid-column',
  'grid-row',
])

const KEYWORDS = new Set([
  'auto',
  'none',
  'block',
  'flex',
  'grid',
  'inline',
  'inline-block',
  'inline-flex',
  'hidden',
  'visible',
  'scroll',
  'left',
  'center',
  'right',
  'start',
  'end',
  'stretch',
  'space-between',
  'space-around',
  'bold',
  'normal',
  'solid',
  'dashed',
  'dotted',
  'transparent',
  'inherit',
  'initial',
  'row',
  'column',
  'wrap',
  'nowrap',
  'primary',
  'secondary',
  'success',
  'info',
  'warning',
  'error',
  'surface',
])

const LENGTH = /^-?(?:0|[1-9]\d{0,3})(?:\.\d{1,3})?(?:px|em|rem|%|vh|vw)?$/i
const HEX = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i
const VAR = /^var\(\s*--[a-z][a-z0-9-]{0,47}\s*\)$/i
const CLASS_TOKEN = /^[a-z][a-z0-9-]{0,31}$/
const ALLOWED_CLASS =
  /^(?:text|bg|border)-(?:primary|secondary|success|info|warning|error|muted|surface)$|^(?:ma|pa|mt|mr|mb|ml|pt|pr|pb|pl)-[0-9]$|^text-(?:left|center|right)$|^d-(?:none|block|flex|grid)$/

function dangerous(value: string): boolean {
  const lower = value.toLowerCase()
  return (
    lower.includes('url(') ||
    lower.includes('expression') ||
    lower.includes('javascript:') ||
    lower.includes('behavior') ||
    lower.includes('@') ||
    lower.includes('\\') ||
    lower.includes('<') ||
    lower.includes('>')
  )
}

function sanitizeValue(value: string): string | null {
  const trimmed = value.trim()
  if (!trimmed || trimmed.length > 64 || dangerous(trimmed)) return null
  if (KEYWORDS.has(trimmed.toLowerCase())) return trimmed.toLowerCase()
  if (LENGTH.test(trimmed) || HEX.test(trimmed) || VAR.test(trimmed)) return trimmed
  if (/^(?:0|[1-9]\d{0,3})(?:\.\d{1,3})?$/.test(trimmed)) return trimmed
  return null
}

function sanitizeDeclaration(property: string, value: string): [string, string] | null {
  const name = property.trim().toLowerCase()
  if (!PROPERTIES.has(name)) return null
  const safe = sanitizeValue(value)
  return safe ? [name, safe] : null
}

/** Parse a style object or CSS declaration string into sanitized property map. */
export function sanitizePluginStyle(value: unknown): Record<string, string> | undefined {
  const out: Record<string, string> = {}
  if (value !== null && typeof value === 'object' && !Array.isArray(value)) {
    for (const [key, entry] of Object.entries(value as Record<string, unknown>)) {
      if (typeof entry !== 'string' && typeof entry !== 'number') continue
      const pair = sanitizeDeclaration(key, String(entry))
      if (!pair) return undefined
      out[pair[0]] = pair[1]
      if (Object.keys(out).length > 32) return undefined
    }
    return Object.keys(out).length ? out : undefined
  }
  if (typeof value !== 'string' || value.length > 512) return undefined
  for (const part of value.split(';')) {
    const trimmed = part.trim()
    if (!trimmed) continue
    const colon = trimmed.indexOf(':')
    if (colon <= 0) return undefined
    const pair = sanitizeDeclaration(trimmed.slice(0, colon), trimmed.slice(colon + 1))
    if (!pair) return undefined
    out[pair[0]] = pair[1]
    if (Object.keys(out).length > 32) return undefined
  }
  return Object.keys(out).length ? out : undefined
}

/** Allowlisted utility class tokens mapped onto host plugin CSS helpers. */
export function sanitizePluginClass(value: unknown): string[] {
  if (typeof value !== 'string' || value.length > 256) return []
  const tokens = value
    .split(/\s+/)
    .map((token) => token.trim())
    .filter(Boolean)
  if (tokens.length > 16) return []
  const allowed: string[] = []
  for (const token of tokens) {
    if (!CLASS_TOKEN.test(token) || !ALLOWED_CLASS.test(token)) return []
    allowed.push(`plugin-token-${token}`)
  }
  return allowed
}

/** Normalize PascalCase Vuetify names (`VTextField`) to kebab-case (`v-text-field`). */
export function normalizePluginComponent(name: string): string {
  if (!name || !/[A-Z]/.test(name)) return name
  return name
    .replace(/([a-z0-9])([A-Z])/g, '$1-$2')
    .replace(/([A-Z]+)([A-Z][a-z])/g, '$1-$2')
    .toLowerCase()
}
