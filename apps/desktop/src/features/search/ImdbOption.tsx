import { Checkbox, Field } from '@fluentui/react-components'

export function ImdbOption({
  value,
  label,
  hint,
  change,
}: {
  value: boolean
  label: string
  hint: string
  change: (value: boolean) => void
}) {
  return (
    <Field className="full-width" hint={hint}>
      <Checkbox label={label} checked={value} onChange={(_, { checked }) => change(checked === true)} />
    </Field>
  )
}
