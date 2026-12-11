import { Button, Field, Radio, RadioGroup, Spinner } from '@fluentui/react-components'
import type { CSSProperties } from 'react'
import type { PluginDashboardMeta } from '@/shared/api/generated'
import { PluginDialog, PluginError, type Translate } from './PluginDialog'

export function PluginContribution({
  open,
  title,
  name,
  isForm,
  loading,
  saving,
  acting,
  ready,
  error,
  unsupported,
  dashboards,
  dashboardKey,
  style,
  host,
  choose,
  close,
  save,
  reload,
  t,
}: {
  open: boolean
  title: string
  name: string
  isForm: boolean
  loading: boolean
  saving: boolean
  acting: boolean
  ready: boolean
  error: string
  unsupported: string[]
  dashboards: PluginDashboardMeta[]
  dashboardKey: string
  style?: CSSProperties
  host: (node: HTMLDivElement | null) => void
  choose: (value: string) => void
  close: () => void
  save: () => void
  reload: () => void
  t: Translate
}) {
  const busy = saving || acting
  return (
    <PluginDialog
      open={open}
      title={title}
      busy={busy}
      close={close}
      submit={isForm ? save : undefined}
      className="plugin-contribution-dialog"
      style={style}
      t={t}
      actions={
        <>
          <Button disabled={busy} onClick={close}>
            {t('close')}
          </Button>
          {isForm && (
            <Button type="submit" appearance="primary" disabled={loading || busy || !ready}>
              {t(saving ? 'saving' : 'save')}
            </Button>
          )}
        </>
      }
    >
      {name && <h3>{name}</h3>}
      {loading && <Spinner size="tiny" label={t('loading')} />}
      {dashboards.length > 1 && (
        <Field label={t('pluginDashboardKeys')}>
          <RadioGroup
            layout="horizontal"
            disabled={loading || busy}
            value={dashboardKey}
            onChange={(_, { value }) => choose(value)}
          >
            {dashboards.map((item) => (
              <Radio key={item.key} value={item.key} label={item.name} />
            ))}
          </RadioGroup>
        </Field>
      )}
      {!!unsupported.length && <p role="status">{t('pluginUiUnsupported', { elements: unsupported.join(', ') })}</p>}
      <div ref={host} />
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
    </PluginDialog>
  )
}
