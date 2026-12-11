import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type {
  Download,
  SourceOrganizationPreview,
  TorrentOperation,
  TorrentSettings,
  TorrentSettingsPatch,
  TorrentSettingsResult,
  TorrentSettingsReview,
} from '@/shared/api/generated'
import { TorrentSettingsView } from './TorrentSettingsView'
export type TorrentSettingsPanelHandle = { open: (download: Download, downloaderId?: string) => void; busy: boolean }

import type { Ref } from 'react'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'

const TorrentSettingsPanel = component<
  { revision?: number } & { ref?: Ref<TorrentSettingsPanelHandle> } & { onRefresh?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const candidate = observableState<Pick<Download, 'hash' | 'name'> | null>(null)
  const target = observableState('legacy'),
    busy = observableState(false),
    failure = observableState<unknown>(null),
    historyError = observableState<unknown>(null)
  const current = observableState<TorrentSettings | null>(null),
    review = observableState<TorrentSettingsReview | null>(null),
    outcome = observableState<TorrentSettingsResult | null>(null)
  const sourceMode = observableState(false),
    sourcePreview = observableState<SourceOrganizationPreview | null>(null)
  const moveConsent = observableState(false),
    items = observableState<TorrentSettingsResult[]>([]),
    total = observableState(0),
    page = observableState(1),
    loading = observableState(false)
  const form = observableState({
    tags: '',
    trackers: '',
    download: '',
    upload: '',
    category: '',
    ratio: '',
    time: '',
    path: '',
  })
  const selectedTags = observableState<string[]>([])
  const removableTags = derived(() =>
    [...new Set(current.value?.download.tags ?? [])].filter((tag) => {
      const normalized = tag.toLowerCase()
      return normalized !== 'moviepilot' && !normalized.startsWith('moviepilot-')
    }),
  )
  let version = 0,
    historyVersion = 0,
    disposed = false
  const pages = derived(() => Math.max(1, Math.ceil(total.value / 20)))
  const supported = (op: TorrentOperation) => current.value?.capabilities.includes(op) ?? false
  function patch(): TorrentSettingsPatch {
    if (!current.value) throw { code: 'torrent_settings_changed', message: '' }
    const c = current.value,
      f = form.value
    return {
      tags: [
        ...new Set(
          f.tags
            .split(',')
            .map((v) => v.trim())
            .filter(Boolean),
        ),
      ],
      ...(selectedTags.value.length ? { remove_tags: [...selectedTags.value] } : {}),
      trackers: [
        ...new Set(
          f.trackers
            .split(/\r?\n/)
            .map((v) => v.trim())
            .filter(Boolean),
        ),
      ],
      download_limit:
        supported('download_limit') &&
        f.download !== '' &&
        (c.explicit_limits?.includes('download_limit') || Number(f.download) !== c.download_limit)
          ? Number(f.download)
          : null,
      upload_limit:
        supported('upload_limit') &&
        f.upload !== '' &&
        (c.explicit_limits?.includes('upload_limit') || Number(f.upload) !== c.upload_limit)
          ? Number(f.upload)
          : null,
      category: supported('category') && f.category.trim() !== c.download.category ? f.category.trim() : null,
      ratio_limit:
        supported('seeding_policy') && f.ratio !== '' && Number(f.ratio) !== c.ratio_limit ? Number(f.ratio) : null,
      seeding_time_limit:
        supported('seeding_policy') && f.time !== '' && Number(f.time) !== c.seeding_time_limit ? Number(f.time) : null,
      rename_root: null,
      save_path: supported('save_path') && f.path.trim() !== c.save_path ? f.path.trim() : null,
      rebind_directory: supported('rebind_directory') && f.path.trim() !== c.save_path ? f.path.trim() : null,
    }
  }
  async function discard() {
    const id = review.value?.id
    review.value = null
    moveConsent.value = false
    sourcePreview.value = null
    if (id) {
      try {
        await api({ type: 'discard_torrent_settings', args: { review_id: id } })
      } catch {
        /* Expiring in-memory review. */
      }
    }
  }
  async function load() {
    if (!candidate.value || busy.value) return
    const request = ++version
    busy.value = true
    failure.value = null
    current.value = null
    outcome.value = null
    await discard()
    try {
      const c = await api({
        type: 'torrent_settings',
        args: { hash: candidate.value.hash, downloader_id: target.value },
      })
      if (disposed || request !== version) return
      current.value = c
      selectedTags.value = []
      form.value = {
        tags: '',
        trackers: '',
        download: c.explicit_limits?.includes('download_limit') ? '' : String(c.download_limit),
        upload: c.explicit_limits?.includes('upload_limit') ? '' : String(c.upload_limit),
        category: c.download.category,
        ratio: String(c.ratio_limit),
        time: String(c.seeding_time_limit),
        path: c.save_path,
      }
    } catch (error) {
      if (!disposed && request === version) failure.value = error
    } finally {
      if (!disposed && request === version) busy.value = false
    }
  }
  function open(download: Pick<Download, 'hash' | 'name'>, downloaderId = 'legacy') {
    if (busy.value) return
    sourceMode.value = false
    candidate.value = download
    target.value = downloaderId
    void load()
  }
  function acceptSource(result: SourceOrganizationPreview) {
    sourcePreview.value = result
    review.value = result.review
    moveConsent.value = false
    failure.value = null
  }
  function close() {
    if (busy.value) return
    ++version
    void discard()
    candidate.value = null
    current.value = null
    outcome.value = null
    failure.value = null
    form.value.tags = ''
    form.value.trackers = ''
  }
  async function preview() {
    if (!current.value || busy.value) return
    const changes = patch()
    if (
      !changes.tags.length &&
      !changes.trackers.length &&
      !Object.entries(changes).some(([k, v]) => !['tags', 'trackers'].includes(k) && v !== null)
    ) {
      failure.value = { code: 'torrent_settings_empty', message: t('torrentSettingsNothing') }
      return
    }
    busy.value = true
    failure.value = null
    try {
      const result = await api({
        type: 'preview_torrent_settings',
        args: {
          hash: current.value.download.hash,
          downloader_id: target.value,
          revision: current.value.revision,
          patch: changes,
        },
      })
      if (disposed) {
        await api({ type: 'discard_torrent_settings', args: { review_id: result.id } })
        return
      }
      review.value = result
      moveConsent.value = false
    } catch (error) {
      if (!disposed) failure.value = error
    } finally {
      if (!disposed) busy.value = false
    }
  }
  async function submit() {
    if (!review.value || busy.value || ((review.value.destination || review.value.rename_root) && !moveConsent.value))
      return
    busy.value = true
    failure.value = null
    try {
      const result = await api({
        type: 'confirm_torrent_settings',
        args: { review_id: review.value.id, confirmed_move: moveConsent.value },
      })
      if (disposed) return
      outcome.value = result
      review.value = null
      form.value.trackers = ''
      form.value.tags = ''
      await loadHistory(1)
      props.onRefresh?.()
    } catch (error) {
      if (!disposed) {
        failure.value = error
        await loadHistory(1)
      }
    } finally {
      if (!disposed) busy.value = false
    }
  }
  async function loadHistory(number = page.value) {
    const request = ++historyVersion
    loading.value = true
    historyError.value = null
    try {
      const result = await api({ type: 'torrent_settings_history', args: { page: number } })
      if (disposed || request !== historyVersion) return
      items.value = result.items ?? []
      page.value = result.page ?? 1
      total.value = result.total ?? 0
    } catch (error) {
      if (!disposed && request === historyVersion) historyError.value = error
    } finally {
      if (!disposed && request === historyVersion) loading.value = false
    }
  }
  async function check(item: TorrentSettingsResult) {
    if (busy.value) return
    busy.value = true
    historyError.value = null
    try {
      const result = await api({ type: 'check_torrent_settings', args: { id: item.id } })
      if (disposed) return
      if (outcome.value?.id === result.id) outcome.value = result
      await loadHistory()
      props.onRefresh?.()
    } catch (error) {
      if (!disposed) historyError.value = error
    } finally {
      if (!disposed) busy.value = false
    }
  }
  function requested(op: TorrentOperation): string {
    if (!review.value) return '—'
    const f = form.value,
      c = review.value.current,
      p = patch()
    const policy = (value: number) =>
      value === -2 ? t('torrentSettingsGlobal') : value === -1 ? t('torrentSettingsUnlimited') : String(value)
    const seeding = (ratio: number, minutes: number) =>
      t('torrentSettingsPolicyValue', {
        ratio: policy(ratio),
        kind: t(c.seeding_time_kind === 'idle' ? 'torrentSettingsIdle' : 'torrentSettingsTotal'),
        minutes: policy(minutes),
      })
    return {
      tags: f.tags,
      remove_tags: selectedTags.value.join(', '),
      trackers: t('torrentSettingsTrackersCount', { count: f.trackers.split(/\r?\n/).filter((v) => v.trim()).length }),
      download_limit: `${c.download_limit} → ${f.download} ${c.speed_unit}`,
      upload_limit: `${c.upload_limit} → ${f.upload} ${c.speed_unit}`,
      category: `${c.download.category || t('torrentSettingsNoCategory')} → ${f.category || t('torrentSettingsNoCategory')}`,
      seeding_policy: `${seeding(c.ratio_limit, c.seeding_time_limit)} → ${seeding(p.ratio_limit ?? c.ratio_limit, p.seeding_time_limit ?? c.seeding_time_limit)}`,
      save_path: review.value?.destination ?? f.path,
      rename_root: `${review.value?.rename_root?.old_name} → ${review.value?.rename_root?.new_name}`,
      prepare_download_limit:
        p.download_limit === null ? t('torrentSettingsPreserveLimit') : `${f.download} ${c.speed_unit}`,
      prepare_upload_limit: p.upload_limit === null ? t('torrentSettingsPreserveLimit') : `${f.upload} ${c.speed_unit}`,
      activate_limits: t('torrentSettingsActivateHint'),
      rebind_directory: review.value?.destination ?? f.path,
    }[op]
  }
  scope.watch(
    () => props.revision,
    () => void loadHistory(),
    { immediate: true },
  )
  scope.dispose(() => {
    disposed = true
    ++version
    ++historyVersion
    void discard()
    form.value.trackers = ''
  })
  function setBusy(value: boolean) {
    busy.value = value
  }

  const renderContent = () =>
    createElement(TorrentSettingsView, {
      candidate: candidate.value,
      target: target.value,
      busy: busy.value,
      loading: loading.value,
      failure: failure.value == null ? '' : errorMessage(failure.value),
      historyError: historyError.value == null ? '' : errorMessage(historyError.value),
      current: current.value,
      review: review.value,
      outcome: outcome.value,
      sourceMode: sourceMode.value,
      sourcePreview: sourcePreview.value,
      moveConsent: moveConsent.value,
      items: items.value,
      page: page.value,
      pages: pages.value,
      form: { ...form.value },
      selectedTags: selectedTags.value,
      removableTags: removableTags.value,
      requested: review.value ? Object.fromEntries(review.value.operations.map((op) => [op, requested(op)])) : {},
      updateField: (field, value) => {
        form.value[field] = value
      },
      updateTags: (value) => {
        selectedTags.value = value
      },
      setSourceMode: (value) => {
        sourceMode.value = value
        sourcePreview.value = null
      },
      setBusy,
      clearSourcePreview: () => {
        sourcePreview.value = null
      },
      setMoveConsent: (value) => {
        moveConsent.value = value
      },
      open,
      close,
      load,
      preview,
      discard,
      submit,
      check,
      loadHistory,
      acceptSource,
      locale: locale.value,
      t,
    })
  scope.expose({
    open,
    get busy() {
      return busy.value
    },
  })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default TorrentSettingsPanel
