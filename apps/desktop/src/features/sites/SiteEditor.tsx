import { Button, Checkbox, Field, Input, Select } from '@fluentui/react-components'
import { DownloaderTarget } from '@/features/downloads/DestinationFields'
import type { DownloaderConnections, NexusAccountTemplate, SiteConfig, SiteKind } from '@/shared/api/generated'
import { SiteDialog, SiteError, type SiteTranslate } from './SiteDialog'

const urlExamples: Partial<Record<SiteKind, string>> = {
  mtorrent: 'https://api.m-team.cc',
  sunnypt: 'https://api.sunnypt.top/api/v1/mp',
  milkie: 'https://milkie.cc',
  yema: 'https://www.yemapt.org',
  hddolby: 'https://www.hddolby.com',
  rousi: 'https://rousi.pro',
  tnode: 'https://pt.example',
}
const numberText = (value: number) => (Number.isNaN(value) ? '' : String(value))

export function SiteEditor({
  draft,
  names,
  hint,
  apiUrl,
  apiKey,
  messagesDisabled,
  pagesDisabled,
  busy,
  error,
  credential,
  savedCredential,
  clearCredential,
  downloaders,
  downloaderFailure,
  loadDownloaders,
  change,
  changeCredential,
  changeClear,
  close,
  save,
  t,
}: {
  draft: SiteConfig
  names: Readonly<Record<SiteKind, string>>
  hint: string
  apiUrl: boolean
  apiKey: boolean
  messagesDisabled: boolean
  pagesDisabled: boolean
  busy: boolean
  error: string
  credential: string
  savedCredential: boolean
  clearCredential: boolean
  downloaders: DownloaderConnections['instances']
  downloaderFailure: unknown
  loadDownloaders: () => void
  change: (patch: Partial<SiteConfig>) => void
  changeCredential: (value: string) => void
  changeClear: (value: boolean) => void
  close: () => void
  save: () => void
  t: SiteTranslate
}) {
  const number = (value: string) => (value === '' ? Number.NaN : Number(value))
  return (
    <SiteDialog
      title={t(draft.id ? 'siteEditTitle' : 'siteAdd')}
      busy={busy}
      close={close}
      submit={save}
      t={t}
      actions={
        <>
          <Button type="button" disabled={busy} onClick={close}>
            {t('cancel')}
          </Button>
          <Button type="submit" appearance="primary" disabled={busy}>
            {t(busy ? 'saving' : 'save')}
          </Button>
        </>
      }
    >
      {error && <SiteError>{error}</SiteError>}
      <fieldset className="site-editor-fields" disabled={busy}>
        <div className="site-field-grid">
          <Field label={t('siteName')}>
            <Input value={draft.name} maxLength={160} required onChange={(_, { value }) => change({ name: value })} />
          </Field>
          <Field label={t('siteType')}>
            <Select value={draft.kind} onChange={(_, { value }) => change({ kind: value as SiteKind })}>
              {Object.entries(names).map(([id, name]) => (
                <option key={id} value={id}>
                  {name}
                </option>
              ))}
            </Select>
          </Field>
        </div>
        <Field label={t(apiUrl ? 'siteApiUrl' : 'serviceUrl')} hint={hint}>
          <Input
            type="url"
            value={draft.url}
            placeholder={urlExamples[draft.kind] ?? 'https://tracker.example'}
            required
            maxLength={2048}
            onChange={(_, { value }) => change({ url: value })}
          />
        </Field>
        <Field
          label={t(apiKey ? 'apiKey' : 'siteCookie')}
          hint={savedCredential ? t('siteCredentialEditHint') : undefined}
        >
          <Input
            key={draft.kind}
            type="password"
            autoComplete="new-password"
            value={credential}
            disabled={clearCredential}
            placeholder={savedCredential ? '••••••••' : ''}
            maxLength={16384}
            onChange={(_, { value }) => changeCredential(value)}
          />
        </Field>
        {draft.id && (
          <Checkbox
            checked={clearCredential}
            label={t('siteClearCredential')}
            onChange={(_, { checked }) => changeClear(checked === true)}
          />
        )}
        {draft.kind === 'nexus_php' && (
          <div className="site-field-grid">
            <Field label={t('siteImdbSearchArea')} hint={t('siteImdbSearchAreaHint')}>
              <Input
                type="number"
                value={String(draft.imdb_search_area ?? '')}
                min={0}
                max={100}
                onChange={(_, { value }) => change({ imdb_search_area: value === '' ? null : Number(value) })}
              />
            </Field>
            <Field label={t('siteAccountTemplate')} hint={t('siteAccountTemplateHint')}>
              <Select
                value={draft.account_template}
                onChange={(_, { value }) => change({ account_template: value as NexusAccountTemplate })}
              >
                <option value="auto">{t('siteAccountAuto')}</option>
                <option value="standard">{t('siteAccountStandard')}</option>
                <option value="pterclub">PterClub</option>
                <option value="keepfrds">keepfrds</option>
                <option value="sjtu">{t('siteAccountSjtu')}</option>
                <option value="file_list">FileList</option>
              </Select>
            </Field>
          </div>
        )}
        <DownloaderTarget
          selected={draft.downloader_id ?? null}
          instances={downloaders}
          failure={downloaderFailure}
          hint={t('siteDownloaderHint')}
          change={(id) => change({ downloader_id: id })}
          retry={loadDownloaders}
          t={t}
        />
        <div className="site-field-grid">
          <Field label={t('sitePriority')} hint={t('sitePriorityHint')}>
            <Input
              type="number"
              required
              min={0}
              max={1000}
              value={numberText(draft.priority)}
              onChange={(_, { value }) => change({ priority: number(value) })}
            />
          </Field>
          <Field label={t('siteTimeout')}>
            <Input
              type="number"
              required
              min={3}
              max={60}
              value={numberText(draft.timeout_seconds)}
              onChange={(_, { value }) => change({ timeout_seconds: number(value) })}
            />
          </Field>
          <Field label={t('sitePages')}>
            <Input
              type="number"
              required
              min={1}
              max={5}
              disabled={pagesDisabled}
              value={numberText(draft.max_pages)}
              onChange={(_, { value }) => change({ max_pages: number(value) })}
            />
          </Field>
          <Field label={t('siteUserAgent')}>
            <Input
              value={draft.user_agent}
              maxLength={512}
              onChange={(_, { value }) => change({ user_agent: value })}
            />
          </Field>
        </div>
        <Field hint={t('siteRatioWarningHint')}>
          <Checkbox
            checked={draft.warn_low_ratio}
            label={t('siteRatioWarning')}
            onChange={(_, { checked }) => change({ warn_low_ratio: checked === true })}
          />
        </Field>
        <Field hint={t(messagesDisabled ? 'errorSiteMessagesUnsupported' : 'siteCollectMessagesHint')}>
          <Checkbox
            checked={draft.collect_messages}
            disabled={messagesDisabled}
            label={t('siteCollectMessages')}
            onChange={(_, { checked }) => change({ collect_messages: checked === true })}
          />
        </Field>
        <Checkbox
          checked={draft.enabled}
          label={t('siteEnabled')}
          onChange={(_, { checked }) => change({ enabled: checked === true })}
        />
      </fieldset>
    </SiteDialog>
  )
}
