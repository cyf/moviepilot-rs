import { Field, Input, Select } from '@fluentui/react-components'
import { useState } from 'react'
import type { TranslationKey } from '@/shared/i18n'
import './editor-fields.css'

export function ScheduleFields({
  value,
  systemHours,
  change,
  t,
}: {
  value: number | null
  systemHours?: number
  change: (value: number | null) => void
  t: (key: TranslationKey, named?: Record<string, number>) => string
}) {
  const [unit, setUnit] = useState<'minutes' | 'hours'>(() =>
    value != null && (value < 60 || value % 60 !== 0) ? 'minutes' : 'hours',
  )
  const hours = unit === 'hours'
  const factor = hours ? 60 : 1
  return (
    <div className="subscription-schedule">
      <Field
        label={t('subscriptionSchedule')}
        hint={value == null && systemHours ? t('subscriptionScheduleInherited', { hours: systemHours }) : undefined}
      >
        <Select
          value={value == null ? 'system' : 'custom'}
          onChange={(_, { value }) => {
            setUnit('hours')
            change(value === 'system' ? null : 24 * 60)
          }}
        >
          <option value="system">{t('subscriptionScheduleSystem')}</option>
          <option value="custom">{t('subscriptionScheduleCustom')}</option>
        </Select>
      </Field>
      {value != null && (
        <div className="form-grid">
          <Field label={t('subscriptionScheduleValue')} required>
            <Input
              type="number"
              min={hours ? 1 : 5}
              max={hours ? 8760 : 525600}
              step={1}
              value={value ? String(value / factor) : ''}
              onChange={(_, { value }) => change(Number(value) * factor)}
            />
          </Field>
          <Field label={t('subscriptionScheduleUnit')}>
            <Select
              value={unit}
              onChange={(_, data) => {
                if (data.value === 'hours') {
                  setUnit('hours')
                  change(Math.max(1, Math.ceil(value / 60)) * 60)
                } else {
                  setUnit('minutes')
                }
              }}
            >
              <option value="hours">{t('subscriptionScheduleHours')}</option>
              <option value="minutes">{t('subscriptionScheduleMinutes')}</option>
            </Select>
          </Field>
        </div>
      )}
      <small>{t('subscriptionScheduleHint')}</small>
    </div>
  )
}
