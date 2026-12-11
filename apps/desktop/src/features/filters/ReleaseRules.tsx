import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Spinner,
} from '@fluentui/react-components'
import { AddRegular, ArrowClockwiseRegular, SaveRegular } from '@fluentui/react-icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { ReleaseRule, ReleaseRuleCatalog, ReleaseRuleGroup } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { GroupFields, RuleFields, RuleRow, type Translate } from './RuleFields'
import { RulePreview } from './RulePreview'
import './release-rules.css'

type Row<T> = { key: string; value: T; open: boolean }
type Draft = { revision: string; rules: Row<ReleaseRule>[]; groups: Row<ReleaseRuleGroup>[] }
type Confirm = 'reload' | { section: 'rules' | 'groups'; key: string }

function rows<T extends { id: string }>(items: T[], previous: Row<T>[] = []): Row<T>[] {
  return items.map((value) => {
    const existing = previous.find((item) => item.value.id === value.id)
    return existing ? { ...existing, value } : { key: crypto.randomUUID(), value, open: false }
  })
}

export function ReleaseRules({ t, hasLabel }: { t: Translate; hasLabel: (key: string) => boolean }) {
  const [draft, setDraft] = useState<Draft>()
  const [builtins, setBuiltins] = useState<ReleaseRule[]>([])
  const [action, setAction] = useState<'load' | 'save'>()
  const [failure, setFailure] = useState<unknown>()
  const [saved, setSaved] = useState(false)
  const [confirm, setConfirm] = useState<Confirm>()
  const generation = useRef(0)
  const catalog = useMemo(
    (): ReleaseRuleCatalog | undefined =>
      draft && {
        revision: draft.revision,
        rules: draft.rules.map((item) => item.value),
        groups: draft.groups.map((item) => item.value),
      },
    [draft],
  )

  const load = useCallback(async () => {
    if (!desktop) return
    const current = ++generation.current
    setAction('load')
    setFailure(undefined)
    setSaved(false)
    try {
      const library = await api({ type: 'release_rule_library' })
      if (current !== generation.current || !library?.catalog) return
      setDraft({
        revision: library.catalog.revision,
        rules: rows(library.catalog.rules),
        groups: rows(library.catalog.groups),
      })
      setBuiltins(library.builtins)
    } catch (error) {
      if (current === generation.current) setFailure(error)
    } finally {
      if (current === generation.current) setAction(undefined)
    }
  }, [])

  useEffect(() => {
    void load()
    return () => {
      generation.current++
    }
  }, [load])

  async function save() {
    if (!catalog || action) return
    const current = ++generation.current
    setAction('save')
    setFailure(undefined)
    setSaved(false)
    try {
      const result = await api({ type: 'save_release_rule_catalog', args: { catalog } })
      if (current !== generation.current) return
      setDraft((previous) => ({
        revision: result.revision,
        rules: rows(result.rules, previous?.rules),
        groups: rows(result.groups, previous?.groups),
      }))
      setSaved(true)
    } catch (error) {
      if (current === generation.current) setFailure(error)
    } finally {
      if (current === generation.current) setAction(undefined)
    }
  }

  function changeDraft(update: (value: Draft) => Draft) {
    setSaved(false)
    setDraft((current) => current && update(current))
  }

  function addRule() {
    const key = crypto.randomUUID()
    const value: ReleaseRule = {
      id: `rule-${key.slice(0, 8)}`,
      name: t('ruleNew'),
      required: '',
      excluded: '',
      fields: [],
      min_seeders: 0,
      min_size_mib: null,
      max_size_mib: null,
      min_age_minutes: null,
      max_age_minutes: null,
      download_volume_factor: null,
      original_languages: [],
      origin_countries: [],
    }
    changeDraft((current) => ({ ...current, rules: [...current.rules, { key, value, open: true }] }))
  }

  function addGroup() {
    const key = crypto.randomUUID()
    const value: ReleaseRuleGroup = {
      id: `group-${key.slice(0, 8)}`,
      name: t('ruleNewGroup'),
      expression: '1080P > 4K',
      media_kind: null,
      category_id: null,
    }
    changeDraft((current) => ({ ...current, groups: [...current.groups, { key, value, open: true }] }))
  }

  const reload = confirm === 'reload'
  const currentBuiltins = builtins.filter((rule) => !draft?.rules.some(({ value }) => value.id === rule.id))
  return (
    <section className="settings-section release-rules-panel" aria-labelledby="release-rules-heading">
      <form
        onSubmit={(event) => {
          event.preventDefault()
          void save()
        }}
        onInvalid={(event) => {
          const target = event.target as HTMLElement
          const row = target.closest('details')
          if (row) row.open = true
        }}
      >
        <div className="rule-heading">
          <h2 id="release-rules-heading">{t('releaseRules')}</h2>
          <div className="rule-actions">
            <Button
              type="button"
              appearance="subtle"
              icon={<ArrowClockwiseRegular />}
              disabled={!!action || !desktop}
              onClick={() => (draft ? setConfirm('reload') : void load())}
            >
              {t('refresh')}
            </Button>
            {draft && (
              <Button type="submit" icon={<SaveRegular />} disabled={!!action}>
                {t('ruleSave')}
              </Button>
            )}
          </div>
        </div>
        {!!failure && (
          <p className="error-banner" role="alert">
            {errorMessage(failure)}
          </p>
        )}
        {saved && (
          <p className="rule-feedback" role="status">
            {t('ruleSaved')}
          </p>
        )}
        {!draft && action === 'load' && <Spinner size="tiny" label={t('loading')} />}
        {draft && (
          <fieldset className="rule-catalog" disabled={!!action}>
            <div className="rule-section">
              <div className="rule-heading">
                <h3>{t('ruleCustom')}</h3>
                <Button type="button" icon={<AddRegular />} disabled={draft.rules.length >= 64} onClick={addRule}>
                  {t('ruleAdd')}
                </Button>
              </div>
              {!draft.rules.length && <p className="rule-hint">{t('ruleNoCustom')}</p>}
              {draft.rules.map(({ key, value, open }) => {
                const change = (value: ReleaseRule) =>
                  changeDraft((current) => ({
                    ...current,
                    rules: current.rules.map((row) => (row.key === key ? { ...row, value } : row)),
                  }))
                return (
                  <RuleRow
                    key={key}
                    item={value}
                    detail={value.required}
                    open={open}
                    change={change}
                    remove={() => setConfirm({ section: 'rules', key })}
                    t={t}
                  >
                    <RuleFields rule={value} change={change} t={t} />
                  </RuleRow>
                )
              })}
              <details className="rule-builtin-details">
                <summary>{t('ruleBuiltins')}</summary>
                <p className="rule-hint">{t('ruleBuiltinsHint')}</p>
                <dl className="rule-builtins">
                  {currentBuiltins.map((rule) => {
                    const key = `ruleBuiltin_${rule.id}` as TranslationKey
                    return (
                      <div key={rule.id}>
                        <dt>
                          <code>{rule.id}</code>
                        </dt>
                        <dd>
                          <span>{hasLabel(key) ? t(key) : rule.name}</span>
                          {rule.required && <code>{rule.required}</code>}
                          {rule.excluded && (
                            <span>
                              {t('excluded')} · <code>{rule.excluded}</code>
                            </span>
                          )}
                          {rule.download_volume_factor != null && (
                            <span>
                              {t('ruleFactor')} · {rule.download_volume_factor}
                            </span>
                          )}
                          {!!rule.original_languages?.length && (
                            <span>
                              {t('ruleLanguages')} · {rule.original_languages.join(', ')}
                            </span>
                          )}
                          {!!rule.origin_countries?.length && (
                            <span>
                              {t('ruleCountries')} · {rule.origin_countries.join(', ')}
                            </span>
                          )}
                        </dd>
                      </div>
                    )
                  })}
                </dl>
              </details>
            </div>
            <div className="rule-section">
              <div className="rule-heading">
                <h3>{t('ruleGroups')}</h3>
                <Button type="button" icon={<AddRegular />} disabled={draft.groups.length >= 32} onClick={addGroup}>
                  {t('ruleAddGroup')}
                </Button>
              </div>
              <p className="rule-hint">{t('ruleExpressionHint')}</p>
              {draft.groups.map(({ key, value, open }) => {
                const change = (value: ReleaseRuleGroup) =>
                  changeDraft((current) => ({
                    ...current,
                    groups: current.groups.map((row) => (row.key === key ? { ...row, value } : row)),
                  }))
                return (
                  <RuleRow
                    key={key}
                    item={value}
                    detail={value.expression}
                    open={open}
                    change={change}
                    remove={() => setConfirm({ section: 'groups', key })}
                    t={t}
                  >
                    <GroupFields group={value} change={change} t={t} />
                  </RuleRow>
                )
              })}
            </div>
          </fieldset>
        )}
      </form>
      {catalog && <RulePreview catalog={catalog} disabled={!!action} t={t} />}
      <Dialog
        open={!!confirm}
        modalType="alert"
        onOpenChange={(_, data) => {
          if (!data.open) setConfirm(undefined)
        }}
      >
        <DialogSurface>
          <DialogBody>
            <DialogTitle>{t(reload ? 'refresh' : 'remove')}</DialogTitle>
            <DialogContent>{t(reload ? 'ruleReloadConfirm' : 'ruleDeleteConfirm')}</DialogContent>
            <DialogActions>
              <Button onClick={() => setConfirm(undefined)}>{t('cancel')}</Button>
              <Button
                appearance="primary"
                onClick={() => {
                  if (!confirm) return
                  setConfirm(undefined)
                  if (confirm === 'reload') void load()
                  else if (confirm.section === 'rules')
                    changeDraft((current) => ({
                      ...current,
                      rules: current.rules.filter((row) => row.key !== confirm.key),
                    }))
                  else
                    changeDraft((current) => ({
                      ...current,
                      groups: current.groups.filter((row) => row.key !== confirm.key),
                    }))
                }}
              >
                {t(reload ? 'refresh' : 'remove')}
              </Button>
            </DialogActions>
          </DialogBody>
        </DialogSurface>
      </Dialog>
    </section>
  )
}
