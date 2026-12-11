import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { BrowseFilters, CatalogCode, CatalogKeywordPage, CatalogOptions } from '@/shared/api/generated'
import {
  component,
  controlled,
  derived,
  desktopStrings,
  state as observableState,
  withPropDefaults,
} from '@/shared/controller'
import { AdvancedFiltersView } from './AdvancedFiltersView'
import { emptyCatalogFilters } from './catalog-filters'

const CatalogAdvancedFilters = component<
  { kind: string; configured?: boolean; revision?: number } & {
    modelValue?: BrowseFilters | null | undefined | undefined
    onModelValueChange?: (value: BrowseFilters | null | undefined | undefined) => void
  }
>((scope, input) => {
  const props = withPropDefaults(input, {
    configured: true,
    revision: 0,
  })
  const model = controlled<BrowseFilters | null | undefined | undefined>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    undefined,
  )
  const { t, locale } = desktopStrings()
  const filters = derived(() => model.value ?? emptyCatalogFilters())
  const opened = observableState(false),
    choices = observableState<CatalogOptions | null>(null),
    choicesBusy = observableState(false),
    choicesError = observableState<unknown>(null)
  const keywordQuery = observableState(''),
    keywordApplied = observableState(''),
    keywordPage = observableState<CatalogKeywordPage | null>(null),
    keywordBusy = observableState(false),
    keywordError = observableState<unknown>(null)
  const keywordNames = observableState<Record<number, string>>({})
  let choicesVersion = 0,
    keywordVersion = 0,
    disposed = false,
    choicesKey = ''
  function update(value: Partial<BrowseFilters>) {
    model.value = { ...filters.value, ...value }
  }
  function codeName(value: CatalogCode, type: 'language' | 'region') {
    try {
      return new Intl.DisplayNames([locale.value], { type }).of(value.code) ?? value.name
    } catch {
      return value.native_name || value.name
    }
  }
  const languages = derived(() => choices.value?.languages ?? []),
    countries = derived(() => choices.value?.countries ?? [])
  const missingProviders = derived(() =>
    filters.value.watch_provider_ids.filter((id) => !choices.value?.watch_providers.some((value) => value.id === id)),
  )
  async function loadChoices() {
    if (!props.configured || disposed) return
    const version = ++choicesVersion,
      kind = props.kind,
      region = filters.value.watch_region
    choicesBusy.value = true
    choicesError.value = null
    try {
      const result = await api({ type: 'catalog_options', args: { kind, region } })
      if (version !== choicesVersion || disposed) return
      choices.value = result
      choicesKey = `${kind}:${region}:${props.revision}`
    } catch (error) {
      if (version === choicesVersion && !disposed) choicesError.value = error
    } finally {
      if (version === choicesVersion && !disposed) choicesBusy.value = false
    }
  }
  function toggled(open: boolean) {
    opened.value = open
    if (opened.value && choicesKey !== `${props.kind}:${filters.value.watch_region}:${props.revision}`)
      void loadChoices()
  }
  function regionChanged(value: string) {
    update({ watch_region: value || null, watch_provider_ids: [] })
  }
  async function searchKeywords(page = 1, query = keywordQuery.value) {
    if (!props.configured || !query.trim() || disposed) return
    const version = ++keywordVersion
    keywordBusy.value = true
    keywordError.value = null
    try {
      const result = await api({ type: 'catalog_keywords', args: { query, page } })
      if (version !== keywordVersion || disposed) return
      keywordPage.value = result
      keywordApplied.value = query.trim()
    } catch (error) {
      if (version === keywordVersion && !disposed) keywordError.value = error
    } finally {
      if (version === keywordVersion && !disposed) keywordBusy.value = false
    }
  }
  function toggleKeyword(id: number, name: string, enabled: boolean) {
    if (enabled) {
      if (filters.value.keyword_ids.includes(id) || filters.value.keyword_ids.length >= 20) return
      keywordNames.value[id] = name
      update({ keyword_ids: [...filters.value.keyword_ids, id] })
    } else {
      delete keywordNames.value[id]
      update({ keyword_ids: filters.value.keyword_ids.filter((value) => value !== id) })
    }
  }
  function reset() {
    model.value = null
    keywordNames.value = {}
    keywordPage.value = null
    keywordError.value = null
    keywordQuery.value = ''
    keywordApplied.value = ''
    keywordVersion++
    keywordBusy.value = false
  }
  scope.watch(
    () => [props.kind, props.revision, filters.value.watch_region, props.configured],
    (next, previous) => {
      choicesVersion++
      choicesBusy.value = false
      choicesKey = ''
      choicesError.value = null
      choices.value =
        next[0] === previous[0] && next[1] === previous[1] && choices.value
          ? { ...choices.value, watch_providers: [] }
          : null
      if (opened.value) void loadChoices()
    },
  )
  scope.watch(
    () => [props.kind, props.revision],
    () => {
      keywordVersion++
      keywordBusy.value = false
      keywordPage.value = null
      keywordError.value = null
      keywordApplied.value = ''
      keywordNames.value = {}
    },
  )
  scope.dispose(() => {
    disposed = true
    choicesVersion++
    keywordVersion++
  })
  const renderContent = () => {
    const language = locale.value
    const options = (codes: CatalogCode[], type: 'language' | 'region') =>
      codes.map((code) => ({ value: code.code, label: codeName(code, type) }))
    return createElement(AdvancedFiltersView, {
      filters: { ...filters.value },
      update,
      languages: options(languages.value, 'language'),
      countries: options(countries.value, 'region'),
      providers: [
        ...missingProviders.value.map((id) => ({ value: String(id), label: t('catalogUnavailableProvider', { id }) })),
        ...(choices.value?.watch_providers ?? []).map(({ id, name }) => ({ value: String(id), label: name })),
      ],
      busy: choicesBusy.value,
      error: choicesError.value ? errorMessage(choicesError.value) : '',
      configured: props.configured,
      setOpen: toggled,
      refresh: loadChoices,
      reset,
      changeRegion: regionChanged,
      keywords: {
        query: keywordQuery.value,
        applied: keywordApplied.value,
        page: keywordPage.value,
        names: { ...keywordNames.value },
        busy: keywordBusy.value,
        error: keywordError.value ? errorMessage(keywordError.value) : '',
        setQuery: (value) => {
          keywordQuery.value = value
        },
        search: searchKeywords,
        toggle: toggleKeyword,
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'full-width'}>{renderContent()}</div>
  }
})
export default CatalogAdvancedFilters
