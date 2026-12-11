import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { Media, MediaPage, MetadataProviderKind, PersonDetails } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState, withPropDefaults } from '@/shared/controller'
import { PersonDetail } from './CatalogDetails'

const PersonPanel = component<
  {
    id: number
    revision: number
    provider?: MetadataProviderKind
    backLabel?: string
    active?: boolean
    configured?: boolean
  } & { onBack?: (...args: []) => unknown } & { onSelect?: (...args: [media: Media]) => unknown }
>((scope, input) => {
  const props = withPropDefaults(input, { provider: 'tmdb', active: true, configured: true })

  const { t } = desktopStrings()
  const person = observableState<PersonDetails | null>(null),
    credits = observableState<MediaPage | null>(null),
    kind = observableState('movie'),
    busy = observableState(false),
    creditsBusy = observableState(false),
    errorDetail = observableState<unknown>(null),
    creditsError = observableState<unknown>(null)
  const creditsPending = observableState(1)
  let version = 0,
    creditsVersion = 0
  const error = derived(() => (errorDetail.value ? errorMessage(errorDetail.value) : ''))
  async function load() {
    if (!props.active || !props.configured) return
    const current = ++version
    person.value = null
    busy.value = true
    errorDetail.value = null
    try {
      const value = await api({ type: 'person_details', args: { id: props.id, provider: props.provider } })
      if (current === version) person.value = value
    } catch (error) {
      if (current === version) errorDetail.value = error
    } finally {
      if (current === version) busy.value = false
    }
  }
  async function loadCredits(page = 1) {
    if (!props.active || !props.configured) return
    const current = ++creditsVersion
    creditsPending.value = page
    creditsBusy.value = true
    creditsError.value = null
    try {
      const value = await api({
        type: 'browse',
        args: {
          request: {
            kind: kind.value,
            source: 'person_credits',
            query: '',
            page,
            genre_ids: [],
            year: null,
            sort: 'popularity',
            reference_id: props.id,
            provider: props.provider,
          },
        },
      })
      if (current === creditsVersion) credits.value = value
    } catch (error) {
      if (current === creditsVersion) creditsError.value = error
    } finally {
      if (current === creditsVersion) creditsBusy.value = false
    }
  }
  scope.watch(
    () => [props.id, props.provider, props.revision, props.active, props.configured],
    () => {
      version++
      creditsVersion++
      busy.value = false
      creditsBusy.value = false
      person.value = null
      credits.value = null
      errorDetail.value = null
      creditsError.value = null
      void load()
      void loadCredits()
    },
    { immediate: true },
  )
  scope.watch(kind, () => {
    credits.value = null
    void loadCredits()
  })
  scope.dispose(() => {
    version++
    creditsVersion++
  })

  const renderContent = () =>
    createElement(PersonDetail, {
      person: person.value,
      credits: credits.value,
      kind: kind.value,
      loading: busy.value,
      loadingCredits: creditsBusy.value,
      error: error.value,
      creditsError: creditsError.value ? errorMessage(creditsError.value) : '',
      backLabel: props.backLabel ?? t('backToTitle'),
      back: () => props.onBack?.(),
      retry: load,
      retryCredits: () => loadCredits(creditsPending.value),
      changeKind: (value) => {
        kind.value = value
      },
      changePage: loadCredits,
      select: (media) => props.onSelect?.(media),
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default PersonPanel
