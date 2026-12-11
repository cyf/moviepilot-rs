import { Button, Slider } from '@fluentui/react-components'
import { ArrowResetRegular } from '@fluentui/react-icons'
import { useId } from 'react'
import { defaultHue, maxHue, minHue, normalizeHue } from '@/shared/appearance'
import './hue-picker.css'

export function HuePicker({
  value,
  onChange,
  label,
  resetLabel,
  autoFocus = false,
  controlId,
}: {
  value: number
  onChange: (hue: number) => void
  label: string
  resetLabel: string
  autoFocus?: boolean
  controlId?: string
}) {
  const generatedId = useId()
  const id = controlId ?? generatedId
  const hue = normalizeHue(value)
  const controls = (
    <>
      <output className="theme-color-value" htmlFor={id}>
        {hue}°
      </output>
      <Button
        appearance="subtle"
        className="theme-color-reset"
        size="small"
        icon={<ArrowResetRegular />}
        aria-label={resetLabel}
        title={resetLabel}
        disabled={hue === defaultHue}
        onClick={() => onChange(defaultHue)}
      />
    </>
  )
  return (
    <div className={controlId ? 'theme-color-picker theme-color-inline' : 'theme-color-picker'}>
      {!controlId && (
        <div className="hue-label">
          <label htmlFor={id}>{label}</label>
          {controls}
        </div>
      )}
      <div className="theme-color-track">
        <div className="hue-colors" aria-hidden="true">
          {Array.from({ length: 24 }, (_, index) => (
            <span key={index * 15} style={{ backgroundColor: `oklch(0.72 0.16 ${index * 15})` }} />
          ))}
        </div>
        <Slider
          id={id}
          min={minHue}
          max={maxHue}
          step={1}
          value={hue}
          input={{ className: 'theme-color-slider' }}
          autoFocus={autoFocus}
          onChange={(_, data) => onChange(data.value)}
        />
      </div>
      {controlId && controls}
    </div>
  )
}
