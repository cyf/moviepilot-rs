import { Button, MessageBar, MessageBarBody, Select, Spinner } from '@fluentui/react-components'
import { useEffect, useState } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { BrowseRequest, Media } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { emptyCatalogFilters } from './catalog-filters'
import { MediaGrid } from './MediaGrid'

const sources = {
  all: 'browse_trending',
  movie: 'dashboardPopularMovies',
  tv: 'dashboardPopularTv',
} as const satisfies Record<'all' | 'movie' | 'tv', TranslationKey>
type Source = keyof typeof sources
type Result = { items: Media[] } | { error: unknown }

export function Recommendations({
  revision,
  select,
  t,
}: {
  revision: number
  select: (media: Media) => void
  t: (key: TranslationKey) => string
}) {
  const [source, setSource] = useState<Source>('all')
  const [attempt, setAttempt] = useState(0)
  const [result, setResult] = useState<{ key: string; result: Result }>()
  const requestKey = `${revision}:${source}:${attempt}`

  useEffect(() => {
    if (!desktop) return
    let active = true
    const request: BrowseRequest = {
      kind: source,
      source: source === 'all' ? 'trending' : 'filtered',
      query: '',
      page: 1,
      genre_ids: [],
      year: null,
      sort: 'popularity',
      reference_id: null,
      provider: 'tmdb',
      filters: source === 'tv' ? { ...emptyCatalogFilters(), original_language: 'zh|en|ja|ko' } : null,
    }
    void api({ type: 'browse', args: { request } })
      .then(({ items }) => {
        if (active)
          setResult({
            key: requestKey,
            result: { items: items.filter((item) => item.poster || item.backdrop).slice(0, 5) },
          })
      })
      .catch((error: unknown) => {
        if (active) setResult({ key: requestKey, result: { error } })
      })
    return () => {
      active = false
    }
  }, [requestKey, source])

  if (!desktop) return null
  const current = result?.key === requestKey ? result.result : undefined
  const heading = t('browse_recommendations')
  return (
    <section className="panel recommendations fluent-recommendations" aria-label={heading}>
      <div className="section-heading">
        <h2>{heading}</h2>
        <Select
          value={source}
          aria-label={heading}
          onChange={(_, data) => {
            if (Object.hasOwn(sources, data.value)) {
              setSource(data.value as Source)
              setAttempt((value) => value + 1)
            }
          }}
        >
          {Object.entries(sources).map(([value, label]) => (
            <option key={value} value={value}>
              {t(label)}
            </option>
          ))}
        </Select>
      </div>
      <div className="recommendation-status">
        {!current ? (
          <Spinner size="small" label={t('loading')} labelPosition="after" />
        ) : 'error' in current ? (
          <>
            <MessageBar intent="error" role="alert">
              <MessageBarBody>{errorMessage(current.error)}</MessageBarBody>
            </MessageBar>
            <Button appearance="subtle" onClick={() => setAttempt((value) => value + 1)}>
              {t('browseRetry')}
            </Button>
          </>
        ) : current.items.length ? (
          <MediaGrid items={current.items} movies={t('movies')} television={t('tv')} select={select} />
        ) : (
          <p role="status">{t('noResults')}</p>
        )}
      </div>
    </section>
  )
}
