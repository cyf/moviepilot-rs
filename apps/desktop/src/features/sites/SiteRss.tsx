import { Button, Checkbox, Field, Input, Spinner } from '@fluentui/react-components'
import { RssRegular } from '@fluentui/react-icons'
import type { SiteRssOptions, SiteRssPreview } from '@/shared/api/generated'
import { SiteDialog, SiteError, type SiteTranslate } from './SiteDialog'

export function SiteRss({
  disabled,
  busy,
  active,
  open,
  title,
  hint,
  preview,
  options,
  error,
  notice,
  change,
  start,
  cancel,
  close,
  save,
  t,
}: {
  disabled: boolean
  busy: boolean
  active: boolean
  open: boolean
  title: string
  hint: string
  preview: SiteRssPreview | null
  options: SiteRssOptions
  error: string
  notice: string
  change: (patch: Partial<SiteRssOptions>) => void
  start: () => void
  cancel: () => void
  close: () => void
  save: () => void
  t: SiteTranslate
}) {
  return (
    <>
      <Button size="small" icon={<RssRegular />} disabled={disabled || busy || active} onClick={start}>
        {t('siteRssGenerate')}
      </Button>
      {error && !open && (
        <div className="site-row-feedback">
          <SiteError>{error}</SiteError>
        </div>
      )}
      {notice && (
        <p className="site-row-feedback" role="status">
          {notice}
        </p>
      )}
      {open && (
        <SiteDialog
          title={title}
          busy={busy || active}
          close={close}
          submit={save}
          t={t}
          actions={
            <>
              <Button
                type="button"
                disabledFocusable={busy}
                onClick={() => {
                  if (!busy) (active ? cancel : close)()
                }}
              >
                {t(active ? 'cancelJob' : 'siteRssDiscard')}
              </Button>
              {preview && (
                <Button type="submit" appearance="primary" disabled={busy || !options.name.trim()}>
                  {t('siteRssSave')}
                </Button>
              )}
            </>
          }
        >
          {active && (
            <>
              <div role="status">
                <Spinner size="tiny" label={t('siteRssRunning')} />
              </div>
              <p className="site-secondary">{hint}</p>
            </>
          )}
          {error && <SiteError>{error}</SiteError>}
          {preview && (
            <>
              <p>{preview.item_count ? t('siteRssCount', { count: preview.item_count }) : t('siteRssEmpty')}</p>
              {!!preview.samples.length && (
                <ul className="site-rss-samples">
                  {preview.samples.map((sample, index) => (
                    <li key={index}>{sample}</li>
                  ))}
                </ul>
              )}
              {preview.existing_feed && <p>{t('siteRssReplacing', { name: preview.existing_feed.name })}</p>}
              <p className="site-secondary">{t('siteRssPrivate')}</p>
              <fieldset className="site-editor-fields" disabled={busy}>
                <div className="site-field-grid">
                  <Field label={t('siteRssName')}>
                    <Input
                      value={options.name}
                      maxLength={160}
                      required
                      onChange={(_, { value }) => change({ name: value })}
                    />
                  </Field>
                  <Field label={t('siteRssInterval')}>
                    <Input
                      type="number"
                      min={5}
                      max={10080}
                      required
                      value={Number.isNaN(options.interval_minutes) ? '' : String(options.interval_minutes)}
                      onChange={(_, { value }) => change({ interval_minutes: value ? Number(value) : Number.NaN })}
                    />
                  </Field>
                </div>
                <Field hint={t('siteRssEnableHint')}>
                  <Checkbox
                    checked={options.enabled}
                    label={t('siteRssEnabled')}
                    onChange={(_, { checked }) => change({ enabled: checked === true })}
                  />
                </Field>
              </fieldset>
            </>
          )}
        </SiteDialog>
      )}
    </>
  )
}
