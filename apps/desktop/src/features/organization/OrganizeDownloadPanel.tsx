import { createElement } from 'react'
import type { Media, OrganizationPlan } from '@/shared/api/generated'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { OrganizeDownload } from './OrganizeDownload'

const OrganizeDownloadPanel = component<
  {
    name: string | null
    downloader: string
    matches: Media[]
    searched: boolean
    plan: OrganizationPlan | null
    searching: boolean
    previewing: boolean
    executing: boolean
    failure: string
    minimumSize: string
    onMinimumSizeChange: (value: string) => void
  } & { query: string; onQueryChange?: (value: string) => void } & {
    kind: string
    onKindChange?: (value: string) => void
  } & { media: Media | null; onMediaChange?: (value: Media | null) => void } & {
    onSearch?: (...args: []) => unknown
  } & { onPreview?: (minimumSize: number | null) => unknown } & { onEdit?: (...args: []) => unknown } & {
    onExecute?: (...args: []) => unknown
  } & { onClose?: (...args: []) => unknown }
>((_scope, props) => {
  const query = controlled<string>(
    () => props.query,
    (value) => props.onQueryChange?.(value),
    props.query,
  )
  const kind = controlled<string>(
    () => props.kind,
    (value) => props.onKindChange?.(value),
    props.kind,
  )
  const media = controlled<Media | null>(
    () => props.media,
    (value) => props.onMediaChange?.(value),
    props.media,
  )

  const { t } = desktopStrings()
  const renderContent = () =>
    createElement(OrganizeDownload, {
      ...props,
      query: query.value,
      kind: kind.value,
      media: media.value,
      changeQuery: (value) => {
        query.value = value
      },
      changeKind: (value) => {
        kind.value = value
      },
      select: (value) => {
        media.value = value
      },
      search: () => props.onSearch?.(),
      changeMinimumSize: props.onMinimumSizeChange,
      preview: (minimumSize) => props.onPreview?.(minimumSize),
      edit: () => props.onEdit?.(),
      execute: () => props.onExecute?.(),
      close: () => props.onClose?.(),
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default OrganizeDownloadPanel
