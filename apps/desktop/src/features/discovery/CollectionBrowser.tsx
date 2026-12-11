import { Film, LoaderCircle, Search } from 'lucide-react'
import { api, errorMessage } from '@/shared/api/client'
import type { CollectionPage, Media } from '@/shared/api/generated'
import { component, desktopStrings, state as observableState } from '@/shared/controller'
import CollectionPanel from './CollectionPanel'

const CollectionBrowser = component<
  { active: boolean; configured: boolean; revision: number } & { onSelect?: (...args: [media: Media]) => unknown } & {
    onSettings?: (...args: []) => unknown
  }
>((scope, props) => {
  const { t } = desktopStrings()
  const query = observableState(''),
    applied = observableState(''),
    pending = observableState({ query: '', page: 1 })
  const result = observableState<CollectionPage | null>(null),
    selected = observableState<number | null>(null)
  const busy = observableState(false),
    failure = observableState<unknown>(null)
  let version = 0

  async function load(name = query.value.trim(), page = 1) {
    if (!props.active || !props.configured || !name.trim()) return
    const current = ++version
    pending.value = { query: name, page }
    busy.value = true
    failure.value = null
    try {
      const response = await api({ type: 'search_collections', args: { query: name, page } })
      if (current === version) {
        result.value = response
        applied.value = name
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
      if (active && !result.value && applied.value) void load(applied.value)
    },
  )
  scope.dispose(() => {
    version++
  })
  return () => {
    const renderedSelected = selected.value
    const renderedRevision = props.revision
    const renderedQuery = query.value
    const renderedConfigured = props.configured
    const renderedFailure = failure.value
    const renderedPending = pending.value
    const renderedBusy = busy.value
    const renderedResult = result.value
    const renderedApplied = applied.value
    return (
      <>
        {renderedSelected !== null ? (
          <CollectionPanel
            id={renderedSelected}
            revision={renderedRevision}
            backLabel={t('backToCollections')}
            onBack={() => {
              selected.value = null
            }}
            onSelect={($event) => {
              props.onSelect?.($event)
            }}
          />
        ) : (
          <section aria-label={t('collectionSearch')}>
            <form
              onSubmit={($event) => {
                $event.preventDefault()
                load()
              }}
              className={'resource-search'}
            >
              <div className={'search-field'}>
                <Search size={18} />
                <input
                  aria-label={t('collectionQuery')}
                  placeholder={t('collectionQuery')}
                  maxLength={200}
                  required={true}
                  value={renderedQuery ?? ''}
                  onChange={($event) => {
                    query.value = $event.currentTarget.value
                  }}
                />
                <button
                  type={'submit'}
                  disabled={!renderedConfigured || !renderedQuery.trim()}
                  className={'button secondary'}
                >
                  {t('searchCollections')}
                </button>
              </div>
            </form>
            <p className={'helper'}>{t('collectionSearchHint')}</p>
            {renderedFailure ? (
              <div role={'alert'} className={'modal-error'}>
                {errorMessage(renderedFailure)}{' '}
                <button
                  type={'button'}
                  onClick={() => {
                    load(renderedPending.query, renderedPending.page)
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
            {renderedResult ? (
              <>
                <div className={'section-heading'}>
                  <h2>{t('collectionSearchResults', { query: renderedApplied })}</h2>
                  <span className={'muted-label'}>{t('browseTotal', { count: renderedResult.total_results })}</span>
                </div>
                <div className={'media-grid'}>
                  {renderedResult.items.map((item) => (
                    <button
                      type={'button'}
                      key={item.id}
                      onClick={() => {
                        selected.value = item.id
                      }}
                      className={'media-card'}
                    >
                      <div className={'poster'}>
                        {item.poster ? <img src={item.poster} alt={item.name} loading={'lazy'} /> : <Film size={42} />}
                      </div>
                      <h3>{item.name}</h3>
                      <p>{t('collections')}</p>
                    </button>
                  ))}
                </div>
                {!renderedResult.items.length && !renderedBusy ? <p className={'helper'}>{t('noResults')}</p> : null}
                {renderedResult.total_pages > 1 ? (
                  <div className={'library-pagination'}>
                    <button
                      type={'button'}
                      disabled={renderedBusy || renderedResult.page <= 1}
                      onClick={() => {
                        load(renderedApplied, renderedResult.page - 1)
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
                        load(renderedApplied, renderedResult.page + 1)
                      }}
                      className={'button secondary'}
                    >
                      {t('nextPage')}
                    </button>
                  </div>
                ) : null}
                {renderedResult.total_pages === 500 ? <p className={'helper'}>{t('browseLimit')}</p> : null}
              </>
            ) : null}
            {!renderedConfigured ? (
              <button
                type={'button'}
                onClick={() => {
                  props.onSettings?.()
                }}
                className={'button primary'}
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
export default CollectionBrowser
