import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { Job, Site, SiteRssOptions, SiteRssPreview } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { SiteRss } from './SiteRss'

const SiteRssButton = component<{ site: Site; disabled: boolean } & { onRefresh?: (...args: []) => unknown }>(
  (scope, props) => {
    const { t } = desktopStrings()
    const open = observableState(false)
    const preview = observableState<SiteRssPreview | null>(null),
      job = observableState<Job | null>(null)
    const busy = observableState(false),
      errorDetail = observableState<unknown>(null),
      savedName = observableState('')
    const options = observableState<SiteRssOptions>({ name: '', enabled: false, interval_minutes: 15 })
    const active = derived(() => job.value?.state === 'running')
    const error = derived(() =>
      errorDetail.value
        ? typeof errorDetail.value === 'object' && 'code' in errorDetail.value && errorDetail.value.code === 'cancelled'
          ? t('siteRssCancelled')
          : errorMessage(errorDetail.value)
        : '',
    )
    let disposed = false,
      timer: ReturnType<typeof setTimeout> | undefined
    async function task(action: () => Promise<void>) {
      if (busy.value) return
      busy.value = true
      errorDetail.value = null
      savedName.value = ''
      try {
        await action()
      } catch (error) {
        errorDetail.value = error
      } finally {
        busy.value = false
      }
    }
    async function poll() {
      if (disposed || !job.value) return
      const id = job.value.id
      try {
        const result = await api({ type: 'site_rss_review', args: { job_id: id } })
        if (disposed || job.value?.id !== id) return
        job.value = result.job
        if (result.job.state === 'running') {
          timer = setTimeout(() => void poll(), 350)
          return
        }
        if (result.job.state === 'completed' && result.preview) {
          preview.value = result.preview
          const feed = result.preview.existing_feed
          options.value = {
            name: feed?.name ?? `${props.site.config.name} RSS`,
            enabled: feed?.enabled ?? false,
            interval_minutes: feed?.interval_minutes ?? 15,
          }
        } else
          errorDetail.value = {
            code: result.job.localized_detail?.kind === 'error' ? result.job.localized_detail.code : 'site_rss_expired',
            message: '',
            retryable: false,
          }
      } catch (error) {
        if (!disposed) {
          errorDetail.value = error
          job.value = null
        }
      }
    }
    async function start() {
      await task(async () => {
        job.value = await api({ type: 'start_site_rss', args: { site_id: props.site.config.id } })
        if (disposed) {
          void api({ type: 'cancel_job', args: { id: job.value.id } }).catch(() => {})
          return
        }
        open.value = true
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
    async function closed() {
      open.value = false
      const id = preview.value?.id
      preview.value = null
      job.value = null
      errorDetail.value = null
      if (id)
        try {
          await api({ type: 'discard_site_rss', args: { preview_id: id } })
        } catch (error) {
          if (!disposed) errorDetail.value = error
        }
    }
    async function save() {
      await task(async () => {
        if (!preview.value) return
        const result = await api({
          type: 'save_site_rss',
          args: { preview_id: preview.value.id, options: { ...options.value } },
        })
        preview.value = null
        savedName.value = result.feed.name
        await closed()
        props.onRefresh?.()
      })
    }
    scope.dispose(() => {
      disposed = true
      if (timer) clearTimeout(timer)
      if (preview.value) void api({ type: 'discard_site_rss', args: { preview_id: preview.value.id } }).catch(() => {})
      if (active.value && job.value) void api({ type: 'cancel_job', args: { id: job.value.id } }).catch(() => {})
    })

    const renderContent = () =>
      createElement(SiteRss, {
        disabled: props.disabled || !props.site.config.enabled || !props.site.credential_saved,
        busy: busy.value,
        active: active.value,
        open: open.value,
        title: t('siteRssReview', { name: props.site.config.name }),
        hint: t(
          props.site.config.kind === 'mtorrent'
            ? 'siteRssHintMtorrent'
            : props.site.config.kind === 'torrent_leech'
              ? 'siteRssHintTorrentLeech'
              : 'siteRssHint',
        ),
        preview: preview.value,
        options: { ...options.value },
        error: error.value,
        notice: savedName.value ? t('siteRssSaved', { name: savedName.value }) : '',
        change: (patch) => {
          Object.assign(options.value, patch)
        },
        start,
        cancel,
        close: closed,
        save,
        t,
      })
    return () => {
      return <div className={'shell-component'}>{renderContent()}</div>
    }
  },
)
export default SiteRssButton
