import { Button, MessageBar, MessageBarBody } from '@fluentui/react-components'
import { ArrowSyncRegular } from '@fluentui/react-icons'
import { useEffect, useState } from 'react'
import type { TranslateEpisodes } from '@/features/discovery/EpisodeOrder'
import { api, errorMessage } from '@/shared/api/client'
import type { Subscription, SubscriptionFiles } from '@/shared/api/generated'
import { SubscriptionDialog, SubscriptionLoading } from './SubscriptionDialog'

export function Files({
  subscription,
  close,
  t,
}: {
  subscription: Pick<Subscription, 'id' | 'media' | 'season'>
  close: () => void
  t: TranslateEpisodes
}) {
  const [attempt, setAttempt] = useState(0)
  const [result, setResult] = useState<{ attempt: number; data?: SubscriptionFiles; error?: unknown }>()
  const { id, media, season: selectedSeason } = subscription
  useEffect(() => {
    let active = true
    void api({ type: 'subscription_files', args: { id } }).then(
      (data) => {
        if (active) setResult({ attempt, data })
      },
      (error: unknown) => {
        if (active) setResult({ attempt, error })
      },
    )
    return () => {
      active = false
    }
  }, [id, attempt])

  const current = result?.attempt === attempt ? result : undefined
  return (
    <SubscriptionDialog title={`${t('subscriptionFiles')} · ${media.title}`} closeLabel={t('close')} close={close}>
      {!current && <SubscriptionLoading label={t('loading')} />}
      {current?.error != null && (
        <>
          <MessageBar intent="error" role="alert">
            <MessageBarBody>{errorMessage(current.error)}</MessageBarBody>
          </MessageBar>
          <div className="subscription-dialog-actions">
            <Button type="button" icon={<ArrowSyncRegular />} onClick={() => setAttempt((value) => value + 1)}>
              {t('torrentFilesReload')}
            </Button>
          </div>
        </>
      )}
      {current?.data && !current.data.episodes.length && (
        <p className="subscription-file-source">{t('subscriptionFilesEmpty')}</p>
      )}
      {current?.data?.episodes.map(({ season, episode, files }) => (
        <section key={`${season}:${episode}`} className="episode-files">
          {media.kind === 'tv' && (
            <h3>
              {season != null && selectedSeason == null && <>{t('seasonNumber', { season })} · </>}
              {t('episodeNumber', { number: episode })}
              {files.title && ` · ${files.title}`}
            </h3>
          )}
          {!files.download.length && !files.library.length && (
            <p className="subscription-file-source">{t('subscriptionFilesEmpty')}</p>
          )}
          {files.download.length > 0 && (
            <div>
              <h4>{t('downloads')}</h4>
              <ul>
                {files.download.map((file) => (
                  <li key={`${file.downloader}:${file.hash}:${file.file_path}`}>
                    <span className="subscription-file-path">{file.file_path}</span>
                    {file.downloader && <small className="subscription-file-source">{file.downloader}</small>}
                  </li>
                ))}
              </ul>
            </div>
          )}
          {files.library.length > 0 && (
            <div>
              <h4>{t('library')}</h4>
              <ul>
                {files.library.map((file) => (
                  <li key={`${'server' in file ? file.server : file.storage}:${file.file_path}`}>
                    <span className="subscription-file-path">{file.file_path}</span>
                    <small className="subscription-file-source">
                      {'server' in file ? file.server : t(file.storage === 'local' ? 'localLibrary' : 'storageRemote')}
                    </small>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </section>
      ))}
    </SubscriptionDialog>
  )
}
