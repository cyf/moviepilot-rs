import type { Settings } from '@/shared/api/generated'
import Workspace from './App'
import type { ServerSession } from './Desktop'

export function WorkspaceHost({
  settings,
  server,
  switchServer,
}: {
  settings?: Settings
  server?: ServerSession
  switchServer?: () => void
}) {
  return (
    <div className="desktop-content">
      <Workspace initialSettings={settings} server={server} switchServer={switchServer} />
    </div>
  )
}
