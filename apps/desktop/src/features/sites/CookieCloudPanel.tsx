import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { CookieCloudConfig, CookieCloudPreview, CookieCloudState, Job, Site } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError, messageText } from '@/shared/i18n'
import { CookieCloud } from './CookieCloud'

const CookieCloudPanel = component<{ sites: Site[] } & { onRefresh?: (...args: []) => unknown }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const state = observableState<CookieCloudState | null>(null),
    draft = observableState<CookieCloudConfig | null>(null)
  const userKey = observableState(''),
    password = observableState(''),
    clearCredentials = observableState(false),
    busy = observableState(false),
    errorDetail = observableState<unknown>(null)
  const notice = observableState<'' | 'cookiecloudSaved' | 'cookiecloudExpired' | 'cookiecloudUpdated'>(''),
    updated = observableState(0),
    rssCandidates = observableState<string[]>([])
  const rssCandidateNames = derived(() =>
    rssCandidates.value
      .map((id) => props.sites.find((site) => site.config.id === id)?.config.name)
      .filter((name): name is string => !!name),
  )
  const preview = observableState<CookieCloudPreview | null>(null),
    selected = observableState<string[]>([]),
    job = observableState<Job | null>(null)
  const error = derived(() =>
    errorDetail.value
      ? typeof errorDetail.value === 'object' && 'code' in errorDetail.value && errorDetail.value.code === 'cancelled'
        ? t('cookiecloudCancelled')
        : errorMessage(errorDetail.value)
      : '',
  )
  const eligible = derived(() => props.sites.filter((site) => site.config.kind !== 'mtorrent'))
  const active = derived(() => job.value?.state === 'running')
  const dirty = derived(
    () =>
      JSON.stringify(draft.value) !== JSON.stringify(state.value?.config) ||
      !!userKey.value ||
      !!password.value ||
      clearCredentials.value,
  )
  const excludedText = observableState('')
  function changeExcluded(value: string) {
    excludedText.value = value
    if (draft.value)
      draft.value.excluded_domains = value
        .split('\n')
        .map((part) => part.trim())
        .filter(Boolean)
  }
  const partialCredentials = derived(() => !clearCredentials.value && !!userKey.value !== !!password.value)
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  let disposed = false,
    generation = 0,
    timer: ReturnType<typeof setTimeout> | undefined
  async function load(reset = false) {
    if (!desktop) return
    const current = ++generation
    try {
      const result = await api({ type: 'cookiecloud' })
      if (disposed || current !== generation || !result?.config) return
      state.value = result
      if (!draft.value || reset) {
        draft.value = clone(result.config)
        excludedText.value = result.config.excluded_domains.join('\n')
      }
    } catch (error) {
      if (!disposed && current === generation) errorDetail.value = error
    }
  }
  async function task(action: () => Promise<void>) {
    if (busy.value) return
    busy.value = true
    errorDetail.value = null
    notice.value = ''
    try {
      await action()
    } catch (error) {
      errorDetail.value = error
    } finally {
      busy.value = false
    }
  }
  async function save() {
    await task(async () => {
      if (!draft.value) return
      const credentials = clearCredentials.value
        ? { key: '', password: '' }
        : userKey.value || password.value
          ? { key: userKey.value, password: password.value }
          : null
      const saved = await api({ type: 'save_cookiecloud', args: { config: clone(draft.value), credentials } })
      state.value = saved
      draft.value = clone(saved.config)
      excludedText.value = saved.config.excluded_domains.join('\n')
      userKey.value = ''
      password.value = ''
      clearCredentials.value = false
      rssCandidates.value = []
      notice.value = 'cookiecloudSaved'
    })
  }
  async function poll() {
    if (disposed || !job.value) return
    const id = job.value.id
    try {
      const result = await api({ type: 'cookiecloud_review', args: { job_id: id } })
      if (disposed || job.value?.id !== id) return
      job.value = result.job
      if (result.job.state === 'running') {
        timer = setTimeout(() => void poll(), 350)
        return
      }
      await load()
      if (disposed || job.value?.id !== id) return
      if (result.job.state === 'completed' && result.preview) {
        preview.value = result.preview
        selected.value = result.preview.entries.filter((e) => e.state === 'ready').map((e) => e.site_id)
      } else if (result.job.state !== 'completed')
        errorDetail.value = {
          code: result.job.localized_detail?.kind === 'error' ? result.job.localized_detail.code : result.job.state,
          message: messageText(result.job.detail, result.job.localized_detail),
          retryable: false,
        }
      else notice.value = 'cookiecloudExpired'
    } catch (error) {
      if (!disposed) errorDetail.value = error
    }
  }
  async function start() {
    await task(async () => {
      job.value = await api({ type: 'start_cookiecloud_preview' })
      timer = setTimeout(() => void poll(), 100)
    })
  }
  async function cancel() {
    if (job.value)
      await task(async () => {
        if (!job.value) return
        await api({ type: 'cancel_job', args: { id: job.value.id } })
      })
  }
  async function discard() {
    const id = preview.value?.id
    preview.value = null
    selected.value = []
    if (id)
      try {
        await api({ type: 'discard_cookiecloud_preview', args: { preview_id: id } })
      } catch (error) {
        errorDetail.value = error
      }
  }
  async function apply() {
    await task(async () => {
      if (!preview.value) return
      const result = await api({
        type: 'apply_cookiecloud_preview',
        args: { preview_id: preview.value.id, site_ids: [...selected.value] },
      })
      preview.value = null
      selected.value = []
      updated.value = result.updated_site_ids.length
      rssCandidates.value = result.rss_candidate_site_ids ?? []
      notice.value = 'cookiecloudUpdated'
      await load(true)
      props.onRefresh?.()
    })
  }
  async function reload() {
    await load(true)
    userKey.value = ''
    password.value = ''
    clearCredentials.value = false
  }
  scope.mount(() => void load())
  scope.watch(
    () => props.sites.map((site) => site.config.id + site.revision).join(','),
    () => {
      if (!busy.value) void load()
    },
  )
  scope.dispose(() => {
    disposed = true
    generation++
    if (timer) clearTimeout(timer)
  })

  const renderContent = () => {
    const current = state.value
    const names = rssCandidateNames.value.length
      ? rssCandidateNames.value
      : (current?.last_result?.rss_candidate_site_ids ?? []).map(
          (id) => props.sites.find((site) => site.config.id === id)?.config.name ?? id,
        )
    const lastError =
      current?.last_error === 'cancelled'
        ? t('cookiecloudCancelled')
        : current?.last_error
          ? localizedError(current.last_error, t('errorCookiecloudResponse'))
          : ''
    return createElement(CookieCloud, {
      state: current,
      draft: draft.value ? { ...draft.value, site_ids: [...draft.value.site_ids] } : null,
      userKey: userKey.value,
      password: password.value,
      excludedText: excludedText.value,
      clear: clearCredentials.value,
      dirty: dirty.value,
      busy: busy.value,
      active: active.value,
      desktop,
      error: error.value,
      notice: notice.value ? t(notice.value, { count: updated.value }) : '',
      lastError,
      candidates: names.length ? t('cookiecloudRssCandidates', { names: names.join(', ') }) : '',
      eligible: eligible.value,
      partial: partialCredentials.value,
      preview: preview.value,
      selected: [...selected.value],
      date,
      change: (patch) => {
        if (draft.value) Object.assign(draft.value, patch)
      },
      changeKey: (value) => {
        userKey.value = value
      },
      changePassword: (value) => {
        password.value = value
      },
      changeClear: (value) => {
        clearCredentials.value = value
      },
      changeExcluded,
      choose: (id, enabled) => {
        selected.value = enabled
          ? [...new Set([...selected.value, id])]
          : selected.value.filter((value) => value !== id)
      },
      reload,
      save,
      start,
      cancel,
      discard,
      apply,
      t,
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default CookieCloudPanel
