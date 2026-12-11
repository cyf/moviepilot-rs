import {
  Avatar,
  Button,
  Checkbox,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  Select,
  Spinner,
} from '@fluentui/react-components'
import { DismissRegular, SearchRegular, StarFilled } from '@fluentui/react-icons'
import { type ReactNode, useLayoutEffect, useRef, useState } from 'react'
import type {
  BrowseSource,
  EpisodeGroupDetails,
  EpisodeMetadata,
  Media,
  MediaMetadata,
  MediaPage,
  ServerMediaAvailability,
} from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { DetailPages } from './CatalogDetails'
import { EpisodeOrderPicker, type TranslateEpisodes } from './EpisodeOrder'
import { MediaGrid } from './MediaGrid'
import './media-detail.css'

type Season = {
  order: string | null
  options: { id: number | string; season: number; title: string }[]
  selected: number | null
  ready: boolean
  loading: boolean
  error: string
  overview?: string
  next?: MediaMetadata['next_episode']
  loaded: boolean
  episodes: EpisodeMetadata[]
  count: number
  page: number
  pages: number
  limit: boolean
  canLimit: boolean
  choose: (season: number) => void
  changeOrder: (order: string | null) => void
  resolveOrder: (order: EpisodeGroupDetails | null) => void
  setOrderReady: (ready: boolean) => void
  changePage: (page: number) => void
  changeLimit: (limit: boolean) => void
  retry: () => void
  search: (() => void) | null
}

type RelatedSource = Extract<BrowseSource, 'recommendations' | 'similar'>

function DetailError({
  text,
  title,
  retry,
  label,
}: {
  text: string
  title?: string
  retry?: () => void
  label?: string
}) {
  return (
    <MessageBar intent="error" role="alert">
      <MessageBarBody>
        {title && <strong>{title} </strong>}
        {text}
      </MessageBarBody>
      {retry && (
        <MessageBarActions>
          <Button size="small" onClick={retry}>
            {label}
          </Button>
        </MessageBarActions>
      )}
    </MessageBar>
  )
}

function DetailsPoster({ poster }: { poster: string }) {
  const [failed, fail] = useState(false)
  return failed ? null : (
    <div className="media-detail-poster">
      <img src={poster} alt="" onError={() => fail(true)} />
    </div>
  )
}

function Seasons({
  media,
  revision,
  season,
  loading,
  searching,
  t,
}: {
  media: Media
  revision: number
  season: Season
  loading: boolean
  searching: boolean
  t: TranslateEpisodes
}) {
  return (
    <section className="media-detail-group" aria-label={t('seasonsEpisodes')}>
      <h3>{t('seasonsEpisodes')}</h3>
      <div className="media-detail-fields">
        <EpisodeOrderPicker
          media={media}
          revision={revision}
          selected={season.order}
          choose={season.changeOrder}
          resolved={season.resolveOrder}
          ready={season.setOrderReady}
          t={t}
        />
        {season.options.length > 0 && (
          <Field label={t('seasonChoice')}>
            <Select value={season.selected ?? ''} onChange={(_, { value }) => season.choose(Number(value))}>
              {season.options.map((option) => (
                <option key={option.id} value={option.season}>
                  {t(season.order ? 'episodeOrderSeason' : 'seasonNumber', { season: option.season })}
                  {option.title && ` · ${option.title}`}
                </option>
              ))}
            </Select>
          </Field>
        )}
      </div>
      {season.search && (
        <Button icon={<SearchRegular />} disabled={searching} onClick={season.search}>
          {t('findSeasonReleases')}
        </Button>
      )}
      {season.next && (
        <p className="media-detail-secondary">
          {t('nextEpisode', {
            season: season.next.season,
            episode: season.next.episode,
            date: season.next.air_date || t('emptyValue'),
          })}
        </p>
      )}
      {!season.options.length && !loading && season.ready && <p>{t('noSeasons')}</p>}
      {season.loading && <Spinner size="tiny" label={t('loading')} />}
      {season.error && <DetailError text={season.error} retry={season.retry} label={t('browseRetry')} />}
      {season.loaded && (
        <div className="media-detail-episode-summary">
          <span className="media-detail-secondary">{t('seasonEpisodeCount', { count: season.count })}</span>
          {season.canLimit && (
            <Checkbox
              label={t('episodeLimit')}
              checked={season.limit}
              onChange={(_, { checked }) => season.changeLimit(checked === true)}
            />
          )}
        </div>
      )}
      {season.overview && <p>{season.overview}</p>}
      {!!season.episodes.length && (
        <ol className="media-detail-episodes">
          {season.episodes.map((episode) => (
            <li key={episode.id}>
              {episode.still && <img src={episode.still} alt="" loading="lazy" />}
              <div>
                <h4>
                  {t('episodeNumber', { number: episode.episode })} · {episode.title}
                </h4>
                {episode.air_date && (
                  <time className="media-detail-secondary" dateTime={episode.air_date}>
                    {episode.air_date}
                  </time>
                )}
                <p>{episode.overview || t('noOverview')}</p>
              </div>
            </li>
          ))}
        </ol>
      )}
      {season.loaded && !season.episodes.length && !season.loading && <p>{t('noEpisodes')}</p>}
      <DetailPages page={season.page} pages={season.pages} change={season.changePage} t={t} />
    </section>
  )
}

export function MediaDetail({
  media,
  revision,
  identity,
  tagline,
  facts,
  cast,
  collection,
  season,
  details,
  related,
  availability,
  match,
  nested,
  contentHost,
  comments,
  appError,
  select,
  showPerson,
  showCollection,
  close,
  search,
  searchImdb,
  searching,
  subscribe,
  t,
}: {
  media: Media
  revision: number
  identity: boolean
  tagline?: string
  facts: { label: TranslationKey; value: string }[]
  cast: MediaMetadata['cast']
  collection?: MediaMetadata['collection']
  season: Season | null
  details: { loading: boolean; error: string; retry: () => void }
  related: {
    source: RelatedSource
    shown: boolean
    loading: boolean
    error: string
    result: MediaPage | null
    changeSource: (source: RelatedSource) => void
    load: (page?: number) => void
  } | null
  availability: {
    loading: boolean
    error: string
    items: ServerMediaAvailability[] | null
    load: () => void
  }
  match: {
    loading: boolean
    error: string
    items: Media[] | null
    find: () => void
    select: (item: Media) => void
  } | null
  nested: boolean
  contentHost: (node: HTMLDivElement | null) => void
  comments?: (node: HTMLDivElement | null) => void
  appError: string
  select: (media: Media) => void
  showPerson: (id: number) => void
  showCollection: (id: number) => void
  close: () => void
  search: () => void
  searchImdb: (() => void) | null
  searching: boolean
  subscribe: (() => void) | null
  t: TranslateEpisodes
}) {
  const scroll = useRef<HTMLDivElement>(null)
  const closeButton = useRef<HTMLButtonElement>(null)
  const titleKey = [media.provider, media.kind, media.id].join(':')
  useLayoutEffect(() => {
    if (scroll.current) scroll.current.scrollTop = 0
    closeButton.current?.focus({ preventScroll: true })
  }, [titleKey, nested])

  const grid = (items: Media[], onSelect = select) => (
    <MediaGrid items={items} select={onSelect} movies={t('movies')} television={t('tv')} />
  )

  return (
    <Dialog
      open
      onOpenChange={(_, { open }) => {
        if (!open) close()
      }}
    >
      <DialogSurface className="media-detail-dialog" backdrop={{ className: 'media-detail-backdrop' }}>
        <DialogBody>
          <DialogTitle
            action={
              <Button
                ref={closeButton}
                appearance="subtle"
                icon={<DismissRegular />}
                aria-label={t('close')}
                onClick={close}
              />
            }
          >
            {media.title}
          </DialogTitle>
          <DialogContent ref={scroll} className="media-detail-scroll">
            {nested ? (
              <div ref={contentHost} className="media-detail-nested" />
            ) : (
              <>
                <div className="media-detail-intro">
                  {media.poster && <DetailsPoster key={media.poster} poster={media.poster} />}
                  <div className="media-detail-overview">
                    <div className="media-detail-summary">
                      <span>{t(media.kind === 'tv' ? 'tv' : 'movies')}</span>
                      {media.year && <span>{media.year}</span>}
                      {media.rating > 0 && (
                        <span>
                          <StarFilled /> {media.rating.toFixed(1)}
                        </span>
                      )}
                    </div>
                    {tagline && <p className="media-detail-tagline">{tagline}</p>}
                    <h3>{t('overviewLabel')}</h3>
                    <p>{media.overview || t('noOverview')}</p>
                    {facts.length > 0 && (
                      <dl className="media-detail-facts">
                        {facts.map(({ label, value }) => (
                          <div key={label}>
                            <dt>{t(label)}</dt>
                            <dd>{value}</dd>
                          </div>
                        ))}
                      </dl>
                    )}
                    {identity && collection && (
                      <Button size="small" appearance="subtle" onClick={() => showCollection(collection.id)}>
                        {t('openCollection', { name: collection.name })}
                      </Button>
                    )}
                  </div>
                </div>
                {details.loading && <Spinner size="tiny" label={t('loading')} />}
                {details.error && (
                  <DetailError
                    text={details.error}
                    title={t('detailsUnavailable')}
                    retry={details.retry}
                    label={t('loadDetails')}
                  />
                )}
                {appError && <DetailError text={appError} />}
                {match && (
                  <section className="media-detail-group">
                    <Button disabled={match.loading} onClick={match.find}>
                      {t('findTmdbMatch')}
                    </Button>
                    {match.loading && <Spinner size="tiny" label={t('loading')} />}
                    {match.error && <DetailError text={match.error} />}
                    {match.items?.length === 0 && <p>{t('noResults')}</p>}
                    {!!match.items?.length && grid(match.items, match.select)}
                  </section>
                )}
                {!identity && !match && <p className="media-detail-secondary">{t('metadataIdentityHint')}</p>}
                {season && (
                  <Seasons
                    media={media}
                    revision={revision}
                    season={season}
                    loading={details.loading}
                    searching={searching}
                    t={t}
                  />
                )}
                {!!cast.length && (
                  <section className="media-detail-group">
                    <h3>{t('cast')}</h3>
                    <ul className="media-detail-cast">
                      {cast.map((actor) => {
                        const body: ReactNode = (
                          <>
                            <Avatar
                              name={actor.name}
                              size={40}
                              image={actor.thumbnail ? { src: actor.thumbnail } : undefined}
                              aria-hidden
                            />
                            <span>
                              <strong>{actor.name}</strong>
                              {actor.role && <small>{actor.role}</small>}
                            </span>
                          </>
                        )
                        return (
                          <li key={`${actor.id}:${actor.order}`}>
                            {identity && actor.id ? (
                              <Button appearance="subtle" onClick={() => showPerson(Number(actor.id))}>
                                {body}
                              </Button>
                            ) : (
                              <div>{body}</div>
                            )}
                          </li>
                        )
                      })}
                    </ul>
                  </section>
                )}
                {identity && (
                  <section className="media-detail-group">
                    <div className="media-detail-row">
                      <h3>{t('serverAvailability')}</h3>
                      <Button size="small" disabled={availability.loading} onClick={availability.load}>
                        {t(availability.loading ? 'serverAvailabilityLoading' : 'checkServerAvailability')}
                      </Button>
                    </div>
                    {availability.error && <DetailError text={availability.error} />}
                    {availability.items?.length === 0 && <p role="status">{t('serverAvailabilityUnavailable')}</p>}
                    {!!availability.items?.length && (
                      <ul className="media-detail-servers" aria-live="polite">
                        {availability.items.map((item) => (
                          <li key={item.server_id}>
                            <strong>{item.server_name || item.server_kind}</strong>
                            <span>
                              {t(
                                !item.current
                                  ? 'serverAvailabilityUnavailable'
                                  : item.exists
                                    ? 'serverAvailabilityExists'
                                    : 'serverAvailabilityMissing',
                              )}
                            </span>
                            {!!item.episodes.length && (
                              <small>
                                {t('serverAvailabilityEpisodes', {
                                  episodes: item.episodes
                                    .map(({ season, episodes }) => `S${season}: ${episodes.join(', ')}`)
                                    .join(' · '),
                                })}
                              </small>
                            )}
                          </li>
                        ))}
                      </ul>
                    )}
                  </section>
                )}
                {related && (
                  <section className="media-detail-group" aria-label={t('showRelated')}>
                    <div className="media-detail-row">
                      {identity && (
                        <Select
                          aria-label={t('showRelated')}
                          value={related.source}
                          onChange={(_, { value }) =>
                            related.changeSource(value === 'similar' ? 'similar' : 'recommendations')
                          }
                        >
                          <option value="recommendations">{t('browse_recommendations')}</option>
                          <option value="similar">{t('browse_similar')}</option>
                        </Select>
                      )}
                      {!related.shown && (
                        <Button size="small" onClick={() => related.load()}>
                          {t('showRelated')}
                        </Button>
                      )}
                    </div>
                    {related.loading && <Spinner size="tiny" label={t('loading')} />}
                    {related.error && (
                      <DetailError
                        text={related.error}
                        retry={() => related.load(related.result?.page ?? 1)}
                        label={t('browseRetry')}
                      />
                    )}
                    {!!related.result?.items.length && grid(related.result.items)}
                    {related.result?.items.length === 0 && <p>{t('noRelated')}</p>}
                    {related.result && (
                      <DetailPages
                        page={related.result.page}
                        pages={related.result.total_pages}
                        loading={related.loading}
                        change={related.load}
                        t={t}
                      />
                    )}
                  </section>
                )}
                {comments && <div className="media-detail-group" ref={comments} />}
              </>
            )}
          </DialogContent>
          {!nested && (
            <DialogActions fluid>
              {identity && (
                <Button disabled={!subscribe} onClick={subscribe ?? undefined}>
                  {t(season?.selected != null ? 'subscribeSeason' : 'subscribe')}
                </Button>
              )}
              {searchImdb && (
                <Button disabled={searching} onClick={searchImdb}>
                  {t('findReleasesByImdb')}
                </Button>
              )}
              <Button appearance="primary" icon={<SearchRegular />} disabled={searching} onClick={search}>
                {t('findReleases')}
              </Button>
            </DialogActions>
          )}
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
