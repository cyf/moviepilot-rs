import { Button, Field, Input } from '@fluentui/react-components'
import { Fragment, createElement as h } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { Job, LibraryItem, ScrapeBatch } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { messageText, stateKeys } from '@/shared/i18n'
import { FileSelection, LibraryBatch, type Translate } from './LibraryBatch'
import { ScrapeBatchReview, ScrapeOptionsFields } from './ScrapeReview'

const ScrapeBatchPanel = component<{ items: LibraryItem[]; jobs: Job[] } & { onRefresh?: (...args: []) => unknown }>(
  (scope, props) => {
    const { t, locale } = desktopStrings()
    const busy = observableState(false),
      loaded = observableState(false),
      error = observableState<unknown>(null)
    const selected = observableState<string[]>([]),
      approved = observableState<string[]>([]),
      query = observableState(''),
      page = observableState(1)
    const nfo = observableState(true),
      artwork = observableState(true),
      replaceExisting = observableState(false),
      allSeasonArtwork = observableState(false),
      roots = observableState<Record<string, string>>({})
    const batches = observableState<ScrapeBatch[]>([]),
      history = observableState<ScrapeBatch[]>([]),
      review = observableState<ScrapeBatch | null>(null)
    let alive = true
    scope.dispose(() => {
      alive = false
    })
    const choices = derived(() =>
      props.items.filter(
        (item) =>
          ['present', 'unchecked'].includes(item.availability) &&
          `${item.media.title} ${item.path}`.toLocaleLowerCase().includes(query.value.toLocaleLowerCase()),
      ),
    )
    const pages = derived(() => Math.max(1, Math.ceil(choices.value.length / 50)))
    const currentPage = derived(() => Math.min(page.value, pages.value))
    const visible = derived(() => choices.value.slice((currentPage.value - 1) * 50, currentPage.value * 50))
    const canSelectPage = derived(
      () => new Set([...selected.value, ...visible.value.map((item) => item.id)]).size <= 50,
    )
    const selectedTv = derived(() =>
      props.items.filter((item) => selected.value.includes(item.id) && item.media.kind === 'tv'),
    )
    const jobs = derived(() =>
      props.jobs.filter((job) => ['scrape_batch_preview', 'scrape_batch'].includes(job.kind)).slice(0, 10),
    )
    const date = (value: string) => new Date(value).toLocaleString(locale.value)
    scope.watch(query, () => {
      page.value = 1
    })
    scope.watch(
      () => props.items,
      (items) => {
        const ids = new Set(items.map((item) => item.id))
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
      const values = await Promise.all([api({ type: 'scrape_batches' }), api({ type: 'scrape_batch_history' })])
      batches.value = values[0]
      history.value = values[1]
      loaded.value = true
    }
    function toggle() {
      if (!loaded.value && desktop) void task(load)
    }
    function selectPage() {
      if (canSelectPage.value)
        selected.value = [...new Set([...selected.value, ...visible.value.map((item) => item.id)])]
    }
    function open(value: ScrapeBatch) {
      if (!alive) return
      review.value = value
      error.value = null
      approved.value = value.selected_item_ids
        ? [...value.selected_item_ids]
        : value.entries.filter((entry) => entry.plan).map((entry) => entry.item_id)
    }
    function close() {
      if (busy.value) return
      review.value = null
      error.value = null
    }
    async function preview() {
      const requests = selected.value.map((item_id) => ({
        item_id,
        series_root: roots.value[item_id]?.trim() || null,
        replace_existing: replaceExisting.value,
        all_season_artwork: allSeasonArtwork.value,
      }))
      await task(async () => {
        const value = await api({
          type: 'preview_scrape_batch',
          args: { requests, nfo: nfo.value, artwork: artwork.value },
        })
        await load()
        open(value)
        props.onRefresh?.()
      })
    }
    async function execute() {
      if (!review.value || !approved.value.length) return
      const batch_id = review.value.id,
        item_ids = [...approved.value]
      await task(async () => {
        try {
          const value = await api({ type: 'execute_scrape_batch', args: { batch_id, item_ids } })
          if (review.value?.id === batch_id) review.value = value
        } finally {
          await load()
          props.onRefresh?.()
          const value = [...batches.value, ...history.value].find((batch) => batch.id === batch_id)
          if (value && review.value?.id === batch_id) {
            review.value = value
            approved.value = value.selected_item_ids ?? item_ids
          }
        }
      })
    }
    async function discard(batch: ScrapeBatch) {
      if (!confirm(t('batchScrapeDiscardPrompt'))) return
      await task(async () => {
        await api({ type: 'discard_scrape_batch', args: { batch_id: batch.id } })
        await load()
        props.onRefresh?.()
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
      const options = { nfo, artwork, replaceExisting, allSeasonArtwork }
      return h(
        Fragment,
        null,
        h(LibraryBatch<ScrapeBatch, never>, {
          labels: {
            title: 'batchScrapeTitle',
            limit: 'batchScrapeLimit',
            reload: 'batchScrapeReload',
            preview: 'batchScrapePreview',
            saved: 'batchScrapeSaved',
            review: 'batchScrapeReview',
            discard: 'batchScrapeDiscard',
            history: 'batchScrapeHistory',
            done: 'batchScrapeDone',
          },
          available: desktop,
          busy: busy.value,
          error: plan ? '' : failure,
          query: query.value,
          canSelectPage: canSelectPage.value,
          canPreview: nfo.value || artwork.value,
          selectionCount: selectedIds.length,
          page: currentPage.value,
          pages: pages.value,
          plans: batches.value,
          history: [],
          children: visible.value.map((item) => {
            const checked = selectedIds.includes(item.id)
            return h(FileSelection, {
              key: item.id,
              title: item.media.title,
              path: item.path,
              checked,
              disabled: busy.value || (!checked && selectedIds.length >= 50),
              select: (value) => {
                selected.value = value
                  ? [...new Set([...selected.value, item.id])]
                  : selected.value.filter((id) => id !== item.id)
              },
            })
          }),
          options: h(
            Fragment,
            null,
            h(ScrapeOptionsFields, {
              options: {
                nfo: nfo.value,
                artwork: artwork.value,
                replaceExisting: replaceExisting.value,
                allSeasonArtwork: allSeasonArtwork.value,
              },
              busy: busy.value,
              showSeasonArtwork: true,
              change: (key, value) => {
                options[key].value = value
              },
              t: translate,
            }),
            selectedTv.value.length
              ? h(
                  'details',
                  { className: 'library-batch-overrides' },
                  h('summary', null, translate('scrapeSeries')),
                  ...selectedTv.value.map((item) => {
                    const label = translate('batchScrapeShowRoot', { title: item.media.title })
                    return h(
                      Field,
                      { key: item.id, label, hint: item.path, className: 'library-scrape-root' },
                      h(Input, {
                        value: roots.value[item.id] ?? '',
                        'aria-label': `${label} · ${item.path}`,
                        disabled: busy.value,
                        onChange: (_, data) => {
                          roots.value[item.id] = data.value
                        },
                      }),
                    )
                  }),
                )
              : null,
          ),
          jobs: jobs.value.map((job) => ({
            id: job.id,
            title: translate(job.kind === 'scrape_batch_preview' ? 'batchScrapeReading' : 'batchScrapeTitle'),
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
          renderHistory: () => null,
          historyRows: history.value.length
            ? h(
                Fragment,
                null,
                h('h3', null, translate('batchScrapeHistory')),
                ...history.value.map((batch) =>
                  h(
                    'article',
                    { key: batch.id, className: 'library-review-row' },
                    h(
                      'span',
                      null,
                      `${translate('batchScrapeCount', { count: batch.selected_item_ids?.length ?? 0 })} · ${batch.completed_at ? date(batch.completed_at) : '—'}`,
                    ),
                    h(
                      Button,
                      { size: 'small', disabled: busy.value, onClick: () => open(batch) },
                      translate('batchScrapeReview'),
                    ),
                  ),
                ),
              )
            : null,
          date,
          t: translate,
        }),
        plan &&
          h(ScrapeBatchReview, {
            batch: plan,
            approved: approved.value,
            approve: (id, value) => {
              approved.value = value
                ? [...new Set([...approved.value, id])]
                : approved.value.filter((entry) => entry !== id)
            },
            busy: busy.value,
            error: failure,
            close,
            execute,
            jobs: jobs.value.filter((job) => job.state === 'running').map((job) => job.id),
            cancel,
            t: translate,
          }),
      )
    }
    return () => {
      return <div>{renderContent()}</div>
    }
  },
)
export default ScrapeBatchPanel
