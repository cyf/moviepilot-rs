import { Menu, MenuButton, MenuItem, MenuList, MenuPopover, MenuTrigger } from '@fluentui/react-components'
import { TextBulletListRegular } from '@fluentui/react-icons'
import { useState } from 'react'
import { useTranslation } from '@/shared/i18n/useTranslation'

function jumpTo(section: HTMLElement) {
  requestAnimationFrame(() => {
    const control = section.querySelector<HTMLElement>('summary, input:enabled, select:enabled, button:enabled')
    control?.focus({ preventScroll: true })
    section.scrollIntoView({ block: 'start' })
  })
}

export function ConnectionMenu() {
  const { t } = useTranslation()
  const [sections, setSections] = useState<HTMLElement[]>([])
  return (
    <Menu
      onOpenChange={(_, { open }) => {
        if (open) {
          setSections(
            Array.from(document.querySelectorAll<HTMLElement>('.settings-content :is(.service-form, [data-setting])')),
          )
        }
      }}
    >
      <MenuTrigger disableButtonEnhancement>
        <MenuButton icon={<TextBulletListRegular />}>{t('jumpToSetting')}</MenuButton>
      </MenuTrigger>
      <MenuPopover className="connection-menu">
        <MenuList>
          {sections.map((section) => {
            const label = section.dataset.setting ?? section.querySelector('h3')?.textContent?.trim()
            return (
              label && (
                <MenuItem key={label} onClick={() => jumpTo(section)}>
                  {label}
                </MenuItem>
              )
            )
          })}
        </MenuList>
      </MenuPopover>
    </Menu>
  )
}
