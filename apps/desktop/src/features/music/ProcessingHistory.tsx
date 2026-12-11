import { Badge, Button, MessageBar, MessageBarActions, MessageBarBody } from '@fluentui/react-components'
import { ArrowClockwiseRegular, PlayRegular } from '@fluentui/react-icons'
import type { MusicProcessingPage, MusicProcessingSettings, MusicProcessingTask } from '@/shared/api/generated'
import { MusicPagination, type TranslateMusic } from './DetailControls'
import './processing-settings.css'

export function ProcessingHistory({
  history,
  settings,
  errors,
  accepted,
  loading,
  busy,
  enabled,
  refresh,
  run,
  openSettings,
  inspect,
  loadPage,
  taskError,
  date,
  t,
}: {
  history: MusicProcessingPage | null
  settings: MusicProcessingSettings | null
  errors: string[]
  accepted: boolean
  loading: boolean
  busy: boolean
  enabled: boolean
  refresh: () => void
  run: () => void
  openSettings: () => void
  inspect: (task: MusicProcessingTask) => void
  loadPage: (page: number) => void
  taskError: (code: string) => string
  date: (value: string) => string
  t: TranslateMusic
}) {
  if (!history && !settings && !errors.length) return null
  const title = t('musicProcessingHistory')
  return (
    <section className="processing-history music-processing-panel" aria-label={title}>
      <div className="recognition-heading">
        <h2>{title}</h2>
        <div className="recognition-actions">
          <Button size="small" icon={<ArrowClockwiseRegular />} disabled={busy || loading} onClick={refresh}>
            {t('musicProcessingReload')}
          </Button>
          <Button
            appearance="primary"
            size="small"
            icon={<PlayRegular />}
            disabled={busy || !enabled || !history}
            onClick={run}
          >
            {t('musicProcessingRun')}
          </Button>
        </div>
      </div>
      {settings && !settings.policy.enabled && (
        <MessageBar>
          <MessageBarBody>{t('musicProcessingDisabled')}</MessageBarBody>
          <MessageBarActions>
            <Button size="small" onClick={openSettings}>
              {t('musicProcessingSettings')}
            </Button>
          </MessageBarActions>
        </MessageBar>
      )}
      {errors.map((error) => (
        <MessageBar key={error} intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      ))}
      {accepted && (
        <MessageBar role="status">
          <MessageBarBody>{t('musicProcessingRunAccepted')}</MessageBarBody>
        </MessageBar>
      )}
      {!!history?.items.length && (
        <div>
          {history.items.map((task) => (
            <article key={task.task_id} className="recognition-row music-processing-row">
              <div>
                <h3>{task.title}</h3>
                <p className="helper">
                  {t(`musicProcessingPhase_${task.phase}`)} · {date(task.updated_at)}
                </p>
                {task.error_code && <p className="helper">{taskError(task.error_code)}</p>}
              </div>
              <div className="recognition-actions">
                <Badge appearance="tint" color={task.state === 'review' ? 'warning' : 'subtle'}>
                  {t(`musicProcessingState_${task.state}`)}
                </Badge>
                <Button size="small" disabled={busy} onClick={() => inspect(task)}>
                  {t('musicProcessingInspect')}
                </Button>
              </div>
            </article>
          ))}
        </div>
      )}
      {history && !history.items.length && <p className="helper">{t('musicProcessingEmpty')}</p>}
      {history && (
        <MusicPagination
          page={history.page}
          pages={history.pages}
          label={title}
          disabled={busy || loading}
          change={loadPage}
          t={t}
        />
      )}
    </section>
  )
}
