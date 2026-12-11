import { Button, Checkbox, Field, Input, type InputProps, Select } from '@fluentui/react-components'
import { DeleteRegular } from '@fluentui/react-icons'
import { type ReactNode, useState } from 'react'
import { CategoryPicker } from '@/features/classification/CategoryPicker'
import type { ReleaseMatchField, ReleaseRule, ReleaseRuleGroup } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'

export type Translate = (key: TranslationKey, values?: Record<string, string>) => string

export function TextField({
  label,
  change,
  ...props
}: Omit<InputProps, 'onChange'> & {
  label: string
  change: (value: string) => void
}) {
  return (
    <Field label={label} required={props.required}>
      <Input {...props} onChange={(_, data) => change(data.value)} />
    </Field>
  )
}

export function MediaField({
  value,
  emptyLabel,
  change,
  t,
}: {
  value: string | null
  emptyLabel: string
  change: (value: string | null) => void
  t: Translate
}) {
  return (
    <Field label={t('workflowMediaType')}>
      <Select value={value ?? ''} onChange={(_, data) => change(data.value || null)}>
        <option value="">{emptyLabel}</option>
        <option value="movie">{t('movies')}</option>
        <option value="tv">{t('tv')}</option>
      </Select>
    </Field>
  )
}

export function CodesField({
  label,
  value,
  change,
  placeholder,
  maxLength = 320,
}: {
  label: string
  value: string[]
  change: (values: string[]) => void
  placeholder: string
  maxLength?: number
}) {
  const [editing, setEditing] = useState<string>()
  return (
    <Field label={label}>
      <Input
        value={editing ?? value.join(', ')}
        placeholder={placeholder}
        maxLength={maxLength}
        spellCheck={false}
        onBlur={() => setEditing(undefined)}
        onChange={(_, data) => {
          setEditing(data.value)
          change(data.value.split(/[,\s]+/).filter(Boolean))
        }}
      />
    </Field>
  )
}

const fieldChoices = ['title', 'description', 'labels'] as const satisfies readonly ReleaseMatchField[]
const numberFields = {
  min_seeders: 'minSeeders',
  min_size_mib: 'ruleMinSize',
  max_size_mib: 'ruleMaxSize',
  min_age_minutes: 'ruleMinAge',
  max_age_minutes: 'ruleMaxAge',
  download_volume_factor: 'ruleFactor',
} satisfies Partial<Record<keyof ReleaseRule, TranslationKey>>

export function RuleFields({
  rule,
  change,
  t,
}: {
  rule: ReleaseRule
  change: (rule: ReleaseRule) => void
  t: Translate
}) {
  return (
    <>
      <div className="rule-form-grid">
        <TextField
          label={t('required')}
          value={rule.required}
          change={(required) => change({ ...rule, required })}
          maxLength={4000}
          spellCheck={false}
        />
        <TextField
          label={t('excluded')}
          value={rule.excluded}
          change={(excluded) => change({ ...rule, excluded })}
          maxLength={4000}
          spellCheck={false}
        />
      </div>
      <fieldset className="rule-checks">
        <legend>{t('ruleFields')}</legend>
        {fieldChoices.map((field) => (
          <Checkbox
            key={field}
            label={t(`ruleField_${field}`)}
            checked={rule.fields.includes(field)}
            onChange={(_, data) =>
              change({
                ...rule,
                fields: data.checked ? [...rule.fields, field] : rule.fields.filter((item) => item !== field),
              })
            }
          />
        ))}
      </fieldset>
      <p className="rule-hint">{t('ruleFieldsHint')}</p>
      <div className="rule-form-grid">
        {(Object.keys(numberFields) as (keyof typeof numberFields)[]).map((field) => (
          <TextField
            key={field}
            label={t(numberFields[field])}
            type="number"
            min={0}
            max={field === 'min_seeders' ? 4294967295 : field === 'download_volume_factor' ? 100 : 1000000000}
            step={
              field === 'min_size_mib' || field === 'max_size_mib' || field === 'download_volume_factor' ? 'any' : 1
            }
            value={String(rule[field] ?? '')}
            required={field === 'min_seeders'}
            change={(value) => change({ ...rule, [field]: value === '' ? null : Number(value) })}
          />
        ))}
        <CodesField
          label={t('ruleLanguages')}
          value={rule.original_languages ?? []}
          change={(original_languages) => change({ ...rule, original_languages })}
          placeholder="zh, cn"
        />
        <CodesField
          label={t('ruleCountries')}
          value={rule.origin_countries ?? []}
          change={(origin_countries) => change({ ...rule, origin_countries })}
          placeholder="CN, HK"
        />
      </div>
      <p className="rule-hint">
        {t('ruleSizeHint')} {t('ruleFactsHint')}
      </p>
    </>
  )
}

export function GroupFields({
  group,
  change,
  t,
}: {
  group: ReleaseRuleGroup
  change: (value: ReleaseRuleGroup) => void
  t: Translate
}) {
  return (
    <>
      <TextField
        label={t('ruleExpression')}
        value={group.expression}
        change={(expression) => change({ ...group, expression })}
        required
        maxLength={4096}
        spellCheck={false}
      />
      <div className="rule-form-grid">
        <MediaField
          value={group.media_kind}
          emptyLabel={t('workflowAnyType')}
          t={t}
          change={(media_kind) => change({ ...group, media_kind, category_id: media_kind ? group.category_id : null })}
        />
        <CategoryPicker
          value={group.category_id}
          change={(category_id) => change({ ...group, category_id })}
          kind={group.media_kind ?? undefined}
          label={t('ruleCategory')}
          emptyLabel={t('ruleAnyCategory')}
          hint={t('ruleCategoryHint')}
          disabled={!group.media_kind}
          t={t}
        />
      </div>
    </>
  )
}

export function RuleRow<T extends { id: string; name: string }>({
  item,
  detail,
  open,
  change,
  remove,
  children,
  t,
}: {
  item: T
  detail?: string
  open: boolean
  change: (item: T) => void
  remove: () => void
  children: ReactNode
  t: Translate
}) {
  const [expanded, setExpanded] = useState(open)
  return (
    <details className="rule-card" open={expanded} onToggle={(event) => setExpanded(event.currentTarget.open)}>
      <summary>
        <span>{item.name || item.id}</span>
        {item.id && <code>{item.id}</code>}
        {detail && <span className="rule-summary-detail">{detail}</span>}
      </summary>
      <div className="rule-editor">
        <div className="rule-form-grid">
          <TextField
            label={t('ruleId')}
            value={item.id}
            change={(id) => change({ ...item, id })}
            required
            maxLength={64}
            pattern="[A-Za-z0-9_\-]+"
            spellCheck={false}
          />
          <TextField
            label={t('ruleName')}
            value={item.name}
            change={(name) => change({ ...item, name })}
            required
            maxLength={128}
          />
        </div>
        {children}
        <div>
          <Button type="button" appearance="subtle" icon={<DeleteRegular />} onClick={remove}>
            {t('remove')}
          </Button>
        </div>
      </div>
    </details>
  )
}
