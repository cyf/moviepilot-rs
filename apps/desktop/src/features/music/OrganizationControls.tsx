import { Button, Checkbox, Field, Input, ProgressBar } from '@fluentui/react-components'
import { ArrowClockwiseRegular, ChevronRightRegular, FolderOpenRegular, StopRegular } from '@fluentui/react-icons'
import type { MusicOrganizationPage } from '@/shared/api/generated'
import { displayPath } from '@/shared/path'
import { MusicFeedback, MusicPagination, type TranslateMusic } from './DetailControls'
import './music-organization.css'

export function OrganizationForm({
  count,
  destination,
  template,
  companions,
  locked,
  ready,
  setDestination,
  setTemplate,
  setCompanions,
  preview,
  t,
}: {
  count: number
  destination: string
  template: string
  companions: boolean
  locked: boolean
  ready: boolean
  setDestination: (value: string) => void
  setTemplate: (value: string) => void
  setCompanions: (value: boolean) => void
  preview: () => void
  t: TranslateMusic
}) {
  return (
    <form
      className="organization-form"
      onSubmit={(event) => {
        event.preventDefault()
        if (!locked && ready) preview()
      }}
    >
      <p>{t('musicOrganizationSelected', { count })}</p>
      <div className="organization-fields">
        <Field label={t('musicOrganizationDestination')}>
          <Input
            value={destination}
            maxLength={4096}
            autoComplete="off"
            spellCheck={false}
            disabled={locked}
            onChange={(_, { value }) => setDestination(value)}
          />
        </Field>
        <Field label={t('musicOrganizationTemplate')}>
          <Input
            value={template}
            maxLength={2000}
            spellCheck={false}
            disabled={locked}
            onChange={(_, { value }) => setTemplate(value)}
          />
        </Field>
      </div>
      <Checkbox
        checked={companions}
        label={t('musicOrganizationCompanions')}
        disabled={locked}
        onChange={(_, { checked }) => setCompanions(checked === true)}
      />
      <Button type="submit" appearance="primary" icon={<FolderOpenRegular />} disabled={locked || !ready}>
        {t('musicOrganizationPreview')}
      </Button>
    </form>
  )
}

export function OrganizationHistory({
  history,
  locale,
  busy,
  error,
  locked,
  load,
  retry,
  open,
  t,
}: {
  history: MusicOrganizationPage | null
  locale: string
  busy: boolean
  error: string
  locked: boolean
  load: (page: number) => void
  retry: () => void
  open: (id: string) => void
  t: TranslateMusic
}) {
  const title = t('musicOrganizationHistory')
  return (
    <section className="organization-history" aria-label={title} aria-busy={busy}>
      <div className="organization-history-heading">
        <h3>{title}</h3>
        <Button
          size="small"
          icon={<ArrowClockwiseRegular />}
          disabled={busy || locked}
          onClick={() => load(history?.page ?? 1)}
        >
          {t('musicOrganizationReload')}
        </Button>
      </div>
      <MusicFeedback loading={busy} error={error} retry={retry} t={t} />
      {history?.items.length ? (
        <ul className="organization-history-list">
          {history.items.map((item) => (
            <li key={item.id}>
              <Button
                appearance="subtle"
                className="organization-history-item"
                disabled={locked}
                aria-label={t('musicOrganizationOpenPlan', { id: item.id })}
                onClick={() => open(item.id)}
              >
                <span>
                  <strong>{t(`musicOrganizationState_${item.state}`)}</strong>
                  <time dateTime={item.created_at}>{new Date(item.created_at).toLocaleString(locale)}</time>
                  <small>{displayPath(item.destination_root)}</small>
                </span>
                <ChevronRightRegular aria-hidden />
              </Button>
            </li>
          ))}
        </ul>
      ) : (
        !busy && !error && <p>{t('musicOrganizationEmpty')}</p>
      )}
      {history && (
        <MusicPagination page={history.page} pages={history.pages} label={title} disabled={busy} change={load} t={t} />
      )}
    </section>
  )
}

export function OrganizationRun({
  progress,
  running,
  refreshLocked,
  cancelLocked,
  cancelling,
  refresh,
  cancel,
  t,
}: {
  progress: { completed: number; total: number; detail: string } | null
  running: boolean
  refreshLocked: boolean
  cancelLocked: boolean
  cancelling: boolean
  refresh: () => void
  cancel: () => void
  t: TranslateMusic
}) {
  const progressLabel = progress
    ? t('musicOrganizationProgress', { completed: progress.completed, total: progress.total })
    : ''
  return (
    <div className="organization-run">
      {progress && (
        <div role="status" className="organization-run-progress">
          <p>{progressLabel}</p>
          <ProgressBar value={progress.completed} max={Math.max(1, progress.total)} aria-label={progressLabel} />
          {progress.detail && <p>{progress.detail}</p>}
        </div>
      )}
      <div className="organization-run-actions">
        <Button size="small" icon={<ArrowClockwiseRegular />} disabled={refreshLocked} onClick={refresh}>
          {t('musicOrganizationRefreshPlan')}
        </Button>
        {running && (
          <Button size="small" icon={<StopRegular />} disabled={cancelLocked} onClick={cancel}>
            {t('musicOrganizationCancel')}
          </Button>
        )}
      </div>
      {cancelling && <p role="status">{t('musicOrganizationCancelling')}</p>}
    </div>
  )
}
