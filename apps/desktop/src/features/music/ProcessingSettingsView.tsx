import {
  Button,
  Checkbox,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Select,
  Spinner,
  Textarea,
} from '@fluentui/react-components'
import { ArrowClockwiseRegular, SaveRegular } from '@fluentui/react-icons'
import type { MusicProcessingPolicy, MusicTagPolicy } from '@/shared/api/generated'
import { displayPath } from '@/shared/path'
import type { TranslateMusic } from './DetailControls'
import './processing-settings.css'

export function ProcessingSettingsView({
  policy,
  revision,
  roots,
  setRoots,
  update,
  tagPolicies,
  enabling,
  approved,
  setApproved,
  notice,
  error,
  canSave,
  saving,
  loading,
  save,
  reload,
  t,
}: {
  policy: MusicProcessingPolicy | null
  revision: string
  roots: string
  setRoots: (roots: string) => void
  update: (values: Partial<MusicProcessingPolicy>) => void
  tagPolicies: readonly MusicTagPolicy[]
  enabling: boolean
  approved: boolean
  setApproved: (approved: boolean) => void
  notice: string
  error: string
  canSave: boolean
  saving: boolean
  loading: boolean
  save: () => void
  reload: () => void
  t: TranslateMusic
}) {
  if (!policy && !error) return null
  return (
    <section className="processing-settings music-processing-settings" aria-label={t('musicProcessing')}>
      <div className="recognition-heading">
        <h2>{t('musicProcessing')}</h2>
        {revision && (
          <p className="helper music-processing-revision">
            {t('musicProcessingPolicyRevision')} · <code>{revision}</code>
          </p>
        )}
      </div>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {policy && (
        <>
          <div className="processing-settings-row">
            <Checkbox
              checked={policy.enabled}
              onChange={(_, data) => update({ enabled: data.checked === true })}
              label={t('musicProcessingEnabled')}
            />
          </div>
          <div className="processing-settings-row">
            <Field label={t('musicProcessingRoots')} hint={t('musicProcessingRootsHint')}>
              <Textarea
                value={roots}
                rows={3}
                maxLength={32768}
                spellCheck={false}
                resize="vertical"
                onChange={(_, data) => setRoots(data.value)}
              />
            </Field>
            <Field label={t('musicProcessingDestination')} hint={t('musicProcessingDestinationHint')}>
              <Input
                value={displayPath(policy.destination_root)}
                maxLength={4096}
                spellCheck={false}
                onChange={(_, data) => update({ destination_root: data.value })}
              />
            </Field>
          </div>
          <div className="processing-settings-row">
            <Field label={t('musicProcessingTemplate')} hint={t('musicProcessingTemplateHint')}>
              <Textarea
                value={policy.template}
                rows={2}
                maxLength={4096}
                spellCheck={false}
                resize="vertical"
                onChange={(_, data) => update({ template: data.value })}
              />
            </Field>
            <Field label={t('musicProcessingTagPolicy')}>
              <Select
                value={policy.tag_policy}
                onChange={(_, data) => update({ tag_policy: data.value as MusicTagPolicy })}
              >
                {tagPolicies.map((policy) => (
                  <option key={policy} value={policy}>
                    {t(`musicProcessingTag_${policy}`)}
                  </option>
                ))}
              </Select>
            </Field>
            <div className="processing-settings-toggles">
              <Checkbox
                label={t('musicProcessingCompanions')}
                checked={policy.include_companions}
                onChange={(_, data) => update({ include_companions: data.checked === true })}
              />
              <Checkbox
                label={t('musicProcessingRefreshServers')}
                checked={policy.refresh_media_servers}
                onChange={(_, data) => update({ refresh_media_servers: data.checked === true })}
              />
            </div>
          </div>
          {enabling && (
            <div className="processing-settings-row">
              <p>{t('musicProcessingAuthorization')}</p>
              <Checkbox
                label={t('musicProcessingApproveEnable')}
                checked={approved}
                onChange={(_, data) => setApproved(data.checked === true)}
              />
            </div>
          )}
        </>
      )}
      <div className="processing-settings-actions">
        {policy && (
          <Button
            appearance="primary"
            icon={saving ? <Spinner size="tiny" /> : <SaveRegular />}
            disabled={!canSave}
            onClick={save}
          >
            {t('musicProcessingSave')}
          </Button>
        )}
        <Button icon={<ArrowClockwiseRegular />} disabled={saving || loading} onClick={reload}>
          {t('musicProcessingReloadPolicy')}
        </Button>
      </div>
      {notice && (
        <MessageBar intent="success" role="status">
          <MessageBarBody>{notice}</MessageBarBody>
        </MessageBar>
      )}
    </section>
  )
}
