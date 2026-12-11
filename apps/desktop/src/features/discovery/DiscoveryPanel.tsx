import { Button } from '@fluentui/react-components'
import { ArrowRight, Film, LoaderCircle, Monitor, Search } from 'lucide-react'
import CatalogAdvancedFilters from '@/features/discovery/CatalogAdvancedFilters'
import CollectionBrowser from '@/features/discovery/CollectionBrowser'
import MediaCards from '@/features/discovery/MediaCards'
import PersonBrowser from '@/features/discovery/PersonBrowser'
import { api, errorMessage } from '@/shared/api/client'
import type {
  BrowseFilters,
  BrowseRequest,
  BrowseSort,
  BrowseSource,
  Genre,
  Media,
  MediaPage,
  MetadataProviderKind,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { fieldValue, forwardEvent, joinClasses, optionValue, selectValues } from '@/shared/form-controls'
import { catalogLabel, catalogSorts, providerCharts } from './catalog-filters'
import './discovery.css'

const DiscoveryPanel = component<
  {
    active: boolean
    configured: boolean
    revision: number
    provider?: MetadataProviderKind
    providerName: string
  } & { onSelect?: (...args: [media: Media]) => unknown } & { onSettings?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const kind = observableState('movie'),
    source = observableState<BrowseSource>('trending'),
    query = observableState(''),
    genre = observableState<number[]>([]),
    year = observableState(''),
    sort = observableState<BrowseSort>('popularity'),
    filters = observableState<BrowseFilters | null>(null)
  const mode = observableState<'media' | 'collections' | 'people'>('media')
  const genres = observableState<Genre[]>([]),
    result = observableState<MediaPage | null>(null),
    applied = observableState<BrowseRequest | null>(null),
    pending = observableState<BrowseRequest | null>(null)
  const busy = observableState(false),
    errorDetail = observableState<unknown>(null),
    genreError = observableState<unknown>(null)
  const error = derived(() => (errorDetail.value ? errorMessage(errorDetail.value) : ''))
  const tmdb = derived(() => (props.provider ?? 'tmdb') === 'tmdb')
  const anilist = derived(() => props.provider === 'ani_list')
  const pagedSearch = derived(() => ['tvdb', 'douban'].includes(props.provider ?? ''))
  const doubanSort = observableState('U')
  const doubanGenre = observableState('')
  const doubanRegion = observableState('')
  const doubanPeriod = observableState('')
  const doubanGenres = [
    ['喜剧', 'Comedy'],
    ['爱情', 'Romance'],
    ['动作', 'Action'],
    ['科幻', 'Science fiction'],
    ['动画', 'Animation'],
    ['悬疑', 'Mystery'],
    ['犯罪', 'Crime'],
    ['惊悚', 'Thriller'],
    ['冒险', 'Adventure'],
    ['音乐', 'Music'],
    ['历史', 'History'],
    ['奇幻', 'Fantasy'],
    ['恐怖', 'Horror'],
    ['战争', 'War'],
    ['传记', 'Biography'],
    ['歌舞', 'Musical'],
    ['武侠', 'Martial arts'],
    ['情色', 'Erotic'],
    ['灾难', 'Disaster'],
    ['西部', 'Western'],
    ['纪录片', 'Documentary'],
    ['短片', 'Short film'],
  ]
  const doubanRegions = [
    ['华语', 'Chinese-language'],
    ['欧美', 'Europe and North America'],
    ['韩国', 'South Korea'],
    ['日本', 'Japan'],
    ['中国大陆', 'Mainland China'],
    ['美国', 'United States'],
    ['中国香港', 'Hong Kong'],
    ['中国台湾', 'Taiwan'],
    ['英国', 'United Kingdom'],
    ['法国', 'France'],
    ['德国', 'Germany'],
    ['意大利', 'Italy'],
    ['西班牙', 'Spain'],
    ['印度', 'India'],
    ['泰国', 'Thailand'],
    ['俄罗斯', 'Russia'],
    ['加拿大', 'Canada'],
    ['澳大利亚', 'Australia'],
    ['爱尔兰', 'Ireland'],
    ['瑞典', 'Sweden'],
    ['巴西', 'Brazil'],
    ['丹麦', 'Denmark'],
  ]
  const currentYear = new Date().getFullYear()
  const doubanPeriods = [
    ...Array.from({ length: 6 }, (_, offset) => [String(currentYear - offset), String(currentYear - offset)]),
    ['2020年代', '2020s'],
    ['2010年代', '2010s'],
    ['2000年代', '2000s'],
    ['90年代', '1990s'],
    ['80年代', '1980s'],
    ['70年代', '1970s'],
    ['60年代', '1960s'],
  ]
  const doubanFiltered = derived(() => props.provider === 'douban' && source.value === 'filtered')
  const bangumiFiltered = derived(() => props.provider === 'bangumi' && source.value === 'filtered')
  const bangumiCategory = observableState<number>()
  const bangumiSort = observableState<BrowseSort>('rating')
  const bangumiYear = observableState<number>()
  let version = 0,
    genreVersion = 0
  const categories = derived<BrowseSource[]>(() => {
    if (!tmdb.value) return providerCharts(props.provider, kind.value)
    return [
      'trending',
      'popular',
      'top_rated',
      ...(kind.value === 'movie' ? (['upcoming', 'now_playing'] as const) : (['airing_today', 'on_the_air'] as const)),
      'filtered',
    ]
  })
  const defaultCategory = () => categories.value[0] ?? 'search'
  source.value = defaultCategory()
  function draft(): BrowseRequest {
    return {
      kind: kind.value,
      source: source.value,
      query: source.value === 'search' ? query.value : '',
      page: 1,
      genre_ids: tmdb.value && source.value === 'filtered' ? [...genre.value] : [],
      year: bangumiFiltered.value
        ? (bangumiYear.value ?? null)
        : (tmdb.value || anilist.value) && source.value === 'filtered' && year.value
          ? Number(year.value)
          : null,
      sort: bangumiFiltered.value
        ? bangumiSort.value
        : (tmdb.value || anilist.value) && source.value === 'filtered'
          ? sort.value
          : 'popularity',
      reference_id: null,
      filters: tmdb.value && source.value === 'filtered' ? filters.value : null,
      provider: props.provider,
      douban_sort: doubanFiltered.value ? doubanSort.value : undefined,
      bangumi_category: bangumiFiltered.value ? bangumiCategory.value : undefined,
      douban_tags: doubanFiltered.value
        ? [doubanGenre.value, doubanRegion.value, doubanPeriod.value].filter(Boolean)
        : undefined,
    }
  }
  async function load(request: BrowseRequest = draft()) {
    if (!props.active || !props.configured || mode.value !== 'media') return
    if (!tmdb.value && request.source === 'search' && !request.query.trim()) return
    request = JSON.parse(JSON.stringify(request)) as BrowseRequest
    const current = ++version
    pending.value = request
    busy.value = true
    errorDetail.value = null
    try {
      let response: MediaPage
      if (tmdb.value || anilist.value || pagedSearch.value || request.source !== 'search') {
        response = await api({ type: 'browse', args: { request } })
      } else {
        const items = await api({
          type: 'discover',
          args: { query: request.query, kind: request.kind, provider: props.provider },
        })
        response = { items, page: 1, total_pages: 1, total_results: items.length }
      }
      if (current === version) {
        result.value = response
        applied.value = request
      }
    } catch (error) {
      if (current === version) errorDetail.value = error
    } finally {
      if (current === version) busy.value = false
    }
  }
  async function loadGenres() {
    if (!tmdb.value) return
    const current = ++genreVersion
    try {
      const response = await api({ type: 'genres', args: { kind: kind.value } })
      if (current === genreVersion) {
        genres.value = response
        genreError.value = null
      }
    } catch (error) {
      if (current === genreVersion) genreError.value = error
    }
  }
  function category() {
    query.value = ''
    void load()
    if (source.value === 'filtered' && !genres.value.length) void loadGenres()
  }
  function search() {
    source.value = query.value.trim() ? 'search' : defaultCategory()
    void load()
  }
  function clearSearch() {
    version++
    busy.value = false
    result.value = null
    applied.value = null
    errorDetail.value = null
    query.value = ''
    source.value = defaultCategory()
    void load()
  }
  function changePage(page: number) {
    if (applied.value) void load({ ...applied.value, page })
  }
  scope.watch(
    () => [kind.value, mode.value] as const,
    ([nextKind, nextMode], [previousKind]) => {
      version++
      genreVersion++
      busy.value = false
      if (nextKind !== previousKind) {
        genres.value = []
        genre.value = []
        filters.value = null
        source.value = defaultCategory()
        query.value = ''
        year.value = ''
        sort.value = 'popularity'
        result.value = null
        applied.value = null
        pending.value = null
      }
      if (nextMode === 'media') {
        if (!result.value) void load()
        if (source.value === 'filtered' && !genres.value.length) void loadGenres()
      }
    },
  )
  scope.watch(
    () => [props.revision, props.provider],
    () => {
      version++
      genreVersion++
      busy.value = false
      genres.value = []
      result.value = null
      applied.value = null
      genre.value = []
      filters.value = null
      if (!tmdb.value && !anilist.value) mode.value = 'media'
      if (source.value !== 'search' && !categories.value.includes(source.value)) source.value = defaultCategory()
      if (props.active && props.configured) {
        void load()
        if (source.value === 'filtered') void loadGenres()
      }
    },
  )
  scope.watch(
    () => [props.active, props.configured],
    () => {
      if (props.active && props.configured && !result.value && !busy.value) void load()
    },
    { immediate: true },
  )
  return () => {
    const renderedMode = mode.value
    const renderedKind = kind.value
    const renderedTmdb = tmdb.value
    const renderedAnilist = anilist.value
    const renderedQuery = query.value
    const renderedBusy = busy.value
    const renderedConfigured = props.configured
    const renderedActive = props.active
    const renderedRevision = props.revision
    const renderedProvider = props.provider
    const renderedCategories = categories.value
    const renderedSource = source.value
    const renderedGenre = genre.value
    const renderedGenres = genres.value
    const renderedYear = year.value
    const renderedSort = sort.value
    const renderedGenreError = genreError.value
    const renderedFilters = filters.value
    const renderedDoubanFiltered = doubanFiltered.value
    const renderedDoubanSort = doubanSort.value
    const renderedDoubanGenre = doubanGenre.value
    const renderedLocale = locale.value
    const renderedDoubanRegion = doubanRegion.value
    const renderedDoubanPeriod = doubanPeriod.value
    const renderedBangumiFiltered = bangumiFiltered.value
    const renderedBangumiCategory = bangumiCategory.value
    const renderedBangumiSort = bangumiSort.value
    const renderedBangumiYear = bangumiYear.value
    const renderedError = error.value
    const renderedPending = pending.value
    const renderedResult = result.value
    const renderedApplied = applied.value
    return (
      <>
        <div className="toolbar discovery-toolbar">
          <div className={'segmented'}>
            <button
              type={'button'}
              onClick={() => {
                mode.value = 'media'
                kind.value = 'movie'
              }}
              className={joinClasses({ selected: renderedMode === 'media' && renderedKind === 'movie' })}
              aria-pressed={renderedMode === 'media' && renderedKind === 'movie'}
            >
              <Film size={15} />
              {t('movies')}
            </button>
            <button
              type={'button'}
              onClick={() => {
                mode.value = 'media'
                kind.value = 'tv'
              }}
              className={joinClasses({ selected: renderedMode === 'media' && renderedKind === 'tv' })}
              aria-pressed={renderedMode === 'media' && renderedKind === 'tv'}
            >
              <Monitor size={15} />
              {t('tv')}
            </button>
            {renderedTmdb ? (
              <button
                type={'button'}
                onClick={() => {
                  mode.value = 'collections'
                }}
                className={joinClasses({ selected: renderedMode === 'collections' })}
                aria-pressed={renderedMode === 'collections'}
              >
                {t('collections')}
              </button>
            ) : null}
            {renderedTmdb || renderedAnilist ? (
              <button
                type={'button'}
                onClick={() => {
                  mode.value = 'people'
                }}
                className={joinClasses({ selected: renderedMode === 'people' })}
                aria-pressed={renderedMode === 'people'}
              >
                {t('people')}
              </button>
            ) : null}
          </div>
          {renderedMode === 'media' ? (
            <form
              onSubmit={($event) => {
                $event.preventDefault()
                forwardEvent(search, $event)
              }}
              className={'search-field'}
            >
              <Search size={18} />
              <input
                aria-label={t('searchMedia')}
                placeholder={t('searchMedia')}
                value={renderedQuery ?? ''}
                onChange={($event) => {
                  query.value = $event.currentTarget.value
                }}
              />
              <button
                type={'submit'}
                disabled={renderedBusy || !renderedConfigured || (!renderedTmdb && !renderedQuery.trim())}
                aria-label={t('searchAction')}
                className={'icon-button'}
              >
                {renderedBusy ? <LoaderCircle size={17} className={'spin'} /> : <ArrowRight size={17} />}
              </button>
            </form>
          ) : null}
        </div>
        {renderedMode === 'collections' ? (
          <CollectionBrowser
            active={renderedActive}
            configured={renderedConfigured}
            revision={renderedRevision}
            onSelect={($event) => {
              props.onSelect?.($event)
            }}
            onSettings={() => {
              props.onSettings?.()
            }}
          />
        ) : renderedMode === 'people' ? (
          <PersonBrowser
            active={renderedActive}
            configured={renderedConfigured}
            revision={renderedRevision}
            provider={renderedProvider}
            onSelect={($event) => {
              props.onSelect?.($event)
            }}
            onSettings={() => {
              props.onSettings?.()
            }}
          />
        ) : (
          <>
            {!renderedTmdb && !renderedCategories.length ? (
              <p className={'helper'}>{t('providerSearchLimit')}</p>
            ) : null}
            {renderedCategories.length ? (
              <div className={'discovery-filters'}>
                <label>
                  {t('browseCategory')}
                  <select
                    disabled={!renderedConfigured}
                    value={renderedSource ?? ''}
                    onChange={($event) => {
                      source.value = fieldValue($event.currentTarget, 'text')
                      ;(($event) => {
                        forwardEvent(category, $event)
                      })($event)
                    }}
                  >
                    {renderedCategories.map((category) => (
                      <option key={category} {...optionValue(category)}>
                        {t(catalogLabel(renderedProvider, category))}
                      </option>
                    ))}
                    {renderedSource === 'search' ? <option value={'search'}>{t('browse_search')}</option> : null}
                  </select>
                </label>
                {renderedSource === 'search' ? (
                  <button
                    type={'button'}
                    onClick={($event) => {
                      forwardEvent(clearSearch, $event)
                    }}
                    className={'text-button'}
                  >
                    {t('clearSearch')}
                  </button>
                ) : null}
              </div>
            ) : null}
            {(renderedTmdb || renderedAnilist) && renderedSource === 'filtered' ? (
              <form
                onSubmit={($event) => {
                  $event.preventDefault()
                  load()
                }}
                className={'discovery-filters'}
              >
                {renderedTmdb ? (
                  <label>
                    {t('browseGenres')}
                    <select
                      multiple={true}
                      size={4}
                      aria-describedby={'catalog-genre-help'}
                      value={selectValues(renderedGenre)}
                      onChange={($event) => {
                        genre.value = fieldValue($event.currentTarget, 'multiple')
                      }}
                    >
                      {renderedGenres.map((item) => (
                        <option key={item.id} {...optionValue(item.id)}>
                          {item.name}
                        </option>
                      ))}
                    </select>
                  </label>
                ) : null}
                {renderedTmdb ? (
                  <p id={'catalog-genre-help'} className={'helper full-width'}>
                    {t('catalogGenreHint')}
                  </p>
                ) : null}
                <label>
                  {t('browseYear')}
                  <input
                    type={'number'}
                    min={'1870'}
                    max={'2200'}
                    value={renderedYear ?? ''}
                    onChange={($event) => {
                      year.value = fieldValue($event.currentTarget, 'number')
                    }}
                  />
                </label>
                <label>
                  {t('browseSort')}
                  <select
                    value={renderedSort ?? ''}
                    onChange={($event) => {
                      sort.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    {catalogSorts.map((sort) => (
                      <option key={sort} {...optionValue(sort)}>
                        {t(`sort_${sort}`)}
                      </option>
                    ))}
                  </select>
                </label>
                {renderedTmdb && renderedGenreError ? (
                  <p className={'helper'}>
                    {errorMessage(renderedGenreError)}{' '}
                    <button
                      type={'button'}
                      onClick={($event) => {
                        forwardEvent(loadGenres, $event)
                      }}
                      className={'text-button'}
                    >
                      {t('browseRetry')}
                    </button>
                  </p>
                ) : null}
                {renderedTmdb ? (
                  <CatalogAdvancedFilters
                    kind={renderedKind}
                    configured={renderedConfigured}
                    revision={renderedRevision}
                    modelValue={renderedFilters}
                    onModelValueChange={(value) => {
                      filters.value = value as typeof filters.value
                    }}
                  />
                ) : null}
                <button type={'submit'} disabled={renderedBusy || !renderedConfigured} className={'button secondary'}>
                  {t('applyBrowse')}
                </button>
              </form>
            ) : null}
            {renderedDoubanFiltered ? (
              <form
                onSubmit={($event) => {
                  $event.preventDefault()
                  load()
                }}
                className={'discovery-filters'}
              >
                <label>
                  {t('browseSort')}{' '}
                  <select
                    value={renderedDoubanSort ?? ''}
                    onChange={($event) => {
                      doubanSort.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    {['U', 'R', 'T', 'S'].map((sort) => (
                      <option key={sort} {...optionValue(sort)}>
                        {t(`doubanBrowseSort_${sort}`)}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  {t('browseGenres')}{' '}
                  <select
                    value={renderedDoubanGenre ?? ''}
                    onChange={($event) => {
                      doubanGenre.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    <option value={''}>{t('any')}</option>
                    {doubanGenres.map(([value, label]) => (
                      <option key={value} {...optionValue(value)}>
                        {renderedLocale === 'en' ? label : value}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  {t('doubanBrowseRegion')}{' '}
                  <select
                    value={renderedDoubanRegion ?? ''}
                    onChange={($event) => {
                      doubanRegion.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    <option value={''}>{t('any')}</option>
                    {doubanRegions.map(([value, label]) => (
                      <option key={value} {...optionValue(value)}>
                        {renderedLocale === 'en' ? label : value}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  {t('browseYear')}{' '}
                  <select
                    value={renderedDoubanPeriod ?? ''}
                    onChange={($event) => {
                      doubanPeriod.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    <option value={''}>{t('any')}</option>
                    {doubanPeriods.map(([value, label]) => (
                      <option key={value} {...optionValue(value)}>
                        {renderedLocale === 'en' ? label : value}
                      </option>
                    ))}
                  </select>
                </label>
                <button type={'submit'} disabled={renderedBusy || !renderedConfigured} className={'button secondary'}>
                  {t('applyBrowse')}
                </button>
              </form>
            ) : null}
            {renderedBangumiFiltered ? (
              <form
                onSubmit={($event) => {
                  $event.preventDefault()
                  load()
                }}
                className={'discovery-filters'}
              >
                <label>
                  {t('browseBangumiFormat')}{' '}
                  <select
                    value={renderedBangumiCategory ?? ''}
                    onChange={($event) => {
                      bangumiCategory.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    <option {...optionValue(undefined)}>{t('any')}</option>
                    {[0, 1, 2, 3, 5].map((format) => (
                      <option key={format} {...optionValue(format)}>
                        {t(`browseBangumiFormat_${format}`)}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  {t('browseSort')}{' '}
                  <select
                    value={renderedBangumiSort ?? ''}
                    onChange={($event) => {
                      bangumiSort.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    <option value={'rating'}>{t('browseBangumiRank')}</option>
                    <option value={'release_date'}>{t('doubanBrowseSort_R')}</option>
                  </select>
                </label>
                <label>
                  {t('browseYear')}{' '}
                  <select
                    value={renderedBangumiYear ?? ''}
                    onChange={($event) => {
                      bangumiYear.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    <option {...optionValue(undefined)}>{t('any')}</option>
                    {Array.from({ length: 10 }, (_, index) => index + 1).map((offset) => (
                      <option key={offset} {...optionValue(currentYear - offset + 1)}>
                        {currentYear - offset + 1}
                      </option>
                    ))}
                  </select>
                </label>
                <button type={'submit'} disabled={renderedBusy || !renderedConfigured} className={'button secondary'}>
                  {t('applyBrowse')}
                </button>
              </form>
            ) : null}
            {renderedError ? (
              <div role={'alert'} className={'error-banner'}>
                <p>{renderedError}</p>
                <button
                  type={'button'}
                  onClick={() => {
                    load(renderedPending ?? draft())
                  }}
                  className={'text-button'}
                >
                  {t('browseRetry')}
                </button>
              </div>
            ) : null}
            {renderedBusy ? (
              <p role={'status'} className={'loading-line'}>
                <LoaderCircle size={15} className={'spin'} />
                {t('loading')}
              </p>
            ) : null}
            {renderedResult && renderedApplied ? (
              <div className={'section-heading'}>
                <h2>{t(catalogLabel(renderedApplied.provider, renderedApplied.source))}</h2>
                <span className={'muted-label'}>{t('browseTotal', { count: renderedResult.total_results })}</span>
              </div>
            ) : null}
            {renderedResult?.items.length ? (
              <MediaCards
                items={renderedResult.items}
                onSelect={($event) => {
                  props.onSelect?.($event)
                }}
              />
            ) : !renderedBusy && !renderedError ? (
              <div className="discovery-empty">
                <span className="discovery-empty-icon" aria-hidden="true">
                  <Film size={24} />
                </span>
                <div>
                  {renderedConfigured && <h2>{t('noResults')}</h2>}
                  <p>{renderedConfigured ? t('tryQuery') : t('noMediaBody', { provider: props.providerName })}</p>
                </div>
                {!renderedConfigured && (
                  <Button appearance="primary" onClick={() => props.onSettings?.()}>
                    {t('openSettings')}
                  </Button>
                )}
              </div>
            ) : null}
            {renderedResult && renderedResult.total_pages > 1 ? (
              <div className={'library-pagination'}>
                <button
                  type={'button'}
                  disabled={renderedBusy || renderedResult.page <= 1}
                  onClick={() => {
                    changePage(renderedResult.page - 1)
                  }}
                  className={'button secondary'}
                >
                  {t('previousPage')}
                </button>
                <span>{t('browsePage', { page: renderedResult.page, pages: renderedResult.total_pages })}</span>
                <button
                  type={'button'}
                  disabled={renderedBusy || renderedResult.page >= renderedResult.total_pages}
                  onClick={() => {
                    changePage(renderedResult.page + 1)
                  }}
                  className={'button secondary'}
                >
                  {t('nextPage')}
                </button>
              </div>
            ) : null}
            {renderedResult?.total_pages === 500 ? <p className={'helper'}>{t('browseLimit')}</p> : null}
          </>
        )}
      </>
    )
  }
})
export default DiscoveryPanel
