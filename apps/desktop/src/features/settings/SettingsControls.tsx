import { Button, Checkbox, Spinner } from '@fluentui/react-components'
import { CheckmarkRegular } from '@fluentui/react-icons'
import { useTranslation } from '@/shared/i18n/useTranslation'
import './settings-controls.css'

export function SaveSettings({ saving }: { saving: boolean }) {
  const { t } = useTranslation()
  return (
    <Button
      type="submit"
      appearance="primary"
      className="settings-submit"
      disabled={saving}
      icon={saving ? <Spinner size="extra-tiny" /> : <CheckmarkRegular />}
    >
      {t(saving ? 'saving' : 'save')}
    </Button>
  )
}

export function MemoryCache({ value, change }: { value: boolean; change: (value: boolean) => void }) {
  const { t } = useTranslation()
  return (
    <div className="memory-cache">
      <Checkbox
        checked={value}
        label={t('memoryCache')}
        input={{ 'aria-describedby': 'memory-cache-hint' }}
        onChange={(_, { checked }) => change(checked === true)}
      />
      <p id="memory-cache-hint">{t('memoryCacheHint')}</p>
    </div>
  )
}
