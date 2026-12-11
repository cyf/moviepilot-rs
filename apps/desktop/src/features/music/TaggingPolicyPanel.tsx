import { createElement } from 'react'
import type { MusicTaggingCoverSource, MusicTagPolicy } from '@/shared/api/generated'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { TaggingFields } from './TaggingPolicy'

const TaggingPolicyPanel = component<
  { textPolicy: MusicTagPolicy; onTextPolicyChange?: (value: MusicTagPolicy) => void } & {
    coverPolicy: MusicTagPolicy
    onCoverPolicyChange?: (value: MusicTagPolicy) => void
  } & { coverSource: MusicTaggingCoverSource; onCoverSourceChange?: (value: MusicTaggingCoverSource) => void } & {
    coverPath: string
    onCoverPathChange?: (value: string) => void
  } & { coverUrl: string | null; coverValid: boolean; canPreview: boolean }
>((_scope, props) => {
  const textPolicy = controlled<MusicTagPolicy>(
    () => props.textPolicy,
    (value) => props.onTextPolicyChange?.(value),
    props.textPolicy,
  )
  const coverPolicy = controlled<MusicTagPolicy>(
    () => props.coverPolicy,
    (value) => props.onCoverPolicyChange?.(value),
    props.coverPolicy,
  )
  const coverSource = controlled<MusicTaggingCoverSource>(
    () => props.coverSource,
    (value) => props.onCoverSourceChange?.(value),
    props.coverSource,
  )
  const coverPath = controlled<string>(
    () => props.coverPath,
    (value) => props.onCoverPathChange?.(value),
    props.coverPath,
  )

  const { t, locale } = desktopStrings()

  const renderContent = () => {
    const language = locale.value
    return createElement(TaggingFields, {
      ...props,
      textPolicy: textPolicy.value,
      coverPolicy: coverPolicy.value,
      coverSource: coverSource.value,
      coverPath: coverPath.value,
      setText: (value) => {
        textPolicy.value = value
      },
      setCover: (value) => {
        coverPolicy.value = value
      },
      setSource: (value) => {
        coverSource.value = value
      },
      setPath: (value) => {
        coverPath.value = value
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default TaggingPolicyPanel
