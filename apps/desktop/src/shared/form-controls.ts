import type { SyntheticEvent } from 'react'

type ClassValue = string | Readonly<Record<string, unknown>> | readonly ClassValue[] | undefined | null | false

export function joinClasses(...values: ClassValue[]): string {
  return values
    .flatMap((value) => {
      if (!value || typeof value === 'string') return value || []
      if (Array.isArray(value)) return joinClasses(...value)
      return Object.keys(value).filter((key) => (value as Record<string, unknown>)[key])
    })
    .join(' ')
}

export function fieldValue<T>(
  element: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement,
  kind: 'text' | 'number' | 'multiple',
): T {
  if (element instanceof HTMLSelectElement) {
    const selected = Array.from(element.selectedOptions, (option) => {
      if (option.dataset.valueKind === 'number') return Number(option.value)
      if (option.dataset.valueKind === 'null') return null
      return option.value
    })
    return (kind === 'multiple' ? selected : (selected[0] ?? (selected.length ? null : element.value))) as T
  }
  if (kind === 'number') {
    const number = Number.parseFloat(element.value)
    if (Number.isFinite(number)) return number as T
  }
  return element.value as T
}

export function optionValue(value: string | number | null | undefined) {
  return { value: value ?? '', 'data-value-kind': value === null ? 'null' : typeof value }
}

export function selectValues(value: readonly (string | number)[] | null | undefined) {
  return value?.map(String) ?? []
}

export function checkboxSelection<T>(values: readonly T[], value: T): boolean
export function checkboxSelection<T>(values: readonly T[], value: T, checked: boolean): T[]
export function checkboxSelection<T>(values: readonly T[], value: T, checked?: boolean) {
  if (checked === undefined) return values.includes(value)
  return checked ? [...values.filter((item) => item !== value), value] : values.filter((item) => item !== value)
}

export function forwardEvent<E extends Event>(handler: (event: E) => unknown, event: SyntheticEvent) {
  handler(event as unknown as E)
}
