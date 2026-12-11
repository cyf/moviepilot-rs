import { Checkbox, Field, Input, Select } from '@fluentui/react-components'
import type { KeyboardEvent } from 'react'
import type { MusicExploreRequest } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './music-controls.css'

const modes = ['chart', 'fresh', 'catalog', 'douban', 'douban_chart'] as const
const entities = ['album', 'recording'] as const
const chartRanges = [
  'this_week',
  'this_month',
  'this_year',
  'week',
  'month',
  'quarter',
  'half_yearly',
  'year',
  'all_time',
] as const
const listenOrders = ['listen_count.desc', 'listen_count.asc'] as const
const freshSorts = ['release_date', 'artist_credit_name', 'release_name'] as const
const doubanSorts = ['U', 'S', 'R', 'O'] as const

function commitOnEnter(event: KeyboardEvent<HTMLInputElement>) {
  if (event.key === 'Enter' && !event.nativeEvent.isComposing) event.currentTarget.blur()
}

export function ExploreFilters({
  filters,
  t,
  onChange,
}: {
  filters: MusicExploreRequest
  t: (key: TranslationKey) => string
  onChange: (change: Partial<MusicExploreRequest>) => void
}) {
  function select<Value extends string>(
    label: TranslationKey,
    value: string,
    options: readonly Value[],
    optionLabel: (option: Value) => TranslationKey,
    onSelect: (option: Value) => void,
  ) {
    return (
      <Field className="music-filter" label={t(label)}>
        <Select value={value} onChange={(_, data) => onSelect(data.value as Value)}>
          {options.map((option) => (
            <option key={option} value={option}>
              {t(optionLabel(option))}
            </option>
          ))}
        </Select>
      </Field>
    )
  }

  return (
    <div className="music-explore-filters">
      {select(
        'musicExploreMode',
        filters.mode,
        modes,
        (mode) => `musicExploreMode_${mode}`,
        (mode) => onChange({ mode }),
      )}
      {filters.mode === 'chart' && (
        <>
          {select(
            'musicExploreEntity',
            filters.entity,
            entities,
            (entity) => `musicExploreEntity_${entity}`,
            (entity) => onChange({ entity }),
          )}
          {select(
            'musicExploreRange',
            filters.range_name,
            chartRanges,
            (range) => `musicExploreRange_${range}`,
            (range_name) => onChange({ range_name }),
          )}
          {select(
            'musicExploreSortBy',
            filters.sort_by,
            listenOrders,
            (order) => (order.endsWith('.desc') ? 'musicExploreSortBy_desc' : 'musicExploreSortBy_asc'),
            (sort_by) => onChange({ sort_by }),
          )}
        </>
      )}
      {filters.mode === 'fresh' && (
        <>
          <Field className="music-filter music-filter-days" label={t('musicExploreDays')}>
            <Input
              type="number"
              min={1}
              max={90}
              defaultValue={String(filters.days)}
              onKeyDown={commitOnEnter}
              onBlur={({ currentTarget }) => {
                if (!currentTarget.value || !currentTarget.validity.valid) {
                  currentTarget.value = String(filters.days)
                  return
                }
                if (currentTarget.valueAsNumber !== filters.days) onChange({ days: currentTarget.valueAsNumber })
              }}
            />
          </Field>
          {select(
            'musicExploreFreshSort',
            filters.sort,
            freshSorts,
            (sort) => `musicExploreFreshSort_${sort}`,
            (sort) => onChange({ sort }),
          )}
          <Checkbox
            label={t('musicExplorePast')}
            checked={filters.past}
            onChange={(_, data) => onChange({ past: data.checked === true })}
          />
          <Checkbox
            label={t('musicExploreFuture')}
            checked={filters.future}
            onChange={(_, data) => onChange({ future: data.checked === true })}
          />
        </>
      )}
      {filters.mode === 'douban' && (
        <>
          <Field className="music-filter" label={t('musicExploreTags')}>
            <Input
              defaultValue={filters.tags}
              maxLength={120}
              placeholder={t('musicExploreTagsPlaceholder')}
              onKeyDown={commitOnEnter}
              onBlur={({ currentTarget }) => {
                if (currentTarget.value !== filters.tags) onChange({ tags: currentTarget.value })
              }}
            />
          </Field>
          {select(
            'musicExploreDoubanSort',
            filters.douban_sort,
            doubanSorts,
            (sort) => `musicExploreDoubanSort_${sort}`,
            (douban_sort) => onChange({ douban_sort }),
          )}
        </>
      )}
      {filters.mode !== 'catalog' && filters.mode !== 'douban_chart' && (
        <Checkbox
          label={t('musicExploreWithCover')}
          checked={filters.with_cover}
          onChange={(_, data) => onChange({ with_cover: data.checked === true })}
        />
      )}
    </div>
  )
}
