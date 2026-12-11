import { Field, Input, Label, Switch, Textarea } from '@fluentui/react-components'
import { useId, useState } from 'react'
import type { PostprocessPolicy } from '@/shared/api/generated'
import { useTranslation } from '@/shared/i18n/useTranslation'
import './automation.css'

export function AutomationFields({
  policy,
  interval,
  setPolicy,
  setInterval,
}: {
  policy: PostprocessPolicy
  interval: number
  setPolicy: (value: PostprocessPolicy) => void
  setInterval: (value: number) => void
}) {
  const { t } = useTranslation()
  const enabledId = useId()
  const scrapeId = useId()
  const subtitleId = useId()
  const tvSubtitleId = useId()
  const artworkId = useId()
  const intervalId = useId()
  const [emptyInterval, setEmptyInterval] = useState<number>()

  return (
    <>
      <section className="automation-section" aria-labelledby="processing-heading">
        <h2 id="processing-heading">{t('postprocessing')}</h2>
        <div className="automation-setting">
          <div className="automation-setting-label">
            <Label htmlFor={enabledId}>{t('autoOrganization')}</Label>
            <p id={`${enabledId}-hint`}>{t('autoOrganizationHint')}</p>
          </div>
          <Switch
            id={enabledId}
            aria-describedby={`${enabledId}-hint`}
            checked={policy.enabled}
            onChange={(_, { checked }) => setPolicy({ ...policy, enabled: checked })}
          />
        </div>
        <div className="automation-setting">
          <Label htmlFor={scrapeId}>{t('autoScraping')}</Label>
          <Switch
            id={scrapeId}
            checked={policy.scrape}
            disabled={!policy.enabled}
            onChange={(_, { checked }) => setPolicy({ ...policy, scrape: checked, artwork: checked && policy.artwork })}
          />
        </div>
        <div className="automation-setting">
          <Label htmlFor={artworkId}>{t('autoArtwork')}</Label>
          <Switch
            id={artworkId}
            checked={policy.artwork}
            disabled={!policy.enabled || !policy.scrape}
            onChange={(_, { checked }) => setPolicy({ ...policy, artwork: checked })}
          />
        </div>
        <div className="automation-setting">
          <Label htmlFor={subtitleId}>{t('autoSiteSubtitles')}</Label>
          <Switch
            id={subtitleId}
            checked={policy.site_subtitles ?? false}
            disabled={!policy.enabled}
            onChange={(_, { checked }) => setPolicy({ ...policy, site_subtitles: checked })}
          />
        </div>
        <div className="automation-setting">
          <Label htmlFor={tvSubtitleId}>{t('autoSiteTvSubtitles')}</Label>
          <Switch
            id={tvSubtitleId}
            checked={policy.site_tv_subtitles ?? false}
            disabled={!policy.enabled}
            onChange={(_, { checked }) => setPolicy({ ...policy, site_tv_subtitles: checked })}
          />
        </div>
        {policy.scrape && (
          <Field className="automation-template" label={t('autoSeriesDirectory')} hint={t('autoSeriesHint')}>
            <Textarea
              value={policy.tv_series_directory}
              rows={2}
              maxLength={4096}
              spellCheck={false}
              onChange={(_, { value }) => setPolicy({ ...policy, tv_series_directory: value })}
            />
          </Field>
        )}
      </section>
      <div className="automation-setting automation-interval">
        <div className="automation-setting-label">
          <Label htmlFor={intervalId}>{t('subscriptionSystemInterval')}</Label>
          <p id={`${intervalId}-hint`}>{t('subscriptionSystemIntervalHint')}</p>
        </div>
        <Input
          id={intervalId}
          type="number"
          min={1}
          max={8760}
          step={1}
          required
          aria-describedby={`${intervalId}-hint`}
          value={emptyInterval === interval ? '' : String(interval)}
          onChange={(_, { value }) => {
            setEmptyInterval(value === '' ? interval : undefined)
            if (value !== '') setInterval(Number(value))
          }}
        />
      </div>
    </>
  )
}
