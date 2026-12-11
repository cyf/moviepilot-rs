import {
  Button,
  Checkbox,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Input,
  MessageBar,
  MessageBarBody,
  Select,
  Spinner,
  Table,
  TableBody,
  TableCell,
  TableHeader,
  TableHeaderCell,
  TableRow,
  Tooltip,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import {
  ArrowClockwiseRegular,
  ArrowDownloadRegular,
  ArrowUpRegular,
  ChevronRightRegular,
  CopyRegular,
  DeleteRegular,
  DocumentArrowDownRegular,
  DocumentRegular,
  EditRegular,
  EyeRegular,
  FolderAddRegular,
  FolderRegular,
  SearchRegular,
} from '@fluentui/react-icons'
import type { ReactElement, ReactNode } from 'react'
import type { StorageEntry, StorageImagePreview } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './storage-browser.css'

export type TranslateStorage = (key: TranslationKey, args?: Record<string, string | number>) => string
type Row = {
  entry: StorageEntry
  kind: string
  size: string
  date: string
  mutable: boolean
  previewable: boolean
  download: boolean
  selected: boolean
}

function FileAction({
  label,
  icon,
  onClick,
  disabled,
  busy,
}: {
  label: string
  icon: ReactElement
  onClick: () => void
  disabled?: boolean
  busy?: boolean
}) {
  return (
    <Tooltip content={label} relationship="inaccessible">
      <Button
        size="small"
        appearance="subtle"
        icon={icon}
        aria-label={label}
        aria-busy={busy}
        disabled={disabled}
        onClick={onClick}
      />
    </Tooltip>
  )
}

export function StorageImage({
  preview,
  close,
  t,
}: {
  preview: StorageImagePreview
  close: () => void
  t: TranslateStorage
}) {
  const restore = useRestoreFocusSource()
  const label = t('storagePreviewTitle')
  return (
    <Dialog
      open
      onOpenChange={(_, data) => {
        if (!data.open && data.type !== 'backdropClick') close()
      }}
    >
      <DialogSurface
        {...restore}
        aria-label={label}
        className="storage-image-dialog"
        backdrop={{ className: 'storage-operation-backdrop' }}
      >
        <DialogBody>
          <DialogTitle>{label}</DialogTitle>
          <DialogContent className="storage-image-content">
            <img
              src={`data:${preview.mime_type};base64,${preview.data}`}
              width={preview.width}
              height={preview.height}
              alt={label}
            />
            <p className="storage-operation-path">
              {preview.width} × {preview.height}
            </p>
          </DialogContent>
          <DialogActions>
            <Button onClick={close}>{t('close')}</Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}

export function StorageBrowser({
  roots,
  root,
  currentPath,
  breadcrumbs,
  busy,
  loading,
  noRoot,
  hasPage,
  readOnly,
  showHidden,
  query,
  selecting,
  count,
  canTransfer,
  rows,
  page,
  pages,
  total,
  truncated,
  trash,
  previewing,
  error,
  job,
  commands,
  t,
}: {
  roots: { id: string; label: string; available: boolean }[]
  root: string
  currentPath: string | null
  breadcrumbs: { path: string; label: string }[]
  busy: boolean
  loading: boolean
  noRoot: boolean
  hasPage: boolean
  readOnly: boolean
  showHidden: boolean
  query: string
  selecting: boolean
  count: number
  canTransfer: boolean
  rows: Row[]
  page: number
  pages: number
  total: number
  truncated: boolean
  trash: boolean
  previewing: string | null
  error: string
  job: ReactNode
  commands: {
    changeRoot: (id: string) => void
    browse: (path: string) => void
    refresh: () => void
    parent: () => void
    showHidden: (checked: boolean) => void
    filter: (query: string) => void
    toggleSelection: () => void
    select: (path: string, checked: boolean) => void
    organize: () => void
    create: () => void
    rename: (entry: StorageEntry) => void
    remove: (entry: StorageEntry) => void
    transfer: (entry: StorageEntry) => void
    preview: (entry: StorageEntry) => void
    download: (entry: StorageEntry) => void
    export: (entry: StorageEntry) => void
    page: (page: number) => void
  }
  t: TranslateStorage
}) {
  return (
    <div className="storage-browser">
      <div className="storage-browser-actions storage-toolbar">
        <Select
          value={root}
          aria-label={t('storageRoot')}
          disabled={busy}
          onChange={(_, data) => commands.changeRoot(data.value)}
        >
          {roots.map((item) => (
            <option key={item.id} value={item.id} disabled={!item.available}>
              {item.label}
              {item.available ? '' : ` · ${t('storageUnavailable')}`}
            </option>
          ))}
        </Select>
        <Button disabled={busy || readOnly || !hasPage} icon={<FolderAddRegular />} onClick={commands.create}>
          {t('storageNewFolder')}
        </Button>
        <Button appearance="subtle" disabled={busy} icon={<ArrowClockwiseRegular />} onClick={commands.refresh}>
          {t('refresh')}
        </Button>
      </div>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {job}
      <section className="storage-panel" aria-busy={loading}>
        <div className="storage-pathbar">
          <div className="storage-browser-actions">
            <Button
              size="small"
              appearance="subtle"
              icon={<ArrowUpRegular />}
              disabled={!breadcrumbs.at(-1)?.path || busy}
              onClick={commands.parent}
            >
              {t('storageParent')}
            </Button>
            {breadcrumbs.map((crumb, index) => (
              <span key={crumb.path} className="storage-crumb">
                {index > 0 && <ChevronRightRegular aria-hidden="true" />}
                {crumb.path === currentPath ? (
                  <strong className="storage-current-path" aria-current="location">
                    {crumb.label}
                  </strong>
                ) : (
                  <Button size="small" appearance="subtle" disabled={busy} onClick={() => commands.browse(crumb.path)}>
                    {crumb.label}
                  </Button>
                )}
              </span>
            ))}
          </div>
          <Checkbox
            label={t('storageShowHidden')}
            checked={showHidden}
            disabled={busy}
            onChange={(_, data) => commands.showHidden(data.checked === true)}
          />
        </div>
        <div className="storage-browser-actions storage-filter">
          <Input
            contentBefore={<SearchRegular />}
            value={query}
            aria-label={t('storageFilter')}
            placeholder={t('storageFilter')}
            disabled={!hasPage}
            onChange={(_, data) => commands.filter(data.value)}
          />
          {hasPage && canTransfer && (!!rows.length || selecting) && (
            <>
              <Button disabled={busy} aria-pressed={selecting} onClick={commands.toggleSelection}>
                {t('storageSelectEntries')}
              </Button>
              {selecting && (
                <Button appearance="primary" disabled={busy || !count} onClick={commands.organize}>
                  {t('storageOrganizeSelected', { count })}
                </Button>
              )}
            </>
          )}
          {hasPage && <p className="storage-preview-hint">{t('storagePreviewHint')}</p>}
        </div>
        {loading ? (
          <Spinner className="storage-state" size="small" label={t('loading')} />
        ) : noRoot ? (
          <div className="storage-state">
            <h3>{t('storageNotConfigured')}</h3>
            <p>{t('storageConfigureHint')}</p>
          </div>
        ) : hasPage && !rows.length ? (
          <div className="storage-state">
            <h3>{t(query ? 'storageNoResults' : 'storageEmpty')}</h3>
          </div>
        ) : (
          hasPage && (
            <div className="storage-table-scroll">
              <Table className="storage-table" size="small">
                <TableHeader>
                  <TableRow>
                    <TableHeaderCell>{t('name')}</TableHeaderCell>
                    <TableHeaderCell>{t('type')}</TableHeaderCell>
                    <TableHeaderCell>{t('size')}</TableHeaderCell>
                    <TableHeaderCell>{t('modified')}</TableHeaderCell>
                    <TableHeaderCell>{t('storageActions')}</TableHeaderCell>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {rows.map(({ entry, kind, size, date, mutable, previewable, download, selected }) => {
                    const folder = entry.kind === 'directory'
                    const file = entry.kind === 'file'
                    const previewPending = previewing === entry.path
                    const canOpen = folder && !!entry.revision
                    return (
                      <TableRow key={entry.path}>
                        <TableCell>
                          <div className="storage-file-name">
                            {selecting && mutable && (
                              <Checkbox
                                aria-label={t('storageSelectEntry', { name: entry.name })}
                                checked={selected}
                                disabled={busy || (!selected && count >= 100)}
                                onChange={(_, data) => commands.select(entry.path, data.checked === true)}
                              />
                            )}
                            {canOpen ? (
                              <Button
                                className="storage-name"
                                size="small"
                                appearance="subtle"
                                disabled={busy}
                                icon={<FolderRegular />}
                                onClick={() => commands.browse(entry.path)}
                              >
                                {entry.name}
                              </Button>
                            ) : (
                              <span className="storage-static-name">
                                {folder ? <FolderRegular /> : <DocumentRegular />}
                                {entry.name}
                              </span>
                            )}
                          </div>
                        </TableCell>
                        <TableCell>{kind}</TableCell>
                        <TableCell>{size}</TableCell>
                        <TableCell>{date}</TableCell>
                        <TableCell className="storage-actions">
                          <div>
                            <FileAction
                              label={t('storagePreview')}
                              icon={previewPending ? <Spinner size="tiny" /> : <EyeRegular />}
                              disabled={busy || previewPending || !previewable}
                              busy={previewPending}
                              onClick={() => commands.preview(entry)}
                            />
                            {file && download && (
                              <FileAction
                                label={t('storageDownload')}
                                icon={<ArrowDownloadRegular />}
                                disabled={busy || !entry.revision}
                                onClick={() => commands.download(entry)}
                              />
                            )}
                            {canTransfer && (file || folder) && (
                              <FileAction
                                label={t(folder ? 'storageTransferFolder' : 'storageTransfer')}
                                icon={<CopyRegular />}
                                disabled={busy || !entry.revision}
                                onClick={() => commands.transfer(entry)}
                              />
                            )}
                            <FileAction
                              label={t('storageExportFile', { name: entry.name })}
                              icon={<DocumentArrowDownRegular />}
                              disabled={busy || !file || !entry.revision}
                              onClick={() => commands.export(entry)}
                            />
                            <FileAction
                              label={t('storageRename')}
                              icon={<EditRegular />}
                              disabled={busy || readOnly || !mutable}
                              onClick={() => commands.rename(entry)}
                            />
                            <FileAction
                              label={t(trash ? 'storageTrash' : 'storageDelete')}
                              icon={<DeleteRegular />}
                              disabled={busy || readOnly || !mutable}
                              onClick={() => commands.remove(entry)}
                            />
                          </div>
                        </TableCell>
                      </TableRow>
                    )
                  })}
                </TableBody>
              </Table>
            </div>
          )
        )}
        {!!total && (
          <div className="storage-pagination">
            <span>{t('storageRange', { start: (page - 1) * 50 + 1, end: Math.min(page * 50, total), total })}</span>
            <Button size="small" disabled={page <= 1 || busy} onClick={() => commands.page(page - 1)}>
              {t('storagePrevious')}
            </Button>
            <Button size="small" disabled={page >= pages || busy} onClick={() => commands.page(page + 1)}>
              {t('storageNext')}
            </Button>
          </div>
        )}
        {truncated && (
          <MessageBar intent="warning">
            <MessageBarBody>{t('storageTruncated')}</MessageBarBody>
          </MessageBar>
        )}
      </section>
    </div>
  )
}
