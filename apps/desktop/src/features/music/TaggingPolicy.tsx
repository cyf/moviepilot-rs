import { Button, Field, Input, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { DocumentEditRegular } from '@fluentui/react-icons'
import type { MusicTaggingCoverSource, MusicTagPolicy } from '@/shared/api/generated'
import type { TranslateMusic } from './DetailControls'
import './tagging-policy.css'

const policies: MusicTagPolicy[] = ['skip', 'missing_only', 'overwrite']

export function TaggingFields({
  textPolicy,
  coverPolicy,
  coverSource,
  coverPath,
  coverUrl,
  coverValid,
  canPreview,
  setText,
  setCover,
  setSource,
  setPath,
  t,
}: {
  textPolicy: MusicTagPolicy
  coverPolicy: MusicTagPolicy
  coverSource: MusicTaggingCoverSource
  coverPath: string
  coverUrl: string | null
  coverValid: boolean
  canPreview: boolean
  setText: (value: MusicTagPolicy) => void
  setCover: (value: MusicTagPolicy) => void
  setSource: (value: MusicTaggingCoverSource) => void
  setPath: (value: string) => void
  t: TranslateMusic
}) {
  const title = t('musicTaggingPolicies')
  const options = policies.map((policy) => (
    <option key={policy} value={policy}>
      {t(`musicTaggingPolicy_${policy}`)}
    </option>
  ))
  return (
    <section className="tagging-fields" aria-label={title}>
      <h3>{title}</h3>
      <div className="tagging-fields-grid">
        <Field label={t('musicTaggingTextPolicy')}>
          <Select value={textPolicy} onChange={(_, { value }) => setText(value as MusicTagPolicy)}>
            {options}
          </Select>
        </Field>
        <Field label={t('musicTaggingCoverPolicy')}>
          <Select value={coverPolicy} onChange={(_, { value }) => setCover(value as MusicTagPolicy)}>
            {options}
          </Select>
        </Field>
      </div>
      <Field
        label={t('musicTaggingCoverSource')}
        hint={coverPolicy === 'skip' ? undefined : t(`musicTaggingCoverSourceHint_${coverSource}`)}
      >
        <Select
          value={coverSource}
          disabled={coverPolicy === 'skip'}
          onChange={(_, { value }) => setSource(value === 'release' ? 'release' : 'local')}
        >
          <option value="local">{t('musicTaggingCoverSource_local')}</option>
          <option value="release">{t('musicTaggingCoverSource_release')}</option>
        </Select>
      </Field>
      {coverSource === 'local' && (
        <Field
          label={t('musicTaggingCoverPath')}
          hint={coverPolicy === 'skip' ? undefined : t('musicTaggingCoverHint')}
        >
          <Input
            value={coverPath}
            maxLength={4096}
            autoComplete="off"
            spellCheck={false}
            aria-invalid={!coverValid}
            disabled={coverPolicy === 'skip'}
            onChange={(_, { value }) => setPath(value)}
          />
        </Field>
      )}
      {coverSource === 'release' && coverPolicy !== 'skip' && coverUrl && (
        <div className="tagging-cover-source">
          <strong>{t('musicTaggingCoverArchiveReady')}</strong>
          <p>{coverUrl}</p>
        </div>
      )}
      {!coverValid && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>
            {t(coverSource === 'release' ? 'musicTaggingCoverArchiveSelectEdition' : 'musicTaggingCoverAbsolute')}
          </MessageBarBody>
        </MessageBar>
      )}
      <Button type="submit" appearance="primary" icon={<DocumentEditRegular />} disabled={!canPreview}>
        {t('musicTaggingPreview')}
      </Button>
    </section>
  )
}
