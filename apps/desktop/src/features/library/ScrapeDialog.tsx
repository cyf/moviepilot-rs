import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { Job, LibraryItem, ScrapePlan, ScrapeResult } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { ScrapeReview } from './ScrapeReview'

const ScrapeDialog = component<
  { item: LibraryItem | null; plan: ScrapePlan | null; jobs: Job[] } & { onClose?: (...args: []) => unknown } & {
    onRefresh?: (...args: []) => unknown
  }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const reviewedPlan = observableState<ScrapePlan | null>(null),
    result = observableState<ScrapeResult | null>(null)
  const nfo = observableState(true),
    artwork = observableState(true),
    replaceExisting = observableState(false),
    allSeasonArtwork = observableState(false),
    includeSeries = observableState(false),
    seriesRoot = observableState(''),
    busy = observableState(false),
    errorDetail = observableState<unknown>(null)
  let selectionVersion = 0
  const activeJobTitle = observableState('')
  const error = derived(() => (errorDetail.value ? errorMessage(errorDetail.value) : ''))
  const title = derived(() => reviewedPlan.value?.media.title ?? props.item?.media.title ?? '')
  const source = derived(() => reviewedPlan.value?.source ?? props.item?.path ?? '')
  const runningJob = derived(() =>
    props.jobs.find(
      (job) =>
        ['scrape_preview', 'scrape'].includes(job.kind) &&
        job.state === 'running' &&
        job.title === activeJobTitle.value,
    ),
  )
  scope.watch(
    () => [props.item, props.plan],
    () => {
      selectionVersion++
      if (!props.item && !props.plan) return
      reviewedPlan.value = props.plan
      result.value = null
      nfo.value = true
      artwork.value = true
      replaceExisting.value = false
      allSeasonArtwork.value = false
      includeSeries.value = false
      seriesRoot.value = ''
      errorDetail.value = null
    },
    { immediate: true },
  )
  async function task(fn: () => Promise<unknown>) {
    if (busy.value) return
    busy.value = true
    errorDetail.value = null
    try {
      await fn()
    } catch (e) {
      errorDetail.value = e
    } finally {
      busy.value = false
      props.onRefresh?.()
    }
  }
  async function preview() {
    if (!props.item) return
    const version = selectionVersion
    activeJobTitle.value = props.item.media.title
    await task(async () => {
      if (!props.item) return
      const preview = await api({
        type: 'preview_scrape',
        args: {
          item_id: props.item.id,
          options: {
            nfo: nfo.value,
            artwork: artwork.value,
            series_root: includeSeries.value ? seriesRoot.value : null,
            replace_existing: replaceExisting.value,
            all_season_artwork: allSeasonArtwork.value,
          },
        },
      })
      if (version === selectionVersion) reviewedPlan.value = preview
    })
  }
  async function execute() {
    if (!reviewedPlan.value) return
    const version = selectionVersion
    activeJobTitle.value = reviewedPlan.value.media.title
    await task(async () => {
      if (!reviewedPlan.value) return
      const saved = await api({ type: 'execute_scrape', args: { plan_id: reviewedPlan.value.id } })
      if (version === selectionVersion) result.value = saved
    })
  }
  async function discard() {
    if (!reviewedPlan.value) return
    await task(async () => {
      if (!reviewedPlan.value) return
      await api({ type: 'discard_scrape_plan', args: { plan_id: reviewedPlan.value.id } })
      reviewedPlan.value = null
      if (!props.item) props.onClose?.()
    })
  }
  async function cancel() {
    if (!runningJob.value) return
    try {
      await api({ type: 'cancel_job', args: { id: runningJob.value.id } })
    } catch (e) {
      errorDetail.value = e
    }
  }

  const renderContent = () => {
    if (!props.item && !props.plan) return null
    const language = locale.value
    const options = { nfo, artwork, replaceExisting, allSeasonArtwork }
    return createElement(ScrapeReview, {
      title: title.value,
      source: source.value,
      plan: reviewedPlan.value,
      result: result.value,
      busy: busy.value,
      error: error.value,
      running: !!runningJob.value,
      hasItem: !!props.item,
      series: props.item?.media.kind === 'tv',
      options: {
        nfo: nfo.value,
        artwork: artwork.value,
        replaceExisting: replaceExisting.value,
        allSeasonArtwork: allSeasonArtwork.value,
      },
      includeSeries: includeSeries.value,
      seriesRoot: seriesRoot.value,
      setOption: (key, value) => {
        options[key].value = value
      },
      setIncludeSeries: (value) => {
        includeSeries.value = value
        if (!value) allSeasonArtwork.value = false
      },
      setSeriesRoot: (value) => {
        seriesRoot.value = value
      },
      preview,
      execute,
      discard,
      cancel,
      close: () => {
        if (!busy.value) props.onClose?.()
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default ScrapeDialog
