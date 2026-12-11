import { Field, Input, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { useLayoutEffect } from 'react'
import { EpisodeOrder, type TranslateEpisodes } from '@/features/discovery/EpisodeOrder'
import { useEpisodeOrder } from '@/features/discovery/use-episode-order'
import type { Subscription } from '@/shared/api/generated'
import './editor-fields.css'

const airedSeasons = Array.from({ length: 100 }, (_, index) => index)

export function EpisodeScope({
  subscription,
  disabled,
  change,
  setReady,
  t,
}: {
  subscription: Subscription
  disabled?: boolean
  change: (update: (current: Subscription) => Subscription) => void
  setReady: (ready: boolean) => void
  t: TranslateEpisodes
}) {
  const { media, id, season, start_episode, end_episode, episode_policy } = subscription
  const selectedGroup = media.episode_group ?? null
  const order = useEpisodeOrder(media, selectedGroup)
  const availableSeasons = order.details?.seasons ?? []
  const selectedSeason = availableSeasons.find((item) => item.season === season)
  const firstSeason = order.details?.seasons[0]
  const locked = !!id
  const ready = !selectedGroup || (order.ready && !!selectedSeason)
  const trackedByMetadata = episode_policy === 'metadata'

  useLayoutEffect(() => {
    if (!locked && !selectedSeason && firstSeason && selectedGroup) {
      change((current) => {
        if (
          current.id ||
          current.media.episode_group !== selectedGroup ||
          order.details?.seasons.some((item) => item.season === current.season)
        ) {
          return current
        }
        return {
          ...current,
          season: firstSeason.season,
          start_episode: 1,
          end_episode: current.episode_policy === 'metadata' ? null : firstSeason.episodes.length || null,
        }
      })
    }
    setReady(ready)
  }, [change, firstSeason, locked, order.details, ready, selectedGroup, selectedSeason, setReady])

  return (
    <section className="subscription-episode-scope full-width">
      <EpisodeOrder
        order={order}
        selected={selectedGroup}
        locked={locked}
        disabled={disabled}
        choose={(value) => {
          if (locked || disabled) return
          setReady(!value)
          change((current) => ({
            ...current,
            media: { ...current.media, episode_group: value, episode_order_revision: null },
            season: value ? null : 1,
            start_episode: 1,
            end_episode: null,
          }))
        }}
        t={t}
      />
      <fieldset className="episode-scope-fields form-grid" disabled={disabled} data-locked={locked || undefined}>
        <Field label={t('season')} hint={selectedGroup ? undefined : t('seasonIdentityHint')}>
          <Select
            value={season == null ? '' : String(season)}
            disabled={disabled || locked || (!!selectedGroup && !order.ready)}
            onChange={(_, { value }) => {
              const next = value === '' ? null : Number(value)
              change((current) => {
                if (next === null) {
                  return {
                    ...current,
                    season: null,
                    episode_policy: 'manual',
                    quality: { ...current.quality, full_season_upgrades: false },
                  }
                }
                if (!selectedGroup) return { ...current, season: next }
                return {
                  ...current,
                  season: next,
                  start_episode: 1,
                  end_episode:
                    current.episode_policy === 'metadata'
                      ? null
                      : availableSeasons.find((item) => item.season === next)?.episodes.length || null,
                }
              })
            }}
          >
            {selectedGroup ? (
              <>
                {!selectedSeason && (
                  <option value={season ?? ''}>
                    {season == null ? t('seasonChoice') : t('episodeOrderSeason', { season })}
                  </option>
                )}
                {availableSeasons.map((item) => (
                  <option key={item.id} value={item.season}>
                    {t('episodeOrderSeason', { season: item.season })} · {item.title}
                  </option>
                ))}
              </>
            ) : (
              <>
                <option value="">{t('allSeasons')}</option>
                {airedSeasons.map((season) => (
                  <option key={season} value={season}>
                    {t('seasonNumber', { season })}
                  </option>
                ))}
              </>
            )}
          </Select>
        </Field>
        <Field label={t('startEpisode')} required>
          <Input
            type="number"
            min={1}
            max={999}
            value={start_episode ? String(start_episode) : ''}
            onChange={(_, { value }) => change((current) => ({ ...current, start_episode: Number(value) }))}
          />
        </Field>
        {season !== null && (
          <Field label={t('episodePolicy')} hint={t('episodePolicyHint')}>
            <Select
              value={episode_policy}
              onChange={(_, { value }) =>
                change((current) => ({
                  ...current,
                  episode_policy: value === 'metadata' ? 'metadata' : 'manual',
                  end_episode: value === 'metadata' ? null : current.end_episode,
                }))
              }
            >
              <option value="manual">{t('episodePolicy_manual')}</option>
              <option value="metadata">{t('episodePolicy_metadata')}</option>
            </Select>
          </Field>
        )}
        <Field label={t('endEpisode')}>
          <Input
            type="number"
            disabled={disabled || trackedByMetadata}
            min={start_episode}
            max={999}
            value={end_episode == null ? '' : String(end_episode)}
            onChange={(_, { value }) =>
              change((current) => ({ ...current, end_episode: value === '' ? null : Number(value) }))
            }
          />
        </Field>
        <p className="helper full-width">{t('episodeRangeHint')}</p>
      </fieldset>
      {selectedGroup && order.ready && !selectedSeason && (locked || !firstSeason) && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{t('episodeOrderNoSeason')}</MessageBarBody>
        </MessageBar>
      )}
    </section>
  )
}
