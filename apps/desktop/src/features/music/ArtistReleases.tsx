import { Button, Checkbox, Field, Select } from '@fluentui/react-components'
import { ChevronRightRegular, RecordRegular } from '@fluentui/react-icons'
import type { MusicAlbum, MusicAlbumType, MusicArtistAlbumPage } from '@/shared/api/generated'
import { MusicFeedback, MusicPagination, type TranslateMusic } from './DetailControls'

const releaseTypes: MusicAlbumType[] = [
  'all',
  'album',
  'single',
  'ep',
  'broadcast',
  'other',
  'compilation',
  'soundtrack',
  'live',
  'remix',
]

export function ArtistReleases({
  result,
  type,
  selected,
  busy,
  pending,
  error,
  load,
  retry,
  toggle,
  open,
  clear,
  subscribe,
  t,
}: {
  result: MusicArtistAlbumPage | null
  type: MusicAlbumType
  selected: ReadonlyMap<string, MusicAlbum>
  busy: boolean
  pending?: boolean
  error: string
  load: (page: number, type: MusicAlbumType | null) => void
  retry: () => void
  toggle: (album: MusicAlbum, checked: boolean) => void
  open: (album: MusicAlbum) => void
  clear: () => void
  subscribe: () => void
  t: TranslateMusic
}) {
  const title = t('musicArtistCatalog')
  return (
    <section className="music-detail-section" aria-label={title} aria-busy={busy}>
      <div className="music-detail-heading-row">
        <h3>{title}</h3>
        <Field className="music-release-type" orientation="horizontal" label={t('musicAlbumType')}>
          <Select
            value={type}
            disabled={pending}
            onChange={(_, data) => load(1, data.value === 'all' ? null : (data.value as MusicAlbumType))}
          >
            {releaseTypes.map((value) => (
              <option key={value} value={value}>
                {t(`musicType_${value}`)}
              </option>
            ))}
          </Select>
        </Field>
      </div>
      <MusicFeedback loading={busy} error={error} retry={retry} disabled={pending} t={t} />
      {result && <p className="music-detail-muted">{t('musicCatalogResults', { count: result.total })}</p>}
      {selected.size > 0 && (
        <div className="music-selection">
          <span>{t('musicArtistSelected', { count: selected.size })}</span>
          <Button size="small" appearance="subtle" disabled={pending} onClick={clear}>
            {t('clear')}
          </Button>
          <Button size="small" appearance="primary" disabled={busy || pending} onClick={subscribe}>
            {t('musicArtistSubscribeSelected')}
          </Button>
          <small>{t('musicArtistSubscribeHint')}</small>
        </div>
      )}
      {result?.albums.length ? (
        <ul className="music-detail-list">
          {result.albums.map((album) => (
            <li key={album.id} className="music-artist-release">
              <Checkbox
                aria-label={t('musicArtistSelectAlbum', { title: album.title })}
                checked={selected.has(album.id)}
                disabled={pending || busy || (!selected.has(album.id) && selected.size >= 50)}
                onChange={(_, data) => toggle(album, data.checked === true)}
              />
              <Button
                className="music-artist-release-button"
                appearance="subtle"
                disabled={pending}
                onClick={() => open(album)}
              >
                <RecordRegular className="music-detail-row-icon" aria-hidden />
                <span className="music-detail-row-copy">
                  <strong>{album.title}</strong>
                  {album.release_date && <small>{album.release_date}</small>}
                </span>
                <ChevronRightRegular aria-hidden />
              </Button>
            </li>
          ))}
        </ul>
      ) : (
        !busy && !error && <p className="music-detail-muted">{t('musicCatalogEmpty')}</p>
      )}
      {result && (
        <MusicPagination
          page={result.page}
          pages={result.pages}
          label={title}
          disabled={busy || pending}
          change={(page) => load(page, result.album_type)}
          t={t}
        />
      )}
    </section>
  )
}
