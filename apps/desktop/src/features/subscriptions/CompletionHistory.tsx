import { Badge, Button, Field, Input, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { ArrowCounterclockwiseRegular, ArrowSyncRegular, DeleteRegular } from '@fluentui/react-icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type {
  Media,
  SubscriptionHistory,
  SubscriptionHistoryPage,
  SubscriptionHistoryRequest,
} from '@/shared/api/generated'
import { Activity, type TranslateActivity } from './Activity'
import { SubscriptionLoading } from './SubscriptionDialog'
import './subscription-rows.css'

const firstPage: SubscriptionHistoryRequest = { page: 1, query: '', media_kind: null }

export function CompletionHistory({
  details,
  refresh,
  locale,
  t,
}: {
  details: (media: Media) => void
  refresh: () => void
  locale: string
  t: TranslateActivity
}) {
  const [activityFor, setActivityFor] = useState<SubscriptionHistory | null>(null)
  const [result, setResult] = useState<SubscriptionHistoryPage>()
  const [query, setQuery] = useState('')
  const [kind, setKind] = useState('')
  const [loading, setLoading] = useState(true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const applied = useRef(firstPage)
  const generation = useRef(0)
  const mounted = useRef(false)
  const mutating = useRef(false)
  const date = (value: string) => new Date(value).toLocaleString(locale)

  const load = useCallback(async (request: SubscriptionHistoryRequest) => {
    const token = ++generation.current
    setLoading(true)
    setError(null)
    try {
      let value = await api({ type: 'subscription_history', args: { request } })
      if (token !== generation.current) return
      if (value.page > value.pages && request.page !== value.pages) {
        request = { ...request, page: value.pages }
        value = await api({ type: 'subscription_history', args: { request } })
        if (token !== generation.current) return
      }
      applied.current = request
      setResult(value)
    } catch (reason) {
      if (token === generation.current) setError(reason)
    } finally {
      if (token === generation.current) setLoading(false)
    }
  }, [])

  useEffect(() => {
    mounted.current = true
    void load(firstPage)
    return () => {
      mounted.current = false
      generation.current++
    }
  }, [load])

  async function mutate(record: SubscriptionHistory, restore: boolean) {
    if (
      mutating.current ||
      loading ||
      !window.confirm(
        t(restore ? 'subscriptionHistoryRestoreConfirm' : 'subscriptionHistoryDeleteConfirm', {
          title: record.subscription.media.title,
        }),
      )
    )
      return
    mutating.current = true
    setBusy(true)
    setError(null)
    try {
      await api({
        type: restore ? 'restore_subscription_history' : 'delete_subscription_history',
        args: { id: record.id },
      })
      refresh()
      if (mounted.current) await load(applied.current)
    } catch (reason) {
      if (mounted.current) setError(reason)
    } finally {
      mutating.current = false
      if (mounted.current) setBusy(false)
    }
  }

  return (
    <section className="completion-history" aria-label={t('subscriptionCompletionHistory')} aria-busy={loading || busy}>
      <form
        className="completion-filters"
        onSubmit={(event) => {
          event.preventDefault()
          if (!mutating.current) void load({ page: 1, query: query.trim(), media_kind: kind || null })
        }}
      >
        <Field label={t('subscriptionHistorySearch')}>
          <Input value={query} maxLength={160} onChange={(_, data) => setQuery(data.value)} />
        </Field>
        <Field label={t('calendarKind')}>
          <Select value={kind} onChange={(_, data) => setKind(data.value)}>
            <option value="">{t('calendarAllKinds')}</option>
            <option value="movie">{t('movies')}</option>
            <option value="tv">{t('tv')}</option>
          </Select>
        </Field>
        <Button type="submit" icon={<ArrowSyncRegular />} disabled={busy}>
          {t('subscriptionHistoryReload')}
        </Button>
      </form>
      {error != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(error)}</MessageBarBody>
        </MessageBar>
      )}
      {loading && <SubscriptionLoading label={t('loading')} />}
      {result && (
        <>
          <div className="completion-pagination">
            <span>{t('subscriptionHistoryCount', { count: result.total })}</span>
            <div className="subscription-dialog-actions">
              <Button
                type="button"
                size="small"
                disabled={loading || busy || result.page <= 1}
                onClick={() => void load({ ...applied.current, page: result.page - 1 })}
              >
                {t('subscriptionHistoryPrevious')}
              </Button>
              <span>{t('subscriptionHistoryPage', { page: result.page, pages: result.pages })}</span>
              <Button
                type="button"
                size="small"
                disabled={loading || busy || result.page >= result.pages}
                onClick={() => void load({ ...applied.current, page: result.page + 1 })}
              >
                {t('subscriptionHistoryNext')}
              </Button>
            </div>
          </div>
          {result.items.length ? (
            <div className="subscription-list">
              {result.items.map((record) => {
                const { media, season, completion_policy } = record.subscription
                const group = media.episode_group
                const identity = [
                  media.year,
                  t(media.kind === 'tv' ? 'tv' : 'movies'),
                  season === null ? null : t(group ? 'episodeOrderSeason' : 'seasonNumber', { season }),
                ]
                  .filter(Boolean)
                  .join(' · ')
                return (
                  <article className="subscription-record" key={record.id}>
                    <div className="subscription-copy">
                      <div className="subscription-heading">
                        <h2>
                          <Button type="button" appearance="transparent" onClick={() => details(media)}>
                            {media.title}
                          </Button>
                        </h2>
                        <Badge appearance="tint" color="success">
                          {t(`subscriptionBasis_${record.basis}`)}
                        </Badge>
                      </div>
                      <p>{identity}</p>
                      {media.kind === 'tv' && (
                        <p>{group ? t('episodeOrderGroup', { group }) : t('episodeOrderAired')}</p>
                      )}
                      <p>
                        {t('subscriptionTotal', { count: record.progress.total ?? 0 })}
                        {' · '}
                        {t('subscriptionAcquired', { count: record.progress.acquired })}
                        {' · '}
                        {t('subscriptionAvailable', { count: record.progress.available })}
                      </p>
                      <time dateTime={record.completed_at}>{date(record.completed_at)}</time>
                      <p>{t(`subscriptionCompletion_${completion_policy}`)}</p>
                      {record.restored_at && (
                        <p>
                          {t('subscriptionHistoryRestored')} · {date(record.restored_at)}
                        </p>
                      )}
                    </div>
                    <div className="subscription-row-buttons">
                      <Button type="button" appearance="subtle" size="small" onClick={() => setActivityFor(record)}>
                        {t('subscriptionActivity')}
                      </Button>
                      <Button
                        type="button"
                        size="small"
                        icon={<ArrowCounterclockwiseRegular />}
                        disabled={busy || loading || !!record.restored_at}
                        onClick={() => void mutate(record, true)}
                      >
                        {t('subscriptionHistoryRestore')}
                      </Button>
                      <Button
                        type="button"
                        size="small"
                        appearance="subtle"
                        icon={<DeleteRegular />}
                        aria-label={t('subscriptionHistoryDelete')}
                        disabled={busy || loading}
                        onClick={() => void mutate(record, false)}
                      />
                    </div>
                  </article>
                )
              })}
            </div>
          ) : (
            <div className="subscription-list-empty">
              <h2>{t('subscriptionHistoryEmpty')}</h2>
            </div>
          )}
        </>
      )}
      {activityFor && (
        <Activity
          id={activityFor.id}
          title={activityFor.subscription.media.title}
          history
          locale={locale}
          t={t}
          close={() => setActivityFor(null)}
        />
      )}
    </section>
  )
}
