import { Button, Checkbox, Field, Input, Select, Spinner } from '@fluentui/react-components'
import { MoviesAndTvRegular, SearchRegular } from '@fluentui/react-icons'
import type { Media } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './resource-results.css'

const modes = {
  text: 'resourceQueryText',
  'movie-keywords': 'resourceQueryMovieKeywords',
  'tv-keywords': 'resourceQueryTvKeywords',
  movie: 'resourceQueryMovie',
  tv: 'resourceQueryTv',
} as const satisfies Record<string, TranslationKey>

export type QueryMode = keyof typeof modes
export type SearchQueryView = {
  media: Media | null
  season: number | null
  mode: QueryMode
  query: string
  busy: boolean
  hasSource: boolean
  allSources: boolean
  sites: { id: string; name: string }[]
  selectedSites: string[]
  prowlarr: boolean
  includeProwlarr: boolean
  onePage: boolean
  more: boolean
}

export type ResourceQueryActions = {
  clearMedia: () => void
  mode: (mode: QueryMode) => void
  query: (query: string) => void
  search: () => void
  allSources: (enabled: boolean) => void
  selectedSites: (ids: string[]) => void
  prowlarr: (enabled: boolean) => void
  onePage: (enabled: boolean) => void
  more: () => void
}

export function ResourceQuery({
  view,
  actions,
  t,
}: {
  view: SearchQueryView
  actions: ResourceQueryActions
  t: (key: TranslationKey) => string
}) {
  const imdb = view.mode === 'movie' || view.mode === 'tv'
  const queryLabel = t(imdb ? 'resourceImdbPlaceholder' : 'searchResources')
  return (
    <section className="panel fluent-resource-query" aria-label={t('search')}>
      {view.media && (
        <div className="resource-selected">
          <MoviesAndTvRegular aria-hidden="true" />
          <span>
            {t('selectedMedia')}{' '}
            <strong>
              {view.media.title}
              {view.media.year ? ` (${view.media.year})` : ''}
              {view.season !== null ? ` · S${String(view.season).padStart(2, '0')}` : ''}
            </strong>
          </span>
          <Button appearance="subtle" size="small" onClick={actions.clearMedia}>
            {t('clear')}
          </Button>
        </div>
      )}
      <Field label={t('resourceQueryType')} hint={imdb ? t('resourceImdbHint') : undefined}>
        <Select
          value={view.mode}
          disabled={view.busy}
          onChange={(_, data) => {
            if (Object.hasOwn(modes, data.value)) actions.mode(data.value as QueryMode)
          }}
        >
          {Object.entries(modes).map(([value, label]) => (
            <option key={value} value={value}>
              {t(label)}
            </option>
          ))}
        </Select>
      </Field>
      <form
        className="resource-search"
        onSubmit={(event) => {
          event.preventDefault()
          if (!view.busy && view.hasSource) actions.search()
        }}
      >
        <Input
          className="resource-query-input"
          value={view.query}
          onChange={(_, data) => actions.query(data.value)}
          aria-label={t('searchResources')}
          placeholder={queryLabel}
          maxLength={imdb ? 14 : 500}
          pattern={imdb ? 'tt[0-9]{7,12}' : undefined}
          required
          contentBefore={<SearchRegular />}
        />
        <Button
          type="submit"
          appearance="primary"
          disabled={view.busy || !view.hasSource}
          icon={view.busy ? <Spinner size="tiny" /> : <SearchRegular />}
        >
          {t('searchAction')}
        </Button>
      </form>
      {(view.sites.length > 0 || view.prowlarr || !view.allSources) && (
        <details className="resource-search-report">
          <summary>{t('resourceSources')}</summary>
          <div className="resource-source-options">
            <Checkbox
              checked={view.allSources}
              disabled={view.busy}
              label={t('resourceAllSources')}
              onChange={(_, data) => actions.allSources(data.checked === true)}
            />
            {!view.allSources &&
              view.sites.map(({ id, name }) => (
                <Checkbox
                  key={id}
                  checked={view.selectedSites.includes(id)}
                  disabled={view.busy}
                  label={name}
                  onChange={(_, data) =>
                    actions.selectedSites(
                      data.checked
                        ? [...view.selectedSites, id]
                        : view.selectedSites.filter((selected) => selected !== id),
                    )
                  }
                />
              ))}
            {!view.allSources && view.prowlarr && (
              <Checkbox
                checked={view.includeProwlarr}
                disabled={view.busy}
                label="Prowlarr"
                onChange={(_, data) => actions.prowlarr(data.checked === true)}
              />
            )}
            <Checkbox
              checked={view.onePage}
              disabled={view.busy}
              label={t('resourceOnePage')}
              onChange={(_, data) => actions.onePage(data.checked === true)}
            />
          </div>
        </details>
      )}
      {view.more && (
        <Button className="resource-load-more" disabled={view.busy} onClick={actions.more}>
          {t('resourceLoadMore')}
        </Button>
      )}
    </section>
  )
}
