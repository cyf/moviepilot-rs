import { createElement } from 'react'
import CategorySelector from '@/features/classification/CategorySelector'
import { connectionDirectory } from '@/features/downloads/connections'
import DownloadDirectory from '@/features/downloads/DownloadDirectory'
import DownloaderSelector from '@/features/downloads/DownloaderSelector'
import ReleaseTextFilter from '@/features/filters/ReleaseTextFilter'
import RuleGroupSelector from '@/features/filters/RuleGroupSelector'
import ImdbPreference from '@/features/search/ImdbPreference'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { Site, Workflow, WorkflowNode } from '@/shared/api/generated'
import { component, controlled, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { checkboxSelection, fieldValue, optionValue } from '@/shared/form-controls'
import { WorkflowResourceQuery } from './WorkflowResourceQuery'

const WorkflowResourceActionEditor = component<
  { workflow: Workflow; node: WorkflowNode } & { dataJson: string; onDataJsonChange?: (value: string) => void }
>((scope, props) => {
  const dataJson = controlled<string>(
    () => props.dataJson,
    (value) => props.onDataJsonChange?.(value),
    props.dataJson,
  )
  const { t, locale } = desktopStrings()
  const sites = observableState<Site[]>([]),
    siteError = observableState<unknown>(null)
  const request = derived(() => (props.node.action.kind === 'search_resources' ? props.node.action.request : null))
  const mediaMode = observableState(!!request.value?.medias.length || !!props.node.inputs.medias)
  function setMode(value: string) {
    mediaMode.value = value === 'media'
    if (request.value) {
      request.value.query = ''
      request.value.medias = []
      if (mediaMode.value) {
        request.value.year = undefined
        request.value.kind = undefined
      } else {
        request.value.search_imdb = false
      }
    }
    delete props.node.inputs.medias
    dataJson.value = '[]'
  }
  function resetUpgrades() {
    if (props.node.action.kind === 'download_resources') {
      props.node.action.policy.allow_upgrades = false
      props.node.action.policy.upgrade_until = 0
    }
  }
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
  const field = derived(() => (request.value ? 'medias' : 'resources'))
  const producers = derived(() =>
    props.workflow.nodes.filter(
      (node) =>
        node.id !== props.node.id &&
        (request.value
          ? ['fetch_media', 'fetch_media_charts', 'filter_media']
          : ['search_resources', 'filter_resources']
        ).includes(node.action.kind) &&
        !reaches(props.node.id, node.id),
    ),
  )
  const binding = (id: string) => `outputs[${JSON.stringify(id)}].${field.value}`
  const source = derived(
    () => producers.value.find((node) => props.node.inputs[field.value] === binding(node.id))?.id ?? '',
  )
  function chooseSource(id: string) {
    if (!id) {
      delete props.node.inputs[field.value]
      return
    }
    props.node.inputs[field.value] = binding(id)
    if (!reaches(id, props.node.id))
      props.workflow.edges.push({ source: id, target: props.node.id, condition: 'success' })
  }
  async function loadSites() {
    try {
      sites.value = await api({ type: 'sites' })
      siteError.value = null
    } catch (error) {
      siteError.value = error
    }
  }
  scope.mount(() => {
    if (desktop && request.value) void loadSites()
  })
  const number = (value: string) => (value === '' ? null : Number(value))
  const resolutions = [0, 480, 576, 720, 1080, 2160, 4320]
  const releaseSources = ['unknown', 'cam', 'dvd', 'hdtv', 'webrip', 'webdl', 'bluray', 'remux'] as const
  const renderContent = () => {
    const current = request.value
    if (!current) return null
    const language = locale.value
    return createElement(WorkflowResourceQuery, {
      request: { ...current },
      mediaMode: mediaMode.value,
      mediaBound: !!props.node.inputs.medias,
      source: source.value,
      producers: producers.value.map(({ id, name }) => ({ id, name })),
      dataJson: dataJson.value,
      sites: sites.value,
      error: siteError.value ? errorMessage(siteError.value) : '',
      setMode,
      chooseSource,
      setData: (value) => {
        dataJson.value = value
      },
      change: (patch) => {
        Object.assign(current, patch)
      },
      retry: loadSites,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    const renderedNode = props.node
    const action = renderedNode.action
    const renderedMediaMode = mediaMode.value
    const renderedSource = source.value
    const renderedProducers = producers.value
    const renderedDataJson = dataJson.value
    return (
      <>
        {action.kind === 'search_resources' ? (
          <fieldset disabled={!!renderedNode.inputs.request} className={'workflow-resource-fields'}>
            <div>{renderContent()}</div>
            {renderedMediaMode ? (
              <ImdbPreference
                modelValue={action.request.search_imdb}
                onModelValueChange={(value) => {
                  action.request.search_imdb = value
                }}
              />
            ) : null}
          </fieldset>
        ) : action.kind === 'filter_resources' || action.kind === 'download_resources' ? (
          <>
            <label>
              {t('workflowResourceSource')}
              <select
                value={renderedSource}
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
            <p className={'helper'}>{t('workflowResourceSourceHint')}</p>
            {!renderedNode.inputs.resources ? (
              <label>
                {t('workflowResourceJson')}
                <textarea
                  rows={4}
                  spellCheck={'false'}
                  value={renderedDataJson ?? ''}
                  onChange={($event) => {
                    dataJson.value = $event.currentTarget.value
                  }}
                />
              </label>
            ) : null}
            {action.kind === 'filter_resources' ? (
              <fieldset disabled={!!renderedNode.inputs.filter} className={'workflow-resource-fields'}>
                <div className={'form-grid'}>
                  <label>
                    {t('minSeeders')}
                    <input
                      type={'number'}
                      min={'0'}
                      required={true}
                      value={action.filter.min_seeders ?? ''}
                      onChange={($event) => {
                        action.filter.min_seeders = fieldValue($event.currentTarget, 'number')
                      }}
                    />
                  </label>
                  <label>
                    {t('workflowResourceOrder')}
                    <select
                      value={action.filter.order ?? ''}
                      onChange={($event) => {
                        action.filter.order = fieldValue($event.currentTarget, 'text')
                      }}
                    >
                      {['quality', 'seeders', 'smallest', 'largest'].map((order) => (
                        <option key={order} {...optionValue(order)}>
                          {t(`workflowResourceOrder_${order}`)}
                        </option>
                      ))}
                    </select>
                  </label>
                  <ReleaseTextFilter
                    mode={action.filter.text_match_mode}
                    onModeChange={(value) => {
                      action.filter.text_match_mode = value
                    }}
                    required={action.filter.required}
                    onRequiredChange={(value) => {
                      action.filter.required = value
                    }}
                    excluded={action.filter.excluded}
                    onExcludedChange={(value) => {
                      action.filter.excluded = value
                    }}
                  />
                  {(['quality', 'resolution', 'effect'] as const).map((field) => (
                    <label key={field}>
                      {t(`workflowResourcePattern_${field}`)}{' '}
                      <input
                        value={action.filter[`${field}_pattern`] ?? ''}
                        onInput={($event) => {
                          action.filter[`${field}_pattern`] = ($event.target as HTMLInputElement).value || undefined
                        }}
                        maxLength={4000}
                      />
                    </label>
                  ))}
                  <label>
                    {t('workflowResourceMinSize')}
                    <input
                      value={action.filter.min_size_gib ?? ''}
                      onInput={($event) => {
                        action.filter.min_size_gib = number(($event.target as HTMLInputElement).value)
                      }}
                      type={'number'}
                      min={'0'}
                      max={'1000000'}
                      step={'any'}
                    />
                  </label>
                  <label>
                    {t('workflowResourceMaxSize')}
                    <input
                      value={action.filter.max_size_gib ?? ''}
                      onInput={($event) => {
                        action.filter.max_size_gib = number(($event.target as HTMLInputElement).value)
                      }}
                      type={'number'}
                      min={'0'}
                      max={'1000000'}
                      step={'any'}
                    />
                  </label>
                  <label>
                    {t('minResolution')}
                    <select
                      value={action.filter.min_resolution ?? ''}
                      onChange={($event) => {
                        action.filter.min_resolution = fieldValue($event.currentTarget, 'text')
                      }}
                    >
                      {resolutions.map((resolution) => (
                        <option key={resolution} {...optionValue(resolution)}>
                          {resolution ? `${resolution}p` : t('any')}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    {t('maxResolution')}
                    <select
                      value={action.filter.max_resolution ?? ''}
                      onChange={($event) => {
                        action.filter.max_resolution = fieldValue($event.currentTarget, 'text')
                      }}
                    >
                      {resolutions.map((resolution) => (
                        <option key={resolution} {...optionValue(resolution)}>
                          {resolution ? `${resolution}p` : t('any')}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    {t('workflowResourceLimit')}
                    <input
                      type={'number'}
                      min={'1'}
                      max={'100'}
                      required={true}
                      value={action.filter.limit ?? ''}
                      onChange={($event) => {
                        action.filter.limit = fieldValue($event.currentTarget, 'number')
                      }}
                    />
                  </label>
                </div>
                <label className={'checkbox-label'}>
                  <input
                    type={'checkbox'}
                    checked={!!action.filter.per_media}
                    onChange={($event) => {
                      action.filter.per_media = $event.currentTarget.checked
                    }}
                  />
                  {t('workflowResourcePerMedia')}
                </label>
                <RuleGroupSelector
                  modelValue={action.filter.rule_groups}
                  onModelValueChange={(value) => {
                    action.filter.rule_groups = value
                  }}
                />
                <fieldset className={'workflow-source-options'}>
                  <legend>{t('releaseSources')}</legend>
                  {releaseSources.map((releaseSource) => (
                    <label key={releaseSource} className={'checkbox-label'}>
                      <input
                        type={'checkbox'}
                        value={releaseSource}
                        checked={checkboxSelection(action.filter.sources, releaseSource)}
                        onChange={($event) => {
                          action.filter.sources = checkboxSelection(
                            action.filter.sources,
                            releaseSource,
                            $event.currentTarget.checked,
                          )
                        }}
                      />{' '}
                      {t(`releaseSource_${releaseSource}`)}
                    </label>
                  ))}
                </fieldset>
              </fieldset>
            ) : (
              <>
                <p className={'info-note'}>{t('workflowResourceDownloadHint')}</p>
                <fieldset disabled={!!renderedNode.inputs.policy} className={'workflow-resource-fields'}>
                  <RuleGroupSelector
                    modelValue={action.policy.rule_groups}
                    onModelValueChange={(value) => {
                      action.policy.rule_groups = value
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
                  <label className={'checkbox-label'}>
                    <input
                      type={'checkbox'}
                      checked={!!action.policy.only_missing}
                      onChange={($event) => {
                        action.policy.only_missing = $event.currentTarget.checked
                        ;((_event) => {
                          !action.policy.only_missing && resetUpgrades()
                        })($event)
                      }}
                    />
                    {t('workflowDownloadMissing')}
                  </label>
                  <p className={'helper'}>{t('workflowDownloadMissingHint')}</p>
                  {action.policy.only_missing ? (
                    <>
                      <label className={'checkbox-label'}>
                        <input
                          type={'checkbox'}
                          checked={!!action.policy.allow_upgrades}
                          onChange={($event) => {
                            action.policy.allow_upgrades = $event.currentTarget.checked
                            ;((_event) => {
                              if (!action.policy.allow_upgrades) action.policy.upgrade_until = 0
                            })($event)
                          }}
                        />
                        {t('allowUpgrades')}
                      </label>
                      {action.policy.allow_upgrades ? (
                        <label>
                          {t('upgradeCutoff')}
                          <select
                            value={action.policy.upgrade_until ?? ''}
                            onChange={($event) => {
                              action.policy.upgrade_until = fieldValue($event.currentTarget, 'text')
                            }}
                          >
                            {resolutions.map((resolution) => (
                              <option key={resolution} {...optionValue(resolution)}>
                                {resolution ? `${resolution}p` : t('noCutoff')}
                              </option>
                            ))}
                          </select>
                        </label>
                      ) : null}
                      <div className={'form-grid'}>
                        <label>
                          {t('workflowTvSeason')}
                          <input
                            value={action.policy.season ?? ''}
                            onInput={($event) => {
                              action.policy.season = number(($event.target as HTMLInputElement).value)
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
                        <label>
                          {t('endEpisode')}
                          <input
                            value={action.policy.end_episode ?? ''}
                            onInput={($event) => {
                              action.policy.end_episode = number(($event.target as HTMLInputElement).value)
                            }}
                            type={'number'}
                            min={action.policy.start_episode}
                            max={'999'}
                          />
                        </label>
                      </div>
                      <p className={'helper'}>{t('episodeRangeHint')}</p>
                    </>
                  ) : null}
                </fieldset>
              </>
            )}
          </>
        ) : null}
      </>
    )
  }
})
export default WorkflowResourceActionEditor
