import {
  MessageBar,
  MessageBarBody,
  Spinner,
  Table,
  TableBody,
  TableCell,
  TableHeader,
  TableHeaderCell,
  TableRow,
} from '@fluentui/react-components'
import { useEffect, useRef, useState } from 'react'
import { useDesktopSnapshot } from '@/app/use-desktop-snapshot'
import { api, errorMessage } from '@/shared/api/client'
import type { SystemActivity, SystemProcess, SystemSummary } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './system-overview.css'

const loadSummary = async () => {
  const summary = await api({ type: 'system_summary' })
  return typeof summary?.hostname === 'string' ? summary : undefined
}
const loadActivity = async () => {
  const activity = await api({ type: 'system_activity' })
  return typeof activity?.cpu_percent === 'number' && Number.isFinite(activity.cpu_percent) ? activity : undefined
}

type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string
type Props = { size: (bytes: number) => string; t: Translate; locale: string }

export function SystemActivityCard({ size, t, locale }: Props) {
  const summary = useDesktopSnapshot<SystemSummary | undefined>(loadSummary, { interval: 60000 })
  const activity = useDesktopSnapshot<SystemActivity | undefined>(loadActivity, { interval: 3000 })
  const [processes, setProcesses] = useState<SystemProcess[]>([])
  const [failure, setFailure] = useState<unknown>()
  const [loading, setLoading] = useState(false)
  const request = useRef(0)

  useEffect(
    () => () => {
      request.current++
    },
    [],
  )

  async function loadProcesses() {
    if (loading) return
    const id = ++request.current
    setLoading(true)
    setFailure(undefined)
    try {
      const value = await api({ type: 'system_processes' })
      if (id === request.current) setProcesses(value)
    } catch (error) {
      if (id === request.current) setFailure(error)
    } finally {
      if (id === request.current) setLoading(false)
    }
  }

  if (!summary) return null
  const duration = (seconds: number) =>
    t('dashboardSystemDuration', {
      days: Math.floor(seconds / 86400),
      hours: Math.floor((seconds % 86400) / 3600),
      minutes: Math.floor((seconds % 3600) / 60),
    })
  const counters: [TranslationKey, string][] = [
    ['dashboardHost', summary.hostname],
    ['dashboardOperatingSystem', summary.operating_system],
    ['dashboardSystemVersion', summary.version],
    ['dashboardDaemonRuntime', duration(summary.runtime_seconds)],
    ['dashboardDaemonMemory', size(summary.daemon_memory)],
    [
      'dashboardAvailableMemory',
      t('dashboardMemoryCapacity', { available: size(summary.available_memory), total: size(summary.total_memory) }),
    ],
  ]
  if (activity)
    counters.push(
      [
        'dashboardCpuUsage',
        new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 }).format(
          activity.cpu_percent / 100,
        ),
      ],
      ['dashboardNetworkReceived', `${size(activity.received_per_second)}/s`],
      ['dashboardNetworkSent', `${size(activity.sent_per_second)}/s`],
    )
  return (
    <section className="dashboard-section dashboard-system">
      <h2>{t('dashboardSystem')}</h2>
      <dl className="system-counters">
        {counters.map(([label, value]) => (
          <div key={label}>
            <dt>{t(label)}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      <details
        onToggle={(event) => {
          if (event.currentTarget.open) void loadProcesses()
        }}
      >
        <summary>{t('dashboardProcesses')}</summary>
        {loading ? (
          <Spinner size="small" label={t('loading')} labelPosition="after" />
        ) : failure != null ? (
          <MessageBar intent="error" role="alert">
            <MessageBarBody>{errorMessage(failure)}</MessageBarBody>
          </MessageBar>
        ) : (
          <Table aria-label={t('dashboardProcesses')} size="small">
            <TableHeader>
              <TableRow>
                <TableHeaderCell>PID</TableHeaderCell>
                <TableHeaderCell>{t('dashboardProcessName')}</TableHeaderCell>
                <TableHeaderCell>{t('dashboardProcessMemory')}</TableHeaderCell>
                <TableHeaderCell>{t('dashboardProcessRuntime')}</TableHeaderCell>
              </TableRow>
            </TableHeader>
            <TableBody>
              {processes.map((process) => (
                <TableRow key={process.pid}>
                  <TableCell>{process.pid}</TableCell>
                  <TableCell>{process.name}</TableCell>
                  <TableCell>{size(process.memory)}</TableCell>
                  <TableCell>{duration(process.runtime_seconds)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </details>
    </section>
  )
}
