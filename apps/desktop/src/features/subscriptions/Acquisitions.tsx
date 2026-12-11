import { Badge, Button, Checkbox, Field, Input, MessageBar, MessageBarBody } from '@fluentui/react-components'
import { CheckmarkRegular } from '@fluentui/react-icons'
import { useState } from 'react'
import type { TranslateEpisodes } from '@/features/discovery/EpisodeOrder'
import { api, errorMessage } from '@/shared/api/client'
import type { AcquisitionScope, SubscriptionAcquisition } from '@/shared/api/generated'
import './subscription-records.css'

type ScopeDraft = { season?: string; first?: string; last?: string; fullSeason?: boolean }

function scopeLabel(scope: AcquisitionScope, t: TranslateEpisodes) {
  switch (scope.kind) {
    case 'movie':
      return t('movies')
    case 'legacy':
      return t('legacyAcquisition')
    case 'season':
      return t('seasonNumber', { season: scope.season })
    case 'episodes':
      return `S${String(scope.season).padStart(2, '0')} ${scope.episodes.map((value) => `E${String(value).padStart(2, '0')}`).join(' ')}`
  }
}

function episodeScope(draft: ScopeDraft): AcquisitionScope | null {
  const parse = (value: string | undefined, fallback: number) => {
    if (value === undefined) return fallback
    return value === '' ? Number.NaN : Number(value)
  }
  const season = parse(draft.season, 1)
  if (!Number.isInteger(season) || season < 0 || season > 99) return null
  if (draft.fullSeason) return { kind: 'season', season }
  const first = parse(draft.first, 1)
  const last = parse(draft.last, first)
  if (
    !Number.isInteger(first) ||
    first < 1 ||
    !Number.isInteger(last) ||
    last < first ||
    last > 999 ||
    last - first >= 500
  ) {
    return null
  }
  return { kind: 'episodes', season, episodes: Array.from({ length: last - first + 1 }, (_, index) => index + first) }
}

export function Acquisitions({
  acquisitions,
  busy,
  task,
  date,
  stateLabel,
  t,
}: {
  acquisitions: SubscriptionAcquisition[]
  busy: boolean
  task: (action: () => Promise<unknown>) => Promise<void>
  date: (value: string) => string
  stateLabel: (value: string) => string
  t: TranslateEpisodes
}) {
  const [drafts, setDrafts] = useState<Record<string, ScopeDraft>>({})
  const [invalidRecord, setInvalidRecord] = useState<string | null>(null)

  function update(id: string, fields: Partial<ScopeDraft>) {
    if (invalidRecord === id) setInvalidRecord(null)
    setDrafts((current) => ({ ...current, [id]: { ...current[id], ...fields } }))
  }

  function resolve(record: SubscriptionAcquisition, accepted: boolean) {
    if (busy) return
    const needsScope = accepted && record.scope.kind === 'legacy' && record.media_kind === 'tv'
    const scope = needsScope ? episodeScope(drafts[record.id] ?? {}) : null
    if (needsScope && !scope) {
      setInvalidRecord(record.id)
      return
    }
    if (window.confirm(t(accepted ? 'reconcileAcceptedPrompt' : 'reconcileRetryPrompt'))) {
      setInvalidRecord(null)
      void task(() => api({ type: 'resolve_acquisition', args: { id: record.id, accepted, scope } }))
    }
  }

  return (
    <div className="subscription-records">
      {acquisitions.length > 0 ? (
        <div className="subscription-list">
          {acquisitions.map((record) => {
            const uncertain = record.state === 'uncertain'
            const showsScope = uncertain && record.scope.kind === 'legacy' && record.media_kind === 'tv'
            const draft = drafts[record.id] ?? {}
            return (
              <article className="subscription-record" key={record.id}>
                <div className="subscription-copy">
                  <div className="subscription-heading">
                    <h3>{record.release_title}</h3>
                    <Badge
                      appearance="tint"
                      color={uncertain ? 'warning' : record.state === 'submitted' ? 'success' : 'informative'}
                    >
                      {stateLabel(record.state)}
                    </Badge>
                  </div>
                  <p>
                    {scopeLabel(record.scope, t)} · {record.recognition.resolution || t('unknownQuality')} ·{' '}
                    {date(record.created_at)}
                  </p>
                  {record.error_code && record.state !== 'submitted' && (
                    <p className="subscription-record-error">
                      {errorMessage({ code: record.error_code, message: record.error_code })}
                    </p>
                  )}
                </div>
                {uncertain && (
                  <div className="subscription-row-buttons">
                    <Button
                      type="button"
                      size="small"
                      disabled={busy}
                      icon={<CheckmarkRegular />}
                      onClick={() => resolve(record, true)}
                    >
                      {t('markSubmitted')}
                    </Button>
                    <Button type="button" size="small" disabled={busy} onClick={() => resolve(record, false)}>
                      {t('allowRetry')}
                    </Button>
                  </div>
                )}
                {showsScope && (
                  <div className="acquisition-scope">
                    <p>{t('legacyScopeHint')}</p>
                    <div className="form-grid">
                      <Field label={t('season')}>
                        <Input
                          type="number"
                          min={0}
                          max={99}
                          placeholder="1"
                          value={draft.season ?? ''}
                          onChange={(_, { value }) => update(record.id, { season: value })}
                          disabled={busy}
                        />
                      </Field>
                      <Checkbox
                        label={t('completeSeason')}
                        checked={!!draft.fullSeason}
                        disabled={busy}
                        onChange={(_, { checked }) => update(record.id, { fullSeason: checked === true })}
                      />
                      {!draft.fullSeason && (
                        <>
                          <Field label={t('startEpisode')}>
                            <Input
                              type="number"
                              min={1}
                              max={999}
                              placeholder="1"
                              value={draft.first ?? ''}
                              onChange={(_, { value }) => update(record.id, { first: value })}
                              disabled={busy}
                            />
                          </Field>
                          <Field label={t('endEpisode')}>
                            <Input
                              type="number"
                              min={1}
                              max={999}
                              placeholder="1"
                              value={draft.last ?? ''}
                              onChange={(_, { value }) => update(record.id, { last: value })}
                              disabled={busy}
                            />
                          </Field>
                        </>
                      )}
                    </div>
                    {invalidRecord === record.id && (
                      <MessageBar intent="error" role="alert">
                        <MessageBarBody>{t('errorAcquisitionScope')}</MessageBarBody>
                      </MessageBar>
                    )}
                  </div>
                )}
              </article>
            )
          })}
        </div>
      ) : (
        <div className="subscription-list-empty">
          <h3>{t('noAcquisitions')}</h3>
        </div>
      )}
    </div>
  )
}
