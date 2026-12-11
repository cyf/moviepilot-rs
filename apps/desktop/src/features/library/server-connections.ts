import { api } from '@/shared/api/client'
import type { MediaServerInstance } from '@/shared/api/generated'
import { state } from '@/shared/controller'

export const mediaServers = state<MediaServerInstance[]>([])
let generation = 0
export async function loadMediaServers() {
  const current = ++generation
  const result = await api({ type: 'media_server_connections' })
  if (current === generation && Array.isArray(result)) mediaServers.value = result
}
