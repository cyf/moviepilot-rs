import { Checkbox, Select } from '@fluentui/react-components'
import { Fragment, createElement as h } from 'react'
import { ClassificationDetails } from '@/features/classification/ClassificationDetails'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  ClassificationCategory,
  Job,
  LibraryCategoryChoice,
  LibraryClassificationPlan,
  LibraryClassificationResult,
  LibraryItem,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { messageText, stateKeys } from '@/shared/i18n'
import { ClassificationReview } from './ClassificationReview'
import { FileSelection, LibraryBatch, type Translate } from './LibraryBatch'

const LibraryClassificationPanel = component<
  { items: LibraryItem[]; jobs: Job[] } & { onRefresh?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const loaded = observableState(false),
    busy = observableState(false),
    error = observableState<unknown>(null),
    query = observableState(''),
    page = observableState(1),
    fetchMetadata = observableState(false)
  const selected = observableState<string[]>([]),
    approved = observableState<string[]>([]),
    choices = observableState<Record<string, string>>({}),
    categories = observableState<ClassificationCategory[]>([])
  const plans = observableState<LibraryClassificationPlan[]>([]),
    history = observableState<LibraryClassificationResult[]>([]),
    review = observableState<LibraryClassificationPlan | null>(null),
    result = observableState<LibraryClassificationResult | null>(null)
  const filtered = derived(() =>
    props.items.filter(
      (item) =>
        !['missing', 'unavailable'].includes(item.availability) &&
        `${item.media.title} ${item.path}`.toLocaleLowerCase().includes(query.value.toLocaleLowerCase()),
    ),
  )
  const pages = derived(() => Math.max(1, Math.ceil(filtered.value.length / 50))),
    currentPage = derived(() => Math.min(page.value, pages.value))
  const visible = derived(() => filtered.value.slice((currentPage.value - 1) * 50, currentPage.value * 50))
  const canSelectPage = derived(() => new Set([...selected.value, ...visible.value.map((i) => i.id)]).size <= 50)
  const jobs = derived(() =>
    props.jobs
      .filter((j) => ['library_classification_preview', 'library_classification'].includes(j.kind))
      .slice(0, 10),
  )
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  scope.watch(query, () => {
    page.value = 1
  })
  scope.watch(
    () => props.items,
    (items) => {
      const ids = new Set(
        items.filter((item) => !['missing', 'unavailable'].includes(item.availability)).map((i) => i.id),
      )
      selected.value = selected.value.filter((id) => ids.has(id))
    },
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
    const values = await Promise.all([
      api({ type: 'library_classification_plans' }),
      api({ type: 'library_classification_history' }),
      api({ type: 'classification_library' }),
    ])
    plans.value = values[0]
    history.value = values[1]
    categories.value = values[2]?.state?.policy.categories ?? []
    loaded.value = true
  }
  function toggle() {
    if (!loaded.value && desktop) void task(load)
  }
  function selectPage() {
    if (canSelectPage.value) selected.value = [...new Set([...selected.value, ...visible.value.map((i) => i.id)])]
  }
  function choice(id: string): LibraryCategoryChoice {
    const value = choices.value[id] ?? 'keep_manual'
    return value.startsWith('category:')
      ? { mode: 'manual', category_id: value.slice(9) }
      : { mode: value === 'automatic' ? 'automatic' : 'keep_manual' }
  }
  function open(plan: LibraryClassificationPlan) {
    review.value = plan
    result.value = null
    error.value = null
    approved.value = plan.entries.filter((e) => !e.error).map((e) => e.item_id)
  }
  async function preview() {
    await task(async () => {
      const plan = await api({
        type: 'preview_library_classification',
        args: {
          requests: selected.value.map((item_id) => ({ item_id, choice: choice(item_id) })),
          fetch_metadata: fetchMetadata.value,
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
    if (!review.value || !approved.value.length) return
    await task(async () => {
      if (!review.value) return
      result.value = await api({
        type: 'execute_library_classification',
        args: { plan_id: review.value.id, item_ids: [...approved.value] },
      })
      selected.value = []
      await load()
      props.onRefresh?.()
    })
  }
  async function discard(plan: LibraryClassificationPlan) {
    if (!confirm(t('reclassDiscardPrompt'))) return
    await task(async () => {
      await api({ type: 'discard_library_classification', args: { plan_id: plan.id } })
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
      h(LibraryBatch<LibraryClassificationPlan, LibraryClassificationResult>, {
        labels: {
          title: 'reclassTitle',
          limit: 'reclassLimit',
          reload: 'reclassReload',
          preview: 'reclassPreview',
          saved: 'reclassSaved',
          review: 'reclassReview',
          discard: 'reclassDiscard',
          history: 'reclassHistory',
          done: 'reclassDone',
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
        children: visible.value.map((item) => {
          const checked = selectedIds.includes(item.id)
          return h(
            FileSelection,
            {
              key: item.id,
              title: `${item.media.title} (${item.media.year})`,
              path: item.path,
              checked,
              disabled: busy.value || (!checked && selectedIds.length >= 50),
              select: (value) => {
                selected.value = value
                  ? [...new Set([...selected.value, item.id])]
                  : selected.value.filter((id) => id !== item.id)
              },
            },
            checked &&
              h(
                Select,
                {
                  value: choices.value[item.id] ?? 'keep_manual',
                  'aria-label': translate('reclassChoice', { path: item.path }),
                  disabled: busy.value,
                  onChange: (_, data) => {
                    choices.value[item.id] = data.value
                  },
                },
                h('option', { value: 'keep_manual' }, translate('reclassKeep')),
                h('option', { value: 'automatic' }, translate('classificationAutomatic')),
                ...categories.value
                  .filter((category) => category.enabled && category.media_kind === item.media.kind)
                  .map((category) =>
                    h('option', { key: category.id, value: `category:${category.id}` }, category.name),
                  ),
              ),
          )
        }),
        options: h(Checkbox, {
          label: translate('impactFetch'),
          checked: fetchMetadata.value,
          disabled: busy.value,
          onChange: (_, data) => {
            fetchMetadata.value = data.checked === true
          },
        }),
        jobs: jobs.value.map((job) => ({
          id: job.id,
          title: `${translate(job.kind === 'library_classification_preview' ? 'reclassPreparing' : 'reclassSaving')} · ${job.title}`,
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
              'article',
              { key: item.id, className: 'library-review-entry' },
              h('p', { className: 'library-review-muted' }, `${item.media.title} · ${item.path}`),
              h(ClassificationDetails, { snapshot: item.classification, t: translate }),
            ),
          ),
        date,
        t: translate,
      }),
      plan &&
        h(ClassificationReview, {
          plan,
          approved: approved.value,
          approve: (id, value) => {
            approved.value = value
              ? [...new Set([...approved.value, id])]
              : approved.value.filter((entry) => entry !== id)
          },
          busy: busy.value,
          doneCount: result.value?.items.length,
          error: failure,
          close,
          execute,
          t: translate,
        }),
    )
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default LibraryClassificationPanel
