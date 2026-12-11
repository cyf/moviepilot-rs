import { useEffect, useMemo, useState } from 'react'
import { api } from '@/shared/api/client'
import type { EpisodeGroupDetails, EpisodeGroupSummary, Media } from '@/shared/api/generated'

type Result<T> = { key: symbol; data: T; error?: never } | { key: symbol; data?: never; error: unknown }

export function useEpisodeOrder(media: Pick<Media, 'id' | 'kind' | 'provider'>, selected: string | null, revision = 0) {
  const [attempt, setAttempt] = useState(0)
  const [catalog, setCatalog] = useState<Result<EpisodeGroupSummary[]>>()
  const [group, setGroup] = useState<Result<EpisodeGroupDetails>>()
  const { id, kind, provider = 'tmdb' } = media
  const source = provider ?? 'tmdb'
  const supported = kind === 'tv' && source === 'tmdb'
  const catalogKey = useMemo(() => Symbol(), [id, source, kind, revision, attempt])
  const groupKey = useMemo(() => Symbol(), [catalogKey, selected])

  useEffect(() => {
    if (!supported) return
    let current = true
    void api({ type: 'media_episode_groups', args: { id, provider: source } }).then(
      (data) => {
        if (current) setCatalog({ key: catalogKey, data })
      },
      (error: unknown) => {
        if (current) setCatalog({ key: catalogKey, error })
      },
    )
    return () => {
      current = false
    }
  }, [catalogKey, id, source, supported])

  useEffect(() => {
    if (!supported || !selected) return
    let current = true
    void api({ type: 'media_episode_group', args: { id, provider: source, group_id: selected } }).then(
      (data) => {
        if (!current) return
        if (data.id !== selected || data.media_id !== id) {
          setGroup({ key: groupKey, error: { code: 'episode_group_unavailable', message: '' } })
        } else {
          setGroup({ key: groupKey, data })
        }
      },
      (error: unknown) => {
        if (current) setGroup({ key: groupKey, error })
      },
    )
    return () => {
      current = false
    }
  }, [groupKey, id, selected, source, supported])

  const currentCatalog = supported && catalog?.key === catalogKey ? catalog : undefined
  const currentGroup = supported && selected !== null && group?.key === groupKey ? group : undefined
  const details = currentGroup?.data ?? null

  return {
    supported,
    groups: currentCatalog?.data ?? [],
    catalogError: currentCatalog?.error,
    detailError: selected && !supported ? { code: 'episode_group_provider', message: '' } : currentGroup?.error,
    details,
    ready: !selected || details !== null,
    busy: supported && (!currentCatalog || (!!selected && !currentGroup)),
    retry: () => setAttempt((previous) => previous + 1),
  }
}
