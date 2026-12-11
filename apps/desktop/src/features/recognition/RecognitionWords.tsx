import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { Words } from './Words'

const RecognitionWords = component<
  { modelValue: string[] | undefined; onModelValueChange?: (value: string[] | undefined) => void } & {
    releaseGroups?: string[] | undefined | undefined
    onReleaseGroupsChange?: (value: string[] | undefined | undefined) => void
  } & { global?: boolean }
>((_scope, props) => {
  const model = controlled<string[] | undefined>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    props.modelValue,
  )
  const releaseGroups = controlled<string[] | undefined | undefined>(
    () => props.releaseGroups,
    (value) => props.onReleaseGroupsChange?.(value),
    undefined,
  )

  const { t } = desktopStrings()
  const lines = (value: string) => (value ? value.split(/\r?\n/) : [])

  const renderContent = () =>
    createElement(Words, {
      words: (model.value ?? []).join('\n'),
      groups: (releaseGroups.value ?? []).join('\n'),
      global: props.global,
      updateWords: (text) => {
        model.value = lines(text)
      },
      updateGroups: (text) => {
        releaseGroups.value = lines(text)
      },
      t: (key, values) => t(key, values ?? {}),
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default RecognitionWords
