import { Badge, Button, Input, MessageBar, MessageBarBody, Select, ToggleButton } from '@fluentui/react-components'
import { ArrowClockwiseRegular, DocumentRegular, FolderOpenRegular, SearchRegular } from '@fluentui/react-icons'
import { ClassificationDetails } from '@/features/classification/ClassificationDetails'
import type { LibraryAvailability, LibraryFile, LibraryInventory, LibraryItem } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import type { Translate } from './LibraryBatch'
import './library-review.css'

const tabs = {
  identified: 'identifiedFiles',
  unidentified: 'unidentifiedFiles',
  all: 'inventoryFiles',
} satisfies Record<string, TranslationKey>

const fileStatuses = {
  present: 'libraryPresent',
  missing: 'libraryMissing',
  unavailable: 'libraryUnavailable',
  unchecked: 'libraryUnchecked',
} satisfies Record<LibraryAvailability, TranslationKey>

export type InventoryTab = keyof typeof tabs
export type InventoryRow = {
  id: string
  title: string
  path: string
  item?: LibraryItem
  file?: LibraryFile
  availability: LibraryAvailability
}

export function LibraryInventoryView({
  busy,
  available,
  libraryPath,
  serverConfigured,
  subtitlesConfigured,
  scanReport,
  tab,
  query,
  availability,
  rows,
  page,
  pages,
  error,
  notice,
  date,
  commands,
  t,
}: {
  busy: boolean
  available: boolean
  libraryPath: string
  serverConfigured: boolean
  subtitlesConfigured: boolean
  scanReport: LibraryInventory['last_scan']
  tab: InventoryTab
  query: string
  availability: string
  rows: InventoryRow[]
  page: number
  pages: number
  error: string
  notice: string
  date: (value: string) => string
  commands: {
    scan: () => void
    refresh: () => void
    settings: () => void
    selectTab: (value: InventoryTab) => void
    filter: (value: string) => void
    setAvailability: (value: string) => void
    setPage: (value: number) => void
    identify: (file: LibraryFile, item?: LibraryItem) => void
    scrape: (item: LibraryItem) => void
    subtitles: (item: LibraryItem) => void
  }
  t: Translate
}) {
  return (
    <div className="library-inventory">
      <div className="library-review-actions library-inventory-heading">
        {libraryPath && (
          <div className="library-location">
            <span className="library-review-muted">{t('libraryScanRoot')}</span>
            <strong>{displayPath(libraryPath)}</strong>
          </div>
        )}
        <div className="library-review-actions">
          {serverConfigured && (
            <Button icon={<ArrowClockwiseRegular />} disabled={busy || !available} onClick={commands.refresh}>
              {t('refreshServer')}
            </Button>
          )}
          <Button
            appearance="primary"
            icon={<FolderOpenRegular />}
            disabled={busy || !available || !libraryPath}
            onClick={commands.scan}
          >
            {busy ? t('working') : t('scanLibrary')}
          </Button>
        </div>
      </div>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {notice && (
        <MessageBar intent="success" role="status">
          <MessageBarBody>{notice}</MessageBarBody>
        </MessageBar>
      )}
      {scanReport && (
        <div className="library-inventory-report" role="status">
          <strong>{t('libraryScanSummary', scanReport)}</strong>
          <p className="library-review-muted">{t('lastLibraryScan', { date: date(scanReport.scanned_at) })}</p>
          {scanReport.root !== libraryPath && (
            <p className="library-review-muted">
              {t('libraryScanRoot')} · {displayPath(scanReport.root)}
            </p>
          )}
          {!!scanReport.skipped_links && (
            <p className="library-review-muted">{t('skippedLibraryLinks', { count: scanReport.skipped_links })}</p>
          )}
        </div>
      )}
      <div className="library-review-actions library-inventory-controls">
        <fieldset className="library-review-actions library-inventory-tabs" aria-label={t('library')}>
          {(Object.keys(tabs) as InventoryTab[]).map((id) => (
            <ToggleButton key={id} appearance="subtle" checked={id === tab} onClick={() => commands.selectTab(id)}>
              {t(tabs[id])}
            </ToggleButton>
          ))}
        </fieldset>
        <Input
          contentBefore={<SearchRegular />}
          aria-label={t('filterLibrary')}
          placeholder={t('filterLibrary')}
          value={query}
          onChange={(_, data) => commands.filter(data.value)}
        />
        <Select
          aria-label={t('allAvailability')}
          value={availability}
          onChange={(_, data) => commands.setAvailability(data.value)}
        >
          <option value="all">{t('allAvailability')}</option>
          {(Object.keys(fileStatuses) as LibraryAvailability[]).map((state) => (
            <option key={state} value={state}>
              {t(fileStatuses[state])}
            </option>
          ))}
        </Select>
      </div>
      {rows.length ? (
        <div className="library-inventory-list">
          {rows.map(({ id, title, path, item, file, availability }) => {
            const canManage = item && (availability === 'present' || availability === 'unchecked')
            return (
              <article key={id} className="library-inventory-row">
                {item?.media.poster ? (
                  <img src={item.media.poster} alt="" />
                ) : (
                  <span className="library-inventory-file-icon">
                    <DocumentRegular />
                  </span>
                )}
                <div className="library-inventory-copy">
                  <h3>
                    {title || displayPath(path)}
                    {item?.media.year && <small> {item.media.year}</small>}
                  </h3>
                  {!!title && <p className="library-review-muted">{displayPath(path)}</p>}
                  <ClassificationDetails snapshot={item?.classification} t={t} />
                  {item?.recognition?.season != null && (
                    <p className="library-review-muted">
                      S{String(item.recognition.season).padStart(2, '0')}{' '}
                      {item.recognition.episodes.map((episode) => `E${String(episode).padStart(2, '0')}`).join(' ')}
                    </p>
                  )}
                </div>
                <div className="library-review-actions library-inventory-file-actions">
                  <Badge
                    appearance="tint"
                    color={availability === 'missing' || availability === 'unavailable' ? 'danger' : 'subtle'}
                  >
                    {t(fileStatuses[availability])}
                  </Badge>
                  {canManage && (
                    <Button
                      appearance="subtle"
                      size="small"
                      disabled={busy || !available}
                      aria-label={t('scrapeMetadataFor', { title })}
                      onClick={() => commands.scrape(item)}
                    >
                      {t('scrapeMetadata')}
                    </Button>
                  )}
                  {canManage && subtitlesConfigured && (
                    <Button
                      appearance="subtle"
                      size="small"
                      disabled={busy || !available}
                      onClick={() => commands.subtitles(item)}
                    >
                      {t('subtitleSearchTitle')}
                    </Button>
                  )}
                  {file && availability === 'present' && (
                    <Button size="small" disabled={busy || !available} onClick={() => commands.identify(file, item)}>
                      {t(item ? 'correctIdentification' : 'identifyFile')}
                    </Button>
                  )}
                </div>
              </article>
            )
          })}
        </div>
      ) : (
        <div className="library-inventory-empty">
          <FolderOpenRegular aria-hidden="true" />
          <div>
            <h3>{t(scanReport || query || availability !== 'all' ? 'noLibraryMatches' : 'noLibrary')}</h3>
            {!scanReport && libraryPath && <p className="library-review-muted">{t('scanFirst')}</p>}
          </div>
          {!libraryPath && (
            <Button size="small" onClick={commands.settings}>
              {t('openSettings')}
            </Button>
          )}
        </div>
      )}
      {pages > 1 && (
        <nav className="library-review-actions" aria-label={t('library')}>
          <Button size="small" disabled={page === 1} onClick={() => commands.setPage(page - 1)}>
            {t('previousPage')}
          </Button>
          <span>{t('libraryPage', { page, pages })}</span>
          <Button size="small" disabled={page === pages} onClick={() => commands.setPage(page + 1)}>
            {t('nextPage')}
          </Button>
        </nav>
      )}
    </div>
  )
}
