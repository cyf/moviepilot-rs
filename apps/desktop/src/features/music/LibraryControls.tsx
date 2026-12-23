import { Button, Checkbox, Field, Input } from '@fluentui/react-components'
import {
  ArchiveRegular,
  ArrowClockwiseRegular,
  FolderSearchRegular,
  StopRegular,
  TagRegular,
} from '@fluentui/react-icons'
import type { TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import './music-controls.css'

export function LibraryControls({
  directory,
  savedDirectory,
  scanning,
  disabled,
  working,
  loading,
  cancelRequested,
  watching,
  recognize,
  organize,
  setDirectory,
  setWatching,
  scan,
  cancel,
  refresh,
  tags,
  cache,
  t,
}: {
  directory: string
  savedDirectory: string
  scanning: boolean
  disabled: boolean
  working: boolean
  loading: boolean
  cancelRequested: boolean
  watching: boolean
  recognize: boolean
  organize: boolean
  setDirectory: (value: string) => void
  setWatching: (watching: boolean, recognize?: boolean, organize?: boolean) => void
  scan: () => void
  cancel: () => void
  refresh: () => void
  tags: () => void
  cache: () => void
  t: (key: TranslationKey, params?: Record<string, string>) => string
}) {
  const directoryBusy = disabled || working || scanning
  return (
    <div className="music-library-controls">
      <div className="music-library-toolbar">
        <Button
          appearance="subtle"
          icon={<ArrowClockwiseRegular />}
          onClick={refresh}
          disabled={disabled || loading || working}
        >
          {t('musicLibraryRefresh')}
        </Button>
        <Button appearance="subtle" icon={<TagRegular />} onClick={tags} disabled={disabled}>
          {t('musicTagging')}
        </Button>
        <Button appearance="subtle" icon={<ArchiveRegular />} onClick={cache} disabled={disabled}>
          {t('musicRecognitionCache')}
        </Button>
      </div>
      <form
        className="music-library-scan"
        onSubmit={(event) => {
          event.preventDefault()
          scan()
        }}
      >
        <div className="music-library-directory-row">
          <Field label={t('musicLibraryRoot')} className="music-library-path">
            <Input
              value={displayPath(directory)}
              maxLength={4096}
              autoComplete="off"
              spellCheck={false}
              onChange={(_, { value }) => setDirectory(value)}
            />
          </Field>
          <Button appearance="primary" type="submit" icon={<FolderSearchRegular />} disabled={directoryBusy}>
            {t('musicLibraryScan')}
          </Button>
          {scanning && (
            <Button icon={<StopRegular />} onClick={cancel} disabled={working || cancelRequested}>
              {t('musicLibraryCancel')}
            </Button>
          )}
        </div>
        {savedDirectory && (
          <p className="music-library-path-note">{t('musicLibrarySavedRoot', { root: savedDirectory })}</p>
        )}
      </form>
      <section className="music-library-watch" aria-label={t('musicLibraryWatch')}>
        <Checkbox
          label={t('musicLibraryWatch')}
          aria-describedby={savedDirectory ? undefined : 'music-library-watch-hint'}
          checked={watching}
          disabled={directoryBusy || !savedDirectory}
          onChange={(_, { checked }) => setWatching(checked === true)}
        />
        {savedDirectory ? null : (
          <p id="music-library-watch-hint" className="music-library-path-note">
            {t('musicLibraryWatchNeedsScan')}
          </p>
        )}
        {watching && (
          <div className="music-library-watch-options">
            <Checkbox
              label={t('musicLibraryWatchRecognition')}
              checked={recognize}
              disabled={directoryBusy}
              onChange={(_, { checked }) => setWatching(true, checked === true)}
            />
            {recognize && (
              <Checkbox
                label={t('musicLibraryWatchOrganization')}
                checked={organize}
                disabled={directoryBusy}
                onChange={(_, { checked }) => setWatching(true, undefined, checked === true)}
              />
            )}
          </div>
        )}
      </section>
    </div>
  )
}
