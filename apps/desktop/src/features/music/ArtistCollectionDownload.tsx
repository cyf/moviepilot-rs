import DownloadDirectory from '@/features/downloads/DownloadDirectory'
import DownloaderSelector from '@/features/downloads/DownloaderSelector'
import { api, errorMessage } from '@/shared/api/client'
import type { DownloadDestination } from '@/shared/api/generated'
import { forwardEvent } from '@/shared/form-controls'
import './ArtistCollectionDownload.css'
import { component, desktopStrings, state as observableState } from '@/shared/controller'

const ArtistCollectionDownload = component<{ artistId: string; artistName: string }>((scope, props) => {
  const { t } = desktopStrings()
  const link = observableState('')
  const downloader = observableState<string | null>(null)
  const directory = observableState<string | null>(null)
  const reviewed = observableState<{ id: string; destination: DownloadDestination } | null>(null)
  const busy = observableState(false)
  const failure = observableState('')
  const submitted = observableState(false)

  scope.watch(
    [link, downloader, directory],
    () => {
      reviewed.value = null
      failure.value = ''
      submitted.value = false
    },
    { flush: 'sync' },
  )

  async function submit() {
    if (busy.value || !link.value.trim()) return
    const currentLink = link.value.trim()
    const currentDownloader = downloader.value
    const currentDirectory = directory.value
    const previous = reviewed.value
    busy.value = true
    failure.value = ''
    try {
      if (previous) {
        await api({
          type: 'submit_artist_collection',
          args: {
            artist_id: props.artistId,
            release_id: previous.id,
            download_directory: currentDirectory,
            downloader_id: currentDownloader,
            destination_fingerprint: previous.destination.fingerprint,
          },
        })
        reviewed.value = null
        link.value = ''
        submitted.value = true
        return
      }
      const release = await api({
        type: 'prepare_download_link',
        args: { link: currentLink, title: t('musicArtistCollectionTitle', { name: props.artistName }) },
      })
      const destination = await api({
        type: 'download_destination',
        args: { release_id: release.guid, downloader_id: currentDownloader, download_directory: currentDirectory },
      })
      if (
        currentLink === link.value.trim() &&
        currentDownloader === downloader.value &&
        currentDirectory === directory.value
      ) {
        reviewed.value = { id: release.guid, destination }
      }
    } catch (error) {
      reviewed.value = null
      failure.value = errorMessage(error)
    } finally {
      busy.value = false
    }
  }
  return () => {
    const renderedBusy = busy.value
    const renderedLink = link.value
    const renderedDownloader = downloader.value
    const renderedReviewed = reviewed.value
    const renderedDirectory = directory.value
    const renderedFailure = failure.value
    const renderedSubmitted = submitted.value
    return (
      <details className={'artist-collection'} data-screen-artist-collection-download={''}>
        <summary data-screen-artist-collection-download={''}>{t('musicArtistCollectionDownload')}</summary>
        <form
          onSubmit={($event) => {
            $event.preventDefault()
            forwardEvent(submit, $event)
          }}
          data-screen-artist-collection-download={''}
        >
          <fieldset disabled={renderedBusy} data-screen-artist-collection-download={''}>
            <label data-screen-artist-collection-download={''}>
              {t('downloadLink')}
              <input
                type={'password'}
                maxLength={8192}
                autoComplete={'off'}
                required={true}
                data-screen-artist-collection-download={''}
                value={renderedLink ?? ''}
                onChange={($event) => {
                  link.value = $event.currentTarget.value
                }}
              />
            </label>
            <DownloaderSelector
              modelValue={renderedDownloader}
              onModelValueChange={(value) => {
                downloader.value = value as typeof downloader.value
              }}
            />
            <DownloadDirectory
              inherited={renderedReviewed?.destination.default_directory}
              modelValue={renderedDirectory}
              onModelValueChange={(value) => {
                directory.value = value as typeof directory.value
              }}
            />
          </fieldset>
          {renderedReviewed ? (
            <p role={'status'} className={'helper'} data-screen-artist-collection-download={''}>
              {renderedReviewed.destination.name}
              {' · '}
              {renderedReviewed.destination.requested_directory ?? t('downloadDirectoryProviderDefault')}
            </p>
          ) : null}
          {renderedFailure ? (
            <p role={'alert'} className={'error-banner'} data-screen-artist-collection-download={''}>
              {renderedFailure}
            </p>
          ) : null}
          {renderedSubmitted ? (
            <p role={'status'} className={'helper'} data-screen-artist-collection-download={''}>
              {t('downloadSent')}
            </p>
          ) : null}
          <button
            type={'submit'}
            disabled={renderedBusy || !renderedLink.trim()}
            className={'button secondary'}
            data-screen-artist-collection-download={''}
          >
            {t(renderedReviewed ? 'download' : 'downloadReviewLink')}
          </button>
        </form>
      </details>
    )
  }
})
export default ArtistCollectionDownload
