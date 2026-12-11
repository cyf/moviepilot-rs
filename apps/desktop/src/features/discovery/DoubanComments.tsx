import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { DoubanCommentPage } from '@/shared/api/generated'
import { component, desktopStrings, state as observableState } from '@/shared/controller'
import { Discussion } from './CatalogDetails'

const DoubanComments = component<{ id: number; kind: string }>((scope, props) => {
  const { t } = desktopStrings()
  const open = observableState(false)
  const reviews = observableState(false)
  const page = observableState(1)
  const results = observableState<DoubanCommentPage | null>(null)
  const loading = observableState(false)
  const error = observableState<unknown>(null)
  let generation = 0

  async function load(next: number) {
    const request = ++generation
    page.value = next
    loading.value = true
    results.value = null
    error.value = null
    try {
      const result = await api({
        type: 'douban_comments',
        args: { id: props.id, kind: props.kind, reviews: reviews.value, page: next },
      })
      if (request === generation) results.value = result
    } catch (failure) {
      if (request === generation) error.value = failure
    } finally {
      if (request === generation) loading.value = false
    }
  }

  function toggle(value: boolean) {
    open.value = value
    if (value && !results.value && !loading.value) void load(page.value)
  }

  function selectReviews(value: boolean) {
    if (reviews.value === value) return
    reviews.value = value
    void load(1)
  }

  scope.dispose(() => generation++)

  const renderContent = () =>
    createElement(Discussion, {
      open: open.value,
      reviews: reviews.value,
      page: page.value,
      results: results.value,
      loading: loading.value,
      error: error.value ? errorMessage(error.value) : '',
      toggle,
      changeReviews: selectReviews,
      load,
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DoubanComments
