import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  Button,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  Select,
  Spinner,
} from '@fluentui/react-components'
import { ArrowLeftRegular } from '@fluentui/react-icons'
import type {
  CollectionDetails,
  DoubanCommentPage,
  Media,
  MediaPage,
  PersonDetails,
  WorkflowSubscriptionResult,
} from '@/shared/api/generated'
import type { TranslateEpisodes } from './EpisodeOrder'
import { MediaGrid } from './MediaGrid'
import './catalog-details.css'

export function DetailFailure({ error, retry, t }: { error: string; retry: () => void; t: TranslateEpisodes }) {
  return (
    <MessageBar intent="error" role="alert">
      <MessageBarBody>{error}</MessageBarBody>
      <MessageBarActions>
        <Button size="small" onClick={retry}>
          {t('browseRetry')}
        </Button>
      </MessageBarActions>
    </MessageBar>
  )
}

export function DetailPages({
  page,
  pages,
  loading,
  change,
  t,
}: {
  page: number
  pages: number
  loading?: boolean
  change: (page: number) => void
  t: TranslateEpisodes
}) {
  if (pages < 2) return null
  return (
    <div className="catalog-detail-pagination">
      <Button size="small" disabled={loading || page <= 1} onClick={() => change(page - 1)}>
        {t('previousPage')}
      </Button>
      <span>{t('browsePage', { page, pages })}</span>
      <Button size="small" disabled={loading || page >= pages} onClick={() => change(page + 1)}>
        {t('nextPage')}
      </Button>
    </div>
  )
}

export function CollectionDetail({
  details,
  movies,
  page,
  pages,
  loading,
  error,
  backLabel,
  back,
  retry,
  select,
  changePage,
  subscribe,
  subscribing,
  subscriptionError,
  subscriptionResult,
  t,
}: {
  details: CollectionDetails | null
  movies: Media[]
  page: number
  pages: number
  loading: boolean
  error: string
  backLabel: string
  back: () => void
  retry: () => void
  select: (media: Media) => void
  changePage: (page: number) => void
  subscribe: () => void
  subscribing: boolean
  subscriptionError: string
  subscriptionResult: WorkflowSubscriptionResult | null
  t: TranslateEpisodes
}) {
  return (
    <section className="catalog-detail" aria-label={t('collectionDetails')}>
      <Button appearance="subtle" icon={<ArrowLeftRegular />} onClick={back}>
        {backLabel}
      </Button>
      {loading && <Spinner size="tiny" label={t('loading')} />}
      {error && <DetailFailure error={error} retry={retry} t={t} />}
      {details && (
        <>
          <div className="catalog-detail-summary">
            {details.collection.poster && <img src={details.collection.poster} alt="" />}
            <div>
              <h2>{details.collection.name}</h2>
              <small>{t('collectionMovieCount', { count: details.movies.length })}</small>
              <p>{details.collection.overview || t('noOverview')}</p>
              {details.movies.length > 0 && !subscriptionResult && (
                <Button disabled={subscribing} onClick={subscribe}>
                  {t('collectionSubscribePaused')}
                </Button>
              )}
              {subscriptionError && (
                <MessageBar intent="error" role="alert">
                  <MessageBarBody>{subscriptionError}</MessageBarBody>
                </MessageBar>
              )}
              {subscriptionResult && (
                <p role="status">
                  {t('collectionSubscriptionResult', {
                    created: subscriptionResult.created,
                    skipped: subscriptionResult.existing + subscriptionResult.completed,
                  })}
                </p>
              )}
            </div>
          </div>
          {movies.length ? (
            <MediaGrid items={movies} movies={t('movies')} television={t('tv')} select={select} />
          ) : (
            <p>{t('collectionEmpty')}</p>
          )}
          <DetailPages page={page} pages={pages} change={changePage} t={t} />
        </>
      )}
    </section>
  )
}

export function PersonDetail({
  person,
  credits,
  kind,
  loading,
  loadingCredits,
  error,
  creditsError,
  backLabel,
  back,
  retry,
  retryCredits,
  changeKind,
  changePage,
  select,
  t,
}: {
  person: PersonDetails | null
  credits: MediaPage | null
  kind: string
  loading: boolean
  loadingCredits: boolean
  error: string
  creditsError: string
  backLabel: string
  back: () => void
  retry: () => void
  retryCredits: () => void
  changeKind: (kind: string) => void
  changePage: (page: number) => void
  select: (media: Media) => void
  t: TranslateEpisodes
}) {
  return (
    <div className="catalog-detail">
      <Button appearance="subtle" icon={<ArrowLeftRegular />} onClick={back}>
        {backLabel}
      </Button>
      {loading && <Spinner size="tiny" label={t('loading')} />}
      {error && <DetailFailure error={error} retry={retry} t={t} />}
      {person && (
        <div className="catalog-detail-summary">
          {person.profile && <img src={person.profile} alt="" />}
          <div>
            <h2>{person.name}</h2>
            <dl>
              {(['birthday', 'deathday', 'birthplace', 'department'] as const).map((key) =>
                person[key] ? (
                  <div key={key}>
                    <dt>{t(key)}</dt>
                    <dd>{person[key]}</dd>
                  </div>
                ) : null,
              )}
            </dl>
            <h3>{t('biography')}</h3>
            <p>{person.biography || t('noBiography')}</p>
          </div>
        </div>
      )}
      <div className="catalog-detail-heading">
        <h3>{t('filmography')}</h3>
        <Select value={kind} aria-label={t('filmography')} onChange={(_, { value }) => changeKind(value)}>
          <option value="movie">{t('movies')}</option>
          <option value="tv">{t('tv')}</option>
        </Select>
      </div>
      {loadingCredits && <Spinner size="tiny" label={t('loading')} />}
      {creditsError && <DetailFailure error={creditsError} retry={retryCredits} t={t} />}
      {!!credits?.items.length && (
        <MediaGrid items={credits.items} movies={t('movies')} television={t('tv')} select={select} />
      )}
      {!loadingCredits && !creditsError && !credits?.items.length && <p>{t('noResults')}</p>}
      {credits && (
        <DetailPages
          page={credits.page}
          pages={credits.total_pages}
          loading={loadingCredits}
          change={changePage}
          t={t}
        />
      )}
    </div>
  )
}

export function Discussion({
  open,
  reviews,
  page,
  results,
  loading,
  error,
  toggle,
  changeReviews,
  load,
  t,
}: {
  open: boolean
  reviews: boolean
  page: number
  results: DoubanCommentPage | null
  loading: boolean
  error: string
  toggle: (open: boolean) => void
  changeReviews: (reviews: boolean) => void
  load: (page: number) => void
  t: TranslateEpisodes
}) {
  return (
    <Accordion
      role="region"
      aria-label={t('doubanComments')}
      collapsible
      openItems={open ? ['comments'] : []}
      onToggle={(_, { openItems }) => toggle(openItems.includes('comments'))}
    >
      <AccordionItem value="comments">
        <AccordionHeader as="h3">{t('doubanComments')}</AccordionHeader>
        <AccordionPanel aria-hidden={!open} inert={!open}>
          <div className="catalog-discussion">
            <div className="catalog-discussion-actions">
              <Button
                appearance={reviews ? 'subtle' : 'secondary'}
                aria-pressed={!reviews}
                onClick={() => changeReviews(false)}
              >
                {t('doubanShortComments')}
              </Button>
              <Button
                appearance={reviews ? 'secondary' : 'subtle'}
                aria-pressed={reviews}
                onClick={() => changeReviews(true)}
              >
                {t('doubanReviews')}
              </Button>
            </div>
            {loading && <Spinner size="tiny" label={t('loading')} />}
            {error && <DetailFailure error={error} retry={() => load(page)} t={t} />}
            {!!results?.items.length && (
              <ul className="catalog-discussion-list">
                {results.items.map((item, index) => (
                  <li key={index}>
                    {item.title && <strong>{item.title}</strong>}
                    {item.author && <small>{item.author}</small>}
                    <p>{item.text}</p>
                  </li>
                ))}
              </ul>
            )}
            {results?.items.length === 0 && <p role="status">{t('noResults')}</p>}
            {!loading && (page > 1 || results?.has_more) && (
              <div className="catalog-discussion-actions">
                <Button size="small" disabled={page === 1} onClick={() => load(page - 1)}>
                  {t('previousPage')}
                </Button>
                <Button size="small" disabled={!results?.has_more} onClick={() => load(page + 1)}>
                  {t('nextPage')}
                </Button>
              </div>
            )}
          </div>
        </AccordionPanel>
      </AccordionItem>
    </Accordion>
  )
}
