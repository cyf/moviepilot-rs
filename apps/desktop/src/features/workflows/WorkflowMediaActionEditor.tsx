import CategorySelector from '@/features/classification/CategorySelector'
import CatalogAdvancedFilters from '@/features/discovery/CatalogAdvancedFilters'
import { catalogLabel, catalogSorts, providerCharts } from '@/features/discovery/catalog-filters'
import { connectionDirectory } from '@/features/downloads/connections'
import DownloadDirectory from '@/features/downloads/DownloadDirectory'
import DownloaderSelector from '@/features/downloads/DownloaderSelector'
import ReleaseTextFilter from '@/features/filters/ReleaseTextFilter'
import RuleGroupSelector from '@/features/filters/RuleGroupSelector'
import RecognitionWords from '@/features/recognition/RecognitionWords'
import ImdbPreference from '@/features/search/ImdbPreference'
import SubscriptionSchedule from '@/features/subscriptions/SubscriptionSchedule'
import SubscriptionSources from '@/features/subscriptions/SubscriptionSources'
import { api, errorMessage } from '@/shared/api/client'
import type { BrowseSource, Genre, Workflow, WorkflowNode } from '@/shared/api/generated'
import { component, controlled, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { checkboxSelection, fieldValue, forwardEvent, optionValue, selectValues } from '@/shared/form-controls'

const WorkflowMediaActionEditor = component<
  { workflow: Workflow; node: WorkflowNode } & { mediaJson: string; onMediaJsonChange?: (value: string) => void }
>((scope, props) => {
  const mediaJson = controlled<string>(
    () => props.mediaJson,
    (value) => props.onMediaJsonChange?.(value),
    props.mediaJson,
  )
  const { t } = desktopStrings()
  const charts = [
    ['tmdb_trending', 'TMDB', 'browse_trending'],
    ['tmdb_movies', 'TMDB', 'movies'],
    ['tmdb_tvs?with_original_language=zh|en|ja|ko', 'TMDB', 'tv'],
    ['douban_showing', 'Douban', 'browse_now_playing'],
    ['douban_movie_hot', 'Douban', 'movies'],
    ['douban_tv_hot', 'Douban', 'tv'],
    ['douban_tv_animation', 'Douban', 'browse_douban_animation'],
    ['douban_tv_weekly_chinese', 'Douban', 'browse_douban_weekly_chinese'],
    ['douban_tv_weekly_global', 'Douban', 'browse_douban_weekly_global'],
    ['douban_movie_top250', 'Douban', 'browseDoubanTop250'],
    ['douban_movies', 'Douban', 'browseDoubanNewMovies'],
    ['douban_tvs', 'Douban', 'browseDoubanNewTv'],
    ['bangumi_calendar', 'Bangumi', 'browseBangumiCalendar'],
  ] as const
  const genres = observableState<Genre[]>([]),
    genreError = observableState<unknown>(null)
  let genreGeneration = 0
  const request = derived(() => (props.node.action.kind === 'fetch_media' ? props.node.action.request : null))
  const tmdb = derived(() => (request.value?.provider ?? 'tmdb') === 'tmdb')
  const sources = derived<BrowseSource[]>(() => {
    if (!tmdb.value) return providerCharts(request.value?.provider, request.value?.kind ?? 'movie')
    if (request.value?.kind === 'all') return ['trending']
    return [
      'trending',
      'popular',
      'top_rated',
      ...(request.value?.kind === 'tv'
        ? (['airing_today', 'on_the_air'] as const)
        : (['upcoming', 'now_playing', 'collection'] as const)),
      'filtered',
      'search',
      'recommendations',
      'similar',
      'person_credits',
    ]
  })
  function changeCategory() {
    const value = request.value
    if (!value) return
    value.query = ''
    value.year = null
    value.genre_ids = []
    value.filters = null
    value.sort = 'popularity'
    value.reference_id = ['recommendations', 'similar', 'person_credits'].includes(value.source) ? 1 : null
    if (value.source === 'collection' && props.node.action.kind === 'fetch_media') {
      value.page = 1
      props.node.action.max_pages = 1
    }
  }
  function changeKind() {
    const value = request.value
    if (value) {
      value.source = sources.value[0] ?? 'trending'
      changeCategory()
    }
  }
  function changeProvider(provider: string) {
    const value = request.value
    if (!value) return
    value.provider = provider === 'douban' || provider === 'bangumi' ? provider : null
    if (value.provider === 'bangumi') value.kind = 'tv'
    if (value.provider === 'douban' && value.kind === 'all') value.kind = 'movie'
    changeKind()
  }
  const number = (value: string) => (value === '' ? null : Number(value))
  async function loadGenres() {
    const generation = ++genreGeneration,
      kind = request.value?.kind
    genres.value = []
    genreError.value = null
    if (!tmdb.value || !kind || request.value?.source !== 'filtered') return
    try {
      const result = await api({ type: 'genres', args: { kind } })
      if (generation === genreGeneration) genres.value = result
    } catch (error) {
      if (generation === genreGeneration) genreError.value = error
    }
  }
  scope.watch(
    () => [request.value?.kind, request.value?.source, request.value?.provider],
    () => void loadGenres(),
    { immediate: true },
  )
  scope.dispose(() => {
    genreGeneration++
  })
  function reaches(from: string, to: string) {
    const pending = [from],
      seen = new Set<string>()
    while (pending.length) {
      const id = pending.pop()
      if (id === undefined) break
      if (id === to) return true
      if (seen.has(id)) continue
      seen.add(id)
      pending.push(...props.workflow.edges.filter((edge) => edge.source === id).map((edge) => edge.target))
    }
    return false
  }
  const producers = derived(() =>
    props.workflow.nodes.filter(
      (node) =>
        node.id !== props.node.id &&
        ['fetch_media', 'fetch_media_charts', 'filter_media'].includes(node.action.kind) &&
        !reaches(props.node.id, node.id),
    ),
  )
  const binding = (id: string) => `outputs[${JSON.stringify(id)}].medias`
  const selectedSource = derived(
    () => producers.value.find((node) => props.node.inputs.medias === binding(node.id))?.id ?? '',
  )
  function chooseSource(id: string) {
    if (!id) {
      delete props.node.inputs.medias
      return
    }
    props.node.inputs.medias = binding(id)
    if (!reaches(id, props.node.id))
      props.workflow.edges.push({ source: id, target: props.node.id, condition: 'success' })
  }
  const resolutions = [0, 480, 576, 720, 1080, 2160, 4320]
  const releaseSources = ['unknown', 'cam', 'dvd', 'hdtv', 'webrip', 'webdl', 'bluray', 'remux'] as const
  return () => {
    const renderedNode = props.node
    const action = renderedNode.action
    const renderedTmdb = tmdb.value
    const renderedSources = sources.value
    const renderedGenres = genres.value
    const renderedGenreError = genreError.value
    const renderedSelectedSource = selectedSource.value
    const renderedProducers = producers.value
    const renderedMediaJson = mediaJson.value
    return (
      <>
        {action.kind === 'fetch_media' ? (
          <fieldset disabled={!!renderedNode.inputs.request} className={'workflow-media-fields form-grid'}>
            <label>
              {t('metadataProvider')}{' '}
              <select
                value={action.request.provider ?? 'tmdb'}
                onChange={($event) => {
                  changeProvider(($event.target as HTMLSelectElement).value)
                }}
              >
                <option value={'tmdb'}>{'TMDB'}</option>
                <option value={'douban'}>{t('metadataProviderDouban')}</option>
                <option value={'bangumi'}>{'Bangumi'}</option>
              </select>
            </label>
            <label>
              {t('workflowMediaType')}
              <select
                value={action.request.kind ?? ''}
                onChange={($event) => {
                  action.request.kind = fieldValue($event.currentTarget, 'text')
                  ;(($event) => {
                    forwardEvent(changeKind, $event)
                  })($event)
                }}
              >
                {renderedTmdb ? <option value={'all'}>{t('any')}</option> : null}
                {action.request.provider !== 'bangumi' ? <option value={'movie'}>{t('movies')}</option> : null}
                <option value={'tv'}>{t('tv')}</option>
              </select>
            </label>
            <label>
              {t('browseCategory')}
              <select
                value={action.request.source ?? ''}
                onChange={($event) => {
                  action.request.source = fieldValue($event.currentTarget, 'text')
                  ;(($event) => {
                    forwardEvent(changeCategory, $event)
                  })($event)
                }}
              >
                {renderedSources.map((source) => (
                  <option key={source} {...optionValue(source)}>
                    {t(source === 'collection' ? 'collections' : catalogLabel(action.request.provider, source))}
                  </option>
                ))}
              </select>
            </label>
            {action.request.source === 'search' ? (
              <label>
                {t('query')}
                <input
                  required={true}
                  maxLength={200}
                  value={action.request.query ?? ''}
                  onChange={($event) => {
                    action.request.query = $event.currentTarget.value
                  }}
                />
              </label>
            ) : null}
            {action.request.source === 'collection' || action.request.reference_id !== null ? (
              <label>
                {t('workflowReferenceId')}
                <input
                  type={'number'}
                  min={'1'}
                  max={'4294967295'}
                  required={true}
                  value={action.request.reference_id ?? ''}
                  onChange={($event) => {
                    action.request.reference_id = fieldValue($event.currentTarget, 'number')
                  }}
                />
              </label>
            ) : null}
            {renderedTmdb && action.request.source === 'filtered' ? (
              <>
                <label>
                  {t('browseYear')}
                  <input
                    value={action.request.year ?? ''}
                    onInput={($event) => {
                      action.request.year = number(($event.target as HTMLInputElement).value)
                    }}
                    type={'number'}
                    min={'1870'}
                    max={'2200'}
                  />
                </label>
                <label>
                  {t('browseSort')}
                  <select
                    value={action.request.sort ?? ''}
                    onChange={($event) => {
                      action.request.sort = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    {catalogSorts.map((sort) => (
                      <option key={sort} {...optionValue(sort)}>
                        {t(`sort_${sort}`)}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  {t('browseGenres')}
                  <select
                    multiple={true}
                    size={4}
                    value={selectValues(action.request.genre_ids)}
                    onChange={($event) => {
                      action.request.genre_ids = fieldValue($event.currentTarget, 'multiple')
                    }}
                  >
                    {renderedGenres.map((genre) => (
                      <option key={genre.id} {...optionValue(genre.id)}>
                        {genre.name}
                      </option>
                    ))}
                  </select>
                </label>
                {renderedGenreError ? (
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
                <CatalogAdvancedFilters
                  kind={action.request.kind}
                  modelValue={action.request.filters}
                  onModelValueChange={(value) => {
                    action.request.filters = value
                  }}
                />
              </>
            ) : null}
            {action.request.source !== 'collection' ? (
              <label>
                {t('workflowFirstPage')}
                <input
                  type={'number'}
                  min={'1'}
                  max={'500'}
                  required={true}
                  value={action.request.page ?? ''}
                  onChange={($event) => {
                    action.request.page = fieldValue($event.currentTarget, 'number')
                  }}
                />
              </label>
            ) : null}
            {action.request.source !== 'collection' ? (
              <label>
                {t('workflowMaxPages')}
                <input
                  type={'number'}
                  min={'1'}
                  max={'5'}
                  required={true}
                  value={action.max_pages ?? ''}
                  onChange={($event) => {
                    action.max_pages = fieldValue($event.currentTarget, 'number')
                  }}
                />
              </label>
            ) : null}
            <label>
              {t('workflowMaxItems')}
              <input
                type={'number'}
                min={'1'}
                max={'100'}
                required={true}
                value={action.max_items ?? ''}
                onChange={($event) => {
                  action.max_items = fieldValue($event.currentTarget, 'number')
                }}
              />
            </label>
            {action.request.source !== 'collection' ? (
              <p className={'helper full-width'}>{t('workflowFetchHint')}</p>
            ) : null}
          </fieldset>
        ) : action.kind === 'fetch_media_charts' ? (
          <label>
            {t('workflowMediaCharts')}{' '}
            <select
              multiple={true}
              size={6}
              value={selectValues(action.charts)}
              onChange={($event) => {
                action.charts = fieldValue($event.currentTarget, 'multiple')
              }}
            >
              {charts.map(([id, provider, label]) => (
                <option key={id} {...optionValue(`recommend/${id}`)}>
                  {provider === 'Douban' ? t('metadataProviderDouban') : provider}
                  {' · '}
                  {t(label)}
                </option>
              ))}
            </select>
          </label>
        ) : null}
        {action.kind === 'filter_media' || action.kind === 'add_subscriptions' ? (
          <>
            <div className={'workflow-media-fields'}>
              <label>
                {t('workflowMediaSource')}
                <select
                  value={renderedSelectedSource}
                  onChange={($event) => {
                    chooseSource(($event.target as HTMLSelectElement).value)
                  }}
                >
                  <option value={''}>{t('workflowMediaInline')}</option>
                  {renderedProducers.map((producer) => (
                    <option key={producer.id} {...optionValue(producer.id)}>
                      {producer.name || producer.id}
                    </option>
                  ))}
                </select>
              </label>
              <p className={'helper'}>{t('workflowMediaSourceHint')}</p>
              {!renderedNode.inputs.medias ? (
                <label>
                  {t('workflowMediaJson')}
                  <textarea
                    rows={5}
                    spellCheck={'false'}
                    required={true}
                    value={renderedMediaJson ?? ''}
                    onChange={($event) => {
                      mediaJson.value = $event.currentTarget.value
                    }}
                  />
                </label>
              ) : null}
            </div>
            {action.kind === 'filter_media' ? (
              <fieldset disabled={!!renderedNode.inputs.filter} className={'form-grid workflow-media-fields'}>
                <label>
                  {t('workflowMediaType')}
                  <select
                    value={action.filter.kind ?? ''}
                    onChange={($event) => {
                      action.filter.kind = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    <option {...optionValue(null)}>{t('workflowAnyType')}</option>
                    <option value={'movie'}>{t('movies')}</option>
                    <option value={'tv'}>{t('tv')}</option>
                  </select>
                </label>
                <label>
                  {t('workflowMinRating')}
                  <input
                    value={action.filter.min_rating ?? ''}
                    onInput={($event) => {
                      action.filter.min_rating = number(($event.target as HTMLInputElement).value)
                    }}
                    type={'number'}
                    min={'0'}
                    max={'10'}
                    step={'0.1'}
                  />
                </label>
                <label>
                  {t('browseYear')}
                  <input
                    value={action.filter.year ?? ''}
                    onInput={($event) => {
                      action.filter.year = number(($event.target as HTMLInputElement).value)
                    }}
                    type={'number'}
                    min={'1870'}
                    max={'2200'}
                  />
                </label>
              </fieldset>
            ) : null}
            {action.kind === 'add_subscriptions' ? (
              <>
                <p className={'info-note'}>{t('workflowCreateHint')}</p>
                <fieldset disabled={!!renderedNode.inputs.policy} className={'workflow-media-policy'}>
                  <div className={'form-grid workflow-media-fields'}>
                    <label>
                      {t('minSeeders')}
                      <input
                        type={'number'}
                        min={'0'}
                        required={true}
                        value={action.policy.min_seeders ?? ''}
                        onChange={($event) => {
                          action.policy.min_seeders = fieldValue($event.currentTarget, 'number')
                        }}
                      />
                    </label>
                    <label>
                      {t('subscriptionCompletionPolicy')}
                      <select
                        aria-label={t('subscriptionCompletionPolicy')}
                        value={action.policy.completion_policy ?? ''}
                        onChange={($event) => {
                          action.policy.completion_policy = fieldValue($event.currentTarget, 'text')
                        }}
                      >
                        {['keep_watching', 'archive_acquired', 'archive_available'].map((policy) => (
                          <option key={policy} {...optionValue(policy)}>
                            {t(`subscriptionCompletion_${policy}`)}
                          </option>
                        ))}
                      </select>
                      <small>{t('subscriptionArchiveScopeHint')}</small>
                    </label>
                    <RecognitionWords
                      modelValue={action.policy.custom_words}
                      onModelValueChange={(value) => {
                        action.policy.custom_words = value ?? []
                      }}
                    />
                    <SubscriptionSchedule
                      modelValue={action.policy.interval_minutes}
                      onModelValueChange={(value) => {
                        action.policy.interval_minutes = value
                      }}
                    />
                    <DownloaderSelector
                      siteRouting={true}
                      modelValue={action.policy.downloader_id}
                      onModelValueChange={(value) => {
                        action.policy.downloader_id = value ?? null
                      }}
                    />
                    <DownloadDirectory
                      inherited={connectionDirectory(action.policy.downloader_id)}
                      routedDefault={!action.policy.downloader_id}
                      modelValue={action.policy.download_directory}
                      onModelValueChange={(value) => {
                        action.policy.download_directory = value ?? null
                      }}
                    />
                    <CategorySelector
                      modelValue={action.policy.category_id}
                      onModelValueChange={(value) => {
                        action.policy.category_id = value ?? null
                      }}
                    />
                    <ReleaseTextFilter
                      mode={action.policy.text_match_mode}
                      onModeChange={(value) => {
                        action.policy.text_match_mode = value
                      }}
                      required={action.policy.required}
                      onRequiredChange={(value) => {
                        action.policy.required = value
                      }}
                      excluded={action.policy.excluded}
                      onExcludedChange={(value) => {
                        action.policy.excluded = value
                      }}
                    />
                    <label>
                      {t('subscriptionSource')}
                      <select
                        value={action.policy.source ?? ''}
                        onChange={($event) => {
                          action.policy.source = fieldValue($event.currentTarget, 'text')
                        }}
                      >
                        {['search', 'rss', 'both'].map((source) => (
                          <option key={source} {...optionValue(source)}>
                            {t(`source_${source}`)}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label>
                      {t('workflowTvSeason')}
                      <input
                        value={action.policy.season ?? ''}
                        onInput={($event) => {
                          action.policy.season = number(($event.target as HTMLInputElement).value)
                          if (action.policy.season === null) {
                            action.policy.episode_policy = 'manual'
                            action.policy.quality.full_season_upgrades = false
                          }
                        }}
                        type={'number'}
                        min={'0'}
                        max={'99'}
                      />
                    </label>
                    <label>
                      {t('startEpisode')}
                      <input
                        type={'number'}
                        min={'1'}
                        max={'999'}
                        required={true}
                        value={action.policy.start_episode ?? ''}
                        onChange={($event) => {
                          action.policy.start_episode = fieldValue($event.currentTarget, 'number')
                        }}
                      />
                    </label>
                    {action.policy.season !== null ? (
                      <label>
                        {t('episodePolicy')}
                        <select
                          aria-label={t('episodePolicy')}
                          value={action.policy.episode_policy ?? ''}
                          onChange={($event) => {
                            action.policy.episode_policy = fieldValue($event.currentTarget, 'text')
                            ;((_event) => {
                              if (action.policy.episode_policy === 'metadata') action.policy.end_episode = null
                            })($event)
                          }}
                        >
                          <option value={'manual'}>{t('episodePolicy_manual')}</option>
                          <option value={'metadata'}>{t('episodePolicy_metadata')}</option>
                        </select>
                        <small>{t('episodePolicyHint')}</small>
                      </label>
                    ) : null}
                    <label>
                      {t('endEpisode')}
                      <input
                        disabled={action.policy.episode_policy === 'metadata'}
                        value={action.policy.end_episode ?? ''}
                        onInput={($event) => {
                          action.policy.end_episode = number(($event.target as HTMLInputElement).value)
                        }}
                        type={'number'}
                        min={action.policy.start_episode}
                        max={'999'}
                      />
                    </label>
                    <label>
                      {t('minResolution')}
                      <select
                        value={action.policy.quality.min_resolution ?? ''}
                        onChange={($event) => {
                          action.policy.quality.min_resolution = fieldValue($event.currentTarget, 'text')
                        }}
                      >
                        {resolutions.map((value) => (
                          <option key={value} {...optionValue(value)}>
                            {value ? `${value}p` : t('any')}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label>
                      {t('maxResolution')}
                      <select
                        value={action.policy.quality.max_resolution ?? ''}
                        onChange={($event) => {
                          action.policy.quality.max_resolution = fieldValue($event.currentTarget, 'text')
                        }}
                      >
                        {resolutions.map((value) => (
                          <option key={value} {...optionValue(value)}>
                            {value ? `${value}p` : t('any')}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label>
                      {t('upgradeCutoff')}
                      <select
                        value={action.policy.quality.upgrade_until ?? ''}
                        onChange={($event) => {
                          action.policy.quality.upgrade_until = fieldValue($event.currentTarget, 'text')
                        }}
                      >
                        {resolutions.map((value) => (
                          <option key={value} {...optionValue(value)}>
                            {value ? `${value}p` : t('noCutoff')}
                          </option>
                        ))}
                      </select>
                    </label>
                  </div>
                  {action.policy.source !== 'rss' ? (
                    <ImdbPreference
                      modelValue={action.policy.search_imdb}
                      onModelValueChange={(value) => {
                        action.policy.search_imdb = value
                      }}
                    />
                  ) : null}
                  <SubscriptionSources
                    source={action.policy.source}
                    modelValue={action.policy.source_policy}
                    onModelValueChange={(value) => {
                      if (value) action.policy.source_policy = value
                    }}
                  />
                  <RuleGroupSelector
                    modelValue={action.policy.quality.rule_groups}
                    onModelValueChange={(value) => {
                      action.policy.quality.rule_groups = value
                    }}
                  />
                  <label className={'checkbox-label'}>
                    <input
                      type={'checkbox'}
                      checked={!!action.policy.enabled}
                      onChange={($event) => {
                        action.policy.enabled = $event.currentTarget.checked
                      }}
                    />
                    {t('workflowNewSubscriptionsEnabled')}
                  </label>
                  <label className={'checkbox-label'}>
                    <input
                      type={'checkbox'}
                      checked={!!action.policy.quality.allow_upgrades}
                      onChange={($event) => {
                        action.policy.quality.allow_upgrades = $event.currentTarget.checked
                        ;((_event) => {
                          if (!action.policy.quality.allow_upgrades) action.policy.quality.full_season_upgrades = false
                        })($event)
                      }}
                    />
                    {t('allowUpgrades')}
                  </label>
                  {action.policy.quality.allow_upgrades ? (
                    <>
                      <label className={'checkbox-label'}>
                        <input
                          type={'checkbox'}
                          checked={!!action.policy.quality.full_season_upgrades}
                          onChange={($event) => {
                            action.policy.quality.full_season_upgrades = $event.currentTarget.checked
                          }}
                        />{' '}
                        {t('fullSeasonUpgrades')}
                      </label>
                      <p className={'helper'}>
                        {t('fullSeasonUpgradesHint')} {t('fullSeasonUpgradesWorkflowHint')}
                      </p>
                    </>
                  ) : null}
                  <fieldset className={'workflow-source-options'}>
                    <legend>{t('releaseSources')}</legend>
                    {releaseSources.map((source) => (
                      <label key={source} className={'checkbox-label'}>
                        <input
                          value={source}
                          type={'checkbox'}
                          checked={checkboxSelection(action.policy.quality.sources, source)}
                          onChange={($event) => {
                            action.policy.quality.sources = checkboxSelection(
                              action.policy.quality.sources,
                              source,
                              $event.currentTarget.checked,
                            )
                          }}
                        />{' '}
                        {t(`releaseSource_${source}`)}
                      </label>
                    ))}
                  </fieldset>
                </fieldset>
              </>
            ) : null}
          </>
        ) : null}
      </>
    )
  }
})
export default WorkflowMediaActionEditor
