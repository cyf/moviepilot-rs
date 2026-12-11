import { Button, Checkbox, Field, Input, Select } from '@fluentui/react-components'
import { FolderOpenRegular, SearchRegular } from '@fluentui/react-icons'
import { useEffect, useRef, useState } from 'react'
import { useEpisodeOrder } from '@/features/discovery/use-episode-order'
import { errorMessage } from '@/shared/api/client'
import type { Media, StorageRoot, StorageTransferMode } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { StorageOperation } from './StorageOperation'
import { TransferFolders } from './TransferFolders'

type Draft = {
  rootId: string
  directory: string
  organize: boolean
  chooseTitle: boolean
  useHistory: boolean
  scrape: boolean
  minimumSize: string
  mediaTypeFolder: 'settings' | 'include' | 'omit'
  categoryFolders: 'settings' | 'include' | 'omit'
  skipOrganized: boolean
  kind: 'movie' | 'tv'
  query: string
  mediaId: number | null
  episodeGroup: string | null
  season: string
  episodePattern: string
  episodeOffset: string
  episodeRange: string
  episodePart: string
  name: string
  mode: StorageTransferMode
}

export type TransferDraft = Draft

function TransferEpisodeOrder({
  media,
  selected,
  choose,
  disabled,
  t,
}: {
  media: Media
  selected: string | null
  choose: (group: string | null) => void
  disabled: boolean
  t: (key: TranslationKey) => string
}) {
  const { groups, catalogError, retry } = useEpisodeOrder(media, null)
  if (catalogError) {
    return (
      <Field validationState="error" validationMessage={errorMessage(catalogError)}>
        <Button type="button" disabled={disabled} onClick={retry}>
          {t('episodeOrderRetry')}
        </Button>
      </Field>
    )
  }
  if (!groups.length) return null
  return (
    <Field label={t('episodeOrder')}>
      <Select value={selected ?? ''} disabled={disabled} onChange={(_, { value }) => choose(value || null)}>
        <option value="">{t('episodeOrderAired')}</option>
        {groups.map((group) => (
          <option key={group.id} value={group.id}>
            {group.name}
          </option>
        ))}
      </Select>
    </Field>
  )
}

export function TransferOperation({
  draft,
  update,
  routes,
  destination,
  modes,
  sourcePaths,
  batch,
  historyAvailable,
  folder,
  matches,
  result,
  organization,
  find,
  suggestEpisodePattern,
  busy,
  t,
  ...action
}: Omit<React.ComponentProps<typeof StorageOperation>, 'children' | 'warning'> & {
  draft: Draft
  update: <Key extends keyof Draft>(key: Key, value: Draft[Key]) => void
  routes: { id: string; label: string }[]
  destination: StorageRoot | undefined
  modes: { id: StorageTransferMode; label: string }[]
  sourcePaths: string[]
  batch: boolean
  historyAvailable: boolean
  folder: boolean
  matches: Media[] | null
  result: string
  organization: { entries: { id: string; source: string; target: string }[]; skipped: string[] } | null
  find: () => void
  suggestEpisodePattern: () => void
  t: (key: TranslationKey, args?: Record<string, string | number>) => string
}) {
  const choosing = draft.organize && draft.chooseTitle
  const tvTitle = choosing && draft.kind === 'tv' ? matches?.find((media) => media.id === draft.mediaId) : undefined
  const canFind = !busy && !!draft.query.trim()
  const [browsingFolders, setBrowsingFolders] = useState(false)
  const review = useRef<HTMLDivElement>(null)
  const hasReview = organization !== null
  useEffect(() => {
    if (hasReview) review.current?.scrollIntoView({ block: 'nearest' })
  }, [hasReview])
  return (
    <StorageOperation {...action} ready={action.ready && !browsingFolders} busy={busy}>
      {batch ? (
        !organization && (
          <div className="storage-transfer-review">
            <ul>
              {sourcePaths.map((path) => (
                <li key={path} className="storage-operation-path">
                  {path}
                </li>
              ))}
            </ul>
          </div>
        )
      ) : (
        <p className="storage-operation-path">{sourcePaths[0]}</p>
      )}
      <Field label={t('storageTransferTarget')}>
        <Select value={draft.rootId} disabled={busy} onChange={(_, data) => update('rootId', data.value)}>
          {routes.map((route) => (
            <option key={route.id} value={route.id}>
              {route.label}
            </option>
          ))}
        </Select>
      </Field>
      <div className="storage-transfer-directory">
        <Field label={t('storageTransferDirectory')}>
          <Input value={draft.directory} disabled={busy} onChange={(_, data) => update('directory', data.value)} />
        </Field>
        <Button
          type="button"
          icon={<FolderOpenRegular />}
          disabled={busy || !destination}
          aria-expanded={browsingFolders}
          onClick={() => setBrowsingFolders(!browsingFolders)}
        >
          {t(browsingFolders ? 'close' : 'storageBrowseFolders')}
        </Button>
      </div>
      {browsingFolders && destination && (
        <TransferFolders
          key={`${destination.id}:${destination.revision}`}
          root={destination}
          choose={(path) => {
            update('directory', path)
            setBrowsingFolders(false)
          }}
          t={t}
        />
      )}
      {!draft.organize && (
        <Field label={t(folder ? 'storageTransferFolderName' : 'storageTransferName')}>
          <Input
            value={draft.name}
            required
            maxLength={255}
            disabled={busy}
            onChange={(_, data) => update('name', data.value)}
          />
        </Field>
      )}
      {modes.length > 1 && (
        <Field label={t('storageTransferMode')}>
          <Select
            value={draft.mode}
            disabled={busy}
            onChange={(_, data) => update('mode', data.value as StorageTransferMode)}
          >
            {modes.map((mode) => (
              <option key={mode.id} value={mode.id}>
                {mode.label}
              </option>
            ))}
          </Select>
        </Field>
      )}
      {(!batch || draft.organize) && (
        <div className="storage-transfer-options">
          {!batch && (
            <Checkbox
              label={t('storageOrganizeMedia')}
              checked={draft.organize}
              disabled={busy}
              onChange={(_, data) => update('organize', data.checked === true)}
            />
          )}
          {draft.organize && (
            <Checkbox
              label={t('storageOrganizeChooseTitle')}
              checked={draft.chooseTitle}
              disabled={busy || draft.useHistory}
              onChange={(_, data) => update('chooseTitle', data.checked === true)}
            />
          )}
          {draft.organize && historyAvailable && (
            <Checkbox
              label={t('storageOrganizeUseHistory')}
              checked={draft.useHistory}
              disabled={busy || draft.chooseTitle}
              onChange={(_, data) => update('useHistory', data.checked === true)}
            />
          )}
          {draft.organize && draft.mode !== 'softlink' && (
            <Checkbox
              label={t('storageOrganizeScrape')}
              checked={draft.scrape}
              disabled={busy}
              onChange={(_, data) => update('scrape', data.checked === true)}
            />
          )}
          {draft.organize && (
            <Checkbox
              label={t('storageOrganizeSkipOrganized')}
              checked={draft.skipOrganized}
              disabled={busy}
              onChange={(_, data) => update('skipOrganized', data.checked === true)}
            />
          )}
        </div>
      )}
      {draft.organize && (
        <Field label={t('organizeMinimumSize')}>
          <Input
            type="number"
            min={0}
            max={4294967295}
            value={draft.minimumSize}
            disabled={busy}
            onChange={(_, data) => update('minimumSize', data.value)}
          />
        </Field>
      )}
      {draft.organize && (
        <div className="storage-transfer-fields">
          {(
            [
              ['mediaTypeFolder', 'storageOrganizeMediaTypeFolder'],
              ['categoryFolders', 'storageOrganizeCategoryFolders'],
            ] as const
          ).map(([key, label]) => (
            <Field key={key} label={t(label)}>
              <Select
                value={draft[key]}
                disabled={busy}
                onChange={(_, data) => update(key, data.value as Draft[typeof key])}
              >
                <option value="settings">{t('storageOrganizeUseSettings')}</option>
                <option value="include">{t('storageOrganizeIncludeFolders')}</option>
                <option value="omit">{t('storageOrganizeOmitFolders')}</option>
              </Select>
            </Field>
          ))}
        </div>
      )}
      {choosing && (
        <>
          <Field label={t('workflowMediaType')}>
            <Select
              value={draft.kind}
              disabled={busy}
              onChange={(_, data) => update('kind', data.value as Draft['kind'])}
            >
              <option value="movie">{t('movies')}</option>
              <option value="tv">{t('tv')}</option>
            </Select>
          </Field>
          <div className="storage-title-search">
            <Field label={t('searchMedia')}>
              <Input
                type="search"
                value={draft.query}
                disabled={busy}
                maxLength={200}
                onChange={(_, data) => update('query', data.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
                    event.preventDefault()
                    if (canFind) find()
                  }
                }}
              />
            </Field>
            <Button type="button" icon={<SearchRegular />} disabled={!canFind} onClick={find}>
              {t('searchAction')}
            </Button>
          </div>
          {matches?.length ? (
            <Field label={t('storageOrganizeTitle')}>
              <Select
                value={String(draft.mediaId ?? '')}
                disabled={busy}
                onChange={(_, data) => update('mediaId', Number(data.value))}
              >
                <option value="" disabled>
                  {t('storageOrganizeChooseTitle')}
                </option>
                {matches.map((media) => (
                  <option key={media.id} value={media.id}>
                    {media.year ? `${media.title} (${media.year})` : media.title}
                  </option>
                ))}
              </Select>
            </Field>
          ) : (
            matches && <p role="status">{t('noResults')}</p>
          )}
        </>
      )}
      {tvTitle && (
        <TransferEpisodeOrder
          key={tvTitle.id}
          media={tvTitle}
          selected={draft.episodeGroup}
          choose={(value) => update('episodeGroup', value)}
          disabled={busy}
          t={t}
        />
      )}
      {choosing && draft.kind === 'tv' && draft.mediaId !== null && (
        <div className="storage-episode-mapping">
          <Field label={t('season')}>
            <Input
              type="number"
              min={0}
              max={999}
              value={draft.season}
              disabled={busy}
              onChange={(_, data) => update('season', data.value)}
            />
          </Field>
          <div className="storage-title-search">
            <Field label={t('storageEpisodePattern')}>
              <Input
                value={draft.episodePattern}
                maxLength={1024}
                disabled={busy}
                placeholder={t('storageEpisodePatternExample')}
                onChange={(_, data) => update('episodePattern', data.value)}
              />
            </Field>
            <Button type="button" disabled={busy} onClick={suggestEpisodePattern}>
              {t('storageEpisodeSuggestPattern')}
            </Button>
          </div>
          <Field label={t('storageEpisodeOffset')}>
            <Input
              value={draft.episodeOffset}
              maxLength={128}
              disabled={busy}
              onChange={(_, data) => update('episodeOffset', data.value)}
            />
          </Field>
        </div>
      )}
      {choosing && draft.kind === 'tv' && draft.mediaId !== null && (
        <div className="storage-transfer-fields">
          <Field label={t('storageEpisodeRange')}>
            <Input
              value={draft.episodeRange}
              maxLength={32}
              placeholder={t('storageEpisodeRangeExample')}
              disabled={busy}
              onChange={(_, data) => update('episodeRange', data.value)}
            />
          </Field>
          <Field label={t('storageEpisodePart')}>
            <Input
              value={draft.episodePart}
              maxLength={40}
              disabled={busy}
              onChange={(_, data) => update('episodePart', data.value)}
            />
          </Field>
        </div>
      )}
      {result && (
        <p className="storage-operation-path" role="status">
          {result}
        </p>
      )}
      {organization && (
        <div ref={review} className="storage-transfer-review" role="status">
          {organization.entries.length ? (
            <ul>
              {organization.entries.map(({ id, source, target }) => (
                <li key={id} className="storage-operation-path">
                  {source} → {target}
                </li>
              ))}
            </ul>
          ) : (
            <p>{t('storageOrganizeEmpty')}</p>
          )}
          {!!organization.skipped.length && (
            <details>
              <summary>{t('storageOrganizeSkipped', { count: organization.skipped.length })}</summary>
              <ul>
                {organization.skipped.map((path) => (
                  <li key={path} className="storage-operation-path">
                    {path}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </div>
      )}
    </StorageOperation>
  )
}
