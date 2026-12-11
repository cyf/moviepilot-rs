import {
  Badge,
  Button,
  Dialog,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Select,
  Spinner,
} from '@fluentui/react-components'
import { DismissRegular, SaveRegular, SearchRegular } from '@fluentui/react-icons'
import type {
  MusicLyricsBatchResult,
  MusicLyricsLookup,
  MusicLyricsPolicy,
  MusicLyricsQuery,
  MusicLyricsScrapeResult,
} from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { MusicFeedback, type TranslateMusic } from './DetailControls'
import './lyrics.css'

const policies: MusicLyricsPolicy[] = ['upgrade', 'missing_only', 'overwrite', 'skip']
const lookupFields = [
  { key: 'title', label: 'musicLyricsTitleField', required: true, limit: 200 },
  { key: 'artist', label: 'musicLyricsArtist', required: true, limit: 200 },
  { key: 'album', label: 'musicLyricsAlbum', required: false, limit: 200 },
  { key: 'version', label: 'musicLyricsVersion', required: false, limit: 200 },
  { key: 'isrc', label: 'musicLyricsIsrc', required: false, limit: 32 },
] as const

function PolicyField({
  value,
  disabled,
  change,
  t,
}: {
  value: MusicLyricsPolicy
  disabled: boolean
  change: (policy: MusicLyricsPolicy) => void
  t: TranslateMusic
}) {
  return (
    <Field label={t('musicLyricsScrapePolicy')}>
      <Select value={value} disabled={disabled} onChange={(_, data) => change(data.value as MusicLyricsPolicy)}>
        {policies.map((policy) => (
          <option key={policy} value={policy}>
            {t(`musicLyricsScrapePolicy_${policy}`)}
          </option>
        ))}
      </Select>
    </Field>
  )
}

export function LyricsLookup({
  draft,
  audioPath,
  policy,
  result,
  scrapeResult,
  error,
  enabled,
  busy,
  writing,
  change,
  changePath,
  changePolicy,
  lookup,
  save,
  t,
}: {
  draft: MusicLyricsQuery
  audioPath: string
  policy: MusicLyricsPolicy
  result: MusicLyricsLookup | null
  scrapeResult: MusicLyricsScrapeResult | null
  error: string
  enabled: boolean
  busy: boolean
  writing: boolean
  change: (patch: Partial<MusicLyricsQuery>) => void
  changePath: (path: string) => void
  changePolicy: (policy: MusicLyricsPolicy) => void
  lookup: () => void
  save: () => void
  t: TranslateMusic
}) {
  const disabled = !enabled || busy || writing
  const lyrics = result?.lyrics
  const text = lyrics?.synced_lyrics?.trim() || lyrics?.plain_lyrics?.trim()
  return (
    <section className="lyrics-lookup" aria-label={t('musicLyricsTitle')}>
      <h2>{t('musicLyricsTitle')}</h2>
      <form
        className="lyrics-form"
        onSubmit={(event) => {
          event.preventDefault()
          lookup()
        }}
      >
        <div className="lyrics-fields">
          {lookupFields.map(({ key, label, required, limit }) => (
            <Field key={key} label={t(label)} required={required}>
              <Input
                value={draft[key]}
                maxLength={limit}
                disabled={disabled}
                onChange={(_, { value }) => change({ [key]: value })}
              />
            </Field>
          ))}
          <Field label={t('musicLyricsDuration')}>
            <Input
              type="number"
              min={0}
              max={86400}
              value={draft.duration_seconds?.toString() ?? ''}
              disabled={disabled}
              onChange={(event) => {
                const value = event.currentTarget.valueAsNumber
                change({ duration_seconds: Number.isFinite(value) ? value : null })
              }}
            />
          </Field>
        </div>
        <Button
          type="submit"
          appearance="primary"
          icon={busy ? <Spinner size="extra-tiny" /> : <SearchRegular />}
          disabled={disabled || !draft.title.trim() || !draft.artist.trim()}
        >
          {t('musicLyricsLookup')}
        </Button>
      </form>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {result && (
        <section className="lyrics-section" aria-label={t('musicLyricsResult')}>
          {lyrics ? (
            <>
              <div className="lyrics-meta">
                <span>{lyrics.provider}</span>
                <span>{t('musicLyricsScore', { score: Math.round(lyrics.match_score) })}</span>
                {lyrics.instrumental && <Badge appearance="tint">{t('musicLyricsInstrumental')}</Badge>}
              </div>
              {text ? <pre>{text}</pre> : <p>{t('musicLyricsNoText')}</p>}
              {lyrics.lyricsfile && <p className="lyrics-path">{lyrics.lyricsfile}</p>}
            </>
          ) : (
            <p>{t('musicLyricsEmpty')}</p>
          )}
        </section>
      )}
      <section className="lyrics-section" aria-label={t('musicLyricsScrapeTitle')}>
        <h3>{t('musicLyricsScrapeTitle')}</h3>
        <div className="lyrics-save-fields">
          <Field label={t('musicLyricsAudioPath')}>
            <Input
              value={audioPath}
              maxLength={4096}
              placeholder={t('musicLyricsAudioPathExample')}
              spellCheck={false}
              disabled={disabled}
              onChange={(_, { value }) => changePath(value)}
            />
          </Field>
          <PolicyField value={policy} disabled={disabled} change={changePolicy} t={t} />
          <Button
            appearance="primary"
            icon={writing ? <Spinner size="extra-tiny" /> : <SaveRegular />}
            disabled={disabled || !lyrics || !audioPath.trim()}
            onClick={save}
          >
            {t(writing ? 'musicLyricsScrapeSaving' : 'musicLyricsScrapeSave')}
          </Button>
        </div>
        {!lyrics && <p className="lyrics-path">{t('musicLyricsScrapeLookupFirst')}</p>}
        {scrapeResult && (
          <div role="status">
            <strong>{t(`musicLyricsScrapeStatus_${scrapeResult.status}` as TranslationKey)}</strong>
            {scrapeResult.path && <p className="lyrics-path">{scrapeResult.path}</p>}
          </div>
        )}
      </section>
    </section>
  )
}

export function LyricsBatch({
  files,
  policy,
  running,
  valid,
  error,
  result,
  noWrite,
  changePolicy,
  run,
  close,
  t,
}: {
  files: readonly { id: string; name: string }[]
  policy: MusicLyricsPolicy
  running: boolean
  valid: boolean
  error: string
  result: MusicLyricsBatchResult | null
  noWrite: number
  changePolicy: (policy: MusicLyricsPolicy) => void
  run: () => void
  close: () => void
  t: TranslateMusic
}) {
  const title = t('musicLyricsBatchTitle')
  const fileNames = new Map(files.map(({ id, name }) => [id, name]))
  return (
    <Dialog
      open
      onOpenChange={(_, data) => {
        if (!data.open && data.type !== 'backdropClick' && !running) close()
      }}
    >
      <DialogSurface
        className="lyrics-batch-dialog"
        backdrop={{ className: 'lyrics-batch-backdrop' }}
        aria-label={title}
      >
        <DialogBody>
          <DialogTitle
            action={
              <Button
                appearance="subtle"
                icon={<DismissRegular />}
                disabled={running}
                aria-label={t('close')}
                onClick={close}
              />
            }
          >
            {title}
          </DialogTitle>
          <DialogContent className="lyrics-batch-content">
            <section className="lyrics-batch-selection" aria-label={t('musicLyricsBatchSelection')}>
              <strong>{t('musicLyricsBatchSelected', { count: files.length })}</strong>
              <p className="lyrics-path">
                {t(files.length > 50 ? 'musicLyricsBatchOverLimit' : 'musicLyricsBatchLimit', { count: files.length })}
              </p>
              {files.length > 0 && (
                <ul className="lyrics-batch-files">
                  {files.map((file) => (
                    <li key={file.id}>{file.name}</li>
                  ))}
                </ul>
              )}
            </section>
            <div className="lyrics-batch-controls">
              <PolicyField value={policy} disabled={running} change={changePolicy} t={t} />
              <Button
                appearance="primary"
                icon={running ? <Spinner size="extra-tiny" /> : <SearchRegular />}
                disabled={!valid || running}
                onClick={run}
              >
                {t(running ? 'musicLyricsBatchRunning' : 'musicLyricsBatchRun')}
              </Button>
            </div>
            <MusicFeedback loading={running} error={error} retry={run} disabled={running} t={t} />
            {result && (
              <section className="lyrics-section" aria-label={t('musicLyricsBatchResult')}>
                <dl className="lyrics-batch-summary">
                  <div>
                    <dt>{t('musicLyricsBatchSaved')}</dt>
                    <dd>{result.saved}</dd>
                  </div>
                  <div>
                    <dt>{t('musicLyricsBatchNoWrite')}</dt>
                    <dd>{noWrite}</dd>
                  </div>
                  <div>
                    <dt>{t('musicLyricsBatchFailed')}</dt>
                    <dd>{result.failed}</dd>
                  </div>
                </dl>
                <ol className="lyrics-batch-outcomes">
                  {result.items.map((item) => (
                    <li key={item.file_id} data-file-id={item.file_id}>
                      <div>
                        <strong>{fileNames.get(item.file_id) ?? item.file_id}</strong>
                        <p>{t(`musicLyricsBatchStatus_${item.status}` as TranslationKey)}</p>
                        {item.path && <p className="lyrics-path">{item.path}</p>}
                      </div>
                      <Badge
                        appearance="tint"
                        color={
                          item.status === 'saved' || item.status === 'upgraded'
                            ? 'success'
                            : ['failed', 'timeout', 'unavailable', 'missing_query'].includes(item.status)
                              ? 'warning'
                              : 'informative'
                        }
                      >
                        {t(`musicLyricsBatchState_${item.status}` as TranslationKey)}
                      </Badge>
                    </li>
                  ))}
                </ol>
              </section>
            )}
          </DialogContent>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
