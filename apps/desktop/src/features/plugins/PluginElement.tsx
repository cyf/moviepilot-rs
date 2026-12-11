import { normalizePluginComponent, sanitizePluginClass, sanitizePluginStyle } from '@/features/plugins/pluginStyle'
import { pluginElementVisible } from '@/features/plugins/pluginVisibility'
import { forwardEvent, joinClasses, optionValue } from '@/shared/form-controls'
import './PluginElement.css'
import { component, derived, desktopStrings } from '@/shared/controller'

const PluginElement = component<
  {
    element: unknown
    model: Record<string, unknown>
    secrets: Record<string, string | null>
    savedSecrets: Record<string, boolean | undefined>
    readonly?: boolean
    busy?: boolean
  } & { onChange?: (...args: [key: string, value: unknown]) => unknown } & {
    onSecret?: (...args: [key: string, value: string | null]) => unknown
  } & { onAction?: (...args: [api: string, method: string, params: Record<string, unknown>]) => unknown }
>((scope, props) => {
  const { t } = desktopStrings()
  function record(value: unknown): Record<string, unknown> {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : {}
  }
  const node = derived(() => record(props.element))
  const attributes = derived(() => ({ ...record(node.value.props), ...node.value }))
  const component = derived(() =>
    typeof node.value.component === 'string' ? normalizePluginComponent(node.value.component) : '',
  )
  const field = derived(() => {
    const key =
      attributes.value.model ?? attributes.value['v-model'] ?? attributes.value.modelvalue ?? attributes.value.id
    return typeof key === 'string' && /^[a-zA-Z0-9_-]+$/.test(key) ? key : ''
  })
  /** Literal keys or bounded ! / && / || / () predicates; other expressions stay unsupported. */
  const visible = derived(() => pluginElementVisible(attributes.value.show ?? attributes.value['v-show'], props.model))
  const label = derived(() => String(attributes.value.label ?? attributes.value.title ?? field.value))
  const children = derived(() => node.value.content ?? node.value.element ?? node.value.children)
  /** Upstream FormRender named slots; rendered as static trees (no scoped slot props). */
  const slots = derived(() => record(node.value.slots))
  const slotNames = ['title', 'subtitle', 'text', 'actions', 'append', 'prepend', 'default'] as const
  function slotChildren(name: (typeof slotNames)[number]): unknown {
    return slots.value[name]
  }
  const hasSlots = derived(() => slotNames.some((name) => slots.value[name] != null))
  const secret = derived(() => attributes.value.type === 'password' || Object.hasOwn(props.savedSecrets, field.value))
  const disabled = derived(
    () =>
      props.busy === true || props.readonly || attributes.value.disabled === true || attributes.value.readonly === true,
  )
  const buttonLabel = derived(
    () => content.value || text(attributes.value.label ?? attributes.value.title ?? t('pluginUiAction')),
  )
  const imageSrc = derived(() => {
    try {
      const url = new URL(text(attributes.value.src))
      return ['http:', 'https:'].includes(url.protocol) && !url.username && !url.password ? url.href : undefined
    } catch {
      return undefined
    }
  })
  const progressValue = derived(() => {
    const raw = field.value ? props.model[field.value] : (attributes.value.modelValue ?? attributes.value.value)
    const number = typeof raw === 'number' ? raw : typeof raw === 'string' ? Number(raw) : Number.NaN
    return Number.isFinite(number) ? Math.min(100, Math.max(0, number)) : 0
  })
  const clickAction = derived(() => {
    const events = record(node.value.events)
    const action = record(events.click ?? events.Click)
    const api = text(action.api)
    const method = text(action.method).toUpperCase()
    const params = record(action.params)
    if (!api || !['GET', 'POST', 'PUT', 'DELETE', 'PATCH'].includes(method)) return null
    return { api, method, params }
  })
  function fireAction() {
    if (!clickAction.value || props.busy) return
    props.onAction?.(clickAction.value.api, clickAction.value.method, clickAction.value.params)
  }
  const text = (value: unknown): string =>
    value === null || value === undefined ? '' : typeof value === 'object' ? JSON.stringify(value) : String(value)
  const content = derived(() =>
    text(attributes.value.text ?? (typeof children.value === 'string' ? children.value : '')),
  )
  const boolean = derived(() => ['v-switch', 'v-checkbox'].includes(component.value))
  const select = derived(() => ['v-select', 'v-autocomplete', 'v-btn-toggle'].includes(component.value))
  const input = derived(() => ['v-text-field', 'v-textarea', 'v-combobox', 'v-slider'].includes(component.value))
  const radioValue = derived(() => attributes.value.value ?? attributes.value.label ?? true)
  function colSpan(source: Record<string, unknown>): { cols: number; sm?: number; md: number; lg?: number } | null {
    const read = (key: string) => {
      const value = source[key]
      const number = typeof value === 'number' ? value : typeof value === 'string' ? Number(value) : Number.NaN
      return Number.isInteger(number) && number >= 1 && number <= 12 ? number : undefined
    }
    const cols = read('cols')
    const sm = read('sm')
    const md = read('md')
    const lg = read('lg')
    if (cols == null && sm == null && md == null && lg == null) return null
    const base = cols ?? 12
    return { cols: base, sm, md: md ?? base, lg }
  }
  const columnSpan = derived(() => colSpan(attributes.value))
  const columnStyle = derived(() => {
    const span = columnSpan.value
    if (!span) return undefined
    return {
      '--plugin-col-span': String(span.cols),
      ...(span.sm != null ? { '--plugin-col-span-sm': String(span.sm) } : {}),
      '--plugin-col-span-md': String(span.md),
      ...(span.lg != null ? { '--plugin-col-span-lg': String(span.lg) } : {}),
    } as Record<string, string>
  })
  const tokenStyle = derived(() => sanitizePluginStyle(attributes.value.style))
  const tokenClass = derived(() => sanitizePluginClass(attributes.value.class))
  const mergedStyle = derived(() => {
    const column = columnStyle.value
    const tokens = tokenStyle.value
    if (!column && !tokens) return undefined
    return { ...(column ?? {}), ...(tokens ?? {}) } as Record<string, string>
  })
  const layout = new Set([
    '',
    'div',
    'span',
    'p',
    'h1',
    'h2',
    'h3',
    'h4',
    'h5',
    'h6',
    'v-container',
    'v-row',
    'v-col',
    'v-card',
    'v-card-title',
    'v-card-subtitle',
    'v-card-text',
    'v-card-actions',
    'v-card-item',
    'v-sheet',
    'v-alert',
    'v-banner',
    'v-chip',
    'v-chip-group',
    'v-list',
    'v-list-item',
    'v-list-item-title',
    'v-list-item-subtitle',
    'v-list-item-action',
    'v-table',
    'thead',
    'tbody',
    'tr',
    'th',
    'td',
    'v-form',
    'v-label',
    'v-radio-group',
    'v-tabs',
    'v-tab',
    'v-window',
    'v-window-item',
    'v-expansion-panels',
    'v-expansion-panel',
    'v-expansion-panel-title',
    'v-expansion-panel-text',
    'v-toolbar',
    'v-toolbar-title',
    'v-tooltip',
  ])
  const options = derived(() => {
    const values = attributes.value.items
    if (!Array.isArray(values)) return []
    const valueKey = text(attributes.value['item-value'] ?? attributes.value.itemValue ?? 'value')
    const titleKey = text(attributes.value['item-title'] ?? attributes.value.itemTitle ?? 'title')
    return values.map((value) => {
      const object = record(value)
      return {
        value: object[valueKey] ?? value,
        label: text(object[titleKey] ?? object.text ?? object[valueKey] ?? value),
      }
    })
  })
  const headers = derived(() =>
    Array.isArray(attributes.value.headers)
      ? attributes.value.headers.map((value) => {
          const object = record(value)
          return { label: text(object.title ?? object.text ?? value), key: text(object.key ?? object.value ?? value) }
        })
      : [],
  )
  const rows = derived(() => (Array.isArray(attributes.value.items) ? attributes.value.items.map(record) : []))
  const href = derived(() => {
    try {
      const url = new URL(text(attributes.value.href))
      return ['http:', 'https:'].includes(url.protocol) && !url.username && !url.password ? url.href : undefined
    } catch {
      return undefined
    }
  })
  function update(event: Event) {
    const target = event.target as HTMLInputElement
    if (!field.value) return
    if (secret.value) props.onSecret?.(field.value, target.value)
    else if (boolean.value) props.onChange?.(field.value, target.checked)
    else if (attributes.value.type === 'number' || component.value === 'v-slider')
      props.onChange?.(field.value, target.value === '' ? null : Number(target.value))
    else if (component.value === 'v-combobox' && attributes.value.multiple === true)
      props.onChange?.(
        field.value,
        target.value
          .split(',')
          .map((value) => value.trim())
          .filter(Boolean),
      )
    else props.onChange?.(field.value, target.value)
  }
  function choose(event: Event) {
    const target = event.target as HTMLSelectElement
    const values = Array.from(target.selectedOptions).map((option) => options.value[Number(option.value)]?.value)
    props.onChange?.(field.value, attributes.value.multiple === true ? values : (values[0] ?? null))
  }
  function selected(value: unknown): boolean {
    const current = props.model[field.value]
    return attributes.value.multiple === true && Array.isArray(current)
      ? current.some((item) => JSON.stringify(item) === JSON.stringify(value))
      : JSON.stringify(current) === JSON.stringify(value)
  }
  return () => {
    const renderedElement = props.element
    const renderedModel = props.model
    const renderedSecrets = props.secrets
    const renderedSavedSecrets = props.savedSecrets
    const renderedReadonly = props.readonly
    const renderedBusy = props.busy
    const renderedVisible = visible.value
    const renderedBoolean = boolean.value
    const renderedField = field.value
    const renderedColumnSpan = columnSpan.value
    const renderedTokenClass = tokenClass.value
    const renderedMergedStyle = mergedStyle.value
    const renderedDisabled = disabled.value
    const renderedLabel = label.value
    const renderedComponent = component.value
    const renderedRadioValue = radioValue.value
    const renderedInput = input.value
    const renderedSelect = select.value
    const renderedAttributes = attributes.value
    const renderedOptions = options.value
    const renderedSecret = secret.value
    const renderedHeaders = headers.value
    const renderedRows = rows.value
    const renderedHref = href.value
    const renderedContent = content.value
    const renderedClickAction = clickAction.value
    const renderedButtonLabel = buttonLabel.value
    const renderedImageSrc = imageSrc.value
    const renderedProgressValue = progressValue.value
    const renderedHasSlots = hasSlots.value
    const renderedChildren = children.value
    return (
      <>
        {Array.isArray(renderedElement) ? (
          renderedElement.map((child, index) => (
            <PluginElement
              key={index}
              element={child}
              model={renderedModel}
              secrets={renderedSecrets}
              savedSecrets={renderedSavedSecrets}
              readonly={renderedReadonly}
              busy={renderedBusy}
              onChange={(key, value) => props.onChange?.(key, value)}
              onSecret={(key, value) => props.onSecret?.(key, value)}
              onAction={(api, method, params) => props.onAction?.(api, method, params)}
            />
          ))
        ) : renderedElement !== null && typeof renderedElement === 'object' ? (
          renderedVisible && renderedBoolean && renderedField ? (
            <div
              style={renderedMergedStyle}
              className={joinClasses('plugin-ui-field', [
                { 'plugin-ui-column': !!renderedColumnSpan },
                ...renderedTokenClass,
              ])}
              data-screen-plugin-element={''}
            >
              <label className={'checkbox-label'} data-screen-plugin-element={''}>
                <input
                  type={'checkbox'}
                  checked={renderedModel[renderedField] === true}
                  disabled={renderedDisabled}
                  onChange={($event) => {
                    forwardEvent(update, $event)
                  }}
                  data-screen-plugin-element={''}
                />{' '}
                {renderedLabel}
              </label>
            </div>
          ) : renderedVisible && renderedComponent === 'v-radio' && renderedField ? (
            <div
              style={renderedMergedStyle}
              className={joinClasses('plugin-ui-field', [
                { 'plugin-ui-column': !!renderedColumnSpan },
                ...renderedTokenClass,
              ])}
              data-screen-plugin-element={''}
            >
              <label className={'checkbox-label'} data-screen-plugin-element={''}>
                <input
                  type={'radio'}
                  name={renderedField}
                  checked={JSON.stringify(renderedModel[renderedField]) === JSON.stringify(renderedRadioValue)}
                  disabled={renderedDisabled}
                  onChange={() => {
                    props.onChange?.(renderedField, renderedRadioValue)
                  }}
                  data-screen-plugin-element={''}
                />{' '}
                {renderedLabel}
              </label>
            </div>
          ) : renderedVisible && (renderedInput || renderedSelect) && renderedField ? (
            <div
              style={renderedMergedStyle}
              className={joinClasses('plugin-ui-field', [
                { 'plugin-ui-column': !!renderedColumnSpan },
                ...renderedTokenClass,
              ])}
              data-screen-plugin-element={''}
            >
              <label htmlFor={scope.id} data-screen-plugin-element={''}>
                {renderedLabel}{' '}
                {renderedSelect ? (
                  <select
                    id={scope.id}
                    multiple={renderedAttributes.multiple === true}
                    disabled={renderedDisabled}
                    required={renderedAttributes.required === true}
                    onChange={($event) => {
                      forwardEvent(choose, $event)
                    }}
                    data-screen-plugin-element={''}
                  >
                    {renderedOptions.map((option, index) => (
                      <option
                        key={index}
                        selected={selected(option.value)}
                        data-screen-plugin-element={''}
                        {...optionValue(index)}
                      >
                        {option.label}
                      </option>
                    ))}
                  </select>
                ) : renderedComponent === 'v-textarea' ? (
                  <textarea
                    id={scope.id}
                    value={text(renderedModel[renderedField])}
                    disabled={renderedDisabled}
                    required={renderedAttributes.required === true}
                    maxLength={4096}
                    onInput={($event) => {
                      forwardEvent(update, $event)
                    }}
                    data-screen-plugin-element={''}
                  />
                ) : (
                  <input
                    id={scope.id}
                    type={
                      renderedSecret
                        ? 'password'
                        : renderedAttributes.type === 'number' || renderedComponent === 'v-slider'
                          ? 'number'
                          : 'text'
                    }
                    value={
                      renderedSecret
                        ? (renderedSecrets[renderedField] ?? '')
                        : renderedComponent === 'v-combobox' && Array.isArray(renderedModel[renderedField])
                          ? (renderedModel[renderedField] as unknown[]).map(text).join(', ')
                          : text(renderedModel[renderedField])
                    }
                    disabled={renderedDisabled || (renderedSecret && renderedSecrets[renderedField] === null)}
                    required={
                      renderedAttributes.required === true && (!renderedSecret || !renderedSavedSecrets[renderedField])
                    }
                    min={typeof renderedAttributes.min === 'number' ? renderedAttributes.min : undefined}
                    max={typeof renderedAttributes.max === 'number' ? renderedAttributes.max : undefined}
                    maxLength={renderedSecret ? 1024 : 4096}
                    placeholder={
                      renderedSecret && renderedSavedSecrets[renderedField]
                        ? '••••••••'
                        : text(renderedAttributes.placeholder)
                    }
                    autoComplete={renderedSecret ? 'new-password' : 'off'}
                    onInput={($event) => {
                      forwardEvent(update, $event)
                    }}
                    data-screen-plugin-element={''}
                  />
                )}
              </label>
              {renderedAttributes.hint ? (
                <p className={'helper'} data-screen-plugin-element={''}>
                  {text(renderedAttributes.hint)}
                </p>
              ) : null}
              {renderedSecret ? (
                <>
                  <p className={'helper'} data-screen-plugin-element={''}>
                    {t(renderedSavedSecrets[renderedField] ? 'pluginSecretKeep' : 'pluginSecretMissing')}
                  </p>
                  {renderedSavedSecrets[renderedField] && renderedAttributes.required !== true ? (
                    <label className={'checkbox-label'} data-screen-plugin-element={''}>
                      <input
                        type={'checkbox'}
                        checked={renderedSecrets[renderedField] === null}
                        disabled={renderedDisabled}
                        onChange={($event) => {
                          props.onSecret?.(renderedField, ($event.target as HTMLInputElement).checked ? null : '')
                        }}
                        data-screen-plugin-element={''}
                      />
                      {t('pluginSecretClear', { field: renderedLabel })}
                    </label>
                  ) : null}
                </>
              ) : null}
            </div>
          ) : renderedVisible && renderedComponent === 'v-data-table' ? (
            <div
              style={renderedMergedStyle}
              className={joinClasses('table-scroll', renderedTokenClass)}
              data-screen-plugin-element={''}
            >
              <table data-screen-plugin-element={''}>
                <thead data-screen-plugin-element={''}>
                  <tr data-screen-plugin-element={''}>
                    {renderedHeaders.map((header) => (
                      <th key={header.key} data-screen-plugin-element={''}>
                        {header.label}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody data-screen-plugin-element={''}>
                  {renderedRows.map((row, index) => (
                    <tr key={index} data-screen-plugin-element={''}>
                      {renderedHeaders.map((header) => (
                        <td key={header.key} data-screen-plugin-element={''}>
                          {text(row[header.key])}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : renderedVisible && renderedComponent === 'a' && renderedHref ? (
            <a
              href={renderedHref}
              target={'_blank'}
              rel={'noopener noreferrer'}
              style={renderedMergedStyle}
              className={joinClasses(renderedTokenClass)}
              data-screen-plugin-element={''}
            >
              {renderedContent || renderedHref}
            </a>
          ) : renderedVisible && renderedComponent === 'v-btn' ? (
            <button
              type={'button'}
              style={renderedMergedStyle}
              disabled={renderedBusy || renderedAttributes.disabled === true || !renderedClickAction}
              onClick={($event) => {
                forwardEvent(fireAction, $event)
              }}
              className={joinClasses('button secondary plugin-ui-action', renderedTokenClass)}
              data-screen-plugin-element={''}
            >
              {renderedButtonLabel}
            </button>
          ) : renderedVisible && renderedComponent === 'v-img' && renderedImageSrc ? (
            <img
              style={renderedMergedStyle}
              src={renderedImageSrc}
              alt={text(renderedAttributes.alt || renderedLabel)}
              loading={'lazy'}
              referrerPolicy={'no-referrer'}
              className={joinClasses('plugin-ui-image', renderedTokenClass)}
              data-screen-plugin-element={''}
            />
          ) : renderedVisible && ['v-progress-linear', 'v-progress-circular'].includes(renderedComponent) ? (
            <div
              style={renderedMergedStyle}
              role={'progressbar'}
              aria-valuenow={renderedAttributes.indeterminate === true ? undefined : renderedProgressValue}
              aria-valuemin={0}
              aria-valuemax={100}
              className={joinClasses('plugin-ui-progress', [
                { 'plugin-ui-progress-circular': renderedComponent === 'v-progress-circular' },
                ...renderedTokenClass,
              ])}
              data-screen-plugin-element={''}
            >
              <span
                style={renderedAttributes.indeterminate === true ? undefined : { width: `${renderedProgressValue}%` }}
                className={'plugin-ui-progress-bar'}
                data-screen-plugin-element={''}
              />
            </div>
          ) : renderedVisible && ['hr', 'v-divider'].includes(renderedComponent) ? (
            <hr data-screen-plugin-element={''} />
          ) : renderedVisible && renderedComponent === 'br' ? (
            <br data-screen-plugin-element={''} />
          ) : renderedVisible && ['v-icon', 'v-spacer', 'v-skeleton-loader'].includes(renderedComponent) ? (
            <div aria-hidden={'true'} data-screen-plugin-element={''} />
          ) : renderedVisible && layout.has(renderedComponent) ? (
            <div
              style={renderedMergedStyle}
              className={joinClasses('plugin-ui-node', [
                {
                  'plugin-ui-row':
                    renderedComponent === 'v-row' ||
                    renderedComponent === 'v-chip-group' ||
                    renderedComponent === 'v-tabs',
                  'plugin-ui-column': renderedComponent === 'v-col' || !!renderedColumnSpan,
                  'plugin-ui-card': ['v-card', 'v-sheet', 'v-alert', 'v-banner', 'v-expansion-panel'].includes(
                    renderedComponent,
                  ),
                  'plugin-ui-title':
                    /^h[1-6]$/.test(renderedComponent) ||
                    renderedComponent === 'v-card-title' ||
                    renderedComponent === 'v-toolbar-title' ||
                    renderedComponent === 'v-expansion-panel-title',
                },
                ...renderedTokenClass,
              ])}
              data-screen-plugin-element={''}
            >
              {renderedHasSlots
                ? slotNames.map((name) => (
                    <div
                      key={name}
                      className={joinClasses('plugin-ui-slot', {
                        'plugin-ui-title': name === 'title',
                        'plugin-ui-card-actions': name === 'actions',
                      })}
                      style={{ display: slotChildren(name) != null ? undefined : 'none' }}
                      data-screen-plugin-element={''}
                    >
                      {slotChildren(name) != null ? (
                        <PluginElement
                          element={slotChildren(name)}
                          model={renderedModel}
                          secrets={renderedSecrets}
                          savedSecrets={renderedSavedSecrets}
                          readonly={renderedReadonly}
                          busy={renderedBusy}
                          onChange={(key, value) => props.onChange?.(key, value)}
                          onSecret={(key, value) => props.onSecret?.(key, value)}
                          onAction={(api, method, params) => props.onAction?.(api, method, params)}
                        />
                      ) : null}
                    </div>
                  ))
                : null}
              {renderedContent ? <span data-screen-plugin-element={''}>{renderedContent}</span> : null}
              {renderedChildren && typeof renderedChildren === 'object' ? (
                <PluginElement
                  element={renderedChildren}
                  model={renderedModel}
                  secrets={renderedSecrets}
                  savedSecrets={renderedSavedSecrets}
                  readonly={renderedReadonly}
                  busy={renderedBusy}
                  onChange={(key, value) => props.onChange?.(key, value)}
                  onSecret={(key, value) => props.onSecret?.(key, value)}
                  onAction={(api, method, params) => props.onAction?.(api, method, params)}
                />
              ) : null}
            </div>
          ) : renderedVisible ? (
            <p role={'status'} className={'helper'} data-screen-plugin-element={''}>
              {t('pluginUiUnsupportedElement', { component: renderedComponent || 'unknown' })}
            </p>
          ) : null
        ) : null}
      </>
    )
  }
})
export default PluginElement
