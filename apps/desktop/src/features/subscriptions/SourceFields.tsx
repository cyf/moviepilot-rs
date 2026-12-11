import { Button, Checkbox, MessageBar, MessageBarActions, MessageBarBody, Spinner } from '@fluentui/react-components'
import { useEffect, useId, useState } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { RssFeed, Site, SubscriptionSource, SubscriptionSourcePolicy } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './editor-fields.css'

type Translate = (key: TranslationKey, named?: Record<string, string>) => string
type SourceOption = { id: string; name: string; enabled: boolean }

const defaultPolicy: SubscriptionSourcePolicy = {
  site_ids: null,
  include_prowlarr: true,
  allow_partial: true,
  rss_feed_ids: null,
}

function SourceGroup({
  title,
  all,
  options,
  selected,
  change,
  loading,
  failed,
  invalid,
  errorId,
  empty,
  t,
  children,
}: {
  title: TranslationKey
  all: TranslationKey
  options: SourceOption[]
  selected: string[] | null
  change: (ids: string[] | null) => void
  loading: boolean
  failed: boolean
  invalid: boolean
  errorId: string
  empty: TranslationKey
  t: Translate
  children?: React.ReactNode
}) {
  const available = new Set(options.map(({ id }) => id))
  const unavailable = (selected ?? []).filter((id) => !available.has(id))
  return (
    <fieldset className="source-group" aria-describedby={invalid ? errorId : undefined}>
      <legend>{t(title)}</legend>
      <Checkbox label={t(all)} checked={selected === null} onChange={(_, { checked }) => change(checked ? null : [])} />
      {selected !== null && (
        <div className="source-options">
          {[
            ...options,
            ...unavailable.map((id) => ({ id, name: t('subscriptionSourceUnavailable', { id }), enabled: false })),
          ].map(({ id, name, enabled }) => (
            <Checkbox
              key={id}
              label={
                enabled ? (
                  name
                ) : (
                  <>
                    {name} <small>({t('disabled')})</small>
                  </>
                )
              }
              checked={selected.includes(id)}
              onChange={(_, { checked }) =>
                change(checked ? [...selected, id] : selected.filter((value) => value !== id))
              }
            />
          ))}
          {!options.length && !unavailable.length && !loading && !failed && <small>{t(empty)}</small>}
        </div>
      )}
      {children}
    </fieldset>
  )
}

export function SourceFields({
  source,
  value,
  change,
  t,
}: {
  source: SubscriptionSource
  value?: SubscriptionSourcePolicy
  change: (value: SubscriptionSourcePolicy) => void
  t: Translate
}) {
  const policy = value ?? defaultPolicy
  const [sites, setSites] = useState<Site[]>([])
  const [feeds, setFeeds] = useState<RssFeed[]>([])
  const [errors, setErrors] = useState<{ sites?: string; feeds?: string }>({})
  const [loading, setLoading] = useState(true)
  const [revision, reload] = useState(0)
  const errorId = useId()
  useEffect(() => {
    let current = true
    void Promise.allSettled([api({ type: 'sites' }), api({ type: 'rss_feeds' })]).then(([sites, feeds]) => {
      if (!current) return
      if (sites.status === 'fulfilled') setSites(sites.value ?? [])
      if (feeds.status === 'fulfilled') setFeeds(feeds.value ?? [])
      setErrors({
        sites: sites.status === 'rejected' ? errorMessage(sites.reason) : undefined,
        feeds: feeds.status === 'rejected' ? errorMessage(feeds.reason) : undefined,
      })
      setLoading(false)
    })
    return () => {
      current = false
    }
  }, [revision])

  const showSites = source !== 'rss'
  const showFeeds = source !== 'search'
  const invalidSites = showSites && !policy.include_prowlarr && policy.site_ids?.length === 0
  const invalidFeeds = showFeeds && policy.rss_feed_ids?.length === 0
  const shownErrors = [...new Set([showSites ? errors.sites : undefined, showFeeds ? errors.feeds : undefined])].filter(
    Boolean,
  )
  return (
    <fieldset className="subscription-sources">
      <legend>{t('subscriptionSources')}</legend>
      {loading && (
        <div role="status">
          <Spinner size="tiny" label={t('subscriptionSourcesLoading')} labelPosition="after" />
        </div>
      )}
      {shownErrors.length > 0 && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>
            {shownErrors.map((message) => (
              <p key={message}>{message}</p>
            ))}
          </MessageBarBody>
          <MessageBarActions>
            <Button
              type="button"
              size="small"
              disabled={loading}
              onClick={() => {
                setLoading(true)
                reload((current) => current + 1)
              }}
            >
              {t('browseRetry')}
            </Button>
          </MessageBarActions>
        </MessageBar>
      )}
      {showSites && (
        <SourceGroup
          title="subscriptionSites"
          all="subscriptionAllSites"
          options={sites.map(({ config }) => config)}
          selected={policy.site_ids}
          change={(site_ids) => change({ ...policy, site_ids })}
          loading={loading}
          failed={!!errors.sites}
          invalid={invalidSites}
          errorId={errorId}
          empty="subscriptionSitesEmpty"
          t={t}
        >
          <Checkbox
            label={t('subscriptionProwlarr')}
            checked={policy.include_prowlarr}
            onChange={(_, { checked }) => change({ ...policy, include_prowlarr: checked === true })}
          />
          <Checkbox
            label={t('subscriptionPartial')}
            checked={policy.allow_partial}
            onChange={(_, { checked }) => change({ ...policy, allow_partial: checked === true })}
          />
        </SourceGroup>
      )}
      {showFeeds && (
        <SourceGroup
          title="subscriptionFeeds"
          all="subscriptionAllFeeds"
          options={feeds}
          selected={policy.rss_feed_ids}
          change={(rss_feed_ids) => change({ ...policy, rss_feed_ids })}
          loading={loading}
          failed={!!errors.feeds}
          invalid={invalidFeeds}
          errorId={errorId}
          empty="subscriptionFeedsEmpty"
          t={t}
        />
      )}
      {(invalidSites || invalidFeeds) && (
        <MessageBar id={errorId} intent="error" role="alert">
          <MessageBarBody>{t('errorSubscriptionSources')}</MessageBarBody>
        </MessageBar>
      )}
    </fieldset>
  )
}
