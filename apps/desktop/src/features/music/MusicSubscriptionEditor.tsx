import { createElement } from 'react'
import { connectionDirectory } from '@/features/downloads/connections'
import DownloadDirectory from '@/features/downloads/DownloadDirectory'
import DownloaderSelector from '@/features/downloads/DownloaderSelector'
import SubscriptionSources from '@/features/subscriptions/SubscriptionSources'
import { api, errorMessage } from '@/shared/api/client'
import type {
  MusicAcquisitionTarget,
  MusicSubscription,
  MusicSubscriptionConfig,
  MusicSubscriptionRequest,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { forwardEvent } from '@/shared/form-controls'
import MusicResourcePolicy from './MusicResourcePolicy'
import { SubscriptionSave } from './SubscriptionFields'
import SubscriptionSettings from './SubscriptionSettings'

const MusicSubscriptionEditor = component<
  {
    target: MusicAcquisitionTarget
    subscription?: MusicSubscription
    initialConfig?: Partial<MusicSubscriptionConfig>
  } & { onSaved?: (...args: [subscription: MusicSubscription]) => unknown } & {
    onCancel?: (...args: []) => unknown
  } & { onPending?: (...args: [value: boolean]) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  function defaults(): MusicSubscriptionConfig {
    return {
      enabled: false,
      query: '',
      source: 'search',
      source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
      interval_minutes: null,
      audio_policy: {
        qualities: [],
        format_pattern: null,
        min_bitrate_bps: null,
        min_bit_depth: null,
        min_sample_rate_hz: null,
      },
      allow_upgrades: false,
      upgrade_until_score: null,
      min_seeders: 0,
      required: '',
      excluded: '',
      text_match_mode: 'terms',
      downloader_id: null,
      download_directory: null,
      server_policy: 'album',
    }
  }
  const config = observableState<MusicSubscriptionConfig>(defaults())
  const saving = observableState(false)
  const failure = observableState<unknown>(null)
  const stale = observableState(false)
  const inheritedDirectory = derived(() => connectionDirectory(config.value.downloader_id))
  let generation = 0
  let disposed = false
  scope.watch(
    () => [props.target.id, props.subscription?.revision, props.initialConfig],
    () => {
      generation++
      config.value = clone({
        ...defaults(),
        ...(props.subscription?.config ?? props.initialConfig),
        server_policy: props.subscription
          ? (props.subscription.config.server_policy ?? 'ignore')
          : (props.initialConfig?.server_policy ?? 'album'),
      })
      saving.value = false
      props.onPending?.(false)
      failure.value = null
      stale.value = false
    },
    { immediate: true },
  )
  async function save() {
    if (saving.value || stale.value) return
    const current = ++generation
    const request: MusicSubscriptionRequest = {
      id: props.subscription?.id ?? null,
      expected_revision: props.subscription?.revision ?? null,
      target_id: props.target.id,
      config: clone(config.value),
    }
    saving.value = true
    props.onPending?.(true)
    failure.value = null
    try {
      const response = await api({ type: 'save_music_subscription', args: { request } })
      if (!disposed && current === generation) props.onSaved?.(response)
    } catch (reason) {
      if (!disposed && current === generation) {
        failure.value = reason
        stale.value =
          typeof reason === 'object' &&
          reason !== null &&
          'code' in reason &&
          ['music_subscription_changed', 'music_subscription_revision', 'subscription_changed'].includes(
            String(reason.code),
          )
      }
    } finally {
      if (!disposed && current === generation) {
        saving.value = false
        props.onPending?.(false)
      }
    }
  }
  scope.dispose(() => {
    disposed = true
    generation++
  })
  const renderContent = () => {
    const language = locale.value
    return createElement(SubscriptionSave, {
      saving: saving.value,
      stale: stale.value,
      error: failure.value ? (stale.value ? t('musicSubscriptionStale') : errorMessage(failure.value)) : '',
      cancel: () => props.onCancel?.(),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    const renderedSubscription = props.subscription
    const renderedSaving = saving.value
    const renderedTarget = props.target
    const renderedConfig = config.value
    const renderedInheritedDirectory = inheritedDirectory.value
    return (
      <form
        aria-label={t(renderedSubscription ? 'musicSubscriptionEdit' : 'musicSubscriptionCreate')}
        aria-busy={renderedSaving}
        onSubmit={($event) => {
          $event.preventDefault()
          forwardEvent(save, $event)
        }}
        className={'music-subscription-editor music-editor'}
      >
        <h3>{t(renderedSubscription ? 'musicSubscriptionEdit' : 'musicSubscriptionCreate')}</h3>
        <p>
          {renderedTarget.release.artist_name || renderedTarget.album.artist_name}
          {' · '}
          {renderedTarget.release.title}
        </p>
        <p className={'helper'}>
          {t('musicEditionId')}
          {': '}
          {renderedTarget.release.id}
        </p>
        <fieldset disabled={renderedSaving} className={'music-editor-body'}>
          <SubscriptionSettings
            config={renderedConfig}
            editorKey={renderedTarget.id + (renderedSubscription?.revision ?? '')}
            onChange={($event) => {
              Object.assign(renderedConfig, $event)
            }}
          />
          <SubscriptionSources
            source={renderedConfig.source}
            modelValue={renderedConfig.source_policy}
            onModelValueChange={(value) => {
              if (value) renderedConfig.source_policy = value
            }}
          />
          <MusicResourcePolicy
            modelValue={renderedConfig.audio_policy}
            onModelValueChange={(value) => {
              renderedConfig.audio_policy = value
            }}
          />
          <div className={'music-editor-grid'}>
            <DownloaderSelector
              siteRouting={true}
              modelValue={renderedConfig.downloader_id}
              onModelValueChange={(value) => {
                renderedConfig.downloader_id = value
              }}
            />
            <DownloadDirectory
              inherited={renderedInheritedDirectory}
              routedDefault={true}
              modelValue={renderedConfig.download_directory}
              onModelValueChange={(value) => {
                renderedConfig.download_directory = value ?? null
              }}
            />
          </div>
          <p className={'music-editor-hint'}>{t('musicSubscriptionEvidenceHint')}</p>
        </fieldset>
        <div className={'shell-component'}>{renderContent()}</div>
      </form>
    )
  }
})
export default MusicSubscriptionEditor
