import {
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
  type InputProps,
  MessageBar,
  MessageBarBody,
  Spinner,
  Textarea,
  useRestoreFocusSource,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import { ArrowClockwiseRegular, DismissRegular } from '@fluentui/react-icons'
import { Fragment, useId } from 'react'
import type {
  Download,
  SourceOrganizationPreview,
  SourceOrganizationSummary,
  TorrentOperation,
  TorrentSettings,
  TorrentSettingsResult,
  TorrentSettingsReview,
} from '@/shared/api/generated'
import { localizedError, type TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import { SourceOrganization } from './SourceOrganization'
import './torrent-settings.css'

type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string
type Fields = Record<'tags' | 'trackers' | 'download' | 'upload' | 'category' | 'ratio' | 'time' | 'path', string>
type Candidate = Pick<Download, 'hash' | 'name'>

type ViewProps = {
  candidate: Candidate | null
  target: string
  busy: boolean
  loading: boolean
  failure: string
  historyError: string
  current: TorrentSettings | null
  review: TorrentSettingsReview | null
  outcome: TorrentSettingsResult | null
  sourceMode: boolean
  sourcePreview: SourceOrganizationPreview | null
  moveConsent: boolean
  items: TorrentSettingsResult[]
  page: number
  pages: number
  form: Fields
  selectedTags: string[]
  removableTags: string[]
  requested: Partial<Record<TorrentOperation, string>>
  updateField: (field: keyof Fields, value: string) => void
  updateTags: (value: string[]) => void
  setSourceMode: (value: boolean) => void
  setBusy: (value: boolean) => void
  clearSourcePreview: () => void
  setMoveConsent: (value: boolean) => void
  open: (download: Candidate, downloaderId: string) => void
  close: () => void
  load: () => void
  preview: () => void
  discard: () => void
  submit: () => void
  check: (item: TorrentSettingsResult) => void
  loadHistory: (page?: number) => void
  acceptSource: (result: SourceOrganizationPreview) => void
  locale: string
  t: Translate
}

function Failure({ message }: { message: string }) {
  return (
    <MessageBar intent="error" role="alert">
      <MessageBarBody>{message}</MessageBarBody>
    </MessageBar>
  )
}

function rebind(item: TorrentSettingsResult) {
  return item.operations.some(({ operation }) => operation === 'rebind_directory')
}

function OperationResults({ item, t }: { item: TorrentSettingsResult; t: Translate }) {
  return (
    <ul className="torrent-operation-results">
      {item.operations.map(({ operation, state, error_code }) => (
        <li key={operation}>
          <span>{t(`torrentOperation_${operation}`)}</span>
          <span className="torrent-secondary">{t(`torrentOperationState_${state}`)}</span>
          {error_code && <p>{localizedError(error_code, t('errorServiceResponse'))}</p>}
        </li>
      ))}
    </ul>
  )
}

function SourceSummary({
  summary,
  currentPath,
  targetPath,
  t,
}: {
  summary: SourceOrganizationSummary
  currentPath?: string
  targetPath?: string
  t: Translate
}) {
  const entries: [TranslationKey, string | undefined | null][] = [
    [
      'sourceIdentity',
      summary.title &&
        [
          summary.year ? `${summary.title} (${summary.year})` : summary.title,
          summary.media_id == null ? '' : `TMDB ${summary.media_id}`,
        ]
          .filter(Boolean)
          .join(' · '),
    ],
    ['sourceCategory', summary.category.join(' / ')],
    ['sourceSelectedDirectory', summary.directory],
    ['sourceCurrent', currentPath],
    ['sourceTarget', targetPath],
    [
      'sourceRoot',
      summary.old_root && summary.new_root && `${displayPath(summary.old_root)} → ${displayPath(summary.new_root)}`,
    ],
  ]
  return (
    <dl className="torrent-review-values">
      {entries.map(
        ([key, value]) =>
          value && (
            <Fragment key={key}>
              <dt>{t(key)}</dt>
              <dd>{value}</dd>
            </Fragment>
          ),
      )}
    </dl>
  )
}

function SettingsFields({
  current,
  busy,
  form,
  updateField,
  selectedTags,
  removableTags,
  updateTags,
  t,
}: {
  current: TorrentSettings
} & Pick<ViewProps, 'busy' | 'form' | 'updateField' | 'selectedTags' | 'removableTags' | 'updateTags' | 't'>) {
  const has = (operation: TorrentOperation) => current.capabilities.includes(operation)
  const input = (key: keyof Fields, label: string, props: InputProps, hint?: string) => (
    <Field label={label} hint={hint}>
      <Input {...props} value={form[key]} onChange={(_, { value }) => updateField(key, value)} />
    </Field>
  )
  const speed = (key: 'download' | 'upload', operation: 'download_limit' | 'upload_limit', label: TranslationKey) =>
    has(operation) &&
    input(key, t(label, { unit: current.speed_unit }), {
      type: 'number',
      min: 0,
      max: 2000000,
      step: 1,
      placeholder: current.explicit_limits?.includes(operation) ? t('torrentSettingsChooseLimit') : undefined,
    })
  return (
    <fieldset className="torrent-fields" disabled={busy}>
      {has('tags') && input('tags', t('torrentSettingsTags'), { maxLength: 4096 }, t('torrentSettingsTagsHint'))}
      {has('remove_tags') && removableTags.length > 0 && (
        <fieldset className="torrent-tag-options">
          <legend>{t('torrentOperation_remove_tags')}</legend>
          {removableTags.map((tag) => (
            <Checkbox
              key={tag}
              label={tag}
              checked={selectedTags.includes(tag)}
              disabled={selectedTags.length >= 32 && !selectedTags.includes(tag)}
              onChange={(_, { checked }) =>
                updateTags(checked === true ? [...selectedTags, tag] : selectedTags.filter((value) => value !== tag))
              }
            />
          ))}
        </fieldset>
      )}
      {has('trackers') && (
        <Field label={t('torrentSettingsTrackers')} hint={t('torrentSettingsTrackersHint')}>
          <Textarea
            value={form.trackers}
            rows={3}
            maxLength={131072}
            spellCheck={false}
            autoComplete="off"
            onChange={(_, { value }) => updateField('trackers', value)}
          />
        </Field>
      )}
      {(has('download_limit') || has('upload_limit')) && (
        <div className="torrent-field-group">
          <div className="torrent-columns">
            {speed('download', 'download_limit', 'torrentSettingsDownload')}
            {speed('upload', 'upload_limit', 'torrentSettingsUpload')}
          </div>
          <p className="torrent-secondary">{t('torrentSettingsSpeedHint')}</p>
        </div>
      )}
      {has('seeding_policy') && (
        <div className="torrent-field-group">
          <div className="torrent-columns">
            {input('ratio', t('torrentSettingsRatio'), { type: 'number', min: -2, max: 100000, step: 0.01 })}
            {input('time', t(current.seeding_time_kind === 'idle' ? 'torrentSettingsIdle' : 'torrentSettingsTotal'), {
              type: 'number',
              min: -2,
              max: 10000000,
              step: 1,
            })}
          </div>
          <p className="torrent-secondary">{t('torrentSettingsPolicyHint')}</p>
        </div>
      )}
      {has('category') && input('category', t('torrentSettingsCategory'), { maxLength: 128 })}
      {has('save_path') && input('path', t('torrentSettingsPath'), { maxLength: 4096 }, t('torrentSettingsPathHint'))}
      {has('rebind_directory') &&
        input('path', t('torrentSettingsRebindPath'), { maxLength: 4096 }, t('torrentSettingsRebindHint'))}
      {(!has('category') || !has('save_path')) && !has('rebind_directory') && (
        <p className="torrent-secondary">{t('torrentSettingsAuto')}</p>
      )}
    </fieldset>
  )
}

export function TorrentSettingsView(props: ViewProps) {
  const {
    t,
    locale,
    items,
    busy,
    loading,
    candidate,
    current,
    review,
    outcome,
    sourceMode,
    sourcePreview,
    moveConsent,
    failure,
    historyError,
  } = props
  const headingId = useId()
  const restoreFocus = useRestoreFocusSource()
  const restoreTarget = useRestoreFocusTarget()
  const hasMove = !!(review?.destination || review?.rename_root)
  const reviewingRebind = review?.operations.includes('rebind_directory')
  const showModes = current?.capabilities.some((operation) => operation === 'save_path' || operation === 'rename_root')
  return (
    <>
      <section className="torrent-settings-history" aria-labelledby={headingId}>
        <div className="torrent-history-heading">
          <h2 id={headingId}>{t('torrentSettingsHistory')}</h2>
          <Button
            appearance="subtle"
            icon={<ArrowClockwiseRegular />}
            disabled={loading}
            onClick={() => props.loadHistory()}
          >
            {t('refresh')}
          </Button>
        </div>
        {historyError && <Failure message={historyError} />}
        {loading && <Spinner size="tiny" label={t('loading')} />}
        {!items.length && !loading && !historyError && <p className="torrent-secondary">{t('torrentSettingsEmpty')}</p>}
        {items.map((item) => (
          <article className="torrent-record" key={item.id}>
            <header>
              <h3>{item.name}</h3>
              <time className="torrent-secondary" dateTime={item.created_at}>
                {new Date(item.created_at).toLocaleString(locale)}
              </time>
            </header>
            {item.source && <SourceSummary summary={item.source} targetPath={item.destination ?? undefined} t={t} />}
            <OperationResults item={item} t={t} />
            {item.move_pending && (
              <>
                <p className="torrent-secondary">
                  {t(rebind(item) ? 'torrentSettingsRebindPending' : 'torrentSettingsMovePending')}
                </p>
                {!item.source && item.destination && <code>{item.destination}</code>}
              </>
            )}
            <div className="torrent-action-group">
              {item.move_pending && (
                <Button disabled={busy} onClick={() => props.check(item)}>
                  {t(rebind(item) ? 'torrentSettingsRebindCheck' : 'torrentSettingsCheck')}
                </Button>
              )}
              <Button
                {...restoreTarget}
                appearance="subtle"
                aria-haspopup="dialog"
                disabled={busy}
                onClick={() => props.open({ hash: item.hash, name: item.name }, item.downloader_id ?? 'legacy')}
              >
                {t('torrentSettingsReopen')}
              </Button>
            </div>
          </article>
        ))}
        {props.pages > 1 && (
          <div className="torrent-action-group">
            <Button disabled={loading || props.page <= 1} onClick={() => props.loadHistory(props.page - 1)}>
              {t('previousPage')}
            </Button>
            <span>{t('browsePage', { page: props.page, pages: props.pages })}</span>
            <Button disabled={loading || props.page >= props.pages} onClick={() => props.loadHistory(props.page + 1)}>
              {t('nextPage')}
            </Button>
          </div>
        )}
      </section>
      <Dialog
        open={candidate !== null}
        onOpenChange={(_, { open }) => {
          if (!open && !busy) props.close()
        }}
      >
        <DialogSurface
          {...restoreFocus}
          className="torrent-settings-surface"
          backdrop={{ className: 'torrent-settings-backdrop' }}
        >
          <DialogBody>
            <DialogTitle
              action={
                <Button
                  appearance="subtle"
                  icon={<DismissRegular />}
                  aria-label={t('close')}
                  disabledFocusable={busy}
                  onClick={props.close}
                />
              }
            >
              {t('torrentSettingsTitle')}
            </DialogTitle>
            <DialogContent className="torrent-settings-content">
              <p className="torrent-subject">{candidate?.name}</p>
              {busy && <Spinner size="tiny" label={t('working')} />}
              {failure && <Failure message={failure} />}
              {current && !outcome && (
                <>
                  {showModes && !review && (
                    <div className="torrent-action-group">
                      <Button
                        appearance={!sourceMode ? 'secondary' : 'subtle'}
                        aria-pressed={!sourceMode}
                        disabledFocusable={busy}
                        onClick={() => props.setSourceMode(false)}
                      >
                        {t('torrentSettingsTitle')}
                      </Button>
                      <Button
                        appearance={sourceMode ? 'secondary' : 'subtle'}
                        aria-pressed={sourceMode}
                        disabledFocusable={busy}
                        onClick={() => props.setSourceMode(true)}
                      >
                        {t('sourceTitle')}
                      </Button>
                    </div>
                  )}
                  {!review && (
                    <p className="torrent-secondary">{t(sourceMode ? 'sourceHint' : 'torrentSettingsHint')}</p>
                  )}
                  {!!current.warnings?.length && !review && (
                    <MessageBar intent="warning">
                      <MessageBarBody>
                        <ul className="torrent-warnings">
                          {current.warnings.map((warning) => (
                            <li key={warning}>{t(`torrentWarning_${warning}`)}</li>
                          ))}
                        </ul>
                      </MessageBarBody>
                    </MessageBar>
                  )}
                  {current.directory_location && !review && !sourceMode && (
                    <p className="torrent-secondary">
                      {t('torrentSettingsCurrentRoot')} <code>{displayPath(current.directory_location.directory)}</code>
                    </p>
                  )}
                  {sourceMode && (
                    <div hidden={!!review}>
                      <SourceOrganization
                        current={current}
                        downloaderId={props.target}
                        disabled={busy}
                        setBusy={props.setBusy}
                        accept={props.acceptSource}
                        changed={props.clearSourcePreview}
                        t={t}
                      />
                    </div>
                  )}
                  {sourcePreview && (
                    <div className="torrent-review">
                      <SourceSummary
                        summary={sourcePreview.summary}
                        currentPath={sourcePreview.current_path}
                        targetPath={sourcePreview.target_path}
                        t={t}
                      />
                      {!sourcePreview.review && (
                        <p role="status" className="torrent-secondary">
                          {t('sourceNoChange')}
                        </p>
                      )}
                    </div>
                  )}
                  {!review && !sourceMode && <SettingsFields {...props} current={current} />}
                  {review && (
                    <section className="torrent-review" aria-label={t('torrentSettingsPreview')}>
                      <p className="torrent-secondary">{t('torrentSettingsReviewHint')}</p>
                      {!review.source && (
                        <dl className="torrent-review-values">
                          {review.operations.map((operation) => (
                            <Fragment key={operation}>
                              <dt>{t(`torrentOperation_${operation}`)}</dt>
                              <dd>{props.requested[operation]}</dd>
                            </Fragment>
                          ))}
                        </dl>
                      )}
                      {hasMove && (
                        <>
                          {review.destination && !review.source && (
                            <p className="torrent-secondary">
                              {t(reviewingRebind ? 'torrentSettingsRebindReview' : 'torrentSettingsMove', {
                                source: review.current.save_path,
                                destination: review.destination,
                              })}
                            </p>
                          )}
                          <Checkbox
                            disabled={busy}
                            checked={moveConsent}
                            onChange={(_, { checked }) => props.setMoveConsent(checked === true)}
                            label={t(
                              reviewingRebind
                                ? 'torrentSettingsRebindConsent'
                                : review.source
                                  ? 'sourceConsent'
                                  : 'torrentSettingsMoveConsent',
                            )}
                          />
                        </>
                      )}
                    </section>
                  )}
                </>
              )}
              {outcome && (
                <section className="torrent-review" aria-label={t('torrentSettingsAcceptedHint')}>
                  <p className="torrent-secondary">{t('torrentSettingsAcceptedHint')}</p>
                  <OperationResults item={outcome} t={t} />
                  {outcome.move_pending && (
                    <p className="torrent-secondary">
                      {t(rebind(outcome) ? 'torrentSettingsRebindPending' : 'torrentSettingsMovePending')}
                    </p>
                  )}
                </section>
              )}
            </DialogContent>
            <DialogActions fluid className="torrent-settings-actions">
              <Button disabledFocusable={busy} onClick={props.close}>
                {t('close')}
              </Button>
              {(outcome || failure || !current) && (
                <Button disabled={busy} onClick={props.load}>
                  {t('torrentSettingsReload')}
                </Button>
              )}
              {review && (
                <Button disabled={busy} onClick={props.discard}>
                  {t('torrentSettingsEdit')}
                </Button>
              )}
              {current && !review && !outcome && !sourceMode && (
                <Button appearance="primary" disabled={busy} onClick={props.preview}>
                  {t('torrentSettingsPreview')}
                </Button>
              )}
              {review && (
                <Button appearance="primary" disabled={busy || (hasMove && !moveConsent)} onClick={props.submit}>
                  {t('torrentSettingsApply')}
                </Button>
              )}
            </DialogActions>
          </DialogBody>
        </DialogSurface>
      </Dialog>
    </>
  )
}
