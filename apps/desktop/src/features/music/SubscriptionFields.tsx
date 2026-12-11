import { Button, Checkbox, Field, Input, MessageBar, MessageBarBody, Select, Spinner } from '@fluentui/react-components'
import { CheckmarkRegular } from '@fluentui/react-icons'
import type { MusicRecordingSubscriptionConfig, MusicSubscriptionConfig } from '@/shared/api/generated'
import type { TranslateMusic } from './DetailControls'
import './music-subscriptions.css'

type SharedFields = Pick<
  MusicRecordingSubscriptionConfig,
  | 'enabled'
  | 'query'
  | 'source'
  | 'interval_minutes'
  | 'min_seeders'
  | 'text_match_mode'
  | 'required'
  | 'excluded'
  | 'allow_upgrades'
  | 'upgrade_until_score'
>
export type EditableSubscription = SharedFields & Pick<Partial<MusicSubscriptionConfig>, 'server_policy'>

export function SubscriptionFields({
  config,
  recording,
  editorKey,
  change,
  t,
}: {
  config: EditableSubscription
  recording: boolean
  editorKey: string
  change: (patch: Partial<EditableSubscription>) => void
  t: TranslateMusic
}) {
  return (
    <div className="music-editor-fields">
      <Checkbox
        checked={config.enabled}
        label={t('musicSubscriptionEnable')}
        onChange={(_, { checked }) => change({ enabled: checked === true })}
      />
      <Field
        label={t('musicSubscriptionQuery')}
        hint={t(recording ? 'recordingSubscriptionQueryHint' : 'musicSubscriptionQueryHint')}
      >
        <Input value={config.query} maxLength={200} onChange={(_, { value }) => change({ query: value })} />
      </Field>
      <div className="music-editor-grid">
        <Field label={t('musicSubscriptionSource')}>
          <Select
            value={config.source}
            onChange={(_, { value }) => change({ source: value as SharedFields['source'] })}
          >
            <option value="search">{t('source_search')}</option>
            <option value="rss">{t('source_rss')}</option>
            <option value="both">{t('source_both')}</option>
          </Select>
        </Field>
        <Field label={t('musicSubscriptionInterval')}>
          <Input
            type="number"
            min={5}
            max={525600}
            step={1}
            value={config.interval_minutes?.toString() ?? ''}
            placeholder={t('musicSubscriptionInherited')}
            onChange={(event) => change({ interval_minutes: finiteNumber(event.currentTarget.valueAsNumber) })}
          />
        </Field>
        {config.source !== 'search' && <p className="music-editor-hint">{t('musicSubscriptionScheduleHint')}</p>}
      </div>
      {!recording && (
        <Field label={t('musicServerPolicy')} hint={t('musicServerPolicyHint')}>
          <Select
            value={config.server_policy ?? 'ignore'}
            onChange={(_, { value }) => change({ server_policy: value as MusicSubscriptionConfig['server_policy'] })}
          >
            {(['album', 'edition', 'ignore'] as const).map((value) => (
              <option key={value} value={value}>
                {t(`musicServerPolicy_${value}`)}
              </option>
            ))}
          </Select>
        </Field>
      )}
      <div className="music-editor-grid">
        <Field label={t('musicSubscriptionSeeders')}>
          <Input
            key={editorKey}
            type="number"
            min={0}
            max={4294967295}
            step={1}
            defaultValue={String(config.min_seeders)}
            required
            onChange={(event) => {
              const min_seeders = finiteNumber(event.currentTarget.valueAsNumber)
              if (min_seeders != null) change({ min_seeders })
            }}
          />
        </Field>
        <Field label={t('musicSubscriptionTextMode')}>
          <Select
            value={config.text_match_mode}
            onChange={(_, { value }) => change({ text_match_mode: value === 'regex' ? 'regex' : 'terms' })}
          >
            <option value="terms">{t('musicSubscriptionTerms')}</option>
            <option value="regex">{t('musicSubscriptionRegex')}</option>
          </Select>
        </Field>
        <Field label={t('musicSubscriptionRequired')}>
          <Input value={config.required} maxLength={2000} onChange={(_, { value }) => change({ required: value })} />
        </Field>
        <Field label={t('musicSubscriptionExcluded')}>
          <Input value={config.excluded} maxLength={2000} onChange={(_, { value }) => change({ excluded: value })} />
        </Field>
      </div>
      <Checkbox
        checked={config.allow_upgrades}
        label={t('musicSubscriptionUpgrades')}
        onChange={(_, { checked }) => change({ allow_upgrades: checked === true })}
      />
      {config.allow_upgrades && (
        <Field
          label={t('musicSubscriptionUpgradeScore')}
          hint={t(recording ? 'recordingSubscriptionUpgradeHint' : 'musicSubscriptionUpgradeHint')}
        >
          <Input
            type="number"
            min={1}
            max={100}
            step={1}
            value={config.upgrade_until_score?.toString() ?? ''}
            onChange={(event) => change({ upgrade_until_score: finiteNumber(event.currentTarget.valueAsNumber) })}
          />
        </Field>
      )}
    </div>
  )
}

function finiteNumber(value: number) {
  return Number.isFinite(value) ? value : null
}

export function SubscriptionSave({
  saving,
  stale,
  error,
  cancel,
  t,
}: {
  saving: boolean
  stale: boolean
  error: string
  cancel: () => void
  t: TranslateMusic
}) {
  return (
    <div className="music-editor-footer">
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      <div className="music-subscription-actions">
        <Button disabled={saving} onClick={cancel}>
          {t('cancel')}
        </Button>
        <Button
          type="submit"
          appearance="primary"
          icon={saving ? <Spinner size="extra-tiny" /> : <CheckmarkRegular />}
          disabled={stale || saving}
        >
          {t('save')}
        </Button>
      </div>
    </div>
  )
}
