import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { CollectionDetails, Media, WorkflowSubscriptionResult } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { CollectionDetail } from './CatalogDetails'

const CollectionPanel = component<
  { id: number; revision: number; backLabel: string } & { onBack?: (...args: []) => unknown } & {
    onSelect?: (...args: [media: Media]) => unknown
  }
>((scope, props) => {
  const { t } = desktopStrings()
  const details = observableState<CollectionDetails | null>(null)
  const busy = observableState(false),
    failure = observableState<unknown>(null),
    page = observableState(1)
  const subscribing = observableState(false)
  const subscriptionError = observableState('')
  const subscriptionResult = observableState<WorkflowSubscriptionResult | null>(null)
  let version = 0
  const pages = derived(() => Math.max(1, Math.ceil((details.value?.movies.length ?? 0) / 20)))
  const movies = derived(() => details.value?.movies.slice((page.value - 1) * 20, page.value * 20) ?? [])

  async function load() {
    const current = ++version
    busy.value = true
    failure.value = null
    subscribing.value = false
    subscriptionError.value = ''
    subscriptionResult.value = null
    try {
      const response = await api({ type: 'collection_details', args: { id: props.id } })
      if (current === version) {
        details.value = response
        page.value = 1
      }
    } catch (error) {
      if (current === version) failure.value = error
    } finally {
      if (current === version) busy.value = false
    }
  }
  async function subscribe() {
    const collection = details.value
    if (!collection?.movies.length || subscribing.value) return
    const current = version
    subscribing.value = true
    subscriptionError.value = ''
    try {
      const result = await api({
        type: 'subscribe_collection',
        args: { id: collection.collection.id, movie_ids: collection.movies.map((movie) => movie.id) },
      })
      if (current === version) subscriptionResult.value = result
    } catch (error) {
      if (current === version) subscriptionError.value = errorMessage(error)
    } finally {
      if (current === version) subscribing.value = false
    }
  }
  scope.watch(
    () => [props.id, props.revision],
    () => {
      details.value = null
      void load()
    },
    { immediate: true },
  )
  scope.dispose(() => {
    version++
  })

  const renderContent = () =>
    createElement(CollectionDetail, {
      details: details.value,
      movies: movies.value,
      page: page.value,
      pages: pages.value,
      loading: busy.value,
      error: failure.value ? errorMessage(failure.value) : '',
      backLabel: props.backLabel,
      back: () => props.onBack?.(),
      retry: load,
      select: (media) => props.onSelect?.(media),
      changePage: (next) => {
        page.value = next
      },
      subscribe,
      subscribing: subscribing.value,
      subscriptionError: subscriptionError.value,
      subscriptionResult: subscriptionResult.value,
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default CollectionPanel
