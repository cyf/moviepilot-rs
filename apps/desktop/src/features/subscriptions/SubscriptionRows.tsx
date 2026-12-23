import {
  Badge,
  Button,
  Checkbox,
  MessageBar,
  MessageBarBody,
  ProgressBar,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import {
  ArrowDownRegular,
  ArrowSyncRegular,
  ArrowUpRegular,
  DeleteRegular,
  DismissRegular,
  PauseRegular,
  PlayRegular,
  SettingsRegular,
} from '@fluentui/react-icons'
import type { TranslateEpisodes } from '@/features/discovery/EpisodeOrder'
import { errorMessage } from '@/shared/api/client'
import type { Job, Subscription, SubscriptionProgress } from '@/shared/api/generated'
import { displayPath } from '@/shared/path'
import './subscription-rows.css'

export type SubscriptionRow = {
  sub: Subscription
  searchJob?: Job
  searchDetail?: string
  currentProgress?: SubscriptionProgress
  canArchive: boolean
}

const episodeNumbers = (values: number[]) => values.map((value) => `E${String(value).padStart(2, '0')}`).join(', ')
const subscriptionDragType = 'application/x-moviepilot-subscription'

function Progress({ progress, locale, t }: { progress: SubscriptionProgress; locale: string; t: TranslateEpisodes }) {
  const available = t('subscriptionAvailable', { count: progress.available })
  return (
    <section className="subscription-progress" aria-label={t('subscriptionProgress')}>
      <div className="subscription-progress-summary">
        <Badge
          color={progress.state === 'complete' ? 'success' : progress.state === 'review' ? 'warning' : 'informative'}
          appearance="tint"
        >
          {t(`subscriptionProgress_${progress.state}`)}
        </Badge>
        <p>
          {progress.total === null ? t('subscriptionUnknownTotal') : t('subscriptionTotal', { count: progress.total })}
          {' · '}
          {t('subscriptionAcquired', { count: progress.acquired })}
          {' · '}
          {available}
        </p>
      </div>
      {!!progress.total && <ProgressBar value={progress.available} max={progress.total} aria-label={available} />}
      <details>
        <summary>{t('subscriptionProgress')}</summary>
        <p>{t('subscriptionProgressHint')}</p>
        {progress.missing_episodes.length > 0 && (
          <p>{t('subscriptionMissing', { episodes: episodeNumbers(progress.missing_episodes) })}</p>
        )}
        {progress.upcoming_episodes.length > 0 && (
          <p>{t('subscriptionUpcoming', { episodes: episodeNumbers(progress.upcoming_episodes) })}</p>
        )}
        {progress.upgrade_episodes.length > 0 && (
          <p>{t('subscriptionUpgrades', { episodes: episodeNumbers(progress.upgrade_episodes) })}</p>
        )}
        {progress.metadata?.refreshed_at && (
          <p>
            {t('subscriptionMetadataChecked', {
              date: new Date(progress.metadata.refreshed_at).toLocaleString(locale),
            })}
          </p>
        )}
      </details>
      {progress.error_code && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage({ code: progress.error_code, message: progress.error_code })}</MessageBarBody>
        </MessageBar>
      )}
    </section>
  )
}

export type SubscriptionAction =
  'files' | 'activity' | 'cancelSearch' | 'search' | 'archive' | 'metadata' | 'toggle' | 'edit' | 'remove'

export function SubscriptionRows({
  rows,
  filtered,
  systemInterval,
  locale,
  busy,
  running,
  mutating,
  t,
  stateLabel,
  perform,
  selection,
  move,
}: {
  rows: SubscriptionRow[]
  filtered: boolean
  systemInterval: number
  locale: string
  busy: boolean
  running: boolean
  mutating: boolean
  t: TranslateEpisodes
  stateLabel: (state: string) => string
  perform: (action: SubscriptionAction, subscription: Subscription) => void
  selection?: { ids: ReadonlySet<string>; full: boolean; change: (id: string, checked: boolean) => void }
  move?: (from: number, to: number) => void
}) {
  const restoreEditorFocus = useRestoreFocusTarget()
  const date = (value: string) =>
    new Date(value).toLocaleString(locale, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })
  if (!rows.length) {
    return (
      <div className="subscription-list-empty">
        <h2>{t(filtered ? 'noResults' : 'noSubscriptions')}</h2>
      </div>
    )
  }
  return (
    <div className="subscription-list">
      {rows.map(({ sub, searchJob, searchDetail, currentProgress, canArchive }, index) => {
        const activeSearch = searchJob?.state === 'queued' || searchJob?.state === 'running'
        const group = sub.media.episode_group
        const identity = [
          sub.media.year,
          t(sub.media.kind === 'tv' ? 'tv' : 'movies'),
          sub.season === null ? null : t(group ? 'episodeOrderSeason' : 'seasonNumber', { season: sub.season }),
        ]
          .filter(Boolean)
          .join(' · ')
        const interval =
          sub.interval_minutes == null
            ? t('subscriptionScheduleInherited', { hours: systemInterval })
            : `${sub.interval_minutes} ${t('minutesShort')}`
        const qualityRules = [
          sub.quality.allow_upgrades
            ? t(sub.quality.full_season_upgrades ? 'fullSeasonUpgrades' : 'qualityUpgrades')
            : null,
          sub.completion_policy && sub.completion_policy !== 'keep_watching'
            ? t(`subscriptionCompletion_${sub.completion_policy}`)
            : null,
        ].filter(Boolean)
        const draggable = !!move && !busy && !mutating
        return (
          <article
            className="subscription-card"
            key={sub.id}
            draggable={draggable}
            onDragStart={(event) => {
              if (!draggable) return
              event.dataTransfer.setData(subscriptionDragType, sub.id)
              event.dataTransfer.effectAllowed = 'move'
            }}
            onDragOver={(event) => {
              if (!draggable || !event.dataTransfer.types.includes(subscriptionDragType)) return
              event.preventDefault()
              event.dataTransfer.dropEffect = 'move'
            }}
            onDrop={(event) => {
              if (!draggable || !event.dataTransfer.types.includes(subscriptionDragType)) return
              event.preventDefault()
              const id = event.dataTransfer.getData(subscriptionDragType)
              const from = rows.findIndex(({ sub }) => sub.id === id)
              if (from !== index) move?.(from, index)
            }}
          >
            <div className="subscription-identity">
              {selection && (
                <Checkbox
                  aria-label={t('subscriptionSelectTitle', { title: sub.media.title })}
                  checked={selection.ids.has(sub.id)}
                  disabled={busy || mutating || (selection.full && !selection.ids.has(sub.id))}
                  onChange={(_, data) => selection.change(sub.id, data.checked === true)}
                />
              )}
              {sub.media.poster && <img src={sub.media.poster} alt="" width={56} height={84} loading="lazy" />}
              <div className="subscription-copy">
                <div className="subscription-heading">
                  <h2>{sub.media.title}</h2>
                  <Badge color={sub.enabled ? 'brand' : 'informative'} appearance="tint">
                    {t(sub.enabled ? 'watching' : 'disabled')}
                  </Badge>
                </div>
                <p>{identity}</p>
                {sub.media.kind === 'tv' && <p>{group ? t('episodeOrderGroup', { group }) : t('episodeOrderAired')}</p>}
                <p>
                  {interval} · {t(`source_${sub.source}`)}
                </p>
                {(!!sub.quality.min_resolution || !!sub.quality.max_resolution) && (
                  <p>
                    {t('resolution')}
                    {': '}
                    {sub.quality.min_resolution || t('any')}–{sub.quality.max_resolution || t('any')}
                  </p>
                )}
                {qualityRules.length > 0 && <p>{qualityRules.join(' · ')}</p>}
                {sub.download_directory && (
                  <p>
                    {t('downloadRequestedDirectory')}
                    {': '}
                    {displayPath(sub.download_directory)}
                  </p>
                )}
                <p>
                  {t('subscriptionSearchLastStart')}
                  {': '}
                  {sub.last_run ? date(sub.last_run) : t('never')}
                </p>
                {searchJob?.subscription_search && (
                  <div className="subscription-search-status" role="status">
                    <p>
                      {stateLabel(searchJob.state)} · {t(`subscriptionSearch_${searchJob.subscription_search.trigger}`)}
                    </p>
                    {searchDetail && <p>{searchDetail}</p>}
                  </div>
                )}
                {currentProgress && <Progress progress={currentProgress} locale={locale} t={t} />}
              </div>
            </div>
            <div className="subscription-row-buttons">
              {move && (
                <>
                  <Button
                    size="small"
                    icon={<ArrowUpRegular />}
                    aria-label={t('subscriptionMoveUp', { title: sub.media.title })}
                    disabled={!index || busy || mutating}
                    onClick={() => move(index, index - 1)}
                  />
                  <Button
                    size="small"
                    icon={<ArrowDownRegular />}
                    aria-label={t('subscriptionMoveDown', { title: sub.media.title })}
                    disabled={index === rows.length - 1 || busy || mutating}
                    onClick={() => move(index, index + 1)}
                  />
                </>
              )}
              {activeSearch ? (
                <Button
                  type="button"
                  size="small"
                  icon={<DismissRegular />}
                  disabled={busy}
                  onClick={() => perform('cancelSearch', sub)}
                >
                  {t('cancelJob')}
                </Button>
              ) : (
                <Button
                  type="button"
                  size="small"
                  icon={<PlayRegular />}
                  disabled={busy || mutating || !sub.enabled || sub.source === 'rss'}
                  onClick={() => perform('search', sub)}
                >
                  {t('subscriptionSearchNow')}
                </Button>
              )}
              <Button type="button" size="small" appearance="subtle" onClick={() => perform('files', sub)}>
                {t('subscriptionFiles')}
              </Button>
              <Button type="button" size="small" appearance="subtle" onClick={() => perform('activity', sub)}>
                {t('subscriptionActivity')}
              </Button>
              <Button
                type="button"
                size="small"
                appearance="subtle"
                disabled={busy || running || mutating || !canArchive}
                onClick={() => perform('archive', sub)}
              >
                {t('subscriptionArchive')}
              </Button>
              {sub.episode_policy === 'metadata' && (
                <Button
                  type="button"
                  size="small"
                  appearance="subtle"
                  icon={<ArrowSyncRegular />}
                  disabled={busy || running || mutating}
                  onClick={() => perform('metadata', sub)}
                >
                  {t('subscriptionRefreshMetadata')}
                </Button>
              )}
              <Button
                type="button"
                size="small"
                appearance="subtle"
                icon={sub.enabled ? <PauseRegular /> : <PlayRegular />}
                aria-label={t(sub.enabled ? 'pause' : 'resume')}
                disabled={busy || mutating}
                onClick={() => perform('toggle', sub)}
              />
              <Button
                {...restoreEditorFocus}
                type="button"
                size="small"
                appearance="subtle"
                icon={<SettingsRegular />}
                aria-label={t('settings')}
                aria-haspopup="dialog"
                disabled={busy || mutating}
                onClick={() => perform('edit', sub)}
              />
              <Button
                type="button"
                size="small"
                appearance="subtle"
                icon={<DeleteRegular />}
                aria-label={t('remove')}
                disabled={busy || mutating}
                onClick={() => perform('remove', sub)}
              />
            </div>
          </article>
        )
      })}
    </div>
  )
}
