import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { DownloadLink } from './DownloadLink'

const DownloadLinkPanel = component<
  { link: string; onLinkChange?: (value: string) => void } & {
    title: string
    onTitleChange?: (value: string) => void
  } & { busy: boolean } & { onReview?: (...args: []) => unknown }
>((_scope, props) => {
  const link = controlled<string>(
    () => props.link,
    (value) => props.onLinkChange?.(value),
    props.link,
  )
  const title = controlled<string>(
    () => props.title,
    (value) => props.onTitleChange?.(value),
    props.title,
  )

  const { t } = desktopStrings()

  const renderContent = () =>
    createElement(DownloadLink, {
      link: link.value,
      title: title.value,
      busy: props.busy,
      changeLink: (value) => {
        link.value = value
      },
      changeTitle: (value) => {
        title.value = value
      },
      review: () => props.onReview?.(),
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DownloadLinkPanel
