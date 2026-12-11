import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { AcquireReview } from './AcquireControls'

const AcquireReviewActions = component<
  { recording?: boolean; needsConsent: boolean; busy: boolean; canSubmit: boolean } & {
    modelValue: boolean
    onModelValueChange?: (value: boolean) => void
  } & { onSubmit?: (...args: []) => unknown }
>((_scope, props) => {
  const consent = controlled<boolean>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    props.modelValue,
  )

  const { t, locale } = desktopStrings()

  const renderContent = () => {
    const language = locale.value
    return createElement(AcquireReview, {
      ...props,
      recording: !!props.recording,
      consent: consent.value,
      consentChanged: (value) => {
        consent.value = value
      },
      submit: () => props.onSubmit?.(),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default AcquireReviewActions
