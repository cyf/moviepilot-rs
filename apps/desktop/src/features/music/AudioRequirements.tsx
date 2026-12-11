import { Checkbox, Field, Input } from '@fluentui/react-components'
import type { MusicAudioPolicy } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import type { TranslateMusic } from './DetailControls'
import './audio-requirements.css'

const qualities = ['hires', 'lossless', 'lossy'] as const

export function AppliedAudioRequirements({
  policy,
  locale,
  t,
}: {
  policy: MusicAudioPolicy
  locale: string
  t: TranslateMusic
}) {
  const title = t('musicResourceAppliedPolicy')
  const unrestricted = t('musicResourceUnrestricted')
  const number = new Intl.NumberFormat(locale, { maximumFractionDigits: 3 })
  const facts = [
    [
      'musicResourceQualities',
      policy.qualities.map((value) => t(`musicResourceQuality_${value}`)).join(' · ') || unrestricted,
    ],
    ['musicResourceFormat', policy.format_pattern || unrestricted],
    [
      'musicResourceMinBitrate',
      policy.min_bitrate_bps == null ? unrestricted : `${number.format(policy.min_bitrate_bps / 1000)} kbps`,
    ],
    ['musicResourceMinDepth', policy.min_bit_depth ?? unrestricted],
    [
      'musicResourceMinSampleRate',
      policy.min_sample_rate_hz == null ? unrestricted : `${number.format(policy.min_sample_rate_hz / 1000)} kHz`,
    ],
  ] as const
  return (
    <section className="applied-audio" aria-label={title}>
      <h4>{title}</h4>
      <dl className="applied-audio-facts">
        {facts.map(([label, value]) => (
          <div key={label}>
            <dt>{t(label)}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
    </section>
  )
}
const minimums = [
  { key: 'min_bitrate_bps', label: 'musicResourceMinBitrate', scale: 1000, max: 4294967, step: 1 },
  { key: 'min_bit_depth', label: 'musicResourceMinDepth', scale: 1, max: 4294967295, step: 1 },
  { key: 'min_sample_rate_hz', label: 'musicResourceMinSampleRate', scale: 1000, max: 4294967.295, step: 0.001 },
] as const satisfies readonly {
  key: keyof MusicAudioPolicy
  label: TranslationKey
  scale: number
  max: number
  step: number
}[]

export function AudioRequirements({
  policy,
  disabled,
  update,
  t,
}: {
  policy: MusicAudioPolicy
  disabled?: boolean
  update: (patch: Partial<MusicAudioPolicy>) => void
  t: TranslateMusic
}) {
  return (
    <fieldset className="audio-requirements" disabled={disabled} aria-label={t('musicResourcePolicy')}>
      <legend>{t('musicResourcePolicy')}</legend>
      <fieldset className="audio-quality">
        <legend>{t('musicResourceQualities')}</legend>
        <div>
          {qualities.map((value) => (
            <Checkbox
              key={value}
              label={t(`musicResourceQuality_${value}`)}
              checked={policy.qualities.includes(value)}
              onChange={(_, { checked }) =>
                update({
                  qualities: qualities.filter((quality) =>
                    quality === value ? checked === true : policy.qualities.includes(quality),
                  ),
                })
              }
            />
          ))}
        </div>
        <p>{t('musicResourceQualityHint')}</p>
      </fieldset>
      <div className="audio-requirement-grid">
        <Field className="audio-codec" label={t('musicResourceFormat')} hint={t('musicResourceFormatHint')}>
          <Input
            value={policy.format_pattern ?? ''}
            maxLength={200}
            onChange={(_, { value }) => update({ format_pattern: value || null })}
          />
        </Field>
        {minimums.map(({ key, label, scale, max, step }) => {
          const minimum = policy[key]
          return (
            <Field key={key} label={t(label)}>
              <Input
                type="number"
                min={1}
                max={max}
                step={step}
                value={minimum == null ? '' : String(minimum / scale)}
                onChange={(event) => {
                  const value = event.currentTarget.valueAsNumber
                  update({ [key]: Number.isFinite(value) ? Math.round(value * scale) : null })
                }}
              />
            </Field>
          )
        })}
      </div>
    </fieldset>
  )
}
