import { useEffect, useState } from 'react'
import { desktop } from '@/shared/api/client'

export function useDesktopSnapshot<T>(
  read: () => Promise<T>,
  { interval, revision }: { interval?: number; revision?: number | string },
) {
  const [snapshot, setSnapshot] = useState<T>()
  useEffect(() => {
    if (!desktop) return
    let active = true
    let timer: ReturnType<typeof setTimeout> | undefined

    async function update() {
      if (!interval || !document.hidden) {
        const value = await read().catch(() => undefined)
        if (active) setSnapshot(value)
      }
      if (active && interval) timer = setTimeout(update, interval)
    }

    void update()
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [read, interval, revision])
  return snapshot
}
