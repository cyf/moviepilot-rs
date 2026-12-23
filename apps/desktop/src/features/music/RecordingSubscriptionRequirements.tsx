import type { MusicRecordingSubscriptionConfig } from '@/shared/api/generated'
import { displayPath } from '@/shared/path'
import MusicResourcePolicy from './MusicResourcePolicy'
import './RecordingSubscriptionRequirements.css'
import { component, desktopStrings } from '@/shared/controller'

const RecordingSubscriptionRequirements = component<{ config: MusicRecordingSubscriptionConfig }>((_scope, props) => {
  const { t } = desktopStrings()
  return () => {
    const renderedConfig = props.config
    return (
      <div className={'recording-requirements'} data-screen-recording-subscription-requirements={''}>
        <p data-screen-recording-subscription-requirements={''}>
          {t(renderedConfig.enabled ? 'musicSubscriptionEnabled' : 'musicSubscriptionPaused')}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('musicSubscriptionRunQuery')}
          {': '}
          {renderedConfig.query || t('recordingSubscriptionQueryHint')}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('musicSubscriptionRunSource')}
          {': '}
          {t(`source_${renderedConfig.source}`)}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('musicSubscriptionInterval')}
          {': '}
          {renderedConfig.interval_minutes ?? t('musicSubscriptionInherited')}
        </p>
        <dl data-screen-recording-subscription-requirements={''}>
          <div data-screen-recording-subscription-requirements={''}>
            <dt data-screen-recording-subscription-requirements={''}>{t('subscriptionSites')}</dt>
            <dd data-screen-recording-subscription-requirements={''}>
              {renderedConfig.source_policy.site_ids === null
                ? t('subscriptionAllSites')
                : renderedConfig.source_policy.site_ids.join(' · ') || t('musicSubscriptionNone')}
            </dd>
          </div>
          <div data-screen-recording-subscription-requirements={''}>
            <dt data-screen-recording-subscription-requirements={''}>{t('subscriptionProwlarr')}</dt>
            <dd data-screen-recording-subscription-requirements={''}>
              {t(renderedConfig.source_policy.include_prowlarr ? 'enabled' : 'disabled')}
            </dd>
          </div>
          <div data-screen-recording-subscription-requirements={''}>
            <dt data-screen-recording-subscription-requirements={''}>{t('subscriptionPartial')}</dt>
            <dd data-screen-recording-subscription-requirements={''}>
              {t(renderedConfig.source_policy.allow_partial ? 'enabled' : 'disabled')}
            </dd>
          </div>
          <div data-screen-recording-subscription-requirements={''}>
            <dt data-screen-recording-subscription-requirements={''}>{t('subscriptionFeeds')}</dt>
            <dd data-screen-recording-subscription-requirements={''}>
              {renderedConfig.source_policy.rss_feed_ids === null
                ? t('subscriptionAllFeeds')
                : renderedConfig.source_policy.rss_feed_ids.join(' · ') || t('musicSubscriptionNone')}
            </dd>
          </div>
        </dl>
        <MusicResourcePolicy modelValue={renderedConfig.audio_policy} readonly={true} />
        <p data-screen-recording-subscription-requirements={''}>
          {t('musicSubscriptionRequired')}
          {': '}
          {renderedConfig.required || t('musicResourceUnrestricted')}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('musicSubscriptionExcluded')}
          {': '}
          {renderedConfig.excluded || t('musicResourceUnrestricted')}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('musicSubscriptionTextMode')}
          {': '}
          {t(renderedConfig.text_match_mode === 'regex' ? 'musicSubscriptionRegex' : 'musicSubscriptionTerms')}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('musicSubscriptionSeeders')}
          {': '}
          {renderedConfig.min_seeders}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('musicSubscriptionUpgrades')}
          {': '}
          {t(renderedConfig.allow_upgrades ? 'enabled' : 'disabled')}
          {renderedConfig.allow_upgrades ? (
            <span data-screen-recording-subscription-requirements={''}>
              {' · '}
              {renderedConfig.upgrade_until_score ?? 100}
            </span>
          ) : null}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('downloaderTarget')}
          {': '}
          {renderedConfig.downloader_id ?? t('downloaderSiteInherit')}
        </p>
        <p data-screen-recording-subscription-requirements={''}>
          {t('downloadDirectory')}
          {': '}
          {renderedConfig.download_directory
            ? displayPath(renderedConfig.download_directory)
            : t('downloadDirectoryRoutedDefault')}
        </p>
      </div>
    )
  }
})
export default RecordingSubscriptionRequirements
