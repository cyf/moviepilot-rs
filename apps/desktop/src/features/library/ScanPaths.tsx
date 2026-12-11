import { createElement } from 'react'
import type { PathMapping } from '@/shared/api/generated'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { ScanPathFields } from './ScanPathFields'

const ScanPaths = component<{ modelValue?: PathMapping[]; onModelValueChange?: (value: PathMapping[]) => void }>(
  (_scope, props) => {
    const paths = controlled<PathMapping[]>(
      () => props.modelValue,
      (value) => props.onModelValueChange?.(value),
      (() => [])(),
    )
    const { t } = desktopStrings()
    const renderContent = () =>
      createElement(ScanPathFields, {
        paths: paths.value,
        t,
        change: (value) => {
          paths.value = value
        },
      })
    return () => {
      return <div className={'shell-component'}>{renderContent()}</div>
    }
  },
)
export default ScanPaths
