import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  ClassificationEvaluation,
  ClassificationField,
  ClassificationLibrary,
  ClassificationPolicy,
  Media,
  MusicClassificationSubject,
} from '@/shared/api/generated'
import { checkboxSelection, fieldValue, forwardEvent, optionValue } from '@/shared/form-controls'
import ClassificationImpactPanel from './ClassificationImpactPanel'
import ClassificationSummary from './ClassificationSummary'
import ConditionEditor from './ConditionEditor'
import { emptyFacts, fieldKey, splitValues } from './facts'
import './ClassificationPanel.css'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'

const ClassificationPanel = component((scope) => {
  const { t } = desktopStrings()
  const copy = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  const library = observableState<ClassificationLibrary | null>(null),
    draft = observableState<ClassificationPolicy | null>(null)
  const error = observableState<unknown>(null),
    saved = observableState(false),
    saving = observableState(false),
    loadingDefaults = observableState(false),
    previewing = observableState(false),
    result = observableState<ClassificationEvaluation | null>(null)
  const aliases = observableState<{ field: ClassificationField; from: string; to: string }[]>([])
  const history = observableState(''),
    sample = observableState<Media>({
      id: 42,
      kind: 'movie',
      title: 'Example',
      original_title: 'Example',
      aliases: [],
      original_language: null,
      imdb_id: null,
      year: '2026',
      overview: '',
      poster: null,
      backdrop: null,
      rating: 0,
      facts: emptyFacts(),
    })
  const music = observableState<MusicClassificationSubject>({
    source: 'musicbrainz',
    id: '22222222-2222-4222-8222-222222222222',
    title: 'Example album',
    entity_type: 'album',
    album_type: 'Album',
    secondary_types: [],
    genres: ['rock'],
    tags: [],
    artists: ['Example artist'],
    artist_country: 'GB',
    release_status: 'Official',
  })
  const genres = observableState('animation'),
    countries = observableState(''),
    fetchMetadata = observableState(false),
    manual = observableState<string | null>(null)
  let generation = 0
  function invalidate() {
    generation++
    result.value = null
    saved.value = false
    previewing.value = false
  }
  scope.watch(
    [draft, aliases, sample, music, genres, countries, fetchMetadata, manual],
    () => {
      generation++
      result.value = null
      previewing.value = false
      saved.value = false
    },
    { deep: true, flush: 'sync' },
  )
  const fields = derived(() => library.value?.fields ?? [])
  const impactDraft = derived(() => {
    try {
      return draft.value ? policy() : null
    } catch {
      return null
    }
  })
  const aliasFields = derived(() => fields.value.filter((f) => ['string', 'string_list'].includes(f.value_type)))
  function policyAliases(policy: ClassificationPolicy) {
    return Object.entries(policy.aliases).flatMap(([field, pairs]) =>
      Object.entries(pairs ?? {}).map(([from, to]) => ({ field: field as ClassificationField, from, to: to ?? '' })),
    )
  }
  function useDraft(policy: ClassificationPolicy) {
    draft.value = copy(policy)
    aliases.value = policyAliases(policy)
  }
  async function load() {
    error.value = null
    try {
      const response = await api({ type: 'classification_library' })
      if (response?.state?.policy) {
        library.value = response
        useDraft(response.state.policy)
        history.value = ''
      }
    } catch (failure) {
      error.value = failure
    }
  }
  async function restoreDefaults() {
    const published = library.value?.state.policy
    if (!published || saving.value || loadingDefaults.value) return
    const hasEdits =
      JSON.stringify(draft.value) !== JSON.stringify(published) ||
      JSON.stringify(aliases.value) !== JSON.stringify(policyAliases(published))
    if (hasEdits && !window.confirm(t('classificationRestoreDefaultsConfirm'))) return
    loadingDefaults.value = true
    error.value = null
    const draftGeneration = generation
    try {
      const defaults = await api({ type: 'default_classification_policy' })
      if (generation === draftGeneration && library.value?.state.policy === published) {
        useDraft({ ...defaults, revision: published.revision })
        history.value = ''
      }
    } catch (failure) {
      error.value = failure
    } finally {
      loadingDefaults.value = false
    }
  }
  function policy(): ClassificationPolicy {
    if (!draft.value) throw { code: 'classification_policy', message: '' }
    const value = copy(draft.value)
    value.aliases = {}
    for (const alias of aliases.value) {
      const pairs = value.aliases[alias.field] ?? {}
      value.aliases[alias.field] = pairs
      if (Object.hasOwn(pairs, alias.from)) throw { code: 'classification_policy' }
      Object.defineProperty(pairs, alias.from, {
        value: alias.to,
        enumerable: true,
        configurable: true,
        writable: true,
      })
    }
    return value
  }
  async function publish() {
    if (!draft.value || saving.value) return
    error.value = null
    saving.value = true
    try {
      const state = await api({ type: 'save_classification_policy', args: { policy: policy() } })
      if (library.value) library.value.state = state
      useDraft(state.policy)
      saved.value = true
      history.value = ''
      window.dispatchEvent(new Event('classification-published'))
    } catch (failure) {
      error.value = failure
    } finally {
      saving.value = false
    }
  }
  function restore() {
    const old = library.value?.state.history.find((p) => p.revision === history.value)
    if (old && library.value) useDraft({ ...copy(old), revision: library.value.state.policy.revision })
  }
  function addCategory() {
    const id = `category-${crypto.randomUUID().slice(0, 8)}`
    draft.value?.categories.push({
      id,
      name: t('classificationCategoryRule'),
      media_kind: 'movie',
      path: [id],
      enabled: true,
      labels: [],
    })
  }
  function addRule() {
    const category = draft.value?.categories.find((c) => c.enabled)
    const kind = category?.media_kind ?? 'movie'
    draft.value?.rules.push({
      id: `rule-${crypto.randomUUID().slice(0, 8)}`,
      name: t('classificationCategoryRule'),
      kind: category ? 'category' : 'label',
      enabled: true,
      media_kinds: category ? [category.media_kind] : ['movie', 'tv', 'music'],
      sources: [kind === 'music' ? 'musicbrainz' : 'tmdb'],
      category_id: category?.id ?? null,
      labels: category ? [] : ['favorite'],
      when: { kind: 'compare', field: 'media.genre_keys', operator: 'contains_any', value: ['animation'] },
    })
  }
  function move(index: number, offset: number) {
    if (draft.value) {
      const [rule] = draft.value.rules.splice(index, 1)
      if (rule) draft.value.rules.splice(index + offset, 0, rule)
    }
  }
  function setFallback(kind: string, id: string) {
    if (!draft.value) return
    if (id) draft.value.fallbacks[kind] = id
    else delete draft.value.fallbacks[kind]
  }
  async function preview() {
    if (!draft.value) return
    const ticket = ++generation
    previewing.value = true
    error.value = null
    result.value = null
    try {
      const isMusic = sample.value.kind === 'music'
      const media = copy(sample.value)
      media.original_title = media.title
      media.facts.genre_keys = genres.value.trim() ? splitValues(genres.value) : null
      media.facts.countries = countries.value.trim() ? splitValues(countries.value) : null
      const response = await api({
        type: 'preview_classification',
        args: {
          request: {
            policy: policy(),
            media: isMusic ? null : media,
            music: isMusic ? copy(music.value) : null,
            category_id: manual.value,
            fetch_metadata: fetchMetadata.value && !isMusic,
          },
        },
      })
      if (generation === ticket) result.value = response
    } catch (failure) {
      if (generation === ticket) error.value = failure
    } finally {
      if (generation === ticket) previewing.value = false
    }
  }
  scope.mount(() => {
    if (desktop) void load()
  })
  return () => {
    const renderedSaving = saving.value
    const renderedError = error.value
    const renderedSaved = saved.value
    const renderedDraft = draft.value
    const renderedFields = fields.value
    const renderedAliases = aliases.value
    const renderedAliasFields = aliasFields.value
    const renderedLibrary = library.value
    const renderedHistory = history.value
    const renderedLoadingDefaults = loadingDefaults.value
    const renderedImpactDraft = impactDraft.value
    const renderedSample = sample.value
    const renderedGenres = genres.value
    const renderedCountries = countries.value
    const renderedMusic = music.value
    const renderedManual = manual.value
    const renderedFetchMetadata = fetchMetadata.value
    const renderedPreviewing = previewing.value
    const renderedResult = result.value
    return (
      <section
        aria-label={t('classification')}
        className={'panel settings-section classification-panel'}
        data-screen-classification-panel={''}
      >
        <div className={'section-heading'} data-screen-classification-panel={''}>
          <div data-screen-classification-panel={''}>
            <h2 data-screen-classification-panel={''}>{t('classification')}</h2>
            <p className={'helper'} data-screen-classification-panel={''}>
              {t('classificationHint')}
            </p>
          </div>
          <button
            type={'button'}
            disabled={renderedSaving || !desktop}
            onClick={($event) => {
              forwardEvent(load, $event)
            }}
            className={'text-button'}
            data-screen-classification-panel={''}
          >
            {t('classificationReload')}
          </button>
        </div>
        {renderedError ? (
          <p role={'alert'} className={'feed-error'} data-screen-classification-panel={''}>
            {errorMessage(renderedError)}
          </p>
        ) : null}
        {renderedSaved ? (
          <p role={'status'} className={'info-note'} data-screen-classification-panel={''}>
            {t('classificationSaved')}
          </p>
        ) : null}
        {renderedDraft ? (
          <fieldset disabled={renderedSaving} className={'classification-draft'} data-screen-classification-panel={''}>
            <label className={'checkbox-label'} data-screen-classification-panel={''}>
              <input
                type={'checkbox'}
                data-screen-classification-panel={''}
                checked={!!renderedDraft.enabled}
                onChange={($event) => {
                  renderedDraft.enabled = $event.currentTarget.checked
                }}
              />
              {t('classificationEnabled')}
            </label>
            <label className={'checkbox-label'} data-screen-classification-panel={''}>
              <input
                type={'checkbox'}
                data-screen-classification-panel={''}
                checked={!!renderedDraft.category_folders}
                onChange={($event) => {
                  renderedDraft.category_folders = $event.currentTarget.checked
                }}
              />
              {t('classificationFolders')}
            </label>
            <p className={'helper'} data-screen-classification-panel={''}>
              {t('classificationFolderHint')}
            </p>
            <label className={'checkbox-label'} data-screen-classification-panel={''}>
              <input
                type={'checkbox'}
                data-screen-classification-panel={''}
                checked={!!renderedDraft.fetch_missing_metadata}
                onChange={($event) => {
                  renderedDraft.fetch_missing_metadata = $event.currentTarget.checked
                }}
              />
              {t('classificationFetch')}
            </label>
            {renderedDraft.fetch_missing_metadata ? (
              <label className={'checkbox-label'} data-screen-classification-panel={''}>
                <input
                  type={'checkbox'}
                  data-screen-classification-panel={''}
                  checked={!!renderedDraft.enrich_missing}
                  onChange={($event) => {
                    renderedDraft.enrich_missing = $event.currentTarget.checked
                  }}
                />
                {t('classificationFetchOtherSources')}
              </label>
            ) : null}
            <h3 data-screen-classification-panel={''}>{t('classificationCategories')}</h3>
            {renderedDraft.categories.map((category, index) => (
              <fieldset key={index} className={'classification-card'} data-screen-classification-panel={''}>
                <legend data-screen-classification-panel={''}>{category.name}</legend>
                <div className={'form-grid'} data-screen-classification-panel={''}>
                  <label data-screen-classification-panel={''}>
                    {t('classificationId')}
                    <input
                      maxLength={64}
                      data-screen-classification-panel={''}
                      value={category.id ?? ''}
                      onChange={($event) => {
                        category.id = $event.currentTarget.value
                      }}
                    />
                  </label>
                  <label data-screen-classification-panel={''}>
                    {t('classificationName')}
                    <input
                      maxLength={200}
                      data-screen-classification-panel={''}
                      value={category.name ?? ''}
                      onChange={($event) => {
                        category.name = $event.currentTarget.value
                      }}
                    />
                  </label>
                  <label data-screen-classification-panel={''}>
                    {t('classificationType')}
                    <select
                      data-screen-classification-panel={''}
                      value={category.media_kind ?? ''}
                      onChange={($event) => {
                        category.media_kind = fieldValue($event.currentTarget, 'text')
                      }}
                    >
                      <option value={'movie'} data-screen-classification-panel={''}>
                        {t('movies')}
                      </option>
                      <option value={'tv'} data-screen-classification-panel={''}>
                        {t('tv')}
                      </option>
                      <option value={'music'} data-screen-classification-panel={''}>
                        {t('sourceMusic')}
                      </option>
                    </select>
                  </label>
                  <label data-screen-classification-panel={''}>
                    {t('classificationPath')}
                    <input
                      value={category.path.join('/')}
                      onInput={($event) => {
                        category.path = ($event.target as HTMLInputElement).value.split('/')
                      }}
                      placeholder={'Animation/Family'}
                      data-screen-classification-panel={''}
                    />
                  </label>
                  <label data-screen-classification-panel={''}>
                    {t('classificationLabels')}
                    <input
                      value={category.labels.join(', ')}
                      onInput={($event) => {
                        forwardEvent(invalidate, $event)
                      }}
                      onChange={($event) => {
                        category.labels = splitValues(($event.target as HTMLInputElement).value)
                      }}
                      data-screen-classification-panel={''}
                    />
                  </label>
                </div>
                <label className={'checkbox-label'} data-screen-classification-panel={''}>
                  <input
                    type={'checkbox'}
                    data-screen-classification-panel={''}
                    checked={!!category.enabled}
                    onChange={($event) => {
                      category.enabled = $event.currentTarget.checked
                    }}
                  />
                  {t('classificationActive')}
                </label>
                <button
                  type={'button'}
                  onClick={() => {
                    renderedDraft.categories.splice(index, 1)
                  }}
                  className={'text-button danger'}
                  data-screen-classification-panel={''}
                >
                  {t('remove')}
                </button>
              </fieldset>
            ))}
            <button
              type={'button'}
              disabled={renderedDraft.categories.length >= 64}
              onClick={($event) => {
                forwardEvent(addCategory, $event)
              }}
              className={'button secondary'}
              data-screen-classification-panel={''}
            >
              {t('classificationAddCategory')}
            </button>
            <div className={'form-grid'} data-screen-classification-panel={''}>
              {['movie', 'tv', 'music'].map((kind) => (
                <label key={kind} data-screen-classification-panel={''}>
                  {t('classificationFallback')}
                  {' · '}
                  {t(kind === 'tv' ? 'tv' : kind === 'music' ? 'sourceMusic' : 'movies')}
                  <select
                    value={renderedDraft.fallbacks[kind] ?? ''}
                    onChange={($event) => {
                      setFallback(kind, ($event.target as HTMLSelectElement).value)
                    }}
                    data-screen-classification-panel={''}
                  >
                    <option value={''} data-screen-classification-panel={''}>
                      {t('classificationNone')}
                    </option>
                    {renderedDraft.fallbacks[kind] &&
                    !renderedDraft.categories.some(
                      (c) => c.id === renderedDraft?.fallbacks[kind] && c.enabled && c.media_kind === kind,
                    ) ? (
                      <option
                        disabled={true}
                        data-screen-classification-panel={''}
                        {...optionValue(renderedDraft.fallbacks[kind])}
                      >
                        {t('classificationUnavailable')}
                      </option>
                    ) : null}
                    {renderedDraft.categories
                      .filter((c) => c.enabled && c.media_kind === kind)
                      .map((category) => (
                        <option key={category.id} data-screen-classification-panel={''} {...optionValue(category.id)}>
                          {category.name}
                        </option>
                      ))}
                  </select>
                </label>
              ))}
            </div>
            <h3 data-screen-classification-panel={''}>{t('classificationRules')}</h3>
            {renderedDraft.rules.map((rule, index) => (
              <fieldset key={index} className={'classification-card'} data-screen-classification-panel={''}>
                <legend data-screen-classification-panel={''}>
                  {index + 1}
                  {' · '}
                  {rule.name}
                </legend>
                <div className={'form-grid'} data-screen-classification-panel={''}>
                  <label data-screen-classification-panel={''}>
                    {t('classificationId')}
                    <input
                      maxLength={64}
                      data-screen-classification-panel={''}
                      value={rule.id ?? ''}
                      onChange={($event) => {
                        rule.id = $event.currentTarget.value
                      }}
                    />
                  </label>
                  <label data-screen-classification-panel={''}>
                    {t('classificationName')}
                    <input
                      maxLength={200}
                      data-screen-classification-panel={''}
                      value={rule.name ?? ''}
                      onChange={($event) => {
                        rule.name = $event.currentTarget.value
                      }}
                    />
                  </label>
                  <label data-screen-classification-panel={''}>
                    {t('classificationRuleKind')}
                    <select
                      data-screen-classification-panel={''}
                      value={rule.kind ?? ''}
                      onChange={($event) => {
                        rule.kind = fieldValue($event.currentTarget, 'text')
                        ;((_event) => {
                          if (rule.kind === 'label') rule.category_id = null
                        })($event)
                      }}
                    >
                      <option value={'category'} data-screen-classification-panel={''}>
                        {t('classificationCategoryRule')}
                      </option>
                      <option value={'label'} data-screen-classification-panel={''}>
                        {t('classificationLabelRule')}
                      </option>
                    </select>
                  </label>
                  {rule.kind === 'category' ? (
                    <label data-screen-classification-panel={''}>
                      {t('classificationCategoryRule')}
                      <select
                        data-screen-classification-panel={''}
                        value={rule.category_id ?? ''}
                        onChange={($event) => {
                          rule.category_id = fieldValue($event.currentTarget, 'text')
                        }}
                      >
                        <option disabled={true} data-screen-classification-panel={''} {...optionValue(null)}>
                          {t('classificationNone')}
                        </option>
                        {rule.category_id &&
                        !renderedDraft.categories.some((c) => c.id === rule.category_id && c.enabled) ? (
                          <option
                            disabled={true}
                            data-screen-classification-panel={''}
                            {...optionValue(rule.category_id)}
                          >
                            {t('classificationUnavailable')}
                            {' · '}
                            {rule.category_id}
                          </option>
                        ) : null}
                        {renderedDraft.categories
                          .filter((c) => c.enabled)
                          .map((category) => (
                            <option
                              key={category.id}
                              data-screen-classification-panel={''}
                              {...optionValue(category.id)}
                            >
                              {category.name}
                              {' · '}
                              {t(
                                category.media_kind === 'tv'
                                  ? 'tv'
                                  : category.media_kind === 'music'
                                    ? 'sourceMusic'
                                    : 'movies',
                              )}
                            </option>
                          ))}
                      </select>
                    </label>
                  ) : null}
                  <label data-screen-classification-panel={''}>
                    {t('classificationLabels')}
                    <input
                      value={rule.labels.join(', ')}
                      onInput={($event) => {
                        forwardEvent(invalidate, $event)
                      }}
                      onChange={($event) => {
                        rule.labels = splitValues(($event.target as HTMLInputElement).value)
                      }}
                      data-screen-classification-panel={''}
                    />
                  </label>
                </div>
                <div className={'classification-actions'} data-screen-classification-panel={''}>
                  <label className={'checkbox-label'} data-screen-classification-panel={''}>
                    <input
                      type={'checkbox'}
                      data-screen-classification-panel={''}
                      checked={!!rule.enabled}
                      onChange={($event) => {
                        rule.enabled = $event.currentTarget.checked
                      }}
                    />
                    {t('classificationActive')}
                  </label>
                  {['movie', 'tv', 'music'].map((kind) => (
                    <label key={kind} className={'checkbox-label'} data-screen-classification-panel={''}>
                      <input
                        type={'checkbox'}
                        value={kind}
                        data-screen-classification-panel={''}
                        checked={checkboxSelection(rule.media_kinds, kind)}
                        onChange={($event) => {
                          rule.media_kinds = checkboxSelection(rule.media_kinds, kind, $event.currentTarget.checked)
                        }}
                      />{' '}
                      {t(kind === 'tv' ? 'tv' : kind === 'music' ? 'sourceMusic' : 'movies')}
                    </label>
                  ))}
                </div>
                <ConditionEditor
                  fields={renderedFields}
                  modelValue={rule.when}
                  onModelValueChange={(value) => {
                    rule.when = value
                  }}
                />
                <div className={'classification-actions'} data-screen-classification-panel={''}>
                  <button
                    type={'button'}
                    disabled={index === 0}
                    onClick={() => {
                      move(index, -1)
                    }}
                    className={'text-button'}
                    data-screen-classification-panel={''}
                  >
                    {t('classificationUp')}
                  </button>
                  <button
                    type={'button'}
                    disabled={index === renderedDraft.rules.length - 1}
                    onClick={() => {
                      move(index, 1)
                    }}
                    className={'text-button'}
                    data-screen-classification-panel={''}
                  >
                    {t('classificationDown')}
                  </button>
                  <button
                    type={'button'}
                    onClick={() => {
                      renderedDraft.rules.splice(index, 1)
                    }}
                    className={'text-button danger'}
                    data-screen-classification-panel={''}
                  >
                    {t('remove')}
                  </button>
                </div>
              </fieldset>
            ))}
            <button
              type={'button'}
              disabled={renderedDraft.rules.length >= 128}
              onClick={($event) => {
                forwardEvent(addRule, $event)
              }}
              className={'button secondary'}
              data-screen-classification-panel={''}
            >
              {t('classificationAddRule')}
            </button>
            <details data-screen-classification-panel={''}>
              <summary data-screen-classification-panel={''}>{t('classificationAliases')}</summary>
              {renderedAliases.map((alias, index) => (
                <div key={index} className={'classification-card form-grid'} data-screen-classification-panel={''}>
                  <label data-screen-classification-panel={''}>
                    {t('classificationField')}
                    <select
                      data-screen-classification-panel={''}
                      value={alias.field ?? ''}
                      onChange={($event) => {
                        alias.field = fieldValue($event.currentTarget, 'text')
                      }}
                    >
                      {renderedAliasFields.map((field) => (
                        <option key={field.id} data-screen-classification-panel={''} {...optionValue(field.id)}>
                          {t(fieldKey(field.id))}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label data-screen-classification-panel={''}>
                    {t('classificationAliasFrom')}
                    <input
                      maxLength={200}
                      data-screen-classification-panel={''}
                      value={alias.from ?? ''}
                      onChange={($event) => {
                        alias.from = $event.currentTarget.value
                      }}
                    />
                  </label>
                  <label data-screen-classification-panel={''}>
                    {t('classificationAliasTo')}
                    <input
                      maxLength={200}
                      data-screen-classification-panel={''}
                      value={alias.to ?? ''}
                      onChange={($event) => {
                        alias.to = $event.currentTarget.value
                      }}
                    />
                  </label>
                  <button
                    type={'button'}
                    onClick={() => {
                      renderedAliases.splice(index, 1)
                    }}
                    className={'text-button danger'}
                    data-screen-classification-panel={''}
                  >
                    {t('remove')}
                  </button>
                </div>
              ))}
              <button
                type={'button'}
                disabled={renderedAliases.length >= 256}
                onClick={() => {
                  renderedAliases.push({ field: 'media.genre_keys', from: '', to: '' })
                }}
                className={'button secondary'}
                data-screen-classification-panel={''}
              >
                {t('classificationAddAlias')}
              </button>
            </details>
            {renderedLibrary?.state.history.length ? (
              <details data-screen-classification-panel={''}>
                <summary data-screen-classification-panel={''}>{t('classificationHistory')}</summary>
                <p className={'helper'} data-screen-classification-panel={''}>
                  {t('classificationHistoryHint')}
                </p>
                <select
                  aria-label={t('classificationHistory')}
                  data-screen-classification-panel={''}
                  value={renderedHistory ?? ''}
                  onChange={($event) => {
                    history.value = fieldValue($event.currentTarget, 'text')
                    ;(($event) => {
                      forwardEvent(restore, $event)
                    })($event)
                  }}
                >
                  <option value={''} disabled={true} data-screen-classification-panel={''}>
                    {'—'}
                  </option>
                  {renderedLibrary.state.history.map((previous) => (
                    <option
                      key={previous.revision}
                      data-screen-classification-panel={''}
                      {...optionValue(previous.revision)}
                    >
                      {previous.revision}
                    </option>
                  ))}
                </select>
              </details>
            ) : null}
            <div className={'classification-actions'} data-screen-classification-panel={''}>
              <button
                type={'button'}
                disabled={renderedLoadingDefaults || renderedSaving}
                onClick={($event) => {
                  forwardEvent(restoreDefaults, $event)
                }}
                className={'button'}
                data-screen-classification-panel={''}
              >
                {t('classificationRestoreDefaults')}
              </button>
              <button
                type={'button'}
                disabled={renderedLoadingDefaults || renderedSaving}
                onClick={($event) => {
                  forwardEvent(publish, $event)
                }}
                className={'button primary'}
                data-screen-classification-panel={''}
              >
                {t(renderedSaving ? 'saving' : 'classificationSave')}
              </button>
            </div>
            <ClassificationImpactPanel policy={renderedImpactDraft} />
            <details className={'classification-preview'} data-screen-classification-panel={''}>
              <summary data-screen-classification-panel={''}>{t('classificationPreview')}</summary>
              <p className={'helper'} data-screen-classification-panel={''}>
                {t('classificationPreviewHint')}
              </p>
              <div className={'form-grid'} data-screen-classification-panel={''}>
                <label data-screen-classification-panel={''}>
                  {t('classificationType')}
                  <select
                    data-screen-classification-panel={''}
                    value={renderedSample.kind ?? ''}
                    onChange={($event) => {
                      renderedSample.kind = fieldValue($event.currentTarget, 'text')
                      ;((_event) => {
                        manual.value = null
                      })($event)
                    }}
                  >
                    <option value={'movie'} data-screen-classification-panel={''}>
                      {t('movies')}
                    </option>
                    <option value={'tv'} data-screen-classification-panel={''}>
                      {t('tv')}
                    </option>
                    <option value={'music'} data-screen-classification-panel={''}>
                      {t('sourceMusic')}
                    </option>
                  </select>
                </label>
                {renderedSample.kind !== 'music' ? (
                  <>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMediaId')}
                      <input
                        type={'number'}
                        min={'1'}
                        data-screen-classification-panel={''}
                        value={renderedSample.id ?? ''}
                        onChange={($event) => {
                          renderedSample.id = fieldValue($event.currentTarget, 'number')
                        }}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationTitle')}
                      <input
                        maxLength={200}
                        data-screen-classification-panel={''}
                        value={renderedSample.title ?? ''}
                        onChange={($event) => {
                          renderedSample.title = $event.currentTarget.value
                        }}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationYear')}
                      <input
                        maxLength={4}
                        data-screen-classification-panel={''}
                        value={renderedSample.year ?? ''}
                        onChange={($event) => {
                          renderedSample.year = $event.currentTarget.value
                        }}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationLanguage')}
                      <input
                        value={renderedSample.original_language ?? ''}
                        onInput={($event) => {
                          renderedSample.original_language = ($event.target as HTMLInputElement).value || null
                        }}
                        maxLength={10}
                        data-screen-classification-panel={''}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationGenres')}
                      <input
                        data-screen-classification-panel={''}
                        value={renderedGenres ?? ''}
                        onChange={($event) => {
                          genres.value = $event.currentTarget.value
                        }}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationCountries')}
                      <input
                        data-screen-classification-panel={''}
                        value={renderedCountries ?? ''}
                        onChange={($event) => {
                          countries.value = $event.currentTarget.value
                        }}
                      />
                    </label>
                  </>
                ) : (
                  <>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicEntity')}
                      <select
                        data-screen-classification-panel={''}
                        value={renderedMusic.entity_type ?? ''}
                        onChange={($event) => {
                          renderedMusic.entity_type = fieldValue($event.currentTarget, 'text')
                        }}
                      >
                        <option value={'album'} data-screen-classification-panel={''}>
                          {t('classificationMusicAlbum')}
                        </option>
                        <option value={'recording'} data-screen-classification-panel={''}>
                          {t('classificationMusicRecording')}
                        </option>
                        <option value={'artist'} data-screen-classification-panel={''}>
                          {t('classificationMusicArtist')}
                        </option>
                      </select>
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicId')}
                      <input
                        maxLength={128}
                        data-screen-classification-panel={''}
                        value={renderedMusic.id ?? ''}
                        onChange={($event) => {
                          renderedMusic.id = $event.currentTarget.value
                        }}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationTitle')}
                      <input
                        maxLength={200}
                        data-screen-classification-panel={''}
                        value={renderedMusic.title ?? ''}
                        onChange={($event) => {
                          renderedMusic.title = $event.currentTarget.value
                        }}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicAlbumType')}
                      <input
                        maxLength={100}
                        data-screen-classification-panel={''}
                        value={renderedMusic.album_type ?? ''}
                        onChange={($event) => {
                          renderedMusic.album_type = $event.currentTarget.value
                        }}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicSecondary')}
                      <input
                        value={renderedMusic.secondary_types.join(', ')}
                        onInput={($event) => {
                          renderedMusic.secondary_types = splitValues(($event.target as HTMLInputElement).value)
                        }}
                        data-screen-classification-panel={''}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicGenres')}
                      <input
                        value={renderedMusic.genres.join(', ')}
                        onInput={($event) => {
                          renderedMusic.genres = splitValues(($event.target as HTMLInputElement).value)
                        }}
                        data-screen-classification-panel={''}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicTags')}
                      <input
                        value={renderedMusic.tags.join(', ')}
                        onInput={($event) => {
                          renderedMusic.tags = splitValues(($event.target as HTMLInputElement).value)
                        }}
                        data-screen-classification-panel={''}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicArtists')}
                      <input
                        value={renderedMusic.artists.join(', ')}
                        onInput={($event) => {
                          renderedMusic.artists = splitValues(($event.target as HTMLInputElement).value)
                        }}
                        data-screen-classification-panel={''}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicArtistCountry')}
                      <input
                        value={renderedMusic.artist_country ?? ''}
                        onInput={($event) => {
                          renderedMusic.artist_country = ($event.target as HTMLInputElement).value || null
                        }}
                        maxLength={2}
                        data-screen-classification-panel={''}
                      />
                    </label>
                    <label data-screen-classification-panel={''}>
                      {t('classificationMusicReleaseStatus')}
                      <input
                        value={renderedMusic.release_status ?? ''}
                        onInput={($event) => {
                          renderedMusic.release_status = ($event.target as HTMLInputElement).value || null
                        }}
                        maxLength={100}
                        data-screen-classification-panel={''}
                      />
                    </label>
                  </>
                )}
                <label data-screen-classification-panel={''}>
                  {t('classificationOverride')}
                  <select
                    data-screen-classification-panel={''}
                    value={renderedManual ?? ''}
                    onChange={($event) => {
                      manual.value = fieldValue($event.currentTarget, 'text')
                    }}
                  >
                    <option data-screen-classification-panel={''} {...optionValue(null)}>
                      {t('classificationAutomatic')}
                    </option>
                    {renderedDraft.categories
                      .filter((c) => c.enabled && c.media_kind === renderedSample.kind)
                      .map((category) => (
                        <option key={category.id} data-screen-classification-panel={''} {...optionValue(category.id)}>
                          {category.name}
                        </option>
                      ))}
                  </select>
                </label>
              </div>
              <label className={'checkbox-label'} data-screen-classification-panel={''}>
                <input
                  type={'checkbox'}
                  data-screen-classification-panel={''}
                  checked={!!renderedFetchMetadata}
                  onChange={($event) => {
                    fetchMetadata.value = $event.currentTarget.checked
                  }}
                />
                {t('classificationMetadata')}
              </label>
              <button
                type={'button'}
                disabled={renderedPreviewing}
                onClick={($event) => {
                  forwardEvent(preview, $event)
                }}
                className={'button secondary'}
                data-screen-classification-panel={''}
              >
                {t(renderedPreviewing ? 'working' : 'classificationPreview')}
              </button>
              {renderedResult ? (
                <output aria-live={'polite'} className={'classification-result'} data-screen-classification-panel={''}>
                  <ClassificationSummary snapshot={renderedResult.snapshot} />
                  <p data-screen-classification-panel={''}>
                    {t('classificationMissing')}
                    {': '}
                    {renderedResult.snapshot.missing_fields.map((field) => t(fieldKey(field))).join(', ') || '—'}
                  </p>
                  <details data-screen-classification-panel={''}>
                    <summary data-screen-classification-panel={''}>{t('classificationTrace')}</summary>
                    {renderedResult.trace.map((trace) => (
                      <div key={trace.rule_id} className={'classification-card'} data-screen-classification-panel={''}>
                        <strong data-screen-classification-panel={''}>
                          {renderedDraft.rules.find((r) => r.id === trace.rule_id)?.name ?? trace.rule_id}
                          {' · '}
                          {t(trace.matched ? 'classificationMatched' : 'classificationUnmatched')}
                        </strong>
                        {trace.conditions.map((condition, index) => (
                          <p key={index} data-screen-classification-panel={''}>
                            {t(fieldKey(condition.field))}
                            {' · '}
                            {t(`classificationOp_${condition.operator}`)}
                            {' · '}
                            {t(condition.matched ? 'classificationMatched' : 'classificationUnmatched')}
                            <code data-screen-classification-panel={''}>
                              {JSON.stringify(condition.actual)}
                              {' → '}
                              {JSON.stringify(condition.expected)}
                            </code>
                          </p>
                        ))}
                      </div>
                    ))}
                  </details>
                </output>
              ) : null}
            </details>
          </fieldset>
        ) : null}
      </section>
    )
  }
})
export default ClassificationPanel
