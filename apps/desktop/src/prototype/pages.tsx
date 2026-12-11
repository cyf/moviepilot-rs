import {
  Badge,
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Menu,
  MenuItem,
  MenuList,
  MenuPopover,
  MenuTrigger,
  ProgressBar,
  SearchBox,
  Tab,
  TabList,
  Table,
  TableBody,
  TableCell,
  TableHeader,
  TableHeaderCell,
  TableRow,
} from '@fluentui/react-components'
import { ArrowRightRegular, DeleteRegular, MoreHorizontalRegular } from '@fluentui/react-icons'
import { useState } from 'react'
import { backdrop, type DownloadRow, featuredTitle, posterUrl, type Title, titles } from './fixtures'
import { useLabels } from './messages'

function mediaName(locale: string, title: Title) {
  return locale === 'zh-Hans' ? title.chinese : title.title
}

function Poster({ title }: { title: Title }) {
  const [failed, setFailed] = useState(false)
  return failed ? (
    <span className="poster-fallback" aria-hidden="true" />
  ) : (
    <img className="poster" src={posterUrl(title)} alt="" onError={() => setFailed(true)} />
  )
}

export function Discovery({
  overview,
  onBrowse,
  downloads,
}: {
  overview: boolean
  onBrowse: () => void
  downloads: number
}) {
  const { t, locale } = useLabels()
  const [filter, setFilter] = useState<'all' | Title['kind']>('all')
  const [query, setQuery] = useState('')
  const [selected, setSelected] = useState<Title | null>(null)
  const visibleTitles = titles.filter((title) => {
    const needle = query.trim().toLocaleLowerCase(locale)
    return (
      (filter === 'all' || title.kind === filter) &&
      `${title.title} ${title.chinese}`.toLocaleLowerCase(locale).includes(needle)
    )
  })

  return (
    <>
      <div className="page-heading">
        <h1 tabIndex={-1}>{t(overview ? 'overview' : 'discover')}</h1>
        {overview ? (
          <Button icon={<ArrowRightRegular />} iconPosition="after" onClick={onBrowse}>
            {t('browse')}
          </Button>
        ) : (
          <SearchBox
            aria-label={t('catalogSearch')}
            placeholder={t('catalogSearch')}
            value={query}
            onChange={(_, data) => setQuery(data.value)}
          />
        )}
      </div>
      {!overview && (
        <TabList
          className="page-tabs"
          selectedValue={filter}
          onTabSelect={(_, data) => setFilter(data.value as typeof filter)}
        >
          <Tab value="all">{t('all')}</Tab>
          <Tab value="movies">{t('movies')}</Tab>
          <Tab value="tv">{t('tv')}</Tab>
        </TabList>
      )}
      {filter === 'all' && query.trim() === '' && (
        <section className="feature" aria-label={t('featured')}>
          <div className="feature-copy">
            <span>{t('featured')}</span>
            <h2>{mediaName(locale, featuredTitle)}</h2>
            <p>
              {locale === 'zh-Hans'
                ? '保罗与弗雷曼人并肩作战，决定阿拉基斯的未来。'
                : 'Paul Atreides joins the Fremen in the fight for Arrakis.'}
            </p>
            <Button
              appearance="primary"
              icon={<ArrowRightRegular />}
              iconPosition="after"
              onClick={() => setSelected(featuredTitle)}
            >
              {t('details')}
            </Button>
          </div>
          <img src={backdrop} className="feature-art" alt="" />
        </section>
      )}
      {overview && (
        <p className="overview-count">
          <strong>{downloads}</strong> {t('activeDownloads')}
        </p>
      )}
      <section className="catalog" aria-labelledby="popular-heading">
        <h2 id="popular-heading">{t('popular')}</h2>
        {visibleTitles.length ? (
          <div className="poster-grid">
            {visibleTitles.map((title) => (
              <button className="media-card" type="button" key={title.id} onClick={() => setSelected(title)}>
                <Poster title={title} />
                <strong>{mediaName(locale, title)}</strong>
                <span>
                  {title.year} · {t(title.kind)}
                </span>
              </button>
            ))}
          </div>
        ) : (
          <p className="empty" role="status">
            {t('noMedia')}
          </p>
        )}
      </section>
      <Dialog open={selected !== null} onOpenChange={(_, data) => !data.open && setSelected(null)}>
        <DialogSurface>
          <DialogBody>
            <DialogTitle>{selected && mediaName(locale, selected)}</DialogTitle>
            <DialogContent>
              {selected && (
                <div className="media-detail">
                  <Poster key={selected.id} title={selected} />
                  <span>
                    {selected.year} · {t(selected.kind)}
                  </span>
                </div>
              )}
            </DialogContent>
            <DialogActions>
              <Button onClick={() => setSelected(null)}>{t('close')}</Button>
            </DialogActions>
          </DialogBody>
        </DialogSurface>
      </Dialog>
    </>
  )
}

export function Downloads({
  rows,
  setRows,
}: {
  rows: readonly DownloadRow[]
  setRows: (rows: readonly DownloadRow[]) => void
}) {
  const { t, locale } = useLabels()
  const [tab, setTab] = useState('active')
  const [query, setQuery] = useState('')
  const [removal, setRemoval] = useState<DownloadRow | null>(null)
  const titleFor = (id: DownloadRow['id']) => titles.find((title) => title.id === id) ?? featuredTitle
  const rowsToShow = rows.filter((row) => {
    const title = titleFor(row.id)
    return (
      (tab === 'history' || row.state !== 'complete') &&
      `${title.title} ${title.chinese} ${row.format}`
        .toLocaleLowerCase(locale)
        .includes(query.trim().toLocaleLowerCase(locale))
    )
  })

  function togglePause(row: DownloadRow) {
    if (row.state === 'complete') return
    const state = row.state === 'paused' ? 'downloading' : 'paused'
    setRows(rows.map((entry) => (entry.id === row.id ? { ...entry, state } : entry)))
  }

  return (
    <>
      <div className="page-heading">
        <h1 tabIndex={-1}>{t('downloads')}</h1>
        <SearchBox
          aria-label={t('searchDownloads')}
          placeholder={t('searchDownloads')}
          value={query}
          onChange={(_, data) => setQuery(data.value)}
        />
      </div>
      <TabList className="page-tabs" selectedValue={tab} onTabSelect={(_, data) => setTab(String(data.value))}>
        <Tab value="active">{t('activeDownloads')}</Tab>
        <Tab value="history">{t('downloadHistoryLabel')}</Tab>
      </TabList>
      <div className="surface table-frame">
        <Table aria-label={t(tab === 'active' ? 'activeDownloads' : 'downloadHistoryLabel')}>
          <TableHeader>
            <TableRow>
              <TableHeaderCell>{t('name')}</TableHeaderCell>
              <TableHeaderCell>{t('status')}</TableHeaderCell>
              <TableHeaderCell>{t('progress')}</TableHeaderCell>
              <TableHeaderCell>{t('speed')}</TableHeaderCell>
              <TableHeaderCell>{t('added')}</TableHeaderCell>
              <TableHeaderCell>
                <span className="visually-hidden">{t('actions')}</span>
              </TableHeaderCell>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rowsToShow.map((row) => {
              const title = titleFor(row.id)
              const name = mediaName(locale, title)
              return (
                <TableRow key={row.id}>
                  <TableCell>
                    <div className="download-file">
                      <Poster title={title} />
                      <div>
                        <strong>{name}</strong>
                        <span>{row.format}</span>
                      </div>
                    </div>
                  </TableCell>
                  <TableCell>
                    <Badge
                      appearance="tint"
                      color={row.state === 'complete' ? 'success' : row.state === 'paused' ? 'warning' : 'informative'}
                    >
                      {t(row.state)}
                    </Badge>
                  </TableCell>
                  <TableCell>
                    <div className="download-progress">
                      <ProgressBar value={row.progress / 100} aria-label={`${name} ${t('progress')}`} />
                      <span>{row.progress}%</span>
                    </div>
                  </TableCell>
                  <TableCell>{row.state === 'downloading' ? (row.speed ?? '—') : '—'}</TableCell>
                  <TableCell>
                    <time dateTime={row.added}>
                      {new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric' }).format(new Date(row.added))}
                    </time>
                  </TableCell>
                  <TableCell>
                    <Menu positioning="below-end">
                      <MenuTrigger disableButtonEnhancement>
                        <Button
                          appearance="subtle"
                          icon={<MoreHorizontalRegular />}
                          aria-label={`${t('downloadActions')} · ${name}`}
                        />
                      </MenuTrigger>
                      <MenuPopover>
                        <MenuList>
                          {row.state !== 'complete' && (
                            <MenuItem onClick={() => togglePause(row)}>
                              {t(row.state === 'paused' ? 'resumeDownload' : 'pauseDownload')}
                            </MenuItem>
                          )}
                          <MenuItem icon={<DeleteRegular />} onClick={() => setRemoval(row)}>
                            {t('removeDownload')}
                          </MenuItem>
                        </MenuList>
                      </MenuPopover>
                    </Menu>
                  </TableCell>
                </TableRow>
              )
            })}
          </TableBody>
        </Table>
        {!rowsToShow.length && (
          <p className="empty" role="status">
            {t('noDownloads')}
          </p>
        )}
      </div>
      <Dialog open={removal !== null} onOpenChange={(_, data) => !data.open && setRemoval(null)}>
        <DialogSurface>
          <DialogBody>
            <DialogTitle>{t('removeDownload')}</DialogTitle>
            <DialogContent>
              {removal && t('removeDescription', { name: mediaName(locale, titleFor(removal.id)) })}
            </DialogContent>
            <DialogActions>
              <Button onClick={() => setRemoval(null)}>{t('cancel')}</Button>
              <Button
                appearance="primary"
                className="danger-button"
                onClick={() => {
                  if (removal) setRows(rows.filter((row) => row.id !== removal.id))
                  setRemoval(null)
                }}
              >
                {t('confirmRemove')}
              </Button>
            </DialogActions>
          </DialogBody>
        </DialogSurface>
      </Dialog>
    </>
  )
}
