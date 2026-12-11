import { createElement } from 'react'
import type { TextMatchMode } from '@/shared/api/generated'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { ReleaseTextEditor } from './ReleaseTextEditor'

const ReleaseTextFilter = component<
  { mode?: TextMatchMode; onModeChange?: (value: TextMatchMode) => void } & {
    required?: string
    onRequiredChange?: (value: string) => void
  } & { excluded?: string; onExcludedChange?: (value: string) => void }
>((_scope, props) => {
  const mode = controlled<TextMatchMode>(
    () => props.mode,
    (value) => props.onModeChange?.(value),
    'terms',
  )
  const required = controlled<string>(
    () => props.required,
    (value) => props.onRequiredChange?.(value),
    '',
  )
  const excluded = controlled<string>(
    () => props.excluded,
    (value) => props.onExcludedChange?.(value),
    '',
  )
  const { t } = desktopStrings()
  const renderContent = () =>
    createElement(ReleaseTextEditor, {
      mode: mode.value,
      required: required.value,
      excluded: excluded.value,
      changeMode: (value) => {
        mode.value = value
      },
      changeRequired: (value) => {
        required.value = value
      },
      changeExcluded: (value) => {
        excluded.value = value
      },
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default ReleaseTextFilter
