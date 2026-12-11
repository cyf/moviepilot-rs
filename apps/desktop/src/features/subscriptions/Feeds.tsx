import { Badge, Button, Checkbox, Field, Input } from '@fluentui/react-components'
import { AddRegular, ArrowSyncRegular, DeleteRegular, SettingsRegular } from '@fluentui/react-icons'
import { useState } from 'react'
import type { TranslateEpisodes } from '@/features/discovery/EpisodeOrder'
import { api, errorMessage } from '@/shared/api/client'
import type { RssFeed } from '@/shared/api/generated'
import './subscription-records.css'

type Draft = { feed: RssFeed; interval: string; url: string; cookie: string; authorization: string; clearAuth: boolean }

export function Feeds({
  feeds,
  busy,
  task,
  date,
  t,
}: {
  feeds: RssFeed[]
  busy: boolean
  task: (action: () => Promise<unknown>) => Promise<void>
  date: (value: string) => string
  t: TranslateEpisodes
}) {
  const [draft, setDraft] = useState<Draft | null>(null)

  function edit(
    feed: RssFeed = {
      id: '',
      revision: '',
      name: '',
      enabled: true,
      interval_minutes: 15,
      last_run: null,
      last_error: null,
      auth_saved: false,
    },
  ) {
    setDraft({
      feed: { ...feed },
      interval: String(feed.interval_minutes),
      url: '',
      cookie: '',
      authorization: '',
      clearAuth: false,
    })
  }

  async function save(draft: Draft) {
    const { feed, interval, url, cookie, authorization, clearAuth } = draft
    let auth: { cookie: string | null; authorization: string | null } | null = null
    if (clearAuth) auth = { cookie: '', authorization: '' }
    else if (cookie || authorization) auth = { cookie: cookie || null, authorization: authorization || null }
    await task(async () => {
      await api({
        type: 'save_rss_feed',
        args: { feed: { ...feed, interval_minutes: Number(interval) }, url: url || null, auth },
      })
      setDraft(null)
    })
  }

  return (
    <div className="subscription-records">
      <div className="subscription-records-heading">
        <p>{t('rssHint')}</p>
        <div className="subscription-dialog-actions">
          <Button
            type="button"
            disabled={busy}
            icon={<ArrowSyncRegular />}
            onClick={() => void task(() => api({ type: 'run_rss' }))}
          >
            {t('processRss')}
          </Button>
          <Button type="button" appearance="primary" disabled={busy} icon={<AddRegular />} onClick={() => edit()}>
            {t('addFeed')}
          </Button>
        </div>
      </div>
      {draft && (
        <form
          className="subscription-feed-form"
          onSubmit={(event) => {
            event.preventDefault()
            if (!busy) void save(draft)
          }}
        >
          <fieldset className="form-grid" disabled={busy}>
            <Field label={t('feedName')} required>
              <Input
                value={draft.feed.name}
                onChange={(_, { value }) => setDraft({ ...draft, feed: { ...draft.feed, name: value } })}
              />
            </Field>
            <Field label={t('feedInterval')} required>
              <Input
                type="number"
                min={5}
                max={10080}
                value={draft.interval}
                onChange={(_, { value }) => setDraft({ ...draft, interval: value })}
              />
            </Field>
            <Field className="full-width" label={t('feedUrl')} required={!draft.feed.id}>
              <Input
                type="password"
                aria-label={t('feedUrl')}
                autoComplete="new-password"
                value={draft.url}
                placeholder={draft.feed.id ? t('keepFeedUrl') : t('feedUrlExample')}
                onChange={(_, { value }) => setDraft({ ...draft, url: value })}
              />
            </Field>
            <Field label={t('feedCookie')}>
              <Input
                type="password"
                autoComplete="new-password"
                value={draft.cookie}
                disabled={draft.clearAuth}
                placeholder={draft.feed.auth_saved ? '••••••••' : t('feedCookieExample')}
                onChange={(_, { value }) => setDraft({ ...draft, cookie: value })}
              />
            </Field>
            <Field
              label={t('feedAuthorization')}
              hint={draft.feed.auth_saved && !draft.clearAuth ? t('feedAuthPrivacy') : undefined}
            >
              <Input
                type="password"
                autoComplete="new-password"
                value={draft.authorization}
                disabled={draft.clearAuth}
                placeholder={draft.feed.auth_saved ? '••••••••' : t('feedAuthorizationExample')}
                onChange={(_, { value }) => setDraft({ ...draft, authorization: value })}
              />
            </Field>
          </fieldset>
          <div className="subscription-feed-options">
            <Checkbox
              label={t('enabled')}
              disabled={busy}
              checked={draft.feed.enabled}
              onChange={(_, { checked }) => setDraft({ ...draft, feed: { ...draft.feed, enabled: checked === true } })}
            />
            {draft.feed.auth_saved && (
              <Checkbox
                label={t('clearFeedAuth')}
                disabled={busy}
                checked={draft.clearAuth}
                onChange={(_, { checked }) => setDraft({ ...draft, clearAuth: checked === true })}
              />
            )}
          </div>
          <div className="subscription-dialog-actions">
            <Button type="submit" appearance="primary" disabled={busy}>
              {t('save')}
            </Button>
            <Button type="button" disabled={busy} onClick={() => setDraft(null)}>
              {t('cancel')}
            </Button>
          </div>
        </form>
      )}
      {feeds.length > 0 ? (
        <div className="subscription-list">
          {feeds.map((feed) => (
            <article className="subscription-record" key={feed.id}>
              <div className="subscription-copy">
                <div className="subscription-heading">
                  <h3>{feed.name}</h3>
                  <Badge appearance="tint" color={feed.enabled ? 'brand' : 'informative'}>
                    {t(feed.enabled ? 'enabled' : 'disabled')}
                  </Badge>
                </div>
                <p>
                  {feed.interval_minutes} {t('minutesShort')} · {t('lastRun')}
                  {': '}
                  {feed.last_run ? date(feed.last_run) : t('never')}
                </p>
                {feed.auth_saved && <p>{t('feedAuthSaved')}</p>}
                {feed.last_error && (
                  <p className="subscription-record-error">
                    {errorMessage({ code: feed.last_error, message: feed.last_error })}
                  </p>
                )}
              </div>
              <div className="subscription-row-buttons">
                <Button
                  type="button"
                  appearance="subtle"
                  icon={<SettingsRegular />}
                  aria-label={t('settings')}
                  disabled={busy}
                  onClick={() => edit(feed)}
                />
                <Button
                  type="button"
                  appearance="subtle"
                  icon={<DeleteRegular />}
                  aria-label={t('remove')}
                  disabled={busy}
                  onClick={() => {
                    if (window.confirm(t('confirmRemove')))
                      void task(() => api({ type: 'delete_rss_feed', args: { id: feed.id } }))
                  }}
                />
              </div>
            </article>
          ))}
        </div>
      ) : (
        !draft && (
          <div className="subscription-list-empty">
            <h3>{t('noFeeds')}</h3>
          </div>
        )
      )}
    </div>
  )
}
