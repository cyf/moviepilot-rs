import { Badge, Button, Field, MessageBar, MessageBarBody, Textarea } from '@fluentui/react-components'
import { ArrowDownloadRegular, DocumentRegular, FolderOpenRegular } from '@fluentui/react-icons'
import { Fragment, useEffect, useRef, useState } from 'react'
import type { TranslateEpisodes } from '@/features/discovery/EpisodeOrder'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  SubscriptionImportEntry,
  SubscriptionImportPreview,
  SubscriptionImportResult,
} from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './subscription-transfer.css'

function PreviewEntry({ entry, t }: { entry: SubscriptionImportEntry; t: TranslateEpisodes }) {
  const { subscription, duplicate } = entry
  const { media, query, quality, season } = subscription
  const group = media.episode_group
  const television = media.kind === 'tv'
  const title = [
    media.title,
    media.year,
    television && (season === null ? t('allSeasons') : t(group ? 'episodeOrderSeason' : 'seasonNumber', { season })),
    group && t('episodeOrderGroup', { group }),
  ]
    .filter(Boolean)
    .join(' · ')
  const episodeOptions: [TranslationKey, string | number][] = television
    ? [
        ['startEpisode', subscription.start_episode],
        ['endEpisode', subscription.end_episode ?? t('any')],
        ['episodePolicy', t(`episodePolicy_${subscription.episode_policy}`)],
      ]
    : []
  const options: [TranslationKey, string | number][] = [
    ...(television && !group ? [['episodeOrder', t('episodeOrderAired')] as [TranslationKey, string]] : []),
    ['query', query],
    ['searchPreferImdb', t(subscription.search_imdb ? 'enabled' : 'disabled')],
    ['releaseTextMode', t(subscription.text_match_mode === 'regex' ? 'releaseTextRegex' : 'releaseTextTerms')],
    ['required', subscription.required || t('any')],
    ['excluded', subscription.excluded || t('any')],
    [
      'recognitionWords',
      subscription.custom_words.length ? subscription.custom_words.join('\n') : t('recognitionInherited'),
    ],
    [
      'subscriptionSchedule',
      subscription.interval_minutes === null
        ? t('subscriptionScheduleSystem')
        : `${subscription.interval_minutes} ${t('minutesShort')}`,
    ],
    ['minSeeders', subscription.min_seeders],
    ['resolution', `${quality.min_resolution || t('any')}–${quality.max_resolution || t('any')}`],
    [
      'releaseSources',
      quality.sources.length ? quality.sources.map((source) => t(`releaseSource_${source}`)).join(', ') : t('any'),
    ],
    ...episodeOptions,
    ['allowUpgrades', t(quality.allow_upgrades ? 'enabled' : 'disabled')],
    ['upgradeCutoff', quality.upgrade_until ? `${quality.upgrade_until}p` : t('noCutoff')],
    ['fullSeasonUpgrades', t(quality.full_season_upgrades ? 'enabled' : 'disabled')],
    ['subscriptionCompletionPolicy', t(`subscriptionCompletion_${subscription.completion_policy}`)],
  ]
  return (
    <details className="share-entry">
      <summary>
        {title}
        <Badge appearance="tint" color={duplicate ? 'informative' : 'brand'}>
          {t(duplicate ? 'subscriptionShareDuplicate' : 'subscriptionShareNew')}
        </Badge>
      </summary>
      <dl>
        {options.map(([label, value]) => (
          <Fragment key={label}>
            <dt>{t(label)}</dt>
            <dd>{value}</dd>
          </Fragment>
        ))}
      </dl>
    </details>
  )
}

export function Transfer({ count, refresh, t }: { count: number; refresh: () => void; t: TranslateEpisodes }) {
  const filePicker = useRef<HTMLInputElement>(null)
  const [payload, setPayload] = useState('')
  const [exported, setExported] = useState('')
  const [reviewed, setReviewed] = useState<{ payload: string; value: SubscriptionImportPreview }>()
  const [result, setResult] = useState<SubscriptionImportResult>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const mounted = useRef(false)
  const inFlight = useRef(false)
  const preview = reviewed?.payload === payload ? reviewed.value : undefined

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])

  function updatePayload(value: string) {
    setPayload(value)
    setReviewed(undefined)
    setResult(undefined)
    setError(null)
  }

  async function run<T>(action: () => Promise<T>, accept: (value: T) => void) {
    if (inFlight.current) return
    inFlight.current = true
    setBusy(true)
    setError(null)
    try {
      const value = await action()
      if (mounted.current) accept(value)
    } catch (reason) {
      if (mounted.current) setError(reason)
    } finally {
      inFlight.current = false
      if (mounted.current) setBusy(false)
    }
  }

  function download() {
    const url = URL.createObjectURL(new Blob([exported], { type: 'application/json' }))
    const link = document.createElement('a')
    link.href = url
    link.download = 'moviepilot-subscriptions.json'
    link.click()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
  }

  return (
    <details className="subscription-transfer">
      <summary>{t('subscriptionTransfer')}</summary>
      {error != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(error)}</MessageBarBody>
        </MessageBar>
      )}
      <section className="transfer-part" aria-label={t('subscriptionExport')}>
        <div className="subscription-dialog-actions">
          <Button
            type="button"
            icon={<ArrowDownloadRegular />}
            disabled={busy || !desktop || !count}
            onClick={() => void run(() => api({ type: 'export_subscriptions' }), setExported)}
          >
            {t('subscriptionExport')}
          </Button>
          {exported && (
            <Button type="button" onClick={download}>
              {t('subscriptionDownloadShare')}
            </Button>
          )}
        </div>
        {exported && (
          <Field label={t('subscriptionExportData')}>
            <Textarea value={exported} readOnly rows={7} spellCheck={false} />
          </Field>
        )}
      </section>
      <form
        className="transfer-part"
        onSubmit={(event) => {
          event.preventDefault()
          if (inFlight.current) return
          setReviewed(undefined)
          setResult(undefined)
          void run(
            () => api({ type: 'preview_subscription_import', args: { payload } }),
            (value) => setReviewed({ payload, value }),
          )
        }}
      >
        <h3>{t('subscriptionImport')}</h3>
        <div className="subscription-dialog-actions">
          <Button
            type="button"
            icon={<FolderOpenRegular />}
            disabled={busy || !desktop}
            onClick={() => filePicker.current?.click()}
          >
            {t('subscriptionChooseShare')}
          </Button>
          <input
            ref={filePicker}
            type="file"
            hidden
            aria-label={t('subscriptionChooseShare')}
            accept=".json,application/json"
            disabled={busy || !desktop}
            onChange={(event) => {
              const file = event.currentTarget.files?.[0]
              event.currentTarget.value = ''
              if (!file) return
              void run(async () => {
                if (file.size > 4 * 1024 * 1024) throw { code: 'subscription_share' }
                return file.text()
              }, updatePayload)
            }}
          />
        </div>
        <Field label={t('subscriptionImportData')}>
          <Textarea
            value={payload}
            disabled={busy || !desktop}
            rows={7}
            spellCheck={false}
            onChange={(_, { value }) => updatePayload(value)}
          />
        </Field>
        <Button type="submit" icon={<DocumentRegular />} disabled={busy || !desktop || !payload.trim()}>
          {t('subscriptionReviewImport')}
        </Button>
      </form>
      {preview && (
        <section className="transfer-part" aria-label={t('subscriptionImportReview')}>
          <h3>{t('subscriptionImportReview')}</h3>
          <p>{t('subscriptionImportCounts', { count: preview.new_count, duplicates: preview.duplicate_count })}</p>
          <p className="transfer-note">{t('subscriptionImportPaused')}</p>
          <div className="share-entries">
            {preview.entries.map((entry, index) => (
              <PreviewEntry key={`${entry.subscription.id}:${index}`} entry={entry} t={t} />
            ))}
          </div>
          <Button
            type="button"
            appearance="primary"
            disabled={busy || !preview.new_count}
            onClick={() => {
              void run(
                () => api({ type: 'import_subscriptions', args: { payload } }),
                (value) => {
                  setResult(value)
                  setReviewed(undefined)
                  refresh()
                },
              )
            }}
          >
            {t('subscriptionConfirmImport')}
          </Button>
        </section>
      )}
      {result && (
        <MessageBar intent="success" role="status">
          <MessageBarBody>
            {t('subscriptionImportDone', { count: result.imported, duplicates: result.skipped })}
          </MessageBarBody>
        </MessageBar>
      )}
    </details>
  )
}
