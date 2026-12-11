export const settingsPages = [
  'settingsAppearance',
  'settingsConnections',
  'settingsDownloaders',
  'settingsOrganization',
  'settingsAutomation',
  'settingsSystem',
] as const

type SettingsPage = (typeof settingsPages)[number]

export type Page =
  | 'overview'
  | 'discover'
  | 'music'
  | 'search'
  | 'sites'
  | 'library'
  | 'storage'
  | 'intake'
  | 'subscriptions'
  | 'downloads'
  | 'workflows'
  | 'assistant'
  | 'plugins'
  | 'notifications'
  | SettingsPage

export function isSettingsPage(page: Page): page is SettingsPage {
  return settingsPages.some((setting) => setting === page)
}

export type Section = 'media' | 'automation' | 'organize' | 'manage'

export const sections: ReadonlyArray<{ id: Section; pages: readonly [Page, ...Page[]] }> = [
  { id: 'media', pages: ['overview', 'discover', 'music', 'search'] },
  { id: 'automation', pages: ['subscriptions', 'downloads', 'workflows', 'assistant'] },
  { id: 'organize', pages: ['library', 'intake', 'storage'] },
  { id: 'manage', pages: [...settingsPages, 'sites', 'plugins', 'notifications'] },
]

export const sectionOfPage = {} as Record<Page, Section>
for (const section of sections) for (const page of section.pages) sectionOfPage[page] = section.id

/** A section tab leads with its first page. */
export const landingPage = {} as Record<Section, Page>
for (const section of sections) landingPage[section.id] = section.pages[0]

export const allPages: readonly Page[] = sections.flatMap((section) => [...section.pages])

export function pagesOf(section: Section): readonly Page[] {
  return sections.find((item) => item.id === section)?.pages ?? []
}

/**
 * The section a page belongs to. Unknown or future ids fall back to the current
 * section so a stale stored page value cannot hide the whole sidebar.
 */
export function sectionFor(page: Page | string, fallback: Section = 'media'): Section {
  return sectionOfPage[page as Page] ?? fallback
}
