import { Badge, Button, Checkbox, Field, Input } from '@fluentui/react-components'
import { useId } from 'react'
import { errorMessage } from '@/shared/api/client'
import type { ScrapeBatch, ScrapeEntry, ScrapePlan, ScrapeResult } from '@/shared/api/generated'
import { en, type TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import { BatchFeedback, SelectionLabel, type Translate } from './LibraryBatch'
import { LibraryReview } from './LibraryReview'

export type ScrapeOptions = {
  nfo: boolean
  artwork: boolean
  replaceExisting: boolean
  allSeasonArtwork: boolean
}

export function ScrapeOptionsFields({
  options,
  busy,
  showSeasonArtwork,
  seasonArtworkDisabled,
  change,
  t,
}: {
  options: ScrapeOptions
  busy: boolean
  showSeasonArtwork: boolean
  seasonArtworkDisabled?: boolean
  change: (key: keyof ScrapeOptions, value: boolean) => void
  t: Translate
}) {
  return (
    <div className="library-scrape-options">
      <Checkbox
        label={t('scrapeNfo')}
        checked={options.nfo}
        disabled={busy}
        onChange={(_, data) => change('nfo', data.checked === true)}
      />
      <Checkbox
        label={t('scrapeArtwork')}
        checked={options.artwork}
        disabled={busy}
        onChange={(_, data) => change('artwork', data.checked === true)}
      />
      <Checkbox
        label={t('scrapeReplaceExisting')}
        checked={options.replaceExisting}
        disabled={busy}
        onChange={(_, data) => change('replaceExisting', data.checked === true)}
      />
      {showSeasonArtwork && (
        <Checkbox
          label={t('scrapeAllSeasonArtwork')}
          checked={options.allSeasonArtwork}
          disabled={busy || seasonArtworkDisabled}
          onChange={(_, data) => change('allSeasonArtwork', data.checked === true)}
        />
      )}
    </div>
  )
}

function SidecarList({ entries, result, t }: { entries: ScrapeEntry[]; result?: ScrapeResult | null; t: Translate }) {
  return (
    <ul className="library-sidecars">
      {entries.map((entry) => {
        const disposition = result?.created.includes(entry.path) ? 'written' : entry.disposition
        const kind = `sidecar_${entry.kind}` as TranslationKey
        return (
          <li className="library-review-entry" key={entry.id}>
            <div className="library-sidecar-title">
              <strong>{Object.hasOwn(en, kind) ? t(kind) : entry.kind}</strong>
              <Badge appearance="tint" color={disposition === 'replace' ? 'warning' : 'subtle'}>
                {t(`sidecar_${disposition}`)}
              </Badge>
            </div>
            <p className="library-review-muted">{entry.path}</p>
            {entry.backup_path && (
              <p className="library-review-muted">{t('scrapeBackupPath', { path: entry.backup_path })}</p>
            )}
            {entry.nfo_text && (
              <details>
                <summary>{t('previewNfo')}</summary>
                <pre>{entry.nfo_text}</pre>
              </details>
            )}
            {entry.image_url && <p className="library-review-muted">{entry.image_url}</p>}
          </li>
        )
      })}
    </ul>
  )
}

function resultText(result: ScrapeResult, t: Translate) {
  return t('scrapeResult', {
    created: result.created.length,
    replaced: result.replaced?.length ?? 0,
    preserved: result.preserved.length,
  })
}

export function ScrapeReview({
  title,
  source,
  plan,
  result,
  busy,
  error,
  running,
  hasItem,
  series,
  options,
  includeSeries,
  seriesRoot,
  setOption,
  setIncludeSeries,
  setSeriesRoot,
  preview,
  execute,
  discard,
  cancel,
  close,
  t,
}: {
  title: string
  source: string
  plan: ScrapePlan | null
  result: ScrapeResult | null
  busy: boolean
  error: string
  running: boolean
  hasItem: boolean
  series: boolean
  options: ScrapeOptions
  includeSeries: boolean
  seriesRoot: string
  setOption: (key: keyof ScrapeOptions, value: boolean) => void
  setIncludeSeries: (value: boolean) => void
  setSeriesRoot: (value: string) => void
  preview: () => void
  execute: () => void
  discard: () => void
  cancel: () => void
  close: () => void
  t: Translate
}) {
  const formId = useId()
  return (
    <LibraryReview
      title={t('scrapeMetadata')}
      busy={busy}
      close={close}
      actions={
        <>
          {running && busy && (
            <Button appearance="subtle" onClick={cancel}>
              {t('cancelJob')}
            </Button>
          )}
          <Button disabledFocusable={busy} onClick={close}>
            {t(plan || result ? 'close' : 'cancel')}
          </Button>
          {!result &&
            (plan ? (
              <>
                <Button appearance="subtle" disabled={busy} onClick={discard}>
                  {t(hasItem ? 'newScrapePreview' : 'discardScrape')}
                </Button>
                <Button appearance="primary" disabledFocusable={busy} onClick={execute}>
                  {busy ? t('working') : t('confirmSidecars')}
                </Button>
              </>
            ) : (
              <Button
                appearance="primary"
                type="submit"
                form={formId}
                disabledFocusable={busy}
                disabled={!options.nfo && !options.artwork}
              >
                {busy ? t('working') : t('previewSidecars')}
              </Button>
            ))}
        </>
      }
    >
      <div>
        <h3>{title}</h3>
        <p className="library-review-muted">{source}</p>
      </div>
      <BatchFeedback error={error} success={result ? t('scrapeSuccess') : undefined} />
      {result ? (
        <>
          <p>{resultText(result, t)}</p>
          <ul className="library-sidecars">
            {(
              [
                ['sidecar_written', result.created],
                ['sidecar_replace', result.replaced ?? []],
                ['sidecar_preserve', result.preserved],
              ] as const
            ).flatMap(([label, paths]) =>
              paths.map((path) => (
                <li className="library-review-entry" key={`${label}-${path}`}>
                  <strong>{t(label)}</strong>
                  <p className="library-review-muted">{path}</p>
                </li>
              )),
            )}
          </ul>
        </>
      ) : plan ? (
        <>
          <p className="library-review-muted">
            {t('metadataLanguage')}: {plan.language === 'zh-Hans' ? '简体中文' : 'English'}
          </p>
          <SidecarList entries={plan.entries} t={t} />
        </>
      ) : (
        <form
          id={formId}
          className="library-scrape-options"
          onSubmit={(event) => {
            event.preventDefault()
            preview()
          }}
        >
          <ScrapeOptionsFields
            options={options}
            busy={busy}
            showSeasonArtwork={series}
            seasonArtworkDisabled={!seriesRoot || !includeSeries}
            change={setOption}
            t={t}
          />
          {series && (
            <>
              <Checkbox
                label={t('scrapeSeries')}
                checked={includeSeries}
                disabled={busy}
                onChange={(_, data) => setIncludeSeries(data.checked === true)}
              />
              {includeSeries && (
                <Field label={t('scrapeSeriesRoot')} hint={t('scrapeSeriesHint')}>
                  <Input
                    value={seriesRoot}
                    disabled={busy}
                    required
                    onChange={(_, data) => setSeriesRoot(data.value)}
                  />
                </Field>
              )}
            </>
          )}
        </form>
      )}
    </LibraryReview>
  )
}

export function ScrapeBatchReview({
  batch,
  approved,
  approve,
  busy,
  error,
  close,
  execute,
  jobs,
  cancel,
  t,
}: {
  batch: ScrapeBatch
  approved: string[]
  approve: (id: string, value: boolean) => void
  busy: boolean
  error: string
  close: () => void
  execute: () => void
  jobs: string[]
  cancel: (id: string) => void
  t: Translate
}) {
  const locked = !!batch.selected_item_ids
  return (
    <LibraryReview
      title={t('batchScrapeReview')}
      busy={busy}
      close={close}
      actions={
        <>
          {jobs.map((id) => (
            <Button key={id} appearance="subtle" onClick={() => cancel(id)}>
              {t('cancelJob')}
            </Button>
          ))}
          <Button disabledFocusable={busy} onClick={close}>
            {t('close')}
          </Button>
          {!batch.completed_at && (
            <Button appearance="primary" disabledFocusable={busy} disabled={!approved.length} onClick={execute}>
              {busy
                ? t('working')
                : locked
                  ? t('batchScrapeResume')
                  : t('batchScrapeConfirm', { count: approved.length })}
            </Button>
          )}
        </>
      }
    >
      <div className="library-review-muted">
        <p>{displayPath(batch.root)}</p>
        <p>
          {t('metadataLanguage')}: {batch.language === 'zh-Hans' ? '简体中文' : 'English'}
        </p>
      </div>
      <BatchFeedback error={error} success={batch.completed_at ? t('batchScrapeDone') : undefined} />
      {!batch.completed_at && locked && (
        <p role="status" className="library-review-warning">
          {t('batchScrapeNeedsReview')}
        </p>
      )}
      {locked && <p className="library-review-muted">{t('batchScrapeLocked')}</p>}
      <div>
        {batch.entries.map((entry) => (
          <article className="library-review-entry library-batch-entry" key={entry.item_id}>
            <Checkbox
              label={<SelectionLabel title={entry.title || entry.item_id} path={entry.source} />}
              checked={approved.includes(entry.item_id)}
              disabled={busy || !entry.plan || locked}
              onChange={(_, data) => approve(entry.item_id, data.checked === true)}
            />
            <div className="library-entry-fields">
              {entry.error && (
                <p className="library-review-error">
                  {entry.error.code === 'collision' ? t('batchScrapeDestinationChanged') : errorMessage(entry.error)}
                </p>
              )}
              {entry.result && <p className="library-review-muted">{resultText(entry.result, t)}</p>}
              {entry.plan && <SidecarList entries={entry.plan.entries} result={entry.result} t={t} />}
            </div>
          </article>
        ))}
      </div>
    </LibraryReview>
  )
}
