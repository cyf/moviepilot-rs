import { Button, Checkbox, Field, Input, Spinner, Textarea } from '@fluentui/react-components'
import { ArrowSyncRegular, CloudArrowDownRegular } from '@fluentui/react-icons'
import type { CookieCloudConfig, CookieCloudPreview, CookieCloudState, Site } from '@/shared/api/generated'
import { SiteDialog, SiteError, type SiteTranslate } from './SiteDialog'

function CookieCloudReview({
  preview,
  selected,
  busy,
  dirty,
  error,
  choose,
  apply,
  discard,
  t,
}: {
  preview: CookieCloudPreview
  selected: string[]
  busy: boolean
  dirty: boolean
  error: string
  choose: (id: string, selected: boolean) => void
  apply: () => void
  discard: () => void
  t: SiteTranslate
}) {
  return (
    <SiteDialog
      title={t('cookiecloudReview')}
      busy={busy}
      close={discard}
      t={t}
      actions={
        <>
          <Button disabled={busy} onClick={discard}>
            {t('cookiecloudDiscard')}
          </Button>
          <Button appearance="primary" disabled={busy || !selected.length || dirty} onClick={apply}>
            {t('cookiecloudApply')}
          </Button>
        </>
      }
    >
      {error && <SiteError>{error}</SiteError>}
      <p className="site-secondary">{t('cookiecloudReviewHint')}</p>
      {!preview.entries.some(({ state }) => state === 'ready' || state === 'new_site') && (
        <p>{t('cookiecloudNoUpdates')}</p>
      )}
      <ul className="cookiecloud-review">
        {preview.entries.map((entry) => (
          <li key={entry.site_id} className="cookiecloud-entry">
            <div>
              {entry.state === 'ready' || entry.state === 'new_site' ? (
                <Checkbox
                  checked={selected.includes(entry.site_id)}
                  disabled={busy}
                  label={entry.name}
                  input={{
                    'aria-label': t(entry.state === 'new_site' ? 'cookiecloudAdd' : 'cookiecloudSelect', {
                      name: entry.name,
                    }),
                  }}
                  onChange={(_, { checked }) => choose(entry.site_id, checked === true)}
                />
              ) : (
                <strong>{entry.name}</strong>
              )}
              <p className="site-secondary">{entry.host}</p>
            </div>
            <div>
              <span>{t(`cookiecloudEntry_${entry.state}`)}</span>
              {!!entry.cookie_count && (
                <p className="site-secondary">{t('cookiecloudCount', { count: entry.cookie_count })}</p>
              )}
            </div>
          </li>
        ))}
      </ul>
    </SiteDialog>
  )
}

export function CookieCloud({
  state,
  draft,
  userKey,
  password,
  excludedText,
  clear,
  dirty,
  busy,
  active,
  desktop,
  error,
  notice,
  lastError,
  candidates,
  eligible,
  partial,
  preview,
  selected,
  date,
  change,
  changeKey,
  changePassword,
  changeClear,
  changeExcluded,
  choose,
  reload,
  save,
  start,
  cancel,
  discard,
  apply,
  t,
}: {
  state: CookieCloudState | null
  draft: CookieCloudConfig | null
  userKey: string
  password: string
  excludedText: string
  clear: boolean
  dirty: boolean
  busy: boolean
  active: boolean
  desktop: boolean
  error: string
  notice: string
  lastError: string
  candidates: string
  eligible: Site[]
  partial: boolean
  preview: CookieCloudPreview | null
  selected: string[]
  date: (utc: string) => string
  change: (patch: Partial<CookieCloudConfig>) => void
  changeKey: (value: string) => void
  changePassword: (value: string) => void
  changeClear: (value: boolean) => void
  changeExcluded: (value: string) => void
  choose: (id: string, selected: boolean) => void
  reload: () => void
  save: () => void
  start: () => void
  cancel: () => void
  discard: () => void
  apply: () => void
  t: SiteTranslate
}) {
  const disabled = busy || active || !desktop
  return (
    <section className="cookiecloud-view" aria-label={t('cookiecloud')}>
      <header className="site-stats-heading">
        <div>
          <h2>{t('cookiecloud')}</h2>
          <p className="site-secondary">{t('cookiecloudHint')}</p>
        </div>
        <Button size="small" appearance="subtle" disabled={disabled} icon={<ArrowSyncRegular />} onClick={reload}>
          {t('cookiecloudReload')}
        </Button>
      </header>
      {error && !preview && <SiteError>{error}</SiteError>}
      {notice && <p role="status">{notice}</p>}
      {candidates && <p role="status">{candidates}</p>}
      {state && draft && (
        <form
          className="site-editor-fields cookiecloud-form"
          onSubmit={(event) => {
            event.preventDefault()
            save()
          }}
        >
          <fieldset className="site-editor-fields" disabled={disabled}>
            <Field label={t('cookiecloudUrl')}>
              <Input
                type="url"
                value={draft.url}
                maxLength={2048}
                placeholder="https://cookiecloud.example"
                onChange={(_, { value }) => change({ url: value })}
              />
            </Field>
            <div className="site-field-grid">
              <Field label={t('cookiecloudKey')}>
                <Input
                  type="password"
                  autoComplete="new-password"
                  value={userKey}
                  disabled={clear}
                  placeholder={state.credentials_saved ? '••••••••' : ''}
                  maxLength={128}
                  onChange={(_, { value }) => changeKey(value)}
                />
              </Field>
              <Field label={t('cookiecloudPassword')}>
                <Input
                  type="password"
                  autoComplete="new-password"
                  value={password}
                  disabled={clear}
                  placeholder={state.credentials_saved ? '••••••••' : ''}
                  maxLength={1024}
                  onChange={(_, { value }) => changePassword(value)}
                />
              </Field>
            </div>
            {state.credentials_saved && (
              <Checkbox
                checked={clear}
                label={t('cookiecloudClear')}
                onChange={(_, { checked }) => changeClear(checked === true)}
              />
            )}
            <p className="site-secondary">{t('cookiecloudCredentialsHint')}</p>
            <fieldset className="site-stats-targets cookiecloud-sites">
              <legend>{t('cookiecloudSites')}</legend>
              {eligible.map(({ config }) => (
                <Checkbox
                  key={config.id}
                  checked={draft.site_ids.includes(config.id)}
                  label={config.enabled ? config.name : `${config.name} (${t('cookiecloudEntry_disabled')})`}
                  onChange={(_, { checked }) =>
                    change({
                      site_ids:
                        checked === true
                          ? [...draft.site_ids, config.id]
                          : draft.site_ids.filter((id) => id !== config.id),
                    })
                  }
                />
              ))}
              {!eligible.length && <p className="site-secondary">{t('cookiecloudNoSites')}</p>}
            </fieldset>
            <Field label={t('cookiecloudExcluded')} hint={t('cookiecloudExcludedHint')}>
              <Textarea
                value={excludedText}
                rows={2}
                resize="vertical"
                maxLength={16384}
                onChange={(_, { value }) => changeExcluded(value)}
              />
            </Field>
            <div className="site-field-grid">
              <Field label={t('cookiecloudInterval')}>
                <Input
                  type="number"
                  required
                  min={5}
                  max={10080}
                  value={Number.isNaN(draft.interval_minutes) ? '' : String(draft.interval_minutes)}
                  onChange={(_, { value }) => change({ interval_minutes: value ? Number(value) : Number.NaN })}
                />
              </Field>
              <Field label={t('cookiecloudTimeout')}>
                <Input
                  type="number"
                  required
                  min={3}
                  max={60}
                  value={Number.isNaN(draft.timeout_seconds) ? '' : String(draft.timeout_seconds)}
                  onChange={(_, { value }) => change({ timeout_seconds: value ? Number(value) : Number.NaN })}
                />
              </Field>
            </div>
            <Checkbox
              checked={draft.enabled}
              label={t('cookiecloudAutomatic')}
              onChange={(_, { checked }) => change({ enabled: checked === true })}
            />
          </fieldset>
          <div className="site-row-actions">
            <Button type="submit" disabled={disabled || !dirty || partial}>
              {t('cookiecloudSave')}
            </Button>
            <Button
              type="button"
              appearance="primary"
              icon={<CloudArrowDownRegular />}
              disabled={disabled || dirty || !state.credentials_saved || !state.config.url}
              onClick={start}
            >
              {t('cookiecloudPreview')}
            </Button>
            {active && (
              <Button type="button" appearance="subtle" disabled={busy} onClick={cancel}>
                {t('cancelJob')}
              </Button>
            )}
          </div>
          {dirty && <p className="site-secondary">{t('cookiecloudSaveFirst')}</p>}
          {active && (
            <div role="status">
              <Spinner size="tiny" label={t('cookiecloudRunning')} />
            </div>
          )}
          <div className="site-secondary">
            {state.last_attempt_at && <p>{t('cookiecloudLastAttempt', { date: date(state.last_attempt_at) })}</p>}
            {state.last_success_at && <p>{t('cookiecloudLastSuccess', { date: date(state.last_success_at) })}</p>}
            {lastError && lastError !== error && <p>{lastError}</p>}
            {state.last_result && !notice && (
              <p>{t('cookiecloudUpdated', { count: state.last_result.updated_site_ids.length })}</p>
            )}
          </div>
        </form>
      )}
      {preview && (
        <CookieCloudReview
          preview={preview}
          selected={selected}
          busy={busy}
          dirty={dirty}
          error={error}
          choose={choose}
          apply={apply}
          discard={discard}
          t={t}
        />
      )}
    </section>
  )
}
