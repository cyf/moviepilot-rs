import { createElement } from 'react'
import type { MusicAudioPolicy } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { AppliedAudioRequirements, AudioRequirements } from './AudioRequirements'
import type { TranslateMusic } from './DetailControls'

const MusicResourcePolicy = component<
  { modelValue: MusicAudioPolicy; disabled?: boolean; readonly?: boolean } & {
    onModelValueChange?: (...args: [value: MusicAudioPolicy]) => unknown
  }
>((_scope, props) => {
  const { t, locale } = desktopStrings()
  const renderContent = () => {
    const language = locale.value
    const translate: TranslateMusic = (key, params = {}) => t(key, params, { locale: language })
    if (props.readonly)
      return createElement(AppliedAudioRequirements, { policy: props.modelValue, locale: language, t: translate })
    return createElement(AudioRequirements, {
      policy: { ...props.modelValue },
      disabled: props.disabled,
      update: (patch) => props.onModelValueChange?.({ ...props.modelValue, ...patch }),
      t: translate,
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default MusicResourcePolicy
