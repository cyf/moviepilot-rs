import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  Button,
  Field,
  Input,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import { useState } from 'react'
import type { TranslationKey } from '@/shared/i18n'
import './download-link.css'

export function DownloadLink({
  link,
  title,
  busy,
  changeLink,
  changeTitle,
  review,
  t,
}: {
  link: string
  title: string
  busy: boolean
  changeLink: (value: string) => void
  changeTitle: (value: string) => void
  review: () => void
  t: (key: TranslationKey) => string
}) {
  const [open, setOpen] = useState(false)
  const restore = useRestoreFocusTarget()

  return (
    <Accordion
      collapsible
      className="download-link"
      openItems={open ? ['link'] : []}
      onToggle={(_, { openItems }) => setOpen(openItems.includes('link'))}
    >
      <AccordionItem value="link">
        <AccordionHeader as="h2" size="medium">
          {t('downloadAddLink')}
        </AccordionHeader>
        <AccordionPanel aria-hidden={!open} inert={!open}>
          <form
            className="download-link-form"
            onSubmit={(event) => {
              event.preventDefault()
              if (!busy && link.trim()) review()
            }}
          >
            <Field label={t('downloadLink')}>
              <Input
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={link}
                maxLength={8192}
                disabled={busy}
                onChange={(_, { value }) => changeLink(value)}
                required
              />
            </Field>
            <Field label={t('downloadLinkTitle')}>
              <Input value={title} maxLength={500} disabled={busy} onChange={(_, { value }) => changeTitle(value)} />
            </Field>
            <Button {...restore} aria-haspopup="dialog" type="submit" disabledFocusable={busy || !link.trim()}>
              {t(busy ? 'working' : 'downloadReviewLink')}
            </Button>
          </form>
        </AccordionPanel>
      </AccordionItem>
    </Accordion>
  )
}
