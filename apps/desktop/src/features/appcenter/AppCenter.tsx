import { Badge, Button, MessageBar, MessageBarBody, SearchBox, Spinner } from '@fluentui/react-components'
import { PuzzlePieceRegular } from '@fluentui/react-icons'
import { useEffect, useState } from 'react'
import { pageIcons } from '@/app/icons'
import { type Page, sections } from '@/app/navigation'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { PluginInfo, PluginMenuEntry, PluginSidebarEntry } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'

type Translate = (key: TranslationKey) => string
type Entry = {
  id: string
  title: string
  description: string
  page: Page
  status?: TranslationKey
  keywords?: string
}
type Group = { label: string; entries: Entry[] }

const subtitles: Partial<Record<Page, TranslationKey>> = {
  music: 'musicSubtitle',
  search: 'searchSubtitle',
  sites: 'sitesSubtitle',
  intake: 'intakeHint',
  assistant: 'assistantSubtitle',
  notifications: 'notificationsSubtitle',
}

function pluginStatus(plugin: PluginInfo, menu?: PluginMenuEntry): TranslationKey | undefined {
  if (!plugin.enabled) return 'disabled'
  if (plugin.error_code) return 'appCenterUnavailable'
  const permission = menu?.permission?.trim()
  if (permission && !plugin.manifest?.permissions?.operations.includes(permission)) return 'appCenterPermissionDenied'
}

function extensionGroups(
  plugins: readonly PluginInfo[],
  sidebar: readonly PluginSidebarEntry[],
  t: Translate,
): Group[] {
  const groups = new Map<string, (Entry & { order: number })[]>()
  function add(group: string, entry: Entry, order: number) {
    const entries = groups.get(group) ?? []
    entries.push({ ...entry, order })
    groups.set(group, entries)
  }

  for (const plugin of plugins) {
    const keywords = plugin.manifest?.capabilities.join(' ')
    const menus = [
      ...(plugin.manifest?.menu ?? []),
      ...sidebar.filter((entry) => entry.plugin_id === plugin.id).map((entry) => entry.menu),
    ]
    if (!menus.length) {
      add(
        'extensions',
        {
          id: `plugin:${plugin.id}`,
          title: plugin.manifest?.name ?? plugin.id,
          description: plugin.error_code
            ? t('appCenterPluginUnavailable')
            : (plugin.manifest?.capabilities.join(' · ') ?? t('appCenterPluginNoCapabilities')),
          page: 'plugins',
          status: pluginStatus(plugin),
          keywords,
        },
        0,
      )
      continue
    }
    const seen = new Set<string>()
    for (const menu of menus) {
      const key = `${menu.id}:${menu.path}`
      if (seen.has(key)) continue
      seen.add(key)
      add(
        menu.section || 'extensions',
        {
          id: `plugin:${plugin.id}:${key}`,
          title: menu.title,
          description: menu.description || menu.path,
          page: 'plugins',
          status: pluginStatus(plugin, menu),
          keywords: `${menu.path} ${keywords ?? ''}`,
        },
        menu.order ?? 0,
      )
    }
  }
  return [...groups].map(([id, entries]) => ({
    label: id === 'extensions' ? t('appCenterExtensions') : id,
    entries: entries.sort((a, b) => a.order - b.order || a.title.localeCompare(b.title)),
  }))
}

export function AppCenter({ t, navigate }: { t: Translate; navigate: (page: Page) => void }) {
  const [query, setQuery] = useState('')
  const [catalog, setCatalog] = useState<{ plugins: PluginInfo[]; sidebar: PluginSidebarEntry[] }>()
  const [error, setError] = useState<unknown>(null)

  useEffect(() => {
    if (!desktop) return
    let active = true
    async function load() {
      try {
        const plugins = await api({ type: 'plugin_catalog' })
        if (!active) return
        const sidebar = await api({ type: 'plugin_sidebar_entries' }).catch(() => [])
        if (active) setCatalog({ plugins, sidebar })
      } catch (reason) {
        if (active) setError(reason)
      }
    }
    void load()
    return () => {
      active = false
    }
  }, [])

  const groups: Group[] = sections.map(({ id, pages }) => ({
    label: t(id),
    entries: pages.map((page) => {
      const subtitle = subtitles[page]
      return { id: page, page, title: t(page), description: subtitle ? t(subtitle) : '' }
    }),
  }))
  if (catalog) groups.push(...extensionGroups(catalog.plugins, catalog.sidebar, t))
  const needle = query.trim().toLocaleLowerCase()
  const matches = groups
    .map((group) => ({
      ...group,
      entries: group.entries.filter(({ title, description, keywords }) =>
        `${title} ${description} ${keywords ?? ''}`.toLocaleLowerCase().includes(needle),
      ),
    }))
    .filter(({ entries }) => entries.length > 0)
  const loading = desktop && !catalog && !error
  return (
    <section className="app-center" aria-label={t('appCenter')}>
      <h2 className="app-center-heading">{t('appCenter')}</h2>
      <SearchBox
        className="app-center-search"
        value={query}
        onChange={(_, data) => setQuery(data.value)}
        placeholder={t('appCenterSearch')}
        aria-label={t('appCenterSearch')}
        dismiss={null}
        autoFocus
      />
      {loading && <Spinner size="tiny" label={t('loading')} labelPosition="after" />}
      {error != null && (
        <MessageBar intent="error">
          <MessageBarBody>{errorMessage(error)}</MessageBarBody>
        </MessageBar>
      )}
      {!matches.length && !loading && (
        <p role="status" className="app-center-empty">
          {t('appCenterEmpty')}
        </p>
      )}
      {matches.map(({ label, entries }) => (
        <div className="app-center-group" key={label}>
          <h3>{label}</h3>
          {entries.map(({ id, title, description, page, status }) => {
            const Icon = id.startsWith('plugin:') ? PuzzlePieceRegular : pageIcons[page]
            return (
              <Button
                key={id}
                className="app-center-entry"
                appearance="subtle"
                icon={<Icon />}
                disabled={!!status}
                onFocus={(event) => {
                  if (event.currentTarget.matches(':focus-visible')) {
                    event.currentTarget.scrollIntoView({ block: 'nearest', inline: 'nearest' })
                  }
                }}
                onClick={() => navigate(page)}
              >
                <span className="app-center-copy">
                  <strong>{title}</strong>
                  {description && <small>{description}</small>}
                </span>
                {status && (
                  <Badge appearance="tint" color={status === 'appCenterUnavailable' ? 'danger' : 'subtle'}>
                    {t(status)}
                  </Badge>
                )}
              </Button>
            )
          })}
        </div>
      ))}
    </section>
  )
}
