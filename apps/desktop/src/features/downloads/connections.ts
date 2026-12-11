import { api } from '@/shared/api/client'
import type { DownloaderConnections } from '@/shared/api/generated'
import { state } from '@/shared/controller'

export const connections = state<DownloaderConnections>({ instances: [], default_id: null })
let requestVersion = 0
export async function loadConnections() {
  const version = ++requestVersion
  const state = await api({ type: 'downloader_connections' })
  if (version === requestVersion && state?.instances) connections.value = state
}
export function effectiveDownloader(id: string | null | undefined) {
  return id ?? connections.value.default_id ?? 'legacy'
}
export function connectionDirectory(id: string | null | undefined, legacy?: string | null) {
  const selected = effectiveDownloader(id)
  return selected === 'legacy'
    ? legacy
    : (connections.value.instances.find((item) => item.config.id === selected)?.config.download_directory ?? null)
}
