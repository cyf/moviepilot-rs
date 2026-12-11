import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { MusicLyricsBatchResult, MusicLyricsPolicy } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { LyricsBatch } from './Lyrics'

type SelectedLyricsFile = { id: string; name: string }
const MusicLyricsBatch = component<{ files: readonly SelectedLyricsFile[] } & { onClose?: (...args: []) => unknown }>(
  (scope, props) => {
    const { t, locale } = desktopStrings()
    const policy = observableState<MusicLyricsPolicy>('upgrade')
    const running = observableState(false)
    const failure = observableState<unknown>(null)
    const result = observableState<MusicLyricsBatchResult | null>(null)
    const selected = derived(() => {
      const seen = new Set<string>()
      return props.files.filter((file) => {
        if (seen.has(file.id)) return false
        seen.add(file.id)
        return true
      })
    })
    const valid = derived(() => selected.value.length > 0 && selected.value.length <= 50)
    const noWrite = derived(
      () =>
        result.value?.items.filter((item) =>
          ['existing', 'protected', 'missing', 'instrumental', 'disabled'].includes(item.status),
        ).length ?? 0,
    )
    let disposed = false

    async function run() {
      if (!valid.value || running.value) return
      const count = selected.value.length
      if (
        !window.confirm(t('musicLyricsBatchConfirm', { count, policy: t(`musicLyricsScrapePolicy_${policy.value}`) }))
      )
        return
      running.value = true
      failure.value = null
      result.value = null
      try {
        const response = await api({
          type: 'scrape_music_library_lyrics_batch',
          args: {
            file_ids: selected.value.map((file) => file.id),
            policy: policy.value,
          },
        })
        if (!disposed) result.value = response
      } catch (reason) {
        if (!disposed) failure.value = reason
      } finally {
        if (!disposed) running.value = false
      }
    }
    scope.dispose(() => {
      disposed = true
    })

    const renderContent = () => {
      const language = locale.value
      return createElement(LyricsBatch, {
        files: selected.value,
        policy: policy.value,
        running: running.value,
        valid: valid.value,
        error: failure.value ? errorMessage(failure.value) : '',
        result: result.value,
        noWrite: noWrite.value,
        changePolicy: (value) => {
          policy.value = value
        },
        run,
        close: () => {
          if (!running.value) props.onClose?.()
        },
        t: (key, params = {}) => t(key, params, { locale: language }),
      })
    }
    return () => {
      return <div className={'shell-component'}>{renderContent()}</div>
    }
  },
)
export default MusicLyricsBatch
