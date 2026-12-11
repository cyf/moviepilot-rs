import { Button, Dropdown, Field, Input, Option, Switch, Tab, TabList } from '@fluentui/react-components'
import { CheckmarkRegular } from '@fluentui/react-icons'
import { HuePicker } from '@/features/settings/HuePicker'
import type { Appearance, Locale, Theme } from '@/shared/appearance'
import { type Label, useLabels } from './messages'

export const settingsGroups = [
  'appearance',
  'servicesConnections',
  'storageOrganization',
  'automationRules',
  'systemBackups',
] as const
export type SettingsGroup = (typeof settingsGroups)[number]
export const modes = [
  { value: 'system', label: 'systemMode' },
  { value: 'light', label: 'lightMode' },
  { value: 'dark', label: 'darkMode' },
] as const satisfies ReadonlyArray<{ value: Theme; label: Label }>

export type SettingsDraft = { prowlarr: string; library: string; autoOrganize: boolean; memoryCache: boolean }

type Props = {
  appearance: Appearance
  setAppearance: (appearance: Appearance) => void
  draft: SettingsDraft
  setDraft: (draft: SettingsDraft) => void
  group: SettingsGroup
  setGroup: (group: SettingsGroup) => void
  focusHue: boolean
  saved: boolean
  save: () => void
}

export function Settings({
  appearance,
  setAppearance,
  draft,
  setDraft,
  group,
  setGroup,
  focusHue,
  saved,
  save,
}: Props) {
  const { t } = useLabels()
  const themeName = t(modes.find((item) => item.value === appearance.theme)?.label ?? 'systemMode')
  return (
    <>
      <div className="page-heading">
        <h1 tabIndex={-1}>{t('settings')}</h1>
      </div>
      <div className="settings-layout">
        <TabList
          className="settings-tabs"
          aria-label={t('settings')}
          vertical
          selectedValue={group}
          onTabSelect={(_, data) => setGroup(data.value as SettingsGroup)}
        >
          {settingsGroups.map((id) => (
            <Tab key={id} value={id}>
              {t(id)}
            </Tab>
          ))}
        </TabList>
        <section className="surface settings-panel" aria-label={t(group)}>
          {group === 'appearance' && (
            <>
              <div className="settings-fields">
                <Field label={t('theme')}>
                  <Dropdown
                    value={themeName}
                    selectedOptions={[appearance.theme]}
                    onOptionSelect={(_, data) => {
                      setAppearance({ ...appearance, theme: data.optionValue as Theme })
                    }}
                  >
                    {modes.map((mode) => (
                      <Option key={mode.value} value={mode.value}>
                        {t(mode.label)}
                      </Option>
                    ))}
                  </Dropdown>
                </Field>
                <Field label={t('language')}>
                  <Dropdown
                    value={appearance.language === 'en' ? 'English' : '简体中文'}
                    selectedOptions={[appearance.language]}
                    onOptionSelect={(_, data) => setAppearance({ ...appearance, language: data.optionValue as Locale })}
                  >
                    <Option value="en">English</Option>
                    <Option value="zh-Hans">简体中文</Option>
                  </Dropdown>
                </Field>
              </div>
              <HuePicker
                label={t('themeColorLabel')}
                resetLabel={t('resetHue')}
                value={appearance.hue}
                onChange={(hue) => setAppearance({ ...appearance, hue })}
                autoFocus={focusHue}
              />
            </>
          )}
          {group === 'servicesConnections' && (
            <Field label="Prowlarr">
              <Input
                type="url"
                value={draft.prowlarr}
                onChange={(_, data) => setDraft({ ...draft, prowlarr: data.value })}
              />
            </Field>
          )}
          {group === 'storageOrganization' && (
            <Field label={t('libraryPath')}>
              <Input value={draft.library} onChange={(_, data) => setDraft({ ...draft, library: data.value })} />
            </Field>
          )}
          {group === 'automationRules' && (
            <Switch
              label={t('autoOrganization')}
              checked={draft.autoOrganize}
              onChange={(_, data) => setDraft({ ...draft, autoOrganize: data.checked })}
            />
          )}
          {group === 'systemBackups' && (
            <Switch
              label={t('memoryCache')}
              checked={draft.memoryCache}
              onChange={(_, data) => setDraft({ ...draft, memoryCache: data.checked })}
            />
          )}
          <div className="settings-actions">
            <Button appearance="primary" icon={<CheckmarkRegular />} onClick={save}>
              {t('saveAppearance')}
            </Button>
            {saved && <span role="status">{t('saved')}</span>}
          </div>
        </section>
      </div>
    </>
  )
}
