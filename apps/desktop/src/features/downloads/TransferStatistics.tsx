import { useDesktopSnapshot } from '@/app/use-desktop-snapshot'
import { api } from '@/shared/api/client'
import type { TranslationKey } from '@/shared/i18n'

const readTransfer = () => api({ type: 'downloader_statistics' })

export function TransferStatistics({
  size,
  t,
}: {
  size: (bytes: number) => string
  t: (key: TranslationKey) => string
}) {
  const statistics = useDesktopSnapshot(readTransfer, { interval: 3000 })
  if (!statistics || !Number.isFinite(statistics.download_speed)) return null

  const cells: [TranslationKey, string][] = [
    ['downloaderCurrentDownload', `${size(statistics.download_speed)}/s`],
    ['downloaderCurrentUpload', `${size(statistics.upload_speed)}/s`],
    ['downloaderTotalDownload', size(statistics.downloaded)],
    ['downloaderTotalUpload', size(statistics.uploaded)],
  ]
  if (statistics.free_space != null) cells.push(['downloaderFreeSpace', size(statistics.free_space)])

  return (
    <section className="dashboard-section downloader-statistics">
      <h2>{t('downloaderTransferStatistics')}</h2>
      <dl className="system-counters">
        {cells.map(([label, value]) => (
          <div key={label}>
            <dt>{t(label)}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
    </section>
  )
}
