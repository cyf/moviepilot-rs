import { Badge, Button, Checkbox, Input, MessageBar, MessageBarBody, Spinner } from '@fluentui/react-components'
import { ArrowClockwiseRegular, SearchRegular } from '@fluentui/react-icons'
import { ClassificationDetails } from '@/features/classification/ClassificationDetails'
import type { LibraryFile, Media, NfoImportPlan, NfoImportResult } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import { LibraryReview } from './LibraryReview'

type Translate = (key: TranslationKey, params?: Record<string, string | number>) => string

function titleId(media: Media) {
  const provider = media.provider ?? 'tmdb'
  const names = { tmdb: 'TMDB', imdb: 'IMDb', tvdb: 'TVDB', ani_list: 'AniList', bangumi: 'Bangumi', douban: 'Douban' }
  const id = provider === 'imdb' ? (media.imdb_id ?? media.id) : media.id
  return `${names[provider]} ${id}`
}

export function NfoImportView({
  available,
  busy,
  error,
  query,
  unidentified,
  files,
  selected,
  canSelectPage,
  page,
  pages,
  plans,
  history,
  jobs,
  commands,
  date,
  t,
}: {
  available: boolean
  busy: boolean
  error: string
  query: string
  unidentified: boolean
  files: LibraryFile[]
  selected: string[]
  canSelectPage: boolean
  page: number
  pages: number
  plans: NfoImportPlan[]
  history: NfoImportResult[]
  jobs: { id: string; title: string; state: string; detail: string; running: boolean }[]
  commands: {
    open: () => void
    filter: (value: string) => void
    setUnidentified: (value: boolean) => void
    select: (id: string, checked: boolean) => void
    selectPage: () => void
    clear: () => void
    preview: () => void
    changePage: (page: number) => void
    load: () => void
    review: (plan: NfoImportPlan) => void
    discard: (plan: NfoImportPlan) => void
    cancel: (id: string) => void
  }
  date: (value: string) => string
  t: Translate
}) {
  const title = t('nfoImportTitle')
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
          {error && (
            <MessageBar intent="error" role="alert">
              <MessageBarBody>{error}</MessageBarBody>
            </MessageBar>
          )}
          {available && (
            <>
              <div className="library-review-actions">
                <Input
                  contentBefore={<SearchRegular />}
                  aria-label={t('filterLibrary')}
                  placeholder={t('filterLibrary')}
                  value={query}
                  onChange={(_, data) => commands.filter(data.value)}
                />
                <Checkbox
                  label={t('nfoImportOnlyUnidentified')}
                  checked={unidentified}
                  onChange={(_, data) => commands.setUnidentified(data.checked === true)}
                />
              </div>
              <div className="library-review-actions">
                <Button size="small" disabled={busy || !files.length || !canSelectPage} onClick={commands.selectPage}>
                  {t('nfoImportSelectPage')}
                </Button>
                <Button size="small" appearance="subtle" disabled={busy || !selected.length} onClick={commands.clear}>
                  {t('nfoImportClear')}
                </Button>
                <Button
                  size="small"
                  appearance="primary"
                  disabled={busy || !selected.length}
                  onClick={commands.preview}
                >
                  {t('nfoImportPreview', { count: selected.length })}
                </Button>
              </div>
              {!canSelectPage && <p className="library-review-muted">{t('nfoImportLimit')}</p>}
              {files.length ? (
                <ul className="library-review-list">
                  {files.map((file) => {
                    const checked = selected.includes(file.id)
                    return (
                      <li key={file.id}>
                        <Checkbox
                          label={
                            <span>
                              {file.path}
                              {file.library_item_id && <small>{t('identifiedFiles')}</small>}
                            </span>
                          }
                          checked={checked}
                          disabled={busy || (!checked && selected.length >= 200)}
                          onChange={(_, data) => commands.select(file.id, data.checked === true)}
                        />
                      </li>
                    )
                  })}
                </ul>
              ) : (
                <p className="library-review-muted">{t('noLibraryMatches')}</p>
              )}
              {pages > 1 && (
                <nav className="library-review-actions" aria-label={title}>
                  <Button size="small" disabled={busy || page <= 1} onClick={() => commands.changePage(page - 1)}>
                    {t('previousPage')}
                  </Button>
                  <span>{t('libraryPage', { page, pages })}</span>
                  <Button size="small" disabled={busy || page >= pages} onClick={() => commands.changePage(page + 1)}>
                    {t('nextPage')}
                  </Button>
                </nav>
              )}
              <div className="library-review-actions">
                <Button
                  size="small"
                  appearance="subtle"
                  icon={<ArrowClockwiseRegular />}
                  disabled={busy}
                  onClick={commands.load}
                >
                  {t('nfoImportReload')}
                </Button>
              </div>
              {!!plans.length && <h3>{t('nfoImportPending')}</h3>}
              {plans.map((plan) => (
                <article className="library-review-row" key={plan.id}>
                  <span>
                    {t('nfoImportFileCount', { count: plan.entries.length })} · {date(plan.created_at)}
                  </span>
                  <div className="library-review-actions">
                    <Button size="small" disabled={busy} onClick={() => commands.review(plan)}>
                      {t('nfoImportReview')}
                    </Button>
                    <Button size="small" appearance="subtle" disabled={busy} onClick={() => commands.discard(plan)}>
                      {t('nfoImportDiscard')}
                    </Button>
                  </div>
                </article>
              ))}
              {!!history.length && <h3>{t('nfoImportHistory')}</h3>}
              {history.map((entry) => (
                <details key={entry.plan_id} className="nfo-history">
                  <summary>
                    {t('nfoImportDone', { count: entry.items.length })} · {date(entry.completed_at)}
                  </summary>
                  {entry.items.map((item) => (
                    <p className="library-review-muted" key={item.id}>
                      {item.media.title} · {titleId(item.media)} · {item.path}
                    </p>
                  ))}
                </details>
              ))}
              {jobs.map((job) => (
                <article key={job.id} className="library-review-row">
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

export function NfoReviewView({
  plan,
  result,
  error,
  busy,
  approved,
  approve,
  close,
  execute,
  reason,
  t,
}: {
  plan: NfoImportPlan
  result: NfoImportResult | null
  error: string
  busy: boolean
  approved: string[]
  approve: (id: string, checked: boolean) => void
  close: () => void
  execute: () => void
  reason: (code: string) => string
  t: Translate
}) {
  return (
    <LibraryReview
      title={t('nfoImportReview')}
      busy={busy}
      close={close}
      actions={
        <>
          <Button disabledFocusable={busy} onClick={close}>
            {t(result ? 'close' : 'cancel')}
          </Button>
          {!result && (
            <Button
              appearance="primary"
              disabledFocusable={busy}
              disabled={!approved.length}
              icon={busy ? <Spinner size="tiny" /> : undefined}
              onClick={execute}
            >
              {t('nfoImportConfirm', { count: approved.length })}
            </Button>
          )}
        </>
      }
    >
      <p className="library-review-muted">{displayPath(plan.root)}</p>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {result && (
        <MessageBar intent="success" role="status">
          <MessageBarBody>{t('nfoImportDone', { count: result.items.length })}</MessageBarBody>
        </MessageBar>
      )}
      <div>
        {plan.entries.map((entry) => (
          <article key={entry.file_id} className="library-review-entry">
            <Checkbox
              label={entry.path}
              checked={approved.includes(entry.file_id)}
              disabled={busy || !!result || !!entry.error_code || !entry.media}
              onChange={(_, data) => approve(entry.file_id, data.checked === true)}
            />
            {entry.error_code && <p className="library-review-error">{reason(entry.error_code)}</p>}
            {entry.media && (
              <>
                <h3>
                  {entry.media.title} <small>{entry.media.year}</small>
                </h3>
                <p className="library-review-muted">
                  {t(entry.media.kind === 'tv' ? 'tv' : 'movies')} · {titleId(entry.media)}
                </p>
                {entry.season !== null && (
                  <p>{t('nfoImportEpisodes', { season: entry.season, episodes: entry.episodes.join(', ') })}</p>
                )}
                {entry.replaces && (
                  <p className="library-review-warning">
                    {t('nfoImportReplaces', { title: entry.replaces.title, id: titleId(entry.replaces) })}
                  </p>
                )}
                <ClassificationDetails snapshot={entry.classification} t={t} />
                <details>
                  <summary>{t('nfoImportMetadata')}</summary>
                  {entry.media.overview && <p>{entry.media.overview}</p>}
                  {entry.sources.map((source) => (
                    <p key={source} className="library-review-muted">
                      {source}
                    </p>
                  ))}
                </details>
              </>
            )}
          </article>
        ))}
      </div>
    </LibraryReview>
  )
}
