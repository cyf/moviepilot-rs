import { Badge, Button, Checkbox, Input, Select } from '@fluentui/react-components'
import { FolderOpenRegular, SearchRegular } from '@fluentui/react-icons'
import type { RemoteLibraryFile, StorageRoot } from '@/shared/api/generated'
import { BatchFeedback, type Translate } from './LibraryBatch'

export function RemoteLibrary({
  roots,
  selected,
  watching,
  busy,
  error,
  scanned,
  query,
  hasFiles,
  loaded,
  files,
  scrapedPath,
  page,
  pages,
  commands,
  t,
}: {
  roots: StorageRoot[]
  selected: string
  watching: boolean
  busy: boolean
  error: string
  scanned: string
  query: string
  hasFiles: boolean
  loaded: boolean
  files: RemoteLibraryFile[]
  scrapedPath: string
  page: number
  pages: number
  commands: {
    open: (value: boolean) => void
    select: (value: string) => void
    scan: () => void
    watch: () => void
    filter: (value: string) => void
    identify: (file: RemoteLibraryFile) => void
    scrape: (file: RemoteLibraryFile) => void
    subtitles: (file: RemoteLibraryFile) => void
    paginate: (value: number) => void
  }
  t: Translate
}) {
  const writable = roots.some((root) => root.id === selected && !root.read_only)
  return (
    <section className="library-review-section" aria-label={t('remoteLibrary')}>
      <details
        onToggle={(event) => {
          if (event.currentTarget === event.target) commands.open(event.currentTarget.open)
        }}
      >
        <summary>{t('remoteLibrary')}</summary>
        <div className="library-review-content">
          <BatchFeedback error={error} />
          {!roots.length && !busy && <p className="library-review-muted">{t('remoteLibraryNoStorage')}</p>}
          {!!roots.length && (
            <div className="library-review-actions library-batch-toolbar">
              <Select
                aria-label={t('remoteLibraryStorage')}
                value={selected}
                disabled={busy}
                onChange={(_, data) => commands.select(data.value)}
              >
                {roots.map((root) => (
                  <option value={root.id} key={root.id}>
                    {root.name}
                  </option>
                ))}
              </Select>
              <Button
                appearance="primary"
                icon={<FolderOpenRegular />}
                disabled={busy || !selected}
                onClick={commands.scan}
              >
                {t('scanLibrary')}
              </Button>
              <Checkbox
                label={t('remoteLibraryWatch')}
                checked={watching}
                disabled={busy || !selected}
                onChange={commands.watch}
              />
            </div>
          )}
          {scanned && <p className="library-review-muted">{t('lastLibraryScan', { date: scanned })}</p>}
          {hasFiles && (
            <div className="library-review-actions library-batch-toolbar">
              <Input
                type="search"
                contentBefore={<SearchRegular />}
                aria-label={t('filterLibrary')}
                placeholder={t('filterLibrary')}
                value={query}
                onChange={(_, data) => commands.filter(data.value)}
              />
            </div>
          )}
          {loaded && !files.length && !busy && <p className="library-review-muted">{t('noLibraryMatches')}</p>}
          {!!files.length && (
            <ul className="library-remote-files">
              {files.map((entry) => {
                const { file, media, availability } = entry
                const present = availability === 'present'
                const title = media?.title || entry.recognition.title
                return (
                  <li className="library-review-row" key={file.path}>
                    <div>
                      <strong>{title || file.path}</strong>
                      {title && <p className="library-review-muted">{file.path}</p>}
                    </div>
                    <div className="library-review-actions">
                      <Badge appearance="tint" color={present ? 'subtle' : 'danger'}>
                        {t(present ? 'libraryPresent' : 'libraryMissing')}
                      </Badge>
                      {scrapedPath === file.path && (
                        <p role="status" className="library-review-muted">
                          {t('remoteLibraryScraped')}
                        </p>
                      )}
                      {present && media?.provider === 'tmdb' && writable && (
                        <Button
                          size="small"
                          appearance="subtle"
                          disabled={busy}
                          aria-label={t('scrapeMetadataFor', { title: media.title })}
                          onClick={() => commands.scrape(entry)}
                        >
                          {t('scrapeMetadata')}
                        </Button>
                      )}
                      {present && (
                        <Button size="small" disabled={busy} onClick={() => commands.identify(entry)}>
                          {t(media ? 'correctIdentification' : 'identifyFile')}
                        </Button>
                      )}
                      {present && media && writable && (
                        <Button
                          size="small"
                          appearance="subtle"
                          disabled={busy}
                          onClick={() => commands.subtitles(entry)}
                        >
                          {t('subtitleSearchTitle')}
                        </Button>
                      )}
                    </div>
                  </li>
                )
              })}
            </ul>
          )}
          {pages > 1 && (
            <nav className="library-review-actions" aria-label={t('remoteLibrary')}>
              <Button size="small" disabled={page === 1} onClick={() => commands.paginate(page - 1)}>
                {t('previousPage')}
              </Button>
              <span>{t('libraryPage', { page, pages })}</span>
              <Button size="small" disabled={pages === page} onClick={() => commands.paginate(page + 1)}>
                {t('nextPage')}
              </Button>
            </nav>
          )}
        </div>
      </details>
    </section>
  )
}
