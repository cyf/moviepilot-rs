import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  Spinner,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import { DismissRegular } from '@fluentui/react-icons'
import { CategoryPicker } from '@/features/classification/CategoryPicker'
import { ReleaseSubtitles } from '@/features/library/ReleaseSubtitles'
import type { DownloaderConnections } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { DestinationDirectory, DownloaderTarget } from './DestinationFields'
import './review-download.css'

type Translate = (key: TranslationKey, params?: Record<string, string>) => string
export type DownloadReviewItem = {
  id: string
  name: string
  metadata: string[]
  subtitles: boolean
}

export function ReviewDownload({
  item,
  downloaderName,
  instances,
  target,
  directory,
  inheritedDirectory,
  category,
  categoryKind,
  checking,
  submitting,
  ready,
  registryFailure,
  destinationFailure,
  submissionFailure,
  changeTarget,
  changeDirectory,
  changeCategory,
  reloadRegistry,
  reviewDestination,
  close,
  submit,
  t,
}: {
  item: DownloadReviewItem | null
  downloaderName: string
  instances: DownloaderConnections['instances']
  target: string | null
  directory: string | null
  inheritedDirectory?: string | null
  category: string | null
  categoryKind?: string
  checking: boolean
  submitting: boolean
  ready: boolean
  registryFailure: unknown
  destinationFailure: string
  submissionFailure: string
  changeTarget: (value: string | null) => void
  changeDirectory: (value: string | null) => void
  changeCategory: (value: string | null) => void
  reloadRegistry: () => void
  reviewDestination: () => void
  close: () => void
  submit: () => void
  t: Translate
}) {
  const restore = useRestoreFocusSource()
  return (
    <Dialog
      open={!!item}
      onOpenChange={(_, { open }) => {
        if (!open && !submitting) close()
      }}
    >
      <DialogSurface
        {...restore}
        className="review-download-dialog"
        backdrop={{ className: 'review-download-backdrop' }}
      >
        <DialogBody>
          <DialogTitle
            action={
              <Button
                appearance="subtle"
                icon={<DismissRegular />}
                aria-label={t('close')}
                disabledFocusable={submitting}
                onClick={close}
              />
            }
          >
            {t('confirmDownload', { downloader: downloaderName })}
          </DialogTitle>
          <DialogContent className="review-download-content">
            <div className="review-download-release">
              <strong>{item?.name}</strong>
              {!!item?.metadata.length && <p>{item.metadata.join(' · ')}</p>}
            </div>
            {item?.subtitles && <ReleaseSubtitles key={item.id} releaseId={item.id} t={t} />}
            <fieldset className="review-download-fields" disabled={submitting}>
              <DownloaderTarget
                selected={target}
                instances={instances}
                siteRouting
                showHint={false}
                failure={registryFailure}
                change={changeTarget}
                retry={reloadRegistry}
                t={t}
              />
              <DestinationDirectory
                directory={directory}
                inherited={inheritedDirectory}
                change={changeDirectory}
                t={t}
              />
              {categoryKind && <CategoryPicker kind={categoryKind} value={category} change={changeCategory} t={t} />}
            </fieldset>
            {checking && <Spinner size="tiny" label={t('working')} />}
            {destinationFailure && (
              <MessageBar intent="error" role="alert">
                <MessageBarBody>{destinationFailure}</MessageBarBody>
                <MessageBarActions>
                  <Button onClick={reviewDestination}>{t('downloaderReviewDestination')}</Button>
                </MessageBarActions>
              </MessageBar>
            )}
            {submissionFailure && (
              <MessageBar intent="error" role="alert">
                <MessageBarBody>{submissionFailure}</MessageBarBody>
              </MessageBar>
            )}
          </DialogContent>
          <DialogActions fluid>
            <Button disabledFocusable={submitting} onClick={close}>
              {t('cancel')}
            </Button>
            <Button appearance="primary" disabled={submitting || !ready} onClick={submit}>
              {t(submitting ? 'working' : 'sendDownload')}
            </Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
