import type { Settings } from '@/shared/api/generated'
import Workspace from './App'

export function WorkspaceHost({ settings }: { settings?: Settings }) {
  return (
    <div className="desktop-content">
      <Workspace initialSettings={settings} />
    </div>
  )
}
