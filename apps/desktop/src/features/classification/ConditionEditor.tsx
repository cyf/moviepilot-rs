import type {
  ClassificationCondition,
  ClassificationFieldDefinition,
  ClassificationOperator,
} from '@/shared/api/generated'
import { optionValue } from '@/shared/form-controls'
import { fieldKey } from './facts'
import './ConditionEditor.css'
import { component, controlled, derived, desktopStrings } from '@/shared/controller'

const ConditionEditor = component<
  { modelValue: ClassificationCondition; onModelValueChange?: (value: ClassificationCondition) => void } & {
    fields: ClassificationFieldDefinition[]
    depth?: number
  }
>((scope, props) => {
  const model = controlled<ClassificationCondition>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    props.modelValue,
  )

  const { t } = desktopStrings()
  const leaf = (): ClassificationCondition => ({ kind: 'compare', field: 'media.year', operator: 'gte', value: 2020 })
  function changeKind(value: string) {
    model.value =
      value === 'not'
        ? { kind: 'not', condition: leaf() }
        : value === 'all' || value === 'any'
          ? { kind: value, conditions: [leaf()] }
          : leaf()
  }
  const definition = derived(() => {
    const node = model.value
    return node.kind === 'compare' ? props.fields.find((f) => f.id === node.field) : undefined
  })
  const noValue = derived(
    () =>
      model.value.kind === 'compare' && ['exists', 'not_exists', 'is_true', 'is_false'].includes(model.value.operator),
  )
  const multiple = derived(
    () =>
      model.value.kind === 'compare' &&
      (definition.value?.value_type === 'string_list' || ['in', 'not_in', 'between'].includes(model.value.operator)),
  )
  const text = derived({
    get: () =>
      model.value.kind === 'compare'
        ? Array.isArray(model.value.value)
          ? model.value.value.join('\n')
          : String(model.value.value ?? '')
        : '',
    set: (value) => {
      if (model.value.kind !== 'compare') return
      const convert = (s: string) => (definition.value?.value_type === 'number' ? (s.trim() ? Number(s) : null) : s)
      model.value.value = multiple.value ? value.split(/\r?\n/).map(convert) : convert(value)
    },
  })
  function resetValue() {
    if (model.value.kind !== 'compare') return
    model.value.value = noValue.value
      ? null
      : multiple.value
        ? []
        : definition.value?.value_type === 'number'
          ? 0
          : definition.value?.value_type === 'boolean'
            ? false
            : ''
  }
  function changeField(value: string) {
    if (model.value.kind !== 'compare') return
    const field = props.fields.find((f) => f.id === value)
    if (!field) return
    model.value.field = field.id
    model.value.operator = field.operators[0]
    resetValue()
  }
  function changeOperator(value: string) {
    if (model.value.kind === 'compare') {
      model.value.operator = value as ClassificationOperator
      resetValue()
    }
  }
  return () => {
    const renderedModel = model.value
    const renderedFields = props.fields
    const renderedDefinition = definition.value
    const renderedNoValue = noValue.value
    const renderedMultiple = multiple.value
    const renderedText = text.value
    const renderedDepth = props.depth
    return (
      <fieldset className={'classification-condition'} data-screen-condition-editor={''}>
        <legend data-screen-condition-editor={''}>{t('classificationCondition')}</legend>
        <label data-screen-condition-editor={''}>
          {t('classificationCondition')}
          <select
            value={renderedModel.kind}
            onChange={($event) => {
              changeKind(($event.target as HTMLSelectElement).value)
            }}
            data-screen-condition-editor={''}
          >
            <option value={'compare'} data-screen-condition-editor={''}>
              {t('classificationCompare')}
            </option>
            <option value={'all'} data-screen-condition-editor={''}>
              {t('classificationAll')}
            </option>
            <option value={'any'} data-screen-condition-editor={''}>
              {t('classificationAny')}
            </option>
            <option value={'not'} data-screen-condition-editor={''}>
              {t('classificationNot')}
            </option>
          </select>
        </label>
        {renderedModel.kind === 'compare' ? (
          <>
            <div className={'form-grid'} data-screen-condition-editor={''}>
              <label data-screen-condition-editor={''}>
                {t('classificationField')}
                <select
                  value={renderedModel.field}
                  onChange={($event) => {
                    changeField(($event.target as HTMLSelectElement).value)
                  }}
                  data-screen-condition-editor={''}
                >
                  {renderedFields.map((field) => (
                    <option key={field.id} data-screen-condition-editor={''} {...optionValue(field.id)}>
                      {t(fieldKey(field.id))}
                    </option>
                  ))}
                </select>
              </label>
              <label data-screen-condition-editor={''}>
                {t('classificationOperator')}
                <select
                  value={renderedModel.operator}
                  onChange={($event) => {
                    changeOperator(($event.target as HTMLSelectElement).value)
                  }}
                  data-screen-condition-editor={''}
                >
                  {(renderedDefinition?.operators ?? []).map((operator) => (
                    <option key={operator} data-screen-condition-editor={''} {...optionValue(operator)}>
                      {t(`classificationOp_${operator}`)}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            {!renderedNoValue && renderedDefinition?.value_type === 'boolean' ? (
              <label className={'checkbox-label'} data-screen-condition-editor={''}>
                <input
                  type={'checkbox'}
                  data-screen-condition-editor={''}
                  checked={!!renderedModel.value}
                  onChange={($event) => {
                    renderedModel.value = $event.currentTarget.checked
                  }}
                />
                {t('classificationValue')}
              </label>
            ) : !renderedNoValue ? (
              <label htmlFor={scope.id} data-screen-condition-editor={''}>
                {t(renderedMultiple ? 'classificationListValue' : 'classificationValue')}
                {renderedMultiple ? (
                  <textarea
                    id={scope.id}
                    rows={3}
                    maxLength={16000}
                    data-screen-condition-editor={''}
                    value={renderedText ?? ''}
                    onChange={($event) => {
                      text.value = $event.currentTarget.value
                    }}
                  />
                ) : (
                  <input
                    id={scope.id}
                    type={renderedDefinition?.value_type === 'number' ? 'number' : 'text'}
                    step={renderedDefinition?.value_type === 'number' ? 'any' : undefined}
                    maxLength={200}
                    data-screen-condition-editor={''}
                    value={renderedText ?? ''}
                    onChange={($event) => {
                      text.value = $event.currentTarget.value
                    }}
                  />
                )}
              </label>
            ) : null}
          </>
        ) : renderedModel.kind === 'not' && (renderedDepth ?? 0) < 12 ? (
          <ConditionEditor
            fields={renderedFields}
            depth={(renderedDepth ?? 0) + 1}
            modelValue={renderedModel.condition}
            onModelValueChange={(value) => {
              renderedModel.condition = value
            }}
          />
        ) : renderedModel.kind === 'all' || renderedModel.kind === 'any' ? (
          (renderedDepth ?? 0) < 12 ? (
            <>
              {renderedModel.conditions.map((_, index) => (
                <div key={index} className={'classification-child'} data-screen-condition-editor={''}>
                  <ConditionEditor
                    fields={renderedFields}
                    depth={(renderedDepth ?? 0) + 1}
                    modelValue={renderedModel.conditions[index]}
                    onModelValueChange={(value) => {
                      renderedModel.conditions[index] = value
                    }}
                  />
                  <button
                    type={'button'}
                    onClick={() => {
                      renderedModel.conditions.splice(index, 1)
                    }}
                    className={'text-button danger'}
                    data-screen-condition-editor={''}
                  >
                    {t('remove')}
                  </button>
                </div>
              ))}
              <button
                type={'button'}
                disabled={renderedModel.conditions.length >= 64}
                onClick={() => {
                  renderedModel.conditions.push(leaf())
                }}
                className={'button secondary'}
                data-screen-condition-editor={''}
              >
                {t('classificationAddCondition')}
              </button>
            </>
          ) : null
        ) : null}
      </fieldset>
    )
  }
})
export default ConditionEditor
