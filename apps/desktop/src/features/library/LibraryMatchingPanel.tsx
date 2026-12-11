import { Checkbox, Input, Select } from '@fluentui/react-components'
import { Fragment, createElement as h } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  Job,
  LibraryFile,
  LibraryMatchPlan,
  LibraryMatchResult,
  LibraryMatchSelection,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { messageText, stateKeys } from '@/shared/i18n'
import { FileSelection, LibraryBatch, type Translate } from './LibraryBatch'
import { type MatchDraft, MatchReview } from './MatchReview'

const LibraryMatchingPanel = component<
  { files: LibraryFile[]; jobs: Job[] } & { onRefresh?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const loaded = observableState(false),
    busy = observableState(false),
    error = observableState<unknown>(null)
  const selected = observableState<string[]>([]),
    query = observableState(''),
    onlyUnidentified = observableState(true),
    page = observableState(1)
  const overrides = observableState<Record<string, { query: string; kind: string }>>({})
  const plans = observableState<LibraryMatchPlan[]>([]),
    history = observableState<LibraryMatchResult[]>([]),
    review = observableState<LibraryMatchPlan | null>(null),
    result = observableState<LibraryMatchResult | null>(null)
  const drafts = observableState<Record<string, MatchDraft>>({})
  const choices = derived(() =>
    props.files.filter(
      (file) =>
        file.availability === 'present' &&
        (!onlyUnidentified.value || !file.library_item_id) &&
        `${file.recognition.title} ${file.path}`.toLocaleLowerCase().includes(query.value.toLocaleLowerCase()),
    ),
  )
  const pages = derived(() => Math.max(1, Math.ceil(choices.value.length / 50)))
  const currentPage = derived(() => Math.min(page.value, pages.value))
  const visible = derived(() => choices.value.slice((currentPage.value - 1) * 50, currentPage.value * 50))
  const selectedFiles = derived(() => props.files.filter((file) => selected.value.includes(file.id)))
  const canSelectPage = derived(() => new Set([...selected.value, ...visible.value.map((file) => file.id)]).size <= 50)
  const jobs = derived(() =>
    props.jobs.filter((job) => ['library_match_preview', 'library_match'].includes(job.kind)).slice(0, 10),
  )
  const approved = derived(() => review.value?.entries.filter((entry) => drafts.value[entry.file_id]?.approved) ?? [])
  const valid = derived(
    () =>
      approved.value.length > 0 &&
      approved.value.every((entry) => {
        const draft = drafts.value[entry.file_id]
        return (
          draft.media > 0 &&
          (entry.kind !== 'tv' ||
            (draft.season !== null &&
              Number.isInteger(draft.season) &&
              draft.season >= 0 &&
              draft.season <= 99 &&
              /^\s*\d+(\s*,\s*\d+)*\s*$/.test(draft.episodes) &&
              draft.episodes.split(',').length <= 500 &&
              draft.episodes.split(',').every((v) => Number(v) >= 1 && Number(v) <= 999)))
        )
      }),
  )
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  scope.watch([query, onlyUnidentified], () => {
    page.value = 1
  })
  scope.watch(
    () => props.files,
    (files) => {
      const ids = new Set(files.filter((file) => file.availability === 'present').map((file) => file.id))
      selected.value = selected.value.filter((id) => ids.has(id))
      for (const file of files) overrides.value[file.id] ??= { query: '', kind: '' }
    },
    { immediate: true },
  )
  async function task(action: () => Promise<void>) {
    if (busy.value) return
    busy.value = true
    error.value = null
    try {
      await action()
    } catch (cause) {
      error.value = cause
    } finally {
      busy.value = false
    }
  }
  async function load() {
    const values = await Promise.all([api({ type: 'library_match_plans' }), api({ type: 'library_match_history' })])
    plans.value = values[0]
    history.value = values[1]
    loaded.value = true
  }
  function toggle() {
    if (!loaded.value && desktop) void task(load)
  }
  function selectPage() {
    if (canSelectPage.value) selected.value = [...new Set([...selected.value, ...visible.value.map((file) => file.id)])]
  }
  function open(plan: LibraryMatchPlan) {
    review.value = plan
    result.value = null
    error.value = null
    drafts.value = Object.fromEntries(
      plan.entries.map((entry) => [
        entry.file_id,
        {
          approved: !!entry.recommended_id && !entry.replaces && !entry.error,
          media: entry.recommended_id ?? 0,
          season: entry.season,
          episodes: entry.episodes.join(','),
        },
      ]),
    )
  }
  async function preview() {
    await task(async () => {
      const plan = await api({
        type: 'preview_library_matches',
        args: {
          requests: selected.value.map((file_id) => ({
            file_id,
            query: overrides.value[file_id]?.query.trim() || null,
            kind: overrides.value[file_id]?.kind || null,
          })),
        },
      })
      await load()
      open(plan)
    })
  }
  function close() {
    if (!busy.value) {
      review.value = null
      result.value = null
      error.value = null
    }
  }
  async function execute() {
    if (!review.value || !valid.value) return
    const selections: LibraryMatchSelection[] = approved.value.map((entry) => {
      const draft = drafts.value[entry.file_id]
      return {
        file_id: entry.file_id,
        media_id: draft.media,
        season: entry.kind === 'tv' ? draft.season : null,
        episodes: entry.kind === 'tv' ? draft.episodes.split(',').map(Number) : [],
      }
    })
    await task(async () => {
      if (!review.value) return
      result.value = await api({ type: 'execute_library_matches', args: { plan_id: review.value.id, selections } })
      selected.value = []
      await load()
      props.onRefresh?.()
    })
  }
  async function discard(plan: LibraryMatchPlan) {
    if (!confirm(t('onlineMatchDiscardPrompt'))) return
    await task(async () => {
      await api({ type: 'discard_library_matches', args: { plan_id: plan.id } })
      await load()
    })
  }
  async function cancel(id: string) {
    try {
      await api({ type: 'cancel_job', args: { id } })
    } catch (cause) {
      error.value = cause
    }
  }

  const renderContent = () => {
    const language = locale.value
    const translate: Translate = (key, params = {}) => t(key, params, { locale: language })
    const plan = review.value
    const failure = error.value ? errorMessage(error.value) : ''
    const selectedIds = selected.value
    return h(
      Fragment,
      null,
      h(LibraryBatch<LibraryMatchPlan, LibraryMatchResult>, {
        labels: {
          title: 'onlineMatchTitle',
          limit: 'onlineMatchLimit',
          reload: 'onlineMatchReload',
          preview: 'onlineMatchPreview',
          saved: 'onlineMatchSaved',
          review: 'onlineMatchReview',
          discard: 'onlineMatchDiscard',
          history: 'onlineMatchHistory',
          done: 'onlineMatchDone',
        },
        available: desktop,
        busy: busy.value,
        error: plan ? '' : failure,
        query: query.value,
        canSelectPage: canSelectPage.value,
        selectionCount: selectedIds.length,
        page: currentPage.value,
        pages: pages.value,
        plans: plans.value,
        history: history.value,
        children: visible.value.map((file) => {
          const checked = selectedIds.includes(file.id)
          return h(FileSelection, {
            key: file.id,
            title: file.recognition.title,
            path: file.path,
            checked,
            disabled: busy.value || (!checked && selectedIds.length >= 50),
            select: (value) => {
              selected.value = value
                ? [...new Set([...selected.value, file.id])]
                : selected.value.filter((id) => id !== file.id)
            },
          })
        }),
        filters: h(Checkbox, {
          label: translate('nfoImportOnlyUnidentified'),
          checked: onlyUnidentified.value,
          onChange: (_, data) => {
            onlyUnidentified.value = data.checked === true
          },
        }),
        options: selectedFiles.value.length
          ? h(
              'details',
              { className: 'library-batch-overrides' },
              h('summary', null, translate('onlineMatchOverrides')),
              ...selectedFiles.value.map((file) => {
                const draft = overrides.value[file.id]
                return h(
                  'div',
                  { key: file.id, className: 'library-batch-override' },
                  h('p', { className: 'library-review-muted' }, file.path),
                  h(Input, {
                    'aria-label': translate('onlineMatchQuery', { path: file.path }),
                    placeholder: file.recognition.title,
                    value: draft.query,
                    maxLength: 200,
                    disabled: busy.value,
                    onChange: (_, data) => {
                      draft.query = data.value
                    },
                  }),
                  h(
                    Select,
                    {
                      'aria-label': translate('onlineMatchKind', { path: file.path }),
                      value: draft.kind,
                      disabled: busy.value,
                      onChange: (_, data) => {
                        draft.kind = data.value
                      },
                    },
                    h('option', { value: '' }, translate('onlineMatchAutomatic')),
                    h('option', { value: 'movie' }, translate('movies')),
                    h('option', { value: 'tv' }, translate('tv')),
                  ),
                )
              }),
            )
          : null,
        jobs: jobs.value.map((job) => ({
          id: job.id,
          title: `${translate(job.kind === 'library_match_preview' ? 'onlineMatchReading' : 'onlineMatchSaving')} · ${job.title}`,
          detail: messageText(job.detail, job.localized_detail),
          state: stateKeys[job.state] ? translate(stateKeys[job.state]) : job.state,
          running: job.state === 'running',
        })),
        commands: {
          open: toggle,
          filter: (value) => {
            query.value = value
          },
          selectPage,
          clear: () => {
            selected.value = []
          },
          changePage: (value) => {
            page.value = value
          },
          load: () => void task(load),
          preview,
          review: open,
          discard,
          cancel,
        },
        renderHistory: (entry) =>
          entry.items.map((item) =>
            h(
              'p',
              { key: item.id, className: 'library-review-muted' },
              `${item.media.title} (${item.media.year}) · ${item.path}`,
              item.recognition?.season != null
                ? ` · S${item.recognition.season} · ${item.recognition.episodes.join(', ')}`
                : '',
            ),
          ),
        date,
        t: translate,
      }),
      plan &&
        h(MatchReview, {
          plan,
          drafts: Object.fromEntries(plan.entries.map((entry) => [entry.file_id, { ...drafts.value[entry.file_id] }])),
          change: (id, value) => {
            Object.assign(drafts.value[id], value)
          },
          busy: busy.value,
          doneCount: result.value?.items.length,
          approvedCount: approved.value.length,
          valid: valid.value,
          error: failure,
          close,
          execute,
          runningJobs: jobs.value.filter((job) => job.state === 'running').map((job) => job.id),
          cancel,
          t: translate,
        }),
    )
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default LibraryMatchingPanel
