import { Badge, Button, MessageBar, MessageBarBody } from '@fluentui/react-components'
import { ArrowClockwiseRegular } from '@fluentui/react-icons'
import type { MusicLibraryGroup, MusicLibraryGroupPage } from '@/shared/api/generated'
import { MusicFeedback, MusicPagination, type TranslateMusic } from './DetailControls'
import './music-status.css'

export function LibraryGroupView({
  page,
  busy,
  stale,
  error,
  available,
  load,
  retry,
  select,
  identify,
  displayPath,
  t,
}: {
  page: MusicLibraryGroupPage | null
  busy: boolean
  stale: boolean
  error: string
  available: boolean
  load: (page: number) => void
  retry: () => void
  select: (group: MusicLibraryGroup) => void
  identify: (group: MusicLibraryGroup) => void
  displayPath: (value: string) => string
  t: TranslateMusic
}) {
  if (!page?.total && !error) return null
  const title = t('musicLibraryGroupsHeading')
  return (
    <section className="music-status-section" aria-label={title} aria-busy={busy}>
      <div className="music-status-header">
        <h3>{title}</h3>
        <Button
          size="small"
          icon={<ArrowClockwiseRegular />}
          disabled={busy || !available}
          onClick={() => load(page?.page ?? 1)}
        >
          {t('musicLibraryGroupsRefresh')}
        </Button>
      </div>
      <MusicFeedback loading={busy} error={error} disabled={busy} retry={retry} t={t} />
      {stale && (
        <MessageBar intent="warning" role="status">
          <MessageBarBody>{t('musicLibraryGroupStale')}</MessageBarBody>
        </MessageBar>
      )}
      <div>
        {page?.items.map((group) => (
          <article className="music-status-row" key={group.id} data-group-id={group.id} data-group-basis={group.basis}>
            <div className="music-status-header">
              <div>
                <h4>{group.title || t('musicLibraryGroupUnknown')}</h4>
                <p className="helper">{group.artists.join(' · ') || t('musicUnknown')}</p>
              </div>
              <Badge appearance="tint" color="subtle">
                {t(group.basis === 'tags' ? 'musicLibraryGroupTagsBasis' : 'musicLibraryGroupDirectoryBasis')}
              </Badge>
            </div>
            <p className="helper">
              {t('musicLibraryGroupFiles', {
                total: group.total,
                readable: group.readable,
                directories: group.directories,
              })}
            </p>
            {group.directory && group.directories === 1 && <p className="helper">{displayPath(group.directory)}</p>}
            {group.blocked > 0 && (
              <p className="music-status-warning">{t('musicLibraryGroupBlocked', { count: group.blocked })}</p>
            )}
            {group.truncated && <p className="music-status-warning">{t('musicLibraryGroupTruncated')}</p>}
            {group.file_ids.length ? (
              <div className="music-status-actions">
                <Button size="small" disabled={stale} onClick={() => select(group)}>
                  {t('musicLibraryGroupSelect', { count: group.file_ids.length })}
                </Button>
                <Button size="small" disabled={stale} onClick={() => identify(group)}>
                  {t('musicLibraryGroupIdentify')}
                </Button>
              </div>
            ) : (
              <p className="helper">{t('musicLibraryGroupNoFiles')}</p>
            )}
          </article>
        ))}
      </div>
      {page && (
        <MusicPagination
          page={page.page}
          pages={page.pages}
          label={t('musicLibraryGroupsPages')}
          disabled={busy}
          change={load}
          t={t}
        />
      )}
    </section>
  )
}
