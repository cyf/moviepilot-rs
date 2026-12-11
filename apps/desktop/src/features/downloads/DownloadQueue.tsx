import {
  Badge,
  Button,
  Checkbox,
  MessageBar,
  MessageBarBody,
  MessageBarTitle,
  ProgressBar,
  Select,
  Table,
  TableBody,
  TableCell,
  TableHeader,
  TableHeaderCell,
  TableRow,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import {
  ArrowRightRegular,
  DeleteRegular,
  DocumentRegular,
  FolderOpenRegular,
  OptionsRegular,
  PauseRegular,
  PlayRegular,
  ShieldCheckmarkRegular,
} from '@fluentui/react-icons'
import type { Download, DownloadQueueAction } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './queue.css'

type Control = 'resume' | 'pause' | 'recheck'
type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string
export type QueueRow = {
  download: Download
  selected: boolean
  status: string
  size: string
  speed: string
  canOrganize: boolean
  busy: boolean
  queueBusy: boolean
}
export type QueueView = {
  rows: QueueRow[]
  selected: number
  priority: boolean
  batchControlBusy: boolean
  batchRemovalBusy: boolean
  filesBusy: boolean
  settingsBusy: boolean
  removeBusy: boolean
  batchResult: { succeeded: number; failures: { hash: string; name: string; message: string }[] } | null
}
type Actions = {
  search: () => void
  selectAll: (selected: boolean) => void
  select: (download: Download, selected: boolean) => void
  batch: (action: Control) => void
  batchRemove: () => void
  control: (download: Download, action: Control) => void
  priority: (download: Download, action: DownloadQueueAction) => void
  files: (download: Download) => void
  settings: (download: Download) => void
  remove: (download: Download) => void
  organize: (download: Download) => void
}

const order = {
  top: 'downloadQueueTop',
  up: 'downloadQueueUp',
  down: 'downloadQueueDown',
  bottom: 'downloadQueueBottom',
} as const satisfies Record<DownloadQueueAction, TranslationKey>

export function DownloadQueue({ view, actions, t }: { view: QueueView; actions: Actions; t: Translate }) {
  const restoreDialogFocus = useRestoreFocusTarget()
  return (
    <div className="download-queue">
      {view.batchResult && (
        <div className="download-batch-feedback">
          <MessageBar role="status" intent={view.batchResult.failures.length ? 'info' : 'success'}>
            <MessageBarBody>
              {t('downloadBatchResult', {
                succeeded: view.batchResult.succeeded,
                failed: view.batchResult.failures.length,
              })}
            </MessageBarBody>
          </MessageBar>
          {view.batchResult.failures.length > 0 && (
            <MessageBar role="alert" intent="error">
              <MessageBarBody>
                <MessageBarTitle>{t('downloadBatchFailures')}</MessageBarTitle>
                <ul className="download-batch-failures">
                  {view.batchResult.failures.map(({ hash, name, message }) => (
                    <li key={hash}>
                      <strong>{name}</strong>
                      <div>{message}</div>
                    </li>
                  ))}
                </ul>
              </MessageBarBody>
            </MessageBar>
          )}
        </div>
      )}
      {!view.rows.length ? (
        <section className="download-empty">
          <h3>{t('noDownloads')}</h3>
          <Button appearance="primary" iconPosition="after" icon={<ArrowRightRegular />} onClick={actions.search}>
            {t('searchAction')}
          </Button>
        </section>
      ) : (
        <>
          <div className="download-batch-bar">
            <Checkbox
              aria-label={t('downloadSelectAll')}
              label={t('downloadSelectionCount', { count: view.selected })}
              checked={view.selected === 0 ? false : view.selected === view.rows.length ? true : 'mixed'}
              onChange={(_, data) => actions.selectAll(data.checked === true)}
            />
            <div className="download-batch-actions">
              <Button
                size="small"
                icon={<PlayRegular />}
                disabled={!view.selected || view.batchControlBusy}
                onClick={() => actions.batch('resume')}
              >
                {t('downloadBatchResume')}
              </Button>
              <Button
                size="small"
                icon={<PauseRegular />}
                disabled={!view.selected || view.batchControlBusy}
                onClick={() => actions.batch('pause')}
              >
                {t('downloadBatchPause')}
              </Button>
              <Button
                size="small"
                icon={<ShieldCheckmarkRegular />}
                disabled={!view.selected || view.selected > 100 || view.batchControlBusy}
                onClick={() => actions.batch('recheck')}
              >
                {t('downloadBatchRecheck')}
              </Button>
              <Button
                {...restoreDialogFocus}
                size="small"
                icon={<DeleteRegular />}
                disabled={!view.selected || view.batchRemovalBusy}
                aria-haspopup="dialog"
                onClick={actions.batchRemove}
              >
                {t('downloadBatchRemove')}
              </Button>
            </div>
          </div>
          <div className="download-list">
            <Table aria-label={t('downloads')}>
              <TableHeader>
                <TableRow>
                  <TableHeaderCell className="queue-check" />
                  <TableHeaderCell>{t('name')}</TableHeaderCell>
                  <TableHeaderCell className="queue-state">{t('state')}</TableHeaderCell>
                  <TableHeaderCell className="queue-progress-header">{t('progress')}</TableHeaderCell>
                  <TableHeaderCell className="queue-speed">{t('speed')}</TableHeaderCell>
                  <TableHeaderCell className="queue-action-header" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {view.rows.map((row) => {
                  const item = row.download
                  const { name } = item
                  const state = item.state.toLowerCase()
                  const paused = state.includes('stop') || state.includes('pause')
                  const progress = Math.min(1, Math.max(0, item.progress))
                  const action = paused ? 'resume' : 'pause'
                  return (
                    <TableRow key={item.hash} className="download-card">
                      <TableCell className="queue-check">
                        <Checkbox
                          checked={row.selected}
                          aria-label={t('downloadSelectItem', { name })}
                          onChange={(_, data) => actions.select(item, data.checked === true)}
                        />
                      </TableCell>
                      <TableCell>
                        <div className="queue-name">
                          <strong>{name}</strong>
                          <span>{row.size}</span>
                        </div>
                      </TableCell>
                      <TableCell>
                        <Badge
                          appearance="tint"
                          color={paused ? 'warning' : row.canOrganize ? 'success' : 'informative'}
                        >
                          {row.status}
                        </Badge>
                      </TableCell>
                      <TableCell>
                        <div className="queue-progress">
                          <ProgressBar value={Math.round(progress * 100)} max={100} aria-label={name} />
                          <span>{(progress * 100).toFixed(1)}%</span>
                        </div>
                      </TableCell>
                      <TableCell className="queue-speed">{row.speed}/s</TableCell>
                      <TableCell>
                        <div className="queue-actions">
                          {view.priority && (
                            <Select
                              size="small"
                              className="queue-order-select"
                              aria-label={t('downloadQueueOrder', { name })}
                              value=""
                              disabled={row.queueBusy}
                              onChange={(_, data) => {
                                if (Object.hasOwn(order, data.value))
                                  actions.priority(item, data.value as DownloadQueueAction)
                              }}
                            >
                              <option value="">{t('downloadQueueAction')}</option>
                              {Object.entries(order).map(([value, label]) => (
                                <option key={value} value={value}>
                                  {t(label)}
                                </option>
                              ))}
                            </Select>
                          )}
                          <Button
                            appearance="subtle"
                            size="small"
                            icon={paused ? <PlayRegular /> : <PauseRegular />}
                            disabled={row.busy}
                            aria-label={t(action)}
                            title={t(action)}
                            onClick={() => actions.control(item, action)}
                          />
                          <Button
                            appearance="subtle"
                            size="small"
                            icon={<ShieldCheckmarkRegular />}
                            disabled={row.busy || state.startsWith('checking')}
                            aria-label={t('downloadRecheck', { name })}
                            title={t('downloadRecheck', { name })}
                            onClick={() => actions.control(item, 'recheck')}
                          />
                          <Button
                            {...restoreDialogFocus}
                            appearance="subtle"
                            size="small"
                            icon={<DocumentRegular />}
                            aria-haspopup="dialog"
                            disabled={view.filesBusy}
                            aria-label={t('torrentFilesButton', { name })}
                            title={t('torrentFilesButton', { name })}
                            onClick={() => actions.files(item)}
                          />
                          <Button
                            {...restoreDialogFocus}
                            appearance="subtle"
                            size="small"
                            icon={<OptionsRegular />}
                            aria-haspopup="dialog"
                            disabled={view.settingsBusy}
                            aria-label={t('torrentSettingsButton', { name })}
                            title={t('torrentSettingsButton', { name })}
                            onClick={() => actions.settings(item)}
                          />
                          <Button
                            {...restoreDialogFocus}
                            appearance="subtle"
                            size="small"
                            icon={<DeleteRegular />}
                            aria-haspopup="dialog"
                            disabled={view.removeBusy}
                            aria-label={t('removeDownload', { name })}
                            title={t('removeDownload', { name })}
                            onClick={() => actions.remove(item)}
                          />
                          {row.canOrganize && (
                            <Button
                              {...restoreDialogFocus}
                              aria-haspopup="dialog"
                              size="small"
                              icon={<FolderOpenRegular />}
                              onClick={() => actions.organize(item)}
                            >
                              {t('organize')}
                            </Button>
                          )}
                        </div>
                      </TableCell>
                    </TableRow>
                  )
                })}
              </TableBody>
            </Table>
          </div>
        </>
      )}
    </div>
  )
}
