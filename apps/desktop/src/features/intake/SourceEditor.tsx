import { api, desktop } from '@/shared/api/client'
import type { IntakeSource } from '@/shared/api/generated'
import { fieldValue, forwardEvent, optionValue } from '@/shared/form-controls'
import { intakeError } from './errors'
import './SourceEditor.css'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'

const SourceEditor = component<
  { source: IntakeSource | null; disabled: boolean } & { onSaved?: (...args: [source: IntakeSource]) => unknown } & {
    onDeleted?: (...args: []) => unknown
  } & { onCancel?: (...args: []) => unknown } & { onBusy?: (...args: [value: boolean]) => unknown }
>((scope, props) => {
  const { t } = desktopStrings()
  const copy = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  function empty(): IntakeSource {
    return {
      id: '',
      revision: '',
      name: '',
      source_path: '',
      destination_path: '',
      monitoring_enabled: false,
      auto_organize: false,
      import_existing: false,
      settle_seconds: 10,
      kind: null,
      scrape: false,
      artwork: false,
      refresh_media_servers: false,
    }
  }
  const baseline = observableState<IntakeSource>(empty())
  const draft = observableState<IntakeSource>(empty())
  const approved = observableState(false)
  const deleteApproved = observableState(false)
  const pending = observableState(false)
  const conflict = observableState(false)
  const failure = observableState<unknown>(null)
  const notice = observableState<'intakeSourceSaved' | 'intakeNewerDraft' | null>(null)
  const dirty = derived(() => JSON.stringify(draft.value) !== JSON.stringify(baseline.value))
  const blocked = derived(() => props.disabled || pending.value)
  const valid = derived(
    () =>
      !!draft.value.name.trim() &&
      !!draft.value.source_path.trim() &&
      !!draft.value.destination_path.trim() &&
      Number.isInteger(draft.value.settle_seconds) &&
      draft.value.settle_seconds >= 0 &&
      draft.value.settle_seconds <= 3600 &&
      (!draft.value.auto_organize || approved.value),
  )
  let disposed = false
  scope.watch(
    () => draft.value.scrape,
    (value) => {
      if (!value) draft.value.artwork = false
    },
  )
  function adopt(source: IntakeSource | null) {
    baseline.value = copy(source ?? empty())
    draft.value = copy(baseline.value)
    approved.value = draft.value.auto_organize
    deleteApproved.value = false
    conflict.value = false
    failure.value = null
    notice.value = null
  }
  scope.watch(
    () => props.source,
    (source) => {
      if (pending.value) return
      if (!source && baseline.value.id) {
        conflict.value = true
        return
      }
      if (source && source.id === baseline.value.id && source.revision === baseline.value.revision) return
      if (!dirty.value || source?.id !== baseline.value.id) adopt(source)
      else if (source && source.revision !== baseline.value.revision) conflict.value = true
    },
    { immediate: true, deep: true },
  )
  scope.watch(
    [() => draft.value.source_path, () => draft.value.destination_path, () => draft.value.auto_organize],
    () => {
      approved.value = false
      deleteApproved.value = false
      notice.value = null
    },
    { flush: 'sync' },
  )
  function reload() {
    if (!blocked.value) adopt(props.source)
  }
  async function save() {
    if (!desktop || blocked.value || !valid.value || conflict.value || !dirty.value) return
    const snapshot = copy(draft.value)
    const submitted = JSON.stringify(snapshot)
    pending.value = true
    props.onBusy?.(true)
    failure.value = null
    notice.value = null
    try {
      const result = await api({ type: 'save_intake_source', args: { source: snapshot } })
      if (disposed) return
      if (!result?.id || !result.revision) throw new Error(t('intakeUnavailable'))
      const unchanged = JSON.stringify(draft.value) === submitted
      baseline.value = copy(result)
      if (unchanged) {
        draft.value = copy(result)
        approved.value = result.auto_organize
      } else {
        draft.value = { ...draft.value, id: result.id, revision: result.revision }
      }
      conflict.value = false
      deleteApproved.value = false
      notice.value = unchanged ? 'intakeSourceSaved' : 'intakeNewerDraft'
      props.onSaved?.(result)
    } catch (error) {
      if (!disposed) failure.value = error
    } finally {
      if (!disposed) pending.value = false
      props.onBusy?.(false)
    }
  }
  async function remove() {
    if (!desktop || blocked.value || !baseline.value.id || !deleteApproved.value || conflict.value) return
    pending.value = true
    props.onBusy?.(true)
    failure.value = null
    try {
      await api({ type: 'delete_intake_source', args: { id: baseline.value.id, revision: baseline.value.revision } })
      if (!disposed) props.onDeleted?.()
    } catch (error) {
      if (!disposed) failure.value = error
    } finally {
      if (!disposed) pending.value = false
      props.onBusy?.(false)
    }
  }
  scope.dispose(() => {
    disposed = true
  })
  return () => {
    const renderedSource = props.source
    const renderedPending = pending.value
    const renderedDirty = dirty.value
    const renderedFailure = failure.value
    const renderedConflict = conflict.value
    const renderedDisabled = props.disabled
    const renderedDraft = draft.value
    const renderedApproved = approved.value
    const renderedBlocked = blocked.value
    const renderedValid = valid.value
    const renderedNotice = notice.value
    const renderedBaseline = baseline.value
    const renderedDeleteApproved = deleteApproved.value
    return (
      <section
        aria-label={t(renderedSource ? 'intakeEditSource' : 'intakeAddSource')}
        aria-busy={renderedPending}
        className={'intake-source-editor panel'}
        data-screen-source-editor={''}
      >
        <div className={'section-heading'} data-screen-source-editor={''}>
          <h3 data-screen-source-editor={''}>{t(renderedSource ? 'intakeEditSource' : 'intakeAddSource')}</h3>
          {renderedDirty ? (
            <span className={'badge'} data-screen-source-editor={''}>
              {t('intakeUnsaved')}
            </span>
          ) : null}
        </div>
        {renderedFailure ? (
          <p role={'alert'} className={'error-banner'} data-screen-source-editor={''}>
            {intakeError(renderedFailure, t)}
          </p>
        ) : null}
        {renderedConflict ? (
          <p role={'alert'} className={'error-banner'} data-screen-source-editor={''}>
            {t('intakeDraftChanged')}
          </p>
        ) : null}
        <form
          onSubmit={($event) => {
            $event.preventDefault()
            forwardEvent(save, $event)
          }}
          data-screen-source-editor={''}
        >
          <fieldset disabled={renderedDisabled} data-screen-source-editor={''}>
            <label data-screen-source-editor={''}>
              {t('intakeSourceName')}
              <input
                maxLength={100}
                required={true}
                data-screen-source-editor={''}
                value={renderedDraft.name ?? ''}
                onChange={($event) => {
                  renderedDraft.name = $event.currentTarget.value
                }}
              />
            </label>
            <div className={'intake-grid'} data-screen-source-editor={''}>
              <label data-screen-source-editor={''}>
                {t('intakeSourcePath')}
                <input
                  maxLength={4096}
                  required={true}
                  spellCheck={'false'}
                  data-screen-source-editor={''}
                  value={renderedDraft.source_path ?? ''}
                  onChange={($event) => {
                    renderedDraft.source_path = $event.currentTarget.value
                  }}
                />
              </label>
              <label data-screen-source-editor={''}>
                {t('intakeDestination')}
                <input
                  maxLength={4096}
                  required={true}
                  spellCheck={'false'}
                  data-screen-source-editor={''}
                  value={renderedDraft.destination_path ?? ''}
                  onChange={($event) => {
                    renderedDraft.destination_path = $event.currentTarget.value
                  }}
                />
              </label>
            </div>
            <p className={'helper'} data-screen-source-editor={''}>
              {t('intakeSourcesHint')}
            </p>
            <div className={'intake-grid'} data-screen-source-editor={''}>
              <label data-screen-source-editor={''}>
                {t('intakeSourceKind')}
                <select
                  data-screen-source-editor={''}
                  value={renderedDraft.kind ?? ''}
                  onChange={($event) => {
                    renderedDraft.kind = fieldValue($event.currentTarget, 'text')
                  }}
                >
                  <option data-screen-source-editor={''} {...optionValue(null)}>
                    {t('intakeAnyKind')}
                  </option>
                  <option value={'movie'} data-screen-source-editor={''}>
                    {t('intakeMovie')}
                  </option>
                  <option value={'tv'} data-screen-source-editor={''}>
                    {t('intakeTv')}
                  </option>
                </select>
              </label>
              <label data-screen-source-editor={''}>
                {t('intakeSettleSeconds')}
                <input
                  type={'number'}
                  min={'0'}
                  max={'3600'}
                  step={'1'}
                  required={true}
                  data-screen-source-editor={''}
                  value={renderedDraft.settle_seconds ?? ''}
                  onChange={($event) => {
                    renderedDraft.settle_seconds = fieldValue($event.currentTarget, 'number')
                  }}
                />
              </label>
            </div>
            <label className={'checkbox-label'} data-screen-source-editor={''}>
              <input
                type={'checkbox'}
                data-screen-source-editor={''}
                checked={!!renderedDraft.import_existing}
                onChange={($event) => {
                  renderedDraft.import_existing = $event.currentTarget.checked
                }}
              />
              {t('intakeIncludeExisting')}
            </label>
            <p className={'helper'} data-screen-source-editor={''}>
              {t('intakeExistingHint')}
            </p>
            <label className={'checkbox-label'} data-screen-source-editor={''}>
              <input
                type={'checkbox'}
                data-screen-source-editor={''}
                checked={!!renderedDraft.monitoring_enabled}
                onChange={($event) => {
                  renderedDraft.monitoring_enabled = $event.currentTarget.checked
                }}
              />
              {t('intakeSourceEnabled')}
            </label>
            <label className={'checkbox-label'} data-screen-source-editor={''}>
              <input
                type={'checkbox'}
                data-screen-source-editor={''}
                checked={!!renderedDraft.auto_organize}
                onChange={($event) => {
                  renderedDraft.auto_organize = $event.currentTarget.checked
                }}
              />
              {t('intakeAutomatic')}
            </label>
            <p className={'helper'} data-screen-source-editor={''}>
              {t('intakeAutomaticHint')}
            </p>
            {renderedDraft.auto_organize ? (
              <label className={'checkbox-label intake-consent'} data-screen-source-editor={''}>
                <input
                  type={'checkbox'}
                  data-screen-source-editor={''}
                  checked={!!renderedApproved}
                  onChange={($event) => {
                    approved.value = $event.currentTarget.checked
                  }}
                />
                {t('intakeAuthorizeAutomatic')}
              </label>
            ) : null}
            <label className={'checkbox-label'} data-screen-source-editor={''}>
              <input
                type={'checkbox'}
                data-screen-source-editor={''}
                checked={!!renderedDraft.scrape}
                onChange={($event) => {
                  renderedDraft.scrape = $event.currentTarget.checked
                }}
              />
              {t('intakeScrape')}
            </label>
            <label className={'checkbox-label'} data-screen-source-editor={''}>
              <input
                type={'checkbox'}
                disabled={!renderedDraft.scrape}
                data-screen-source-editor={''}
                checked={!!renderedDraft.artwork}
                onChange={($event) => {
                  renderedDraft.artwork = $event.currentTarget.checked
                }}
              />
              {t('intakeArtwork')}
            </label>
            <label className={'checkbox-label'} data-screen-source-editor={''}>
              <input
                type={'checkbox'}
                data-screen-source-editor={''}
                checked={!!renderedDraft.refresh_media_servers}
                onChange={($event) => {
                  renderedDraft.refresh_media_servers = $event.currentTarget.checked
                }}
              />
              {t('intakeRefreshServers')}
            </label>
          </fieldset>
          <div className={'intake-actions'} data-screen-source-editor={''}>
            <button
              type={'submit'}
              disabled={!desktop || renderedBlocked || !renderedValid || !renderedDirty || renderedConflict}
              className={'button primary'}
              data-screen-source-editor={''}
            >
              {t('intakeSaveSource')}
            </button>
            <button
              type={'button'}
              disabled={renderedBlocked}
              onClick={($event) => {
                forwardEvent(reload, $event)
              }}
              className={'button secondary'}
              data-screen-source-editor={''}
            >
              {t('intakeReloadSource')}
            </button>
            <button
              type={'button'}
              disabled={renderedBlocked}
              onClick={() => {
                props.onCancel?.()
              }}
              className={'text-button'}
              data-screen-source-editor={''}
            >
              {t('intakeCancelEdit')}
            </button>
          </div>
          {renderedNotice ? (
            <p role={'status'} className={'info-note'} data-screen-source-editor={''}>
              {t(renderedNotice)}
            </p>
          ) : null}
        </form>
        {renderedBaseline.id ? (
          <details className={'intake-remove'} data-screen-source-editor={''}>
            <summary data-screen-source-editor={''}>{t('intakeDeleteSource')}</summary>
            <label className={'checkbox-label'} data-screen-source-editor={''}>
              <input
                type={'checkbox'}
                disabled={renderedBlocked}
                data-screen-source-editor={''}
                checked={!!renderedDeleteApproved}
                onChange={($event) => {
                  deleteApproved.value = $event.currentTarget.checked
                }}
              />
              {t('intakeApproveDelete')}
            </label>
            <button
              type={'button'}
              disabled={renderedBlocked || !renderedDeleteApproved || renderedConflict}
              onClick={($event) => {
                forwardEvent(remove, $event)
              }}
              className={'button secondary small-button'}
              data-screen-source-editor={''}
            >
              {t('intakeDeleteSource')}
            </button>
          </details>
        ) : null}
      </section>
    )
  }
})
export default SourceEditor
