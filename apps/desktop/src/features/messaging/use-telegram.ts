import { useCallback, useEffect, useRef, useState } from 'react'
import { api, desktop } from '@/shared/api/client'
import type { CommandResults, NotificationChannel, TelegramConfig, TelegramStatus } from '@/shared/api/generated'

type HistoryPage = CommandResults['telegram_history']
type Editor = { draft: TelegramConfig; baseline: string }
const emptyHistory: HistoryPage = { items: [], page: 0, pages: 0, total: 0 }

export function useTelegram(active: boolean, revision: number) {
  const [status, setStatus] = useState<TelegramStatus>()
  const [editor, setEditor] = useState<Editor>()
  const [channels, setChannels] = useState<NotificationChannel[]>([])
  const [history, setHistory] = useState(emptyHistory)
  const [statusLoading, setStatusLoading] = useState(false)
  const [historyLoading, setHistoryLoading] = useState(false)
  const [busy, setBusy] = useState(false)
  const [statusFailure, setStatusFailure] = useState<unknown>()
  const [historyFailure, setHistoryFailure] = useState<unknown>()
  const [failure, setFailure] = useState<unknown>()
  const [notice, setNotice] = useState<'messagingSaved' | 'messagingTestSuccess'>()
  const [testResult, setTestResult] = useState<{
    config: TelegramConfig
    bot: CommandResults['test_telegram_connection']
  }>()
  const statusVersion = useRef(0)
  const historyVersion = useRef(0)
  const actionVersion = useRef(0)
  const running = useRef(false)
  const historyPage = useRef(0)

  const apply = useCallback((result: TelegramStatus, reset: boolean) => {
    setEditor((current) => {
      if (!reset && current && JSON.stringify(current.draft) !== current.baseline) return current
      return { draft: result.config, baseline: JSON.stringify(result.config) }
    })
    setStatus(result)
  }, [])

  const loadStatus = useCallback(
    async (reset = false) => {
      const current = ++statusVersion.current
      setStatusLoading(true)
      try {
        const [result, saved] = await Promise.all([
          api({ type: 'telegram_status' }),
          api({ type: 'notification_channels' }),
        ])
        if (current !== statusVersion.current || !result?.config) return
        apply(result, reset)
        setChannels(saved.filter((channel) => channel.config.kind === 'telegram'))
        setStatusFailure(undefined)
      } catch (error) {
        if (current === statusVersion.current) setStatusFailure(error)
      } finally {
        if (current === statusVersion.current) setStatusLoading(false)
      }
    },
    [apply],
  )

  const loadHistory = useCallback(async (page = historyPage.current) => {
    const current = ++historyVersion.current
    historyPage.current = page
    setHistoryLoading(true)
    try {
      const result = await api({ type: 'telegram_history', args: { page } })
      if (current !== historyVersion.current || !Array.isArray(result?.items)) return
      setHistory(result)
      historyPage.current = result.page
      setHistoryFailure(undefined)
    } catch (error) {
      if (current === historyVersion.current) setHistoryFailure(error)
    } finally {
      if (current === historyVersion.current) setHistoryLoading(false)
    }
  }, [])

  const refresh = useCallback(async () => {
    if (!desktop || running.current) return
    await Promise.all([loadStatus(), loadHistory()])
  }, [loadHistory, loadStatus])

  useEffect(() => {
    if (!desktop || !active) return
    void refresh()
    const timer = window.setInterval(() => {
      if (!document.hidden) void refresh()
    }, 5000)
    return () => {
      window.clearInterval(timer)
      if (!running.current) {
        statusVersion.current++
        historyVersion.current++
      }
    }
  }, [active, revision, refresh])

  useEffect(
    () => () => {
      actionVersion.current++
      statusVersion.current++
      historyVersion.current++
      running.current = false
    },
    [],
  )

  async function action(run: (current: number) => Promise<void>) {
    if (!desktop || running.current) return
    running.current = true
    const current = ++actionVersion.current
    statusVersion.current++
    historyVersion.current++
    setStatusLoading(false)
    setHistoryLoading(false)
    setBusy(true)
    setFailure(undefined)
    setNotice(undefined)
    try {
      await run(current)
    } catch (error) {
      if (current === actionVersion.current) setFailure(error)
    } finally {
      if (current === actionVersion.current) {
        running.current = false
        setBusy(false)
      }
    }
  }

  function save(config: TelegramConfig) {
    void action(async (current) => {
      try {
        const result = await api({ type: 'save_telegram_config', args: { config } })
        if (current === actionVersion.current) {
          apply(result, true)
          setNotice('messagingSaved')
        }
      } catch (error) {
        if (current === actionVersion.current) {
          setFailure(error)
          await loadStatus()
        }
      }
    })
  }

  function test(config: TelegramConfig) {
    void action(async (current) => {
      const bot = await api({ type: 'test_telegram_connection' })
      if (current === actionVersion.current) {
        setTestResult({ config, bot })
        setNotice('messagingTestSuccess')
      }
    })
  }

  function updateDraft(change: (draft: TelegramConfig) => TelegramConfig) {
    setEditor((current) => (current ? { ...current, draft: change(current.draft) } : current))
  }

  const config = status?.config
  const checkedBot =
    config &&
    testResult?.config.revision === config.revision &&
    testResult.config.channel_id === config.channel_id &&
    !status.error_code
      ? testResult.bot
      : undefined

  return {
    status,
    channels,
    history,
    statusLoading,
    historyLoading,
    busy,
    statusFailure,
    historyFailure,
    failure,
    notice,
    draft: editor?.draft,
    dirty: !!editor && JSON.stringify(editor.draft) !== editor.baseline,
    bot: checkedBot ?? status?.bot,
    refresh,
    loadHistory,
    save,
    test,
    updateDraft,
    reload: () => void action(() => loadStatus(true)),
  }
}
