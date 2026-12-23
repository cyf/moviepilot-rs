import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  Button,
  Checkbox,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Spinner,
} from '@fluentui/react-components'
import { ArrowSyncRegular, DeleteRegular, SaveRegular, ShieldCheckmarkRegular } from '@fluentui/react-icons'
import { useState } from 'react'
import type { BackupPolicy, BackupState, BackupVerification, DatabaseBackup } from '@/shared/api/generated'
import { displayPath } from '@/shared/path'
import './backups.css'

export type BackupTranslate = (key: string, options?: Record<string, string | number>) => string
export type PolicyDraft = Omit<BackupPolicy, 'max_count' | 'retention_days'> & {
  max_count: number | ''
  retention_days: number | ''
}

function Recovery({ t }: { t: BackupTranslate }) {
  return (
    <Accordion role="region" aria-label={t('backupRecoveryTitle')} className="backup-recovery" collapsible>
      <AccordionItem value="recovery">
        <AccordionHeader as="h3">{t('backupRecoveryTitle')}</AccordionHeader>
        <AccordionPanel>
          <div className="backup-recovery-steps">
            <p>{t('backupRecoveryQuit')}</p>
            <p>{t('backupRecoveryProfile')}</p>
            <pre>
              {'mpd --profile <profile> recovery list\nmpd --profile <profile> recovery preview <snapshot-name>'}
            </pre>
            <p>{t('backupRecoveryReview')}</p>
            <pre>
              <code>{'mpd --profile <profile> recovery restore <review-id> --confirm-offline'}</code>
            </pre>
            <p>{t('backupRecoveryInterrupted')}</p>
            <pre>
              {
                'mpd --profile <profile> recovery status\nmpd --profile <profile> recovery recover --finish --confirm-offline\nmpd --profile <profile> recovery recover --rollback --confirm-offline'
              }
            </pre>
          </div>
        </AccordionPanel>
      </AccordionItem>
    </Accordion>
  )
}

function PolicyForm({
  state,
  draft,
  disabled,
  saved,
  date,
  change,
  save,
  reload,
  t,
}: {
  state: BackupState
  draft: PolicyDraft
  disabled: boolean
  saved: boolean
  date: (utc: string) => string
  change: (patch: Partial<PolicyDraft>) => void
  save: () => void
  reload: () => void
  t: BackupTranslate
}) {
  return (
    <form
      className="backup-policy"
      onSubmit={(event) => {
        event.preventDefault()
        save()
      }}
    >
      <h3>{t('backupPolicy')}</h3>
      <div className="backup-policy-switches">
        <Checkbox
          checked={draft.enabled}
          disabled={disabled}
          label={t('backupEnabled')}
          onChange={(_, { checked }) => change({ enabled: checked === true })}
        />
        <Checkbox
          checked={draft.on_upgrade}
          disabled={disabled}
          label={t('backupOnUpgrade')}
          onChange={(_, { checked }) => change({ on_upgrade: checked === true })}
        />
      </div>
      <Field label={t('backupCron')} hint={t('backupCronHint')}>
        <Input
          value={draft.cron}
          disabled={disabled}
          maxLength={128}
          placeholder="0 3 * * *"
          onChange={(_, { value }) => change({ cron: value })}
        />
      </Field>
      <Field label={t('backupDirectoryCustom')} hint={t('backupDirectoryHint')}>
        <Input
          value={displayPath(draft.directory ?? '')}
          disabled={disabled}
          maxLength={4096}
          onChange={(_, { value }) => change({ directory: value })}
        />
      </Field>
      <div className="backup-two-fields">
        <Field label={t('backupRetentionDays')}>
          <Input
            type="number"
            min={0}
            max={36500}
            required
            disabled={disabled}
            value={String(draft.retention_days)}
            onChange={(_, { value }) => change({ retention_days: value ? Number(value) : '' })}
          />
        </Field>
        <Field label={t('backupMaxCount')}>
          <Input
            type="number"
            min={0}
            max={10000}
            required
            disabled={disabled}
            value={String(draft.max_count)}
            onChange={(_, { value }) => change({ max_count: value ? Number(value) : '' })}
          />
        </Field>
      </div>
      <p className="backup-secondary">{t('backupRetentionHint')}</p>
      <div className="backup-actions">
        <Button type="submit" appearance="primary" disabled={disabled}>
          {t('backupSave')}
        </Button>
        <Button appearance="subtle" disabled={disabled} onClick={reload}>
          {t('backupReloadPolicy')}
        </Button>
      </div>
      {saved && <p role="status">{t('backupPolicySaved')}</p>}
      {state.next_run && <p className="backup-secondary">{t('backupNextRun', { date: date(state.next_run) })}</p>}
    </form>
  )
}

export function BackupView({
  state,
  draft,
  items,
  verified,
  jobStatus,
  jobError,
  page,
  pages,
  busy,
  running,
  loading,
  saved,
  error,
  listFailed,
  date,
  size,
  change,
  save,
  reloadPolicy,
  refresh,
  create,
  cancel,
  verify,
  remove,
  loadPage,
  t,
}: {
  state: BackupState | null
  draft: PolicyDraft
  items: DatabaseBackup[]
  verified: Record<string, BackupVerification>
  jobStatus: string
  jobError: string
  page: number
  pages: number
  busy: boolean
  running: boolean
  loading: boolean
  saved: boolean
  error: string
  listFailed: boolean
  date: (utc: string) => string
  size: (bytes: number) => string
  change: (patch: Partial<PolicyDraft>) => void
  save: () => void
  reloadPolicy: () => void
  refresh: () => void
  create: () => void
  cancel: () => void
  verify: (item: DatabaseBackup) => void
  remove: (item: DatabaseBackup) => void
  loadPage: (page: number) => void
  t: BackupTranslate
}) {
  const [deleting, setDeleting] = useState<DatabaseBackup | null>(null)
  const disabled = busy || running
  return (
    <div className="backup-view">
      <header className="backup-heading">
        <h2>{t('databaseBackups')}</h2>
        <p className="backup-secondary">{t('backupHint')}</p>
      </header>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {state && (
        <PolicyForm
          state={state}
          draft={draft}
          disabled={disabled}
          saved={saved}
          date={date}
          change={change}
          save={save}
          reload={reloadPolicy}
          t={t}
        />
      )}
      <div className="backup-records">
        <div className="backup-records-heading">
          {state && (
            <dl className="backup-location">
              <dt>{t('backupDirectory')}</dt>
              <dd>
                <code>{displayPath(state.directory)}</code>
              </dd>
            </dl>
          )}
          <div className="backup-actions">
            <Button
              size="small"
              appearance="subtle"
              icon={<ArrowSyncRegular />}
              disabled={busy || loading}
              onClick={refresh}
            >
              {t('refresh')}
            </Button>
            <Button size="small" icon={<SaveRegular />} disabled={disabled || !state} onClick={create}>
              {t('backupCreate')}
            </Button>
          </div>
        </div>
        {running && (
          <div className="backup-actions">
            <Spinner size="tiny" label={t('backupCreating')} />
            <Button size="small" appearance="subtle" disabled={busy} onClick={cancel}>
              {t('cancel')}
            </Button>
          </div>
        )}
        {!running && jobStatus && (
          <p className="backup-secondary">
            {t('backupJob')} · {jobStatus}
          </p>
        )}
        {jobError && (
          <MessageBar intent="warning">
            <MessageBarBody>{jobError}</MessageBarBody>
          </MessageBar>
        )}
        {state?.last_result && (
          <p className="backup-secondary">
            {t('backupLastResult', { name: state.last_result.artifact.name })}
            {state.last_result.pruned > 0 && <> · {t('backupPruned', { count: state.last_result.pruned })}</>}
          </p>
        )}
        {loading && <Spinner size="tiny" label={t('loading')} />}
        {items.map((item) => (
          <article key={item.name} className="backup-record">
            <div>
              <code>{item.name}</code>
              <p className="backup-secondary">
                {date(item.created_at)} · {size(item.size)} · {t(`backupTrigger_${item.trigger}`)}
              </p>
              {verified[item.name] && (
                <p role="status">{t(verified[item.name].valid ? 'backupLastValid' : 'backupLastInvalid')}</p>
              )}
            </div>
            <div className="backup-actions">
              <Button
                size="small"
                appearance="subtle"
                icon={<ShieldCheckmarkRegular />}
                disabled={disabled}
                onClick={() => verify(item)}
              >
                {t('backupVerify')}
              </Button>
              <Button
                size="small"
                appearance="subtle"
                icon={<DeleteRegular />}
                disabled={disabled}
                onClick={() => setDeleting(item)}
              >
                {t('backupDelete')}
              </Button>
            </div>
          </article>
        ))}
        {!items.length && !loading && !listFailed && <p className="backup-secondary">{t('backupNoArtifacts')}</p>}
        {pages > 1 && (
          <div className="backup-actions">
            <Button size="small" disabled={loading || page <= 1} onClick={() => loadPage(page - 1)}>
              {t('previousPage')}
            </Button>
            <span className="backup-secondary">{t('browsePage', { page, pages })}</span>
            <Button size="small" disabled={loading || page >= pages} onClick={() => loadPage(page + 1)}>
              {t('nextPage')}
            </Button>
          </div>
        )}
      </div>
      <Recovery t={t} />
      {deleting && (
        <Dialog
          open
          modalType="alert"
          onOpenChange={(_, data) => {
            if (!data.open) setDeleting(null)
          }}
        >
          <DialogSurface className="backup-delete-dialog">
            <DialogBody>
              <DialogTitle>{t('backupDelete')}</DialogTitle>
              <DialogContent>{t('backupDeleteConfirm', { name: deleting.name })}</DialogContent>
              <DialogActions>
                <Button onClick={() => setDeleting(null)}>{t('cancel')}</Button>
                <Button
                  appearance="primary"
                  onClick={() => {
                    remove(deleting)
                    setDeleting(null)
                  }}
                >
                  {t('backupDelete')}
                </Button>
              </DialogActions>
            </DialogBody>
          </DialogSurface>
        </Dialog>
      )}
    </div>
  )
}
