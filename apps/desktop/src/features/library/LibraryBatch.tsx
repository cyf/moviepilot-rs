import { Badge, Button, Checkbox, Input, MessageBar, MessageBarBody } from '@fluentui/react-components'
import { ArrowClockwiseRegular, SearchRegular } from '@fluentui/react-icons'
import type { ReactNode } from 'react'
import type { TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import './library-review.css'

export type Translate = (key: TranslationKey, params?: Record<string, string | number>) => string

export function SelectionLabel({ title, path }: { title: string; path: string }) {
  return (
    <span className="library-selection-label">
      <strong>{title || displayPath(path)}</strong>
      {title && title !== path && <small className="library-review-muted">{displayPath(path)}</small>}
    </span>
  )
}

export function BatchFeedback({ error, success }: { error: string; success?: string }) {
  return (
    <>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {success && (
        <MessageBar intent="success" role="status">
          <MessageBarBody>{success}</MessageBarBody>
        </MessageBar>
      )}
    </>
  )
}

export function LibraryBatch<
  Plan extends { id: string; created_at: string; entries: unknown[] },
  Result extends {
    plan_id: string
    completed_at: string
    items: unknown[]
  },
>({
  labels,
  available,
  busy,
  error,
  query,
  canSelectPage,
  canPreview = true,
  selectionCount,
  page,
  pages,
  plans,
  history,
  jobs,
  children,
  filters,
  options,
  historyRows,
  commands,
  renderHistory,
  date,
  t,
}: {
  labels: {
    title: TranslationKey
    limit: TranslationKey
    reload: TranslationKey
    preview: TranslationKey
    saved: TranslationKey
    review: TranslationKey
    discard: TranslationKey
    history: TranslationKey
    done: TranslationKey
  }
  available: boolean
  busy: boolean
  error: string
  query: string
  canSelectPage: boolean
  canPreview?: boolean
  selectionCount: number
  page: number
  pages: number
  plans: Plan[]
  history: Result[]
  jobs: { id: string; title: string; detail: string; state: string; running: boolean }[]
  children?: ReactNode[]
  filters?: ReactNode
  options?: ReactNode
  historyRows?: ReactNode
  commands: {
    open: () => void
    filter: (value: string) => void
    selectPage: () => void
    clear: () => void
    changePage: (value: number) => void
    load: () => void
    preview: () => void
    review: (plan: Plan) => void
    discard: (plan: Plan) => void
    cancel: (id: string) => void
  }
  renderHistory: (entry: Result) => ReactNode
  date: (value: string) => string
  t: Translate
}) {
  const title = t(labels.title)
  return (
    <section className="library-review-section" aria-label={title}>
      <details
        onToggle={(event) => {
          if (event.target === event.currentTarget && event.currentTarget.open) commands.open()
        }}
      >
        <summary>{title}</summary>
        <div className="library-review-content">
          {!available && (
            <MessageBar>
              <MessageBarBody>{t('errorDesktop')}</MessageBarBody>
            </MessageBar>
          )}
          <BatchFeedback error={error} />
          {available && (
            <>
              <div className="library-review-actions library-batch-toolbar">
                <Input
                  contentBefore={<SearchRegular />}
                  aria-label={t('filterLibrary')}
                  placeholder={t('filterLibrary')}
                  value={query}
                  onChange={(_, data) => commands.filter(data.value)}
                />
                {filters}
                <Button
                  size="small"
                  appearance="subtle"
                  icon={<ArrowClockwiseRegular />}
                  disabled={busy}
                  onClick={commands.load}
                >
                  {t(labels.reload)}
                </Button>
              </div>
              <div className="library-review-actions">
                <Button
                  size="small"
                  disabled={busy || !canSelectPage || !children?.length}
                  onClick={commands.selectPage}
                >
                  {t('batchScrapeSelectPage')}
                </Button>
                <Button size="small" appearance="subtle" disabled={busy || !selectionCount} onClick={commands.clear}>
                  {t('batchScrapeClear')}
                </Button>
              </div>
              {children?.length ? (
                <ul className="library-review-list">{children}</ul>
              ) : (
                <p className="library-review-muted">{t('noLibraryMatches')}</p>
              )}
              {(!canSelectPage || selectionCount >= 50) && <p className="library-review-muted">{t(labels.limit)}</p>}
              {pages > 1 && (
                <nav className="library-review-actions" aria-label={title}>
                  <Button size="small" disabled={busy || page === 1} onClick={() => commands.changePage(page - 1)}>
                    {t('previousPage')}
                  </Button>
                  <span>{t('libraryPage', { page, pages })}</span>
                  <Button size="small" disabled={busy || page === pages} onClick={() => commands.changePage(page + 1)}>
                    {t('nextPage')}
                  </Button>
                </nav>
              )}
              {options}
              <div className="library-review-actions">
                <Button
                  appearance="primary"
                  disabled={busy || !selectionCount || !canPreview}
                  onClick={commands.preview}
                >
                  {busy ? t('working') : t(labels.preview, { count: selectionCount })}
                </Button>
              </div>
              {!!plans.length && <h3>{t(labels.saved)}</h3>}
              {plans.map((plan) => (
                <article className="library-review-row" key={plan.id}>
                  <span>
                    {t('batchScrapeCount', { count: plan.entries.length })} · {date(plan.created_at)}
                  </span>
                  <div className="library-review-actions">
                    <Button size="small" disabled={busy} onClick={() => commands.review(plan)}>
                      {t(labels.review)}
                    </Button>
                    <Button size="small" appearance="subtle" disabled={busy} onClick={() => commands.discard(plan)}>
                      {t(labels.discard)}
                    </Button>
                  </div>
                </article>
              ))}
              {!!history.length && <h3>{t(labels.history)}</h3>}
              {history.map((entry) => (
                <details key={entry.plan_id} className="library-batch-history">
                  <summary>
                    {t(labels.done, { count: entry.items.length })} · {date(entry.completed_at)}
                  </summary>
                  {renderHistory(entry)}
                </details>
              ))}
              {historyRows}
              {jobs.map((job) => (
                <article className="library-review-row" key={job.id}>
                  <div>
                    <strong>{job.title}</strong>
                    {job.detail && <p className="library-review-muted">{job.detail}</p>}
                  </div>
                  <div className="library-review-actions">
                    <Badge appearance="tint" color="subtle">
                      {job.state}
                    </Badge>
                    {job.running && (
                      <Button size="small" onClick={() => commands.cancel(job.id)}>
                        {t('cancelJob')}
                      </Button>
                    )}
                  </div>
                </article>
              ))}
            </>
          )}
        </div>
      </details>
    </section>
  )
}

export function FileSelection({
  title,
  path,
  checked,
  disabled,
  select,
  children,
}: {
  title: string
  path: string
  checked: boolean
  disabled: boolean
  select: (value: boolean) => void
  children?: ReactNode
}) {
  return (
    <li className="library-selection-row">
      <Checkbox
        label={<SelectionLabel title={title} path={path} />}
        checked={checked}
        disabled={disabled}
        onChange={(_, data) => select(data.checked === true)}
      />
      {children}
    </li>
  )
}
