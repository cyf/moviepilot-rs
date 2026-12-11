import { useDesktopSnapshot } from '@/app/use-desktop-snapshot'
import { api } from '@/shared/api/client'
import type { TranslationKey } from '@/shared/i18n'
import './system-overview.css'

const readUsage = () => api({ type: 'storage_usage' })

export function StorageCapacity({
  revision,
  size,
  t,
}: {
  revision: number
  size: (bytes: number) => string
  t: (key: TranslationKey, values?: Record<string, string>) => string
}) {
  const usage = useDesktopSnapshot(readUsage, { revision })
  if (!usage || !Number.isFinite(usage.total)) return null
  const used = Math.max(0, usage.total - usage.available)
  const label = t('dashboardStorageUsage')

  return (
    <section className="dashboard-section storage-usage fluent-storage-usage">
      <h2>{label}</h2>
      <meter value={used} max={usage.total || 1} aria-label={label} />
      <p>{t('dashboardStorageCapacity', { used: size(used), total: size(usage.total) })}</p>
    </section>
  )
}
