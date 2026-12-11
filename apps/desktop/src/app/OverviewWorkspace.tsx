import { Button, Field, Input } from '@fluentui/react-components'
import { Recommendations } from '@/features/discovery/Recommendations'
import { TransferStatistics } from '@/features/downloads/TransferStatistics'
import { MediaStatisticsCard } from '@/features/library/MediaStatisticsCard'
import { type PlaybackTarget, playbackAccountKinds, ServerDashboardList } from '@/features/library/ServerDashboardList'
import { StorageCapacity } from '@/features/storage/StorageCapacity'
import { SystemActivityCard } from '@/features/storage/SystemActivityCard'
import { UpcomingWorkflows } from '@/features/workflows/UpcomingWorkflows'
import type { Dashboard, Job, Media, MediaServerInstance } from '@/shared/api/generated'
import { useTranslation } from '@/shared/i18n/useTranslation'
import type { Page } from './navigation'
import { OverviewDetails, type OverviewService, OverviewSummary } from './OverviewSummary'

const playbackKinds = new Set([
  'jellyfin',
  'emby',
  'plex',
  'vyo',
  'zspace',
  'ugreen',
  'ugreen_internal',
  'trimemedia',
  'navidrome',
])

export function OverviewWorkspace({
  dashboard,
  configured,
  recommendationReady,
  revision,
  scheduleRevision,
  servers,
  legacyUrl,
  legacyKind,
  playbackUser,
  playbackDraft,
  setPlaybackDraft,
  applyPlaybackUser,
  services,
  size,
  date,
  state,
  navigate,
  select,
  history,
}: {
  dashboard: Dashboard
  configured: boolean
  recommendationReady: boolean
  revision: number
  scheduleRevision: number
  servers: MediaServerInstance[]
  legacyUrl: string
  legacyKind: string
  playbackUser: string
  playbackDraft: string
  setPlaybackDraft: (name: string) => void
  applyPlaybackUser: (name: string) => void
  services: OverviewService[]
  size: (value: number) => string
  date: (value: string) => string
  state: (value: Job['state']) => string
  navigate: (page: Page) => void
  select: (media: Media) => void
  history: (day: string) => void
}) {
  const { t, language } = useTranslation()
  const active = servers.map(({ config }) => config).filter(({ enabled }) => enabled)
  const targets: PlaybackTarget[] = active
    .filter(({ kind }) => playbackKinds.has(kind))
    .map(({ id, revision, name, kind }) => ({ id, revision, name, kind }))
  if (legacyUrl && playbackKinds.has(legacyKind)) {
    targets.unshift({ id: null, revision: legacyUrl, name: t('serverLegacy'), kind: legacyKind })
  }
  const mediaRevision = JSON.stringify([legacyUrl, legacyKind, ...active.map(({ revision }) => revision)])
  return (
    <>
      <OverviewSummary dashboard={dashboard} configured={configured} navigate={navigate} t={t} />
      <MediaStatisticsCard locale={language} revision={mediaRevision} history={history} t={t} />
      <TransferStatistics size={size} t={t} />
      <StorageCapacity size={size} revision={revision} t={t} />
      <SystemActivityCard size={size} locale={language} t={t} />
      <UpcomingWorkflows locale={language} revision={scheduleRevision} open={() => navigate('workflows')} t={t} />
      {recommendationReady && <Recommendations revision={revision} select={select} t={t} />}
      {targets.some(({ kind }) => playbackAccountKinds.has(kind)) && (
        <form
          className="playback-user"
          onSubmit={(event) => {
            event.preventDefault()
            applyPlaybackUser(playbackDraft.trim())
          }}
        >
          <Field label={t('serverPlaybackUsername')}>
            <Input value={playbackDraft} maxLength={128} onChange={(_, data) => setPlaybackDraft(data.value)} />
          </Field>
          <Button type="submit">{t('serverPlaybackApplyUser')}</Button>
        </form>
      )}
      <ServerDashboardList targets={targets} username={playbackUser} />
      <ServerDashboardList targets={targets} username={playbackUser} latest />
      <OverviewDetails jobs={dashboard.recent_jobs} services={services} date={date} state={state} t={t} />
    </>
  )
}
