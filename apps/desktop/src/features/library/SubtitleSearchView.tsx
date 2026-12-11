import {
  Button,
  Field,
  Input,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  Select,
  Spinner,
} from '@fluentui/react-components'
import { ArrowDownloadRegular, SearchRegular } from '@fluentui/react-icons'
import type { SubtitleResult } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './subtitle-search.css'

type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string

export function SubtitleSearchView({
  inLibrary,
  desktop,
  configured,
  canSearch,
  providers,
  provider,
  language,
  site,
  query,
  applied,
  downloaded,
  results,
  error,
  busy,
  page,
  pageSize,
  setProvider,
  setQuery,
  setLanguage,
  settings,
  search,
  download,
  t,
}: {
  inLibrary: boolean
  desktop: boolean
  configured: boolean
  canSearch: boolean
  providers: { id: string; name: string }[]
  provider: string
  language: string
  site: boolean
  query: string
  applied: string
  downloaded: string
  results: SubtitleResult[]
  error: string
  busy: number | null
  page: number
  pageSize: number
  setProvider: (id: string) => void
  setQuery: (value: string) => void
  setLanguage: (value: string) => void
  settings: () => void
  search: (page: number) => void
  download: (item: SubtitleResult) => void
  t: Translate
}) {
  const active = busy !== null
  const ready = desktop && canSearch && !active && !!query.trim()
  const content = (
    <>
      {!canSearch && (
        <MessageBar>
          <MessageBarBody>{t('subtitleSearchNeedsKey')}</MessageBarBody>
          <MessageBarActions>
            <Button size="small" onClick={settings}>
              {t('openSettings')}
            </Button>
          </MessageBarActions>
        </MessageBar>
      )}
      <form
        className="subtitle-search-form"
        onSubmit={(event) => {
          event.preventDefault()
          if (ready) search(1)
        }}
      >
        {!!providers.length && (
          <Field label={t('subtitleSearchSource')}>
            <Select value={provider} disabled={active} onChange={(_, data) => setProvider(data.value)}>
              {configured && <option value="">OpenSubtitles</option>}
              {providers.map(({ id, name }) => (
                <option key={id} value={id}>
                  {name}
                </option>
              ))}
            </Select>
          </Field>
        )}
        <Field label={t('subtitleSearchQuery')} className="subtitle-query">
          <Input
            value={query}
            maxLength={200}
            disabled={!canSearch || active}
            placeholder={t('subtitleSearchPlaceholder')}
            required
            onChange={(_, data) => setQuery(data.value)}
          />
        </Field>
        {!site && (
          <Field label={t('subtitleSearchLanguage')}>
            <Input
              value={language}
              maxLength={16}
              disabled={!configured || active}
              placeholder={t('subtitleDefaultLanguagePlaceholder')}
              onChange={(_, data) => setLanguage(data.value)}
            />
          </Field>
        )}
        <Button
          appearance="primary"
          type="submit"
          disabled={!ready}
          icon={busy === 0 ? <Spinner size="tiny" /> : <SearchRegular />}
        >
          {t('subtitleSearchAction')}
        </Button>
      </form>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {applied && <p className="subtitle-muted">{t('subtitleSearchPage', { query: applied, page })}</p>}
      {results.length ? (
        <div className="subtitle-results">
          {results.map((item) => (
            <article key={item.file_id}>
              <div>
                <strong>{item.file_name}</strong>
                <p className="subtitle-muted">
                  {item.language || t('subtitleUnknownLanguage')} ·{' '}
                  {t('subtitleDownloadCount', { count: item.downloads })}
                </p>
              </div>
              <Button
                size="small"
                disabled={active}
                icon={busy === item.file_id ? <Spinner size="tiny" /> : <ArrowDownloadRegular />}
                aria-label={t(inLibrary ? 'subtitleSaveFile' : 'subtitleDownloadFile', { name: item.file_name })}
                onClick={() => download(item)}
              >
                {t(inLibrary ? 'subtitleSaveToLibrary' : 'subtitleDownload')}
              </Button>
            </article>
          ))}
        </div>
      ) : (
        applied && !active && !error && <p>{t('subtitleSearchEmpty')}</p>
      )}
      {downloaded && (
        <MessageBar intent="success" role="status">
          <MessageBarBody>{t(inLibrary ? 'subtitleSaved' : 'subtitleDownloaded', { name: downloaded })}</MessageBarBody>
        </MessageBar>
      )}
      {applied && (page > 1 || results.length === pageSize) && (
        <nav className="library-pagination" aria-label={t('subtitleSearchTitle')}>
          <Button size="small" disabled={active || page <= 1} onClick={() => search(page - 1)}>
            {t('previousPage')}
          </Button>
          <span>{t('subtitleSearchPageNumber', { page })}</span>
          <Button
            size="small"
            disabled={active || results.length < pageSize || page >= 20}
            onClick={() => search(page + 1)}
          >
            {t('nextPage')}
          </Button>
        </nav>
      )}
    </>
  )
  return inLibrary ? (
    <div className="subtitle-search-content">{content}</div>
  ) : (
    <details className="subtitle-search">
      <summary>{t('subtitleSearchTitle')}</summary>
      <div className="subtitle-search-content">{content}</div>
    </details>
  )
}
