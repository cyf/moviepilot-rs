import { LoaderCircle, Search, UserRound } from 'lucide-react'
import { api, errorMessage } from '@/shared/api/client'
import type { Media, MetadataProviderKind, PersonPage, PersonSummary } from '@/shared/api/generated'
import PersonPanel from './PersonPanel'
import './PersonBrowser.css'
import { component, desktopStrings, state as observableState } from '@/shared/controller'

const PersonBrowser = component<
  { active: boolean; configured: boolean; revision: number; provider?: MetadataProviderKind } & {
    onSelect?: (...args: [media: Media]) => unknown
  } & { onSettings?: (...args: []) => unknown }
>((scope, props) => {
  const { t } = desktopStrings()
  const query = observableState(''),
    applied = observableState(''),
    pending = observableState({ query: '', page: 1, requested: false })
  const result = observableState<PersonPage | null>(null),
    selected = observableState<PersonSummary | null>(null)
  const busy = observableState(false),
    failure = observableState<unknown>(null)
  let version = 0

  async function load(name = query.value.trim(), page = 1) {
    if (!props.active || !props.configured) return
    const current = ++version
    pending.value = { query: name, page, requested: true }
    busy.value = true
    failure.value = null
    try {
      const response = await api({ type: 'search_people', args: { query: name, page } })
      if (current === version) {
        result.value = response
        applied.value = name.trim()
      }
    } catch (error) {
      if (current === version) failure.value = error
    } finally {
      if (current === version) busy.value = false
    }
  }
  scope.watch(
    () => [props.revision, props.configured],
    () => {
      version++
      busy.value = false
      failure.value = null
      result.value = null
      selected.value = null
      if (applied.value) void load(applied.value)
    },
  )
  scope.watch(
    () => props.active,
    (active) => {
      version++
      busy.value = false
      if (active && !result.value && pending.value.requested) void load(pending.value.query, pending.value.page)
    },
  )
  scope.dispose(() => {
    version++
  })
  return () => {
    const renderedSelected = selected.value
    const renderedRevision = props.revision
    const renderedActive = props.active
    const renderedConfigured = props.configured
    const renderedQuery = query.value
    const renderedFailure = failure.value
    const renderedPending = pending.value
    const renderedBusy = busy.value
    const renderedResult = result.value
    const renderedApplied = applied.value
    return (
      <>
        {renderedSelected !== null ? (
          <section aria-label={t('personDetails')} data-screen-person-browser={''}>
            <PersonPanel
              id={renderedSelected.id}
              provider={renderedSelected.provider}
              revision={renderedRevision}
              active={renderedActive}
              configured={renderedConfigured}
              backLabel={t('backToPeople')}
              onBack={() => {
                selected.value = null
              }}
              onSelect={($event) => {
                props.onSelect?.($event)
              }}
            />
          </section>
        ) : (
          <section aria-label={t('personSearch')} data-screen-person-browser={''}>
            <form
              onSubmit={($event) => {
                $event.preventDefault()
                load()
              }}
              className={'resource-search'}
              data-screen-person-browser={''}
            >
              <div className={'search-field'} data-screen-person-browser={''}>
                <Search size={18} />
                <input
                  aria-label={t('personQuery')}
                  placeholder={t('personQuery')}
                  maxLength={200}
                  required={true}
                  data-screen-person-browser={''}
                  value={renderedQuery ?? ''}
                  onChange={($event) => {
                    query.value = $event.currentTarget.value
                  }}
                />
                <button
                  type={'submit'}
                  disabled={!renderedConfigured || !renderedQuery.trim()}
                  className={'button secondary'}
                  data-screen-person-browser={''}
                >
                  {t('searchPeople')}
                </button>
                {props.provider === 'tmdb' ? (
                  <button
                    type={'button'}
                    disabled={!renderedConfigured}
                    onClick={() => {
                      load('', 1)
                    }}
                    className={'button secondary'}
                    data-screen-person-browser={''}
                  >
                    {t('browsePopularPeople')}
                  </button>
                ) : null}
              </div>
            </form>
            <p className={'helper'} data-screen-person-browser={''}>
              {t('personSearchHint')}
            </p>
            {renderedFailure ? (
              <div role={'alert'} className={'modal-error'} data-screen-person-browser={''}>
                {errorMessage(renderedFailure)}{' '}
                <button
                  type={'button'}
                  onClick={() => {
                    load(renderedPending.query, renderedPending.page)
                  }}
                  className={'text-button'}
                  data-screen-person-browser={''}
                >
                  {t('browseRetry')}
                </button>
              </div>
            ) : null}
            {renderedBusy ? (
              <p role={'status'} className={'loading-line'} data-screen-person-browser={''}>
                <LoaderCircle size={15} className={'spin'} />
                {t('loading')}
              </p>
            ) : null}
            {renderedResult ? (
              <>
                <div className={'section-heading'} data-screen-person-browser={''}>
                  <h2 data-screen-person-browser={''}>
                    {renderedApplied ? t('personSearchResults', { query: renderedApplied }) : t('popularPeople')}
                  </h2>
                  <span className={'muted-label'} data-screen-person-browser={''}>
                    {t('browseTotal', { count: renderedResult.total_results })}
                  </span>
                </div>
                <div className={'media-grid'} data-screen-person-browser={''}>
                  {renderedResult.items.map((item) => (
                    <button
                      type={'button'}
                      key={item.id}
                      onClick={() => {
                        selected.value = item
                      }}
                      className={'media-card'}
                      data-screen-person-browser={''}
                    >
                      <div className={'poster'} data-screen-person-browser={''}>
                        {item.profile ? (
                          <img src={item.profile} alt={item.name} loading={'lazy'} data-screen-person-browser={''} />
                        ) : (
                          <UserRound size={42} />
                        )}
                      </div>
                      <h3 data-screen-person-browser={''}>{item.name}</h3>
                      {item.original_name && item.original_name !== item.name ? (
                        <p data-screen-person-browser={''}>{item.original_name}</p>
                      ) : null}
                      {item.department ? <p data-screen-person-browser={''}>{item.department}</p> : null}
                      {item.known_for.length ? (
                        <p className={'person-known-for'} data-screen-person-browser={''}>
                          {t('personKnownFor', { titles: item.known_for.map((media) => media.title).join(' · ') })}
                        </p>
                      ) : null}
                    </button>
                  ))}
                </div>
                {!renderedResult.items.length && !renderedBusy ? (
                  <p className={'helper'} data-screen-person-browser={''}>
                    {t('noResults')}
                  </p>
                ) : null}
                {renderedResult.total_pages > 1 ? (
                  <div className={'library-pagination'} data-screen-person-browser={''}>
                    <button
                      type={'button'}
                      disabled={renderedBusy || renderedResult.page <= 1}
                      onClick={() => {
                        load(renderedApplied, renderedResult.page - 1)
                      }}
                      className={'button secondary'}
                      data-screen-person-browser={''}
                    >
                      {t('previousPage')}
                    </button>
                    <span data-screen-person-browser={''}>
                      {t('browsePage', { page: renderedResult.page, pages: renderedResult.total_pages })}
                    </span>
                    <button
                      type={'button'}
                      disabled={renderedBusy || renderedResult.page >= renderedResult.total_pages}
                      onClick={() => {
                        load(renderedApplied, renderedResult.page + 1)
                      }}
                      className={'button secondary'}
                      data-screen-person-browser={''}
                    >
                      {t('nextPage')}
                    </button>
                  </div>
                ) : null}
                {renderedResult.total_pages === 500 ? (
                  <p className={'helper'} data-screen-person-browser={''}>
                    {t('browseLimit')}
                  </p>
                ) : null}
              </>
            ) : null}
            {!renderedConfigured ? (
              <button
                type={'button'}
                onClick={() => {
                  props.onSettings?.()
                }}
                className={'button primary'}
                data-screen-person-browser={''}
              >
                {t('openSettings')}
              </button>
            ) : null}
          </section>
        )}
      </>
    )
  }
})
export default PersonBrowser
