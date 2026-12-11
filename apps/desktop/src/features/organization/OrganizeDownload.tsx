import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Radio,
  RadioGroup,
  Select,
  Spinner,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import { DismissRegular, SearchRegular } from '@fluentui/react-icons'
import { ClassificationDetails } from '@/features/classification/ClassificationDetails'
import type { Media, OrganizationPlan } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { PlanReview } from './PlanReview'
import './organize-download.css'

type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string
const mediaKey = (item: Media) => `${item.kind}:${item.id}`

export function OrganizeDownload({
  name,
  downloader,
  query,
  kind,
  media,
  matches,
  searched,
  plan,
  searching,
  previewing,
  executing,
  failure,
  minimumSize,
  changeMinimumSize,
  changeQuery,
  changeKind,
  select,
  search,
  preview,
  edit,
  execute,
  close,
  t,
}: {
  name: string | null
  downloader: string
  query: string
  kind: string
  media: Media | null
  matches: Media[]
  searched: boolean
  plan: OrganizationPlan | null
  searching: boolean
  previewing: boolean
  executing: boolean
  failure: string
  minimumSize: string
  changeMinimumSize: (value: string) => void
  changeQuery: (value: string) => void
  changeKind: (value: string) => void
  select: (media: Media) => void
  search: () => void
  preview: (minimumSize: number | null) => void
  edit: () => void
  execute: () => void
  close: () => void
  t: Translate
}) {
  const restore = useRestoreFocusSource()
  const hasCollision = !!plan?.entries.some(({ collision }) => collision)
  const size = Number(minimumSize)
  const validSize = Number.isInteger(size) && size >= 0 && size <= 4294967295
  return (
    <Dialog
      open={name !== null}
      onOpenChange={(_, { open }) => {
        if (!open && !executing) close()
      }}
    >
      <DialogSurface
        {...restore}
        className="organize-download-dialog"
        backdrop={{ className: 'organize-download-backdrop' }}
      >
        <DialogBody>
          <DialogTitle
            action={
              <Button
                appearance="subtle"
                icon={<DismissRegular />}
                aria-label={t('close')}
                disabledFocusable={executing}
                onClick={close}
              />
            }
          >
            {t('organizeTitle')}
          </DialogTitle>
          <DialogContent className="organize-download-content">
            <div className="organize-download-subject">
              <strong>{name}</strong>
              <p>
                {t('downloader')} · {downloader}
              </p>
            </div>
            {failure && (
              <MessageBar intent="error" role="alert">
                <MessageBarBody>{failure}</MessageBarBody>
              </MessageBar>
            )}
            {plan ? (
              <>
                {media && (
                  <p className="organize-matched-title">
                    {media.title} {media.year}
                  </p>
                )}
                <ClassificationDetails snapshot={plan.classification} t={t} />
                <PlanReview plan={plan} t={t} />
              </>
            ) : (
              <>
                <form
                  className="organize-media-search"
                  onSubmit={(event) => {
                    event.preventDefault()
                    if (query.trim() && !searching && !previewing) search()
                  }}
                >
                  <Field label={t('searchMedia')}>
                    <Input value={query} disabled={previewing} onChange={(_, { value }) => changeQuery(value)} />
                  </Field>
                  <Field label={t('sourceKind')}>
                    <Select value={kind} disabled={previewing} onChange={(_, { value }) => changeKind(value)}>
                      <option value="movie">{t('movies')}</option>
                      <option value="tv">{t('tv')}</option>
                    </Select>
                  </Field>
                  <Button type="submit" icon={<SearchRegular />} disabled={!query.trim() || searching || previewing}>
                    {t('searchAction')}
                  </Button>
                </form>
                {searching && <Spinner size="tiny" label={t('working')} />}
                {!searching && searched && matches.length === 0 && <p role="status">{t('noResults')}</p>}
                {media && !matches.some((item) => mediaKey(item) === mediaKey(media)) && (
                  <p className="organize-matched-title">
                    {media.title} {media.year}
                  </p>
                )}
                {matches.length > 0 && (
                  <RadioGroup
                    aria-label={t('identifyMedia')}
                    className="organize-media-matches"
                    value={media ? mediaKey(media) : ''}
                    disabled={previewing}
                    onChange={(_, { value }) => {
                      const match = matches.find((item) => mediaKey(item) === value)
                      if (match) select(match)
                    }}
                  >
                    {matches.map((item) => (
                      <Radio
                        key={mediaKey(item)}
                        value={mediaKey(item)}
                        label={
                          <span className="organize-media-match">
                            {item.poster && <img src={item.poster} alt="" loading="lazy" />}
                            <span>
                              <strong>{item.title}</strong>
                              {item.year && <span> {item.year}</span>}
                            </span>
                          </span>
                        }
                      />
                    ))}
                  </RadioGroup>
                )}
                <Field label={t('organizeMinimumSize')}>
                  <Input
                    type="number"
                    min={0}
                    max={4294967295}
                    value={minimumSize}
                    disabled={previewing}
                    onChange={(_, { value }) => changeMinimumSize(value)}
                  />
                </Field>
              </>
            )}
          </DialogContent>
          <DialogActions fluid>
            <Button disabledFocusable={executing} onClick={plan ? edit : close}>
              {t('cancel')}
            </Button>
            <Button
              appearance="primary"
              disabled={plan ? hasCollision || executing : !media || !validSize || searching || previewing}
              onClick={plan ? execute : () => preview(size || null)}
            >
              {t(executing || previewing ? 'working' : plan ? 'confirmOrganization' : 'previewFiles')}
            </Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
