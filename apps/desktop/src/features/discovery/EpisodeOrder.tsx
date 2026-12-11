import { Button, Field, MessageBar, MessageBarBody, Select, Spinner } from '@fluentui/react-components'
import { useLayoutEffect } from 'react'
import { errorMessage } from '@/shared/api/client'
import type { EpisodeGroupDetails, Media } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { useEpisodeOrder } from './use-episode-order'
import './episode-order.css'

export type TranslateEpisodes = (key: TranslationKey, named?: Record<string, string | number>) => string

export function EpisodeOrderPicker({
  media,
  selected,
  revision,
  choose,
  resolved,
  ready,
  t,
}: {
  media: Pick<Media, 'id' | 'kind' | 'provider'>
  selected: string | null
  revision?: number
  choose: (value: string | null) => void
  resolved: (value: EpisodeGroupDetails | null) => void
  ready: (value: boolean) => void
  t: TranslateEpisodes
}) {
  const order = useEpisodeOrder(media, selected, revision)
  useLayoutEffect(() => {
    resolved(order.details)
    ready(order.ready)
  }, [order.details, order.ready, ready, resolved])

  return <EpisodeOrder order={order} selected={selected} choose={choose} t={t} />
}

export function EpisodeOrder({
  order,
  selected,
  locked,
  disabled,
  choose,
  t,
}: {
  order: ReturnType<typeof useEpisodeOrder>
  selected: string | null
  locked?: boolean
  disabled?: boolean
  choose: (value: string | null) => void
  t: TranslateEpisodes
}) {
  if (!order.supported && !selected) return null
  const { groups, details, busy } = order
  const editable = !locked && !disabled && order.supported
  const errors = new Set<string>()
  if (order.catalogError) errors.add(errorMessage(order.catalogError))
  if (order.detailError) {
    const unavailable = t('errorEpisodeGroupUnavailable')
    const cause = errorMessage(order.detailError)
    errors.add(cause === unavailable ? unavailable : `${unavailable} ${cause}`)
  }
  return (
    <section className="episode-order" aria-label={t('episodeOrder')} data-locked={locked || undefined}>
      <Field label={t('episodeOrder')} hint={t(locked ? 'episodeOrderLocked' : 'episodeOrderNumbering')}>
        <Select
          value={selected ?? ''}
          disabled={!editable}
          onChange={(_, { value }) => {
            if (editable) choose(value || null)
          }}
        >
          <option value="">{t('episodeOrderAired')}</option>
          {selected && !groups.some((group) => group.id === selected) && (
            <option value={selected}>{t('episodeOrderUnavailable', { group: selected })}</option>
          )}
          {groups.map((group) => (
            <option key={group.id} value={group.id}>
              {group.name} · {t('episodeOrderSummary', { seasons: group.season_count, episodes: group.episode_count })}
            </option>
          ))}
        </Select>
      </Field>
      {busy && (
        <div role="status">
          <Spinner size="tiny" label={t('episodeOrderLoading')} labelPosition="after" />
        </div>
      )}
      {details && (
        <small>
          <strong>{details.name}</strong>
          {details.description && <> · {details.description}</>}
        </small>
      )}
      {[...errors].map((error) => (
        <MessageBar key={error} intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      ))}
      {errors.size > 0 && (
        <Button appearance="secondary" size="small" type="button" disabled={disabled || busy} onClick={order.retry}>
          {t('episodeOrderRetry')}
        </Button>
      )}
    </section>
  )
}
