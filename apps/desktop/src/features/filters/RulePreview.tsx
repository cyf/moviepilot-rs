import { Button, Checkbox, Field, Textarea } from '@fluentui/react-components'
import { BeakerRegular } from '@fluentui/react-icons'
import { useLayoutEffect, useRef, useState } from 'react'
import { CategoryPicker } from '@/features/classification/CategoryPicker'
import { api, errorMessage } from '@/shared/api/client'
import type { ReleaseRuleCatalog, ReleaseRuleDecision } from '@/shared/api/generated'
import { MediaField, TextField, type Translate } from './RuleFields'

const example = {
  title: 'Example.2026.1080p.WEB-DL',
  description: '',
  labels: '',
  size: '1024',
  seeders: '10',
  publishedAt: '',
  expiresAt: '',
  factor: '',
  language: '',
  countries: '',
  kind: 'movie' as string | null,
  categoryId: null as string | null,
}

export function RulePreview({
  catalog,
  disabled,
  t,
}: {
  catalog: ReleaseRuleCatalog
  disabled: boolean
  t: Translate
}) {
  const [sample, setSample] = useState(example)
  const [selection, setSelection] = useState<string[]>([])
  const [result, setResult] = useState<ReleaseRuleDecision>()
  const [failure, setFailure] = useState<unknown>()
  const [busy, setBusy] = useState(false)
  const generation = useRef(0)
  const groupIds = selection.filter((id) => catalog.groups.some((group) => group.id === id))

  useLayoutEffect(() => {
    generation.current++
    setResult(undefined)
    setFailure(undefined)
    setBusy(false)
    return () => {
      generation.current++
    }
  }, [catalog, sample, selection])

  function update<K extends keyof typeof example>(key: K, value: (typeof example)[K]) {
    setSample((current) => ({ ...current, [key]: value }))
  }

  async function test() {
    const current = ++generation.current
    setBusy(true)
    setResult(undefined)
    setFailure(undefined)
    try {
      const decision = await api({
        type: 'preview_release_rules',
        args: {
          request: {
            catalog,
            group_ids: groupIds,
            media_kind: sample.kind,
            release: {
              title: sample.title,
              description: sample.description,
              labels: sample.labels
                .split('\n')
                .map((line) => line.trim())
                .filter(Boolean),
              size: Number(sample.size) * 1048576,
              seeders: Number(sample.seeders),
              attributes: {
                published_at: sample.publishedAt || null,
                promotion_expires_at: sample.expiresAt || null,
                download_volume_factor: sample.factor === '' ? null : Number(sample.factor),
              },
              original_language: sample.language || null,
              origin_countries: sample.countries.split(/[,\s]+/).filter(Boolean),
              category_id: sample.categoryId,
              evaluated_at: null,
            },
          },
        },
      })
      if (current === generation.current) setResult(decision)
    } catch (error) {
      if (current === generation.current) setFailure(error)
    } finally {
      if (current === generation.current) setBusy(false)
    }
  }

  return (
    <details className="rule-preview">
      <summary>{t('rulePreview')}</summary>
      <form
        className="rule-editor"
        onSubmit={(event) => {
          event.preventDefault()
          if (!busy && !disabled) void test()
        }}
        onInvalid={(event) => {
          const advanced = (event.target as HTMLElement).closest<HTMLDetailsElement>('details.rule-advanced')
          if (advanced) advanced.open = true
        }}
      >
        <p className="rule-hint">{t('rulePreviewHint')}</p>
        {catalog.groups.length > 0 && (
          <fieldset className="rule-checks">
            <legend>{t('ruleGroups')}</legend>
            {catalog.groups.map((group, index) => (
              <Checkbox
                key={`${group.id}-${index}`}
                label={group.name}
                checked={groupIds.includes(group.id)}
                onChange={(_, data) =>
                  setSelection(data.checked ? [...groupIds, group.id] : groupIds.filter((id) => id !== group.id))
                }
              />
            ))}
            {groupIds.length > 1 && (
              <p className="rule-order">
                {groupIds.map((id) => catalog.groups.find((group) => group.id === id)?.name || id).join(' → ')}
              </p>
            )}
          </fieldset>
        )}
        <div className="rule-form-grid">
          <TextField
            label={t('releaseTextSampleTitle')}
            value={sample.title}
            change={(value) => update('title', value)}
          />
          <TextField
            label={t('releaseTextSampleDescription')}
            value={sample.description}
            change={(value) => update('description', value)}
          />
          <Field label={t('releaseTextSampleLabels')}>
            <Textarea value={sample.labels} rows={2} onChange={(_, data) => update('labels', data.value)} />
          </Field>
          <MediaField
            value={sample.kind}
            emptyLabel={t('ruleUnknownMedia')}
            t={t}
            change={(kind) => setSample((current) => ({ ...current, kind, categoryId: null }))}
          />
          <TextField
            label={t('ruleSampleSize')}
            type="number"
            min={0}
            step="any"
            value={sample.size}
            change={(value) => update('size', value)}
          />
          <TextField
            label={t('ruleSampleSeeders')}
            type="number"
            min={0}
            value={sample.seeders}
            change={(value) => update('seeders', value)}
          />
        </div>
        <details className="rule-advanced">
          <summary>{t('ruleAdvancedSample')}</summary>
          <div className="rule-form-grid">
            <TextField
              label={t('rulePublishedAt')}
              value={sample.publishedAt}
              placeholder="2026-10-22T08:00:00+08:00"
              spellCheck={false}
              change={(value) => update('publishedAt', value)}
            />
            <TextField
              label={t('rulePromotionExpiresAt')}
              value={sample.expiresAt}
              placeholder="2026-10-23T08:00:00+08:00"
              spellCheck={false}
              change={(value) => update('expiresAt', value)}
            />
            <TextField
              label={t('ruleFactor')}
              type="number"
              min={0}
              max={100}
              step="any"
              value={sample.factor}
              change={(value) => update('factor', value)}
            />
            <TextField
              label={t('ruleOriginalLanguage')}
              value={sample.language}
              maxLength={8}
              placeholder="zh"
              change={(value) => update('language', value)}
            />
            <TextField
              label={t('ruleOriginCountries')}
              value={sample.countries}
              maxLength={64}
              placeholder="CN, HK"
              spellCheck={false}
              change={(value) => update('countries', value)}
            />
            <CategoryPicker
              value={sample.categoryId}
              change={(value) => update('categoryId', value)}
              kind={sample.kind ?? undefined}
              label={t('ruleSampleCategory')}
              emptyLabel={t('ruleNoCategory')}
              hint={t('ruleSampleCategoryHint')}
              disabled={!sample.kind}
              t={t}
            />
          </div>
          <p className="rule-hint">{t('ruleSampleFactsHint')}</p>
        </details>
        <div>
          <Button type="submit" icon={<BeakerRegular />} disabled={busy || disabled}>
            {t(busy ? 'working' : 'ruleTest')}
          </Button>
        </div>
        {!!failure && (
          <p role="alert" className="error-banner">
            {errorMessage(failure)}
          </p>
        )}
        {result && (
          <output className="rule-decision" aria-live="polite">
            <strong>{t(result.matches ? 'ruleAccepted' : 'ruleRejected')}</strong>
            {result.priority && (
              <span>
                {t('rulePriority')} · {result.priority.score}
              </span>
            )}
            {result.groups.length > 0 && (
              <ul>
                {result.groups.map((group) => {
                  const name = catalog.groups.find((value) => value.id === group.group_id)?.name ?? group.group_id
                  const outcome = !group.applied
                    ? t('ruleSkipped')
                    : group.level
                      ? t('ruleLevel', { level: String(group.level) })
                      : t('ruleRejected')
                  return (
                    <li key={group.group_id}>
                      {name} · {outcome}
                    </li>
                  )
                })}
              </ul>
            )}
          </output>
        )}
      </form>
    </details>
  )
}
