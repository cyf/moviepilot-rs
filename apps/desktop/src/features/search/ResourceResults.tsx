import {
  Badge,
  Button,
  Card,
  Table,
  TableBody,
  TableCell,
  TableHeader,
  TableHeaderCell,
  TableRow,
  ToggleButton,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import { ArrowDownloadRegular, GridRegular, TableRegular } from '@fluentui/react-icons'
import type { Release } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './resource-results.css'

export type ResultsLayout = 'table' | 'cards'
type Props = {
  results: readonly Release[]
  groups: readonly [Release, ...Release[]][]
  layout: ResultsLayout
  published: boolean
  searching: boolean
  searched: boolean
  filtered: boolean
  t: (key: TranslationKey) => string
  size: (bytes: number) => string
  date: (date: string) => string
  changeLayout: (layout: ResultsLayout) => void
  download: (release: Release) => void
}

export function ResourceResults({
  results,
  groups,
  layout,
  published,
  searching,
  searched,
  filtered,
  t,
  size,
  date,
  changeLayout,
  download,
}: Props) {
  const restore = useRestoreFocusTarget()
  if (!results.length)
    return (
      <div className="panel resource-empty" role="status">
        <h3>{t(filtered ? 'resourceNoFilteredResults' : searched ? 'noResults' : 'noReleases')}</h3>
        {!filtered && <p>{t(searched ? 'tryQuery' : 'noReleasesBody')}</p>}
      </div>
    )
  const downloadButton = (release: Release) => (
    <Button
      {...restore}
      type="button"
      size="small"
      icon={<ArrowDownloadRegular />}
      disabled={searching}
      aria-haspopup="dialog"
      onClick={() => download(release)}
    >
      {t('download')}
    </Button>
  )

  return (
    <>
      <fieldset className="resource-layout" aria-label={t('search')}>
        <ToggleButton
          type="button"
          appearance="subtle"
          icon={<TableRegular />}
          checked={layout === 'table'}
          onClick={() => changeLayout('table')}
        >
          {t('resourceTable')}
        </ToggleButton>
        <ToggleButton
          type="button"
          appearance="subtle"
          icon={<GridRegular />}
          checked={layout === 'cards'}
          onClick={() => changeLayout('cards')}
        >
          {t('resourceCards')}
        </ToggleButton>
      </fieldset>
      {layout === 'cards' ? (
        <div className="resource-card-grid fluent-resource-cards">
          {groups.map(([first, ...remaining]) => (
            <Card key={first.guid} className="resource-card">
              <div>
                <h3>{first.title}</h3>
                <p className="helper">{size(first.size)}</p>
              </div>
              {[first, ...remaining].map((release) => (
                <div key={release.guid} className="resource-card-source">
                  <span>
                    {release.indexer} · {t('seeders')} {release.seeders}
                  </span>
                  {downloadButton(release)}
                </div>
              ))}
            </Card>
          ))}
        </div>
      ) : (
        <div className="panel table-wrap fluent-resource-table">
          <Table aria-label={t('search')}>
            <TableHeader>
              <TableRow>
                <TableHeaderCell>{t('release')}</TableHeaderCell>
                <TableHeaderCell>{t('indexer')}</TableHeaderCell>
                <TableHeaderCell>{t('size')}</TableHeaderCell>
                <TableHeaderCell>{t('seeders')}</TableHeaderCell>
                {published && <TableHeaderCell>{t('resourcePublished')}</TableHeaderCell>}
                <TableHeaderCell />
              </TableRow>
            </TableHeader>
            <TableBody>
              {results.map((release) => (
                <TableRow key={release.guid}>
                  <TableCell className="release-title">{release.title}</TableCell>
                  <TableCell>
                    <Badge appearance="tint" color="subtle">
                      {release.indexer}
                    </Badge>
                  </TableCell>
                  <TableCell className="nowrap">{size(release.size)}</TableCell>
                  <TableCell className="seeder-value">{release.seeders}</TableCell>
                  {published && (
                    <TableCell className="nowrap">
                      {release.attributes.published_at ? date(release.attributes.published_at) : '—'}
                    </TableCell>
                  )}
                  <TableCell>{downloadButton(release)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}
    </>
  )
}
