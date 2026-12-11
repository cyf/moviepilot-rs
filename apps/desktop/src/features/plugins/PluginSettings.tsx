import { Button, Checkbox, Field, Input, Select, Spinner } from '@fluentui/react-components'
import { useState } from 'react'
import type { PluginConfiguration, PluginInfo, PluginText } from '@/shared/api/generated'
import { PluginDialog, PluginError, type Translate } from './PluginDialog'

export function PluginSettings({
  plugin,
  configuration,
  values,
  secrets,
  cleared,
  loading,
  saving,
  resetting,
  invalid,
  error,
  text,
  changeValue,
  changeSecret,
  clearSecret,
  reload,
  reset,
  close,
  save,
  t,
}: {
  plugin: PluginInfo | null
  configuration: PluginConfiguration | null
  values: PluginConfiguration['values']
  secrets: Record<string, string>
  cleared: Record<string, boolean>
  loading: boolean
  saving: boolean
  resetting: boolean
  invalid?: string
  error: string
  text: (value: PluginText) => string
  changeValue: (key: string, value: PluginConfiguration['values'][string]) => void
  changeSecret: (key: string, value: string) => void
  clearSecret: (key: string, value: boolean) => void
  reload: () => void
  reset: () => void
  close: () => void
  save: () => void
  t: Translate
}) {
  const [confirming, setConfirming] = useState(false)
  const busy = saving || resetting
  const disabled = loading || busy || !configuration
  const cancelReset = () => setConfirming(false)
  return (
    <PluginDialog
      open={!!plugin}
      title={t(confirming ? 'pluginSettingsReset' : 'pluginSettings')}
      busy={busy}
      close={confirming ? cancelReset : close}
      submit={confirming ? undefined : save}
      alert={confirming}
      t={t}
      actions={
        confirming ? (
          <>
            <Button onClick={cancelReset}>{t('cancel')}</Button>
            <Button
              appearance="primary"
              onClick={() => {
                cancelReset()
                reset()
              }}
            >
              {t('pluginSettingsReset')}
            </Button>
          </>
        ) : (
          <>
            <Button disabled={busy} onClick={close}>
              {t('cancel')}
            </Button>
            <Button disabled={disabled} onClick={() => setConfirming(true)}>
              {t('pluginSettingsReset')}
            </Button>
            <Button appearance="primary" type="submit" disabled={disabled}>
              {t(saving ? 'saving' : 'save')}
            </Button>
          </>
        )
      }
    >
      {confirming ? (
        <p>{t('pluginSettingsResetConfirm')}</p>
      ) : (
        <>
          {plugin && <h3>{plugin.manifest?.name ?? plugin.id}</h3>}
          {(loading || resetting) && <Spinner size="tiny" label={t('loading')} />}
          {invalid && <p>{t('pluginSettingsIncomplete', { fields: invalid })}</p>}
          {configuration && (
            <fieldset className="fluent-plugin-fields" disabled={disabled}>
              {configuration.fields.map((field) => {
                const { key, kind } = field
                const label = text(field.label)
                const description = text(field.description) || undefined
                const value = values[key]
                const hasSecret = configuration.secrets[key]
                if (kind === 'boolean')
                  return (
                    <div key={key}>
                      <Checkbox
                        label={label}
                        checked={value === true}
                        onChange={(_, { checked }) => changeValue(key, checked === true)}
                      />
                      {description && <p className="plugin-secondary">{description}</p>}
                    </div>
                  )
                if (kind === 'secret')
                  return (
                    <div key={key} className="fluent-plugin-fields">
                      <Field
                        label={label}
                        hint={description ?? t(hasSecret ? 'pluginSecretKeep' : 'pluginSecretMissing')}
                      >
                        <Input
                          type="password"
                          value={secrets[key] ?? ''}
                          autoComplete="new-password"
                          maxLength={1024}
                          disabled={cleared[key]}
                          required={field.required && !hasSecret}
                          placeholder={hasSecret ? '••••••••' : ''}
                          onChange={(_, { value }) => changeSecret(key, value)}
                        />
                      </Field>
                      {!!hasSecret && !field.required && (
                        <Checkbox
                          label={t('pluginSecretClear', { field: label })}
                          checked={!!cleared[key]}
                          onChange={(_, { checked }) => clearSecret(key, checked === true)}
                        />
                      )}
                    </div>
                  )
                return (
                  <Field key={key} label={label} hint={description}>
                    {kind === 'select' ? (
                      <Select
                        value={String(value ?? '')}
                        required={field.required}
                        onChange={(_, { value }) => changeValue(key, value || null)}
                      >
                        <option value="">{t('pluginSettingsChoose')}</option>
                        {field.options.map((option) => (
                          <option key={option.value} value={option.value}>
                            {text(option.label)}
                          </option>
                        ))}
                      </Select>
                    ) : kind === 'integer' ? (
                      <Input
                        type="number"
                        value={String(value ?? '')}
                        min={field.min ?? undefined}
                        max={field.max ?? undefined}
                        step={1}
                        required={field.required}
                        onChange={(_, { value }) => changeValue(key, value === '' ? null : Number(value))}
                      />
                    ) : (
                      <Input
                        value={String(value ?? '')}
                        maxLength={4096}
                        required={field.required}
                        onChange={(_, { value }) => changeValue(key, value)}
                      />
                    )}
                  </Field>
                )
              })}
            </fieldset>
          )}
          {error && (
            <PluginError
              text={error}
              action={
                <Button size="small" disabled={loading || busy} onClick={reload}>
                  {t('pluginSettingsReload')}
                </Button>
              }
            />
          )}
        </>
      )}
    </PluginDialog>
  )
}
