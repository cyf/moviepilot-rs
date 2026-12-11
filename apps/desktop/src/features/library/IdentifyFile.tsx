import { Button, Field, Input, MessageBar, MessageBarBody, Select, Spinner } from '@fluentui/react-components'
import { CheckmarkRegular, SearchRegular } from '@fluentui/react-icons'
import type { Media } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { LibraryReview } from './LibraryReview'

export function IdentifyFile({
  path,
  query,
  kind,
  season,
  episodes,
  remote,
  busy,
  searched,
  candidates,
  selected,
  error,
  setQuery,
  setKind,
  setSeason,
  setEpisodes,
  search,
  choose,
  confirm,
  close,
  t,
}: {
  path: string
  query: string
  kind: string
  season: number
  episodes: string
  remote: boolean
  busy: boolean
  searched: boolean
  candidates: Media[]
  selected: number | undefined
  error: string
  setQuery: (query: string) => void
  setKind: (kind: string) => void
  setSeason: (season: number) => void
  setEpisodes: (episodes: string) => void
  search: () => void
  choose: (media: Media) => void
  confirm: () => void
  close: () => void
  t: (key: TranslationKey) => string
}) {
  return (
    <LibraryReview
      title={t('identifyFile')}
      busy={busy}
      close={close}
      actions={
        <>
          <Button disabled={busy} onClick={close}>
            {t('cancel')}
          </Button>
          <Button appearance="primary" disabled={busy || selected === undefined} onClick={confirm}>
            {t('confirmFileMatch')}
          </Button>
        </>
      }
    >
      <p className="library-review-muted">{path}</p>
      <form
        className="library-identify-search"
        onSubmit={(event) => {
          event.preventDefault()
          if (!busy && query.trim()) search()
        }}
      >
        <Input
          value={query}
          aria-label={t('searchMedia')}
          disabled={busy}
          required
          onChange={(_, data) => setQuery(data.value)}
        />
        <Select
          value={kind}
          aria-label={t('workflowMediaType')}
          disabled={busy}
          onChange={(_, data) => setKind(data.value)}
        >
          <option value="movie">{t('movies')}</option>
          <option value="tv">{t('tv')}</option>
        </Select>
        <Button
          type="submit"
          disabled={busy || !query.trim()}
          icon={busy ? <Spinner size="tiny" /> : <SearchRegular />}
        >
          {t('searchAction')}
        </Button>
      </form>
      {searched && !candidates.length && <p role="status">{t('noResults')}</p>}
      {!!candidates.length && (
        <ul className="library-review-list library-identify-results">
          {candidates.map((media) => (
            <li key={media.id}>
              <Button
                appearance="subtle"
                aria-label={[media.title, media.year].filter(Boolean).join(' ')}
                aria-pressed={media.id === selected}
                disabled={busy}
                icon={media.id === selected ? <CheckmarkRegular /> : undefined}
                iconPosition="after"
                onClick={() => choose(media)}
              >
                {media.poster && <img src={media.poster} alt="" />}
                <span>
                  <strong>{media.title}</strong>
                  {media.year && <small>{media.year}</small>}
                </span>
              </Button>
            </li>
          ))}
        </ul>
      )}
      {kind === 'tv' && !remote && (
        <div className="library-identify-episodes">
          <Field label={t('season')}>
            <Input
              type="number"
              value={Number.isFinite(season) ? String(season) : ''}
              min={0}
              max={99}
              required
              disabled={busy}
              onChange={(event) => setSeason(event.currentTarget.valueAsNumber)}
            />
          </Field>
          <Field label={t('fileEpisodes')} hint={t('fileEpisodesHint')}>
            <Input
              value={episodes}
              placeholder="1,2,3"
              required
              disabled={busy}
              onChange={(_, data) => setEpisodes(data.value)}
            />
          </Field>
        </div>
      )}
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
    </LibraryReview>
  )
}
