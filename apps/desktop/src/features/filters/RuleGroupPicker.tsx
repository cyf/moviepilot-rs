import { Button, Field, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { ArrowDownRegular, ArrowUpRegular, DeleteRegular } from '@fluentui/react-icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { ReleaseRuleGroup } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './release-filter.css'

const maxSelected = 16

export function RuleGroupPicker({
  selected,
  change,
  t,
}: {
  selected: readonly string[]
  change: (value: string[]) => void
  t: (key: TranslationKey) => string
}) {
  const [groups, setGroups] = useState<ReleaseRuleGroup[] | null>(null)
  const [failure, setFailure] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const [choice, setChoice] = useState('')
  const generation = useRef(0)
  const loading = useRef(false)
  const available = (groups ?? []).filter((group) => !selected.includes(group.id))

  const load = useCallback(async () => {
    if (!desktop || loading.current) return
    const current = ++generation.current
    loading.current = true
    setBusy(true)
    setFailure(null)
    try {
      const result = await api({ type: 'release_rule_library' })
      if (current === generation.current && result?.catalog) setGroups(result.catalog.groups)
    } catch (error) {
      if (current === generation.current) setFailure(error)
    } finally {
      if (current === generation.current) {
        loading.current = false
        setBusy(false)
      }
    }
  }, [])

  useEffect(
    () => () => {
      generation.current++
      loading.current = false
    },
    [],
  )

  useEffect(() => {
    if (selected.length && groups == null) void load()
  }, [groups, load, selected.length])

  function move(index: number, offset: number) {
    const next = [...selected]
    const target = index + offset
    if (target < 0 || target >= next.length) return
    const id = next[index]
    next[index] = next[target]
    next[target] = id
    change(next)
  }

  function add() {
    if (available.some(({ id }) => id === choice) && selected.length < maxSelected) change([...selected, choice])
    setChoice('')
  }

  return (
    <fieldset className="rule-group-selector release-filter full-width">
      <legend>{t('ruleGroups')}</legend>
      <p className="helper">{t('ruleGroupsHint')}</p>
      {selected.length > 0 && (
        <ol className="rule-selection">
          {selected.map((id, index) => {
            const group = groups?.find((entry) => entry.id === id)
            return (
              <li key={id}>
                <div className="rule-selection-row">
                  <span>
                    {group?.name ?? id}
                    {group?.category_id && (
                      <small>
                        {' '}
                        · {t('ruleCategory')} · {group.category_id}
                      </small>
                    )}
                    {groups && !group && <small> · {t('ruleUnavailable')}</small>}
                  </span>
                  <div className="rule-selection-actions">
                    <Button
                      appearance="subtle"
                      size="small"
                      icon={<ArrowUpRegular />}
                      aria-label={`${t('ruleMoveUp')} ${id}`}
                      disabled={index === 0}
                      onClick={() => move(index, -1)}
                    />
                    <Button
                      appearance="subtle"
                      size="small"
                      icon={<ArrowDownRegular />}
                      aria-label={`${t('ruleMoveDown')} ${id}`}
                      disabled={index === selected.length - 1}
                      onClick={() => move(index, 1)}
                    />
                    <Button
                      appearance="subtle"
                      size="small"
                      icon={<DeleteRegular />}
                      aria-label={`${t('remove')} ${id}`}
                      onClick={() => change(selected.filter((entry) => entry !== id))}
                    />
                  </div>
                </div>
              </li>
            )
          })}
        </ol>
      )}
      <details
        onToggle={(event) => {
          if (event.currentTarget.open) void load()
        }}
      >
        <summary>{t('ruleChooseGroups')}</summary>
        {groups?.length === 0 && <p className="helper">{t('ruleNoGroups')}</p>}
        <div className="rule-toolbar">
          <Field label={t('ruleAvailableGroups')}>
            <Select
              value={choice}
              onChange={(_, { value }) => setChoice(value)}
              disabled={!available.length || selected.length >= maxSelected}
            >
              <option value="">{t('ruleChooseGroups')}</option>
              {available.map((group) => (
                <option value={group.id} key={group.id}>
                  {group.name}
                </option>
              ))}
            </Select>
          </Field>
          <Button disabled={!choice || selected.length >= maxSelected} onClick={add}>
            {t('ruleAddGroup')}
          </Button>
          <Button appearance="subtle" disabled={busy || !desktop} onClick={() => void load()}>
            {t('refresh')}
          </Button>
        </div>
      </details>
      {failure != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(failure)}</MessageBarBody>
        </MessageBar>
      )}
    </fieldset>
  )
}
