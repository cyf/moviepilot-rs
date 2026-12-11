import { createElement, Fragment } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { Job, LibraryFile, NfoImportPlan, NfoImportResult } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError, messageText, stateKeys, type TranslationKey } from '@/shared/i18n'
import { NfoImportView, NfoReviewView } from './NfoImportView'

const NfoImportPanel = component<{ files: LibraryFile[]; jobs: Job[] } & { onRefresh?: (...args: []) => unknown }>(
  (scope, props) => {
    const { t, locale } = desktopStrings()
    const loaded = observableState(false),
      busy = observableState(false),
      error = observableState<unknown>(null)
    const selected = observableState<string[]>([]),
      approved = observableState<string[]>([]),
      query = observableState(''),
      onlyUnidentified = observableState(true),
      page = observableState(1)
    const plans = observableState<NfoImportPlan[]>([]),
      history = observableState<NfoImportResult[]>([]),
      plan = observableState<NfoImportPlan | null>(null),
      result = observableState<NfoImportResult | null>(null)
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
    const canSelectPage = derived(
      () => new Set([...selected.value, ...visible.value.map((file) => file.id)]).size <= 200,
    )
    const jobs = derived(() =>
      props.jobs.filter((job) => ['nfo_import_preview', 'nfo_import'].includes(job.kind)).slice(0, 10),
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
      const values = await Promise.all([api({ type: 'nfo_import_plans' }), api({ type: 'nfo_import_history' })])
      plans.value = values[0]
      history.value = values[1]
      loaded.value = true
    }
    function toggle() {
      if (!loaded.value && desktop) void task(load)
    }
    function selectPage() {
      if (canSelectPage.value)
        selected.value = [...new Set([...selected.value, ...visible.value.map((file) => file.id)])]
    }
    function open(value: NfoImportPlan) {
      plan.value = value
      result.value = null
      error.value = null
      approved.value = value.entries
        .filter((entry) => !entry.error_code && entry.media && !entry.replaces)
        .map((entry) => entry.file_id)
    }
    async function preview() {
      await task(async () => {
        const value = await api({ type: 'preview_nfo_import', args: { file_ids: [...selected.value] } })
        await load()
        open(value)
      })
    }
    function close() {
      if (!busy.value) {
        plan.value = null
        result.value = null
        error.value = null
      }
    }
    async function execute() {
      if (!plan.value || !approved.value.length) return
      await task(async () => {
        if (!plan.value) return
        result.value = await api({
          type: 'execute_nfo_import',
          args: { plan_id: plan.value.id, file_ids: [...approved.value] },
        })
        selected.value = []
        await load()
        props.onRefresh?.()
      })
    }
    async function discard(value: NfoImportPlan) {
      if (!confirm(t('nfoImportDiscardConfirm'))) return
      await task(async () => {
        await api({ type: 'discard_nfo_import', args: { plan_id: value.id } })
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
    function updateSelection(value: string[], id: string, checked: boolean) {
      return checked ? [...new Set([...value, id])] : value.filter((item) => item !== id)
    }

    const renderContent = () => {
      const language = locale.value
      const translate = (key: TranslationKey, params: Record<string, string | number> = {}) =>
        t(key, params, { locale: language })
      const current = plan.value
      const failure = error.value ? errorMessage(error.value) : ''
      return createElement(
        Fragment,
        null,
        createElement(NfoImportView, {
          available: desktop,
          busy: busy.value,
          error: current ? '' : failure,
          query: query.value,
          unidentified: onlyUnidentified.value,
          files: visible.value,
          selected: selected.value,
          canSelectPage: canSelectPage.value,
          page: currentPage.value,
          pages: pages.value,
          plans: plans.value,
          history: history.value,
          jobs: jobs.value.map((job) => {
            const key = stateKeys[job.state]
            return {
              id: job.id,
              title: t(job.kind === 'nfo_import_preview' ? 'nfoImportReading' : 'nfoImportTitle'),
              state: key ? t(key) : job.state,
              detail: messageText(job.detail, job.localized_detail),
              running: job.state === 'running',
            }
          }),
          commands: {
            open: toggle,
            filter: (value) => {
              query.value = value
            },
            setUnidentified: (value) => {
              onlyUnidentified.value = value
            },
            select: (id, checked) => {
              selected.value = updateSelection(selected.value, id, checked)
            },
            selectPage,
            clear: () => {
              selected.value = []
            },
            preview,
            changePage: (value) => {
              page.value = value
            },
            load: () => void task(load),
            review: open,
            discard,
            cancel,
          },
          date,
          t: translate,
        }),
        current &&
          createElement(NfoReviewView, {
            plan: current,
            result: result.value,
            error: failure,
            busy: busy.value,
            approved: approved.value,
            approve: (id, checked) => {
              approved.value = updateSelection(approved.value, id, checked)
            },
            close,
            execute,
            reason: (code) => localizedError(code, t('errorNfoInvalid')),
            t: translate,
          }),
      )
    }
    return () => {
      return <div>{renderContent()}</div>
    }
  },
)
export default NfoImportPanel
