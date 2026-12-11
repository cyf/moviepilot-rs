import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type {
  Job,
  Media,
  StorageEntry,
  StorageOrganizationReview,
  StorageRoot,
  StorageTransferMode,
  StorageTransferReview,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { storageSize } from './format'
import { type TransferDraft, TransferOperation } from './TransferOperation'

const TransferDialog = component<
  {
    source: StorageRoot
    entry: StorageEntry
    additionalEntries?: StorageEntry[]
    organizeByDefault?: boolean
    historyIds?: string[]
    destinations: StorageRoot[]
    rootLabel: (root: StorageRoot) => string
  } & { onClose?: (...args: []) => unknown } & { onSaved?: (...args: [job: Job]) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const rootId = observableState(props.destinations[0]?.id ?? '')
  const directory = observableState('')
  const name = observableState(props.entry.name)
  const mode = observableState<StorageTransferMode>('copy')
  const review = observableState<StorageTransferReview | null>(null)
  const batch = derived(() => props.additionalEntries !== undefined)
  const organize = observableState(props.organizeByDefault ?? batch.value)
  const scrape = observableState(false)
  const minimumSize = observableState('')
  const mediaTypeFolder = observableState<TransferDraft['mediaTypeFolder']>('settings')
  const categoryFolders = observableState<TransferDraft['categoryFolders']>('settings')
  const skipOrganized = observableState(false)
  const size = derived(() => Number(minimumSize.value))
  const validSize = derived(() => Number.isInteger(size.value) && size.value >= 0 && size.value <= 4294967295)
  const chooseTitle = observableState(false)
  const useHistory = observableState(false)
  const kind = observableState<'movie' | 'tv'>('movie')
  const query = observableState('')
  const matches = observableState<Media[] | null>(null)
  const mediaId = observableState<number | null>(null)
  const episodeGroup = observableState<string | null>(null)
  const season = observableState('')
  const episodePattern = observableState('')
  const episodeOffset = observableState('')
  const episodeRange = observableState('')
  const episodePart = observableState('')
  const mappingVisible = derived(
    () => organize.value && chooseTitle.value && kind.value === 'tv' && mediaId.value !== null,
  )
  const validSeason = derived(() => !mappingVisible.value || /^\d{0,3}$/.test(season.value))
  const organization = observableState<StorageOrganizationReview | null>(null)
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const target = derived(() => props.destinations.find((root) => root.id === rootId.value))
  const transfersFiles = derived(() => organize.value || props.entry.kind === 'file')
  const canMove = derived(() =>
    props.source.kind === 'remote'
      ? transfersFiles.value &&
        ((['webdav:', 'smb:', 'rclone:', 'alist:', 'alistgo:', 'alipan:', 'u115:'].some((prefix) =>
          props.source.id.startsWith(prefix),
        ) &&
          target.value?.id === props.source.id) ||
          (props.source.id.startsWith('webdav:') && target.value?.kind !== 'remote'))
      : target.value?.kind !== 'remote' || transfersFiles.value,
  )
  const canLink = derived(
    () => transfersFiles.value && props.source.kind !== 'remote' && target.value?.kind !== 'remote',
  )
  const transferLabels = {
    copy: 'storageTransferCopy',
    move: 'storageTransferMove',
    link: 'storageTransferLink',
    softlink: 'storageTransferSoftlink',
    reflink: 'storageTransferReflink',
  } as const
  const transferModes = derived<StorageTransferMode[]>(() => [
    'copy',
    ...(canMove.value ? (['move'] as const) : []),
    ...(canLink.value ? (['link', 'softlink', 'reflink'] as const) : []),
  ])

  scope.watch(transferModes, (allowed) => {
    if (!allowed.includes(mode.value)) mode.value = 'copy'
  })

  scope.watch(mode, (value) => {
    if (value === 'softlink') scrape.value = false
  })

  scope.watch([kind, query], () => {
    matches.value = null
    mediaId.value = null
  })

  scope.watch([mediaId, chooseTitle, organize], () => {
    episodeGroup.value = null
  })

  scope.watch(
    [
      rootId,
      directory,
      name,
      mode,
      organize,
      scrape,
      minimumSize,
      mediaTypeFolder,
      categoryFolders,
      skipOrganized,
      chooseTitle,
      useHistory,
      kind,
      mediaId,
      episodeGroup,
      season,
      episodePattern,
      episodeOffset,
      episodeRange,
      episodePart,
    ],
    () => {
      review.value = null
      organization.value = null
      failure.value = null
    },
  )

  async function searchTitles() {
    const text = query.value.trim()
    if (!text || busy.value) return
    busy.value = true
    failure.value = null
    matches.value = null
    mediaId.value = null
    try {
      matches.value = await api({ type: 'discover', args: { query: text, kind: kind.value, provider: 'tmdb' } })
    } catch (error) {
      failure.value = error
    } finally {
      busy.value = false
    }
  }

  const sourceFor = (entry: StorageEntry) => ({
    root_id: props.source.id,
    root_revision: props.source.revision,
    path: entry.path,
    revision: entry.revision,
  })

  async function suggestEpisodePattern() {
    if (!mappingVisible.value || busy.value) return
    busy.value = true
    failure.value = null
    try {
      episodePattern.value = await api({
        type: 'recommend_storage_episode_pattern',
        args: {
          sources: [props.entry, ...(props.additionalEntries ?? [])].map((entry) => ({
            source: sourceFor(entry),
            directory: entry.kind === 'directory',
          })),
        },
      })
    } catch (error) {
      failure.value = error
    } finally {
      busy.value = false
    }
  }

  async function submit() {
    if (
      !target.value ||
      busy.value ||
      (organize.value && (!validSize.value || !validSeason.value || (chooseTitle.value && !mediaId.value)))
    )
      return
    busy.value = true
    failure.value = null
    try {
      const source = sourceFor(props.entry)
      if (organize.value) {
        if (organization.value) {
          const job = await api({
            type: 'execute_storage_organization',
            args: { review_id: organization.value.id, confirmed: true },
          })
          props.onSaved?.(job)
        } else {
          const pattern = episodePattern.value.trim()
          const offset = episodeOffset.value.trim()
          const range = episodeRange.value.trim()
          const part = episodePart.value.trim()
          organization.value = await api({
            type: 'review_storage_organization',
            args: {
              request: {
                source,
                directory: props.entry.kind === 'directory',
                target: { root_id: target.value.id, path: directory.value, show_hidden: false },
                target_revision: target.value.revision,
                history_ids: useHistory.value ? props.historyIds : undefined,
                media:
                  chooseTitle.value && mediaId.value
                    ? {
                        id: mediaId.value,
                        kind: kind.value,
                        episode_group: mappingVisible.value ? (episodeGroup.value ?? undefined) : undefined,
                      }
                    : undefined,
                episodes:
                  mappingVisible.value && (season.value || pattern || offset || range || part)
                    ? {
                        season: season.value ? Number(season.value) : undefined,
                        pattern: pattern || undefined,
                        offset: offset || undefined,
                        range: range || undefined,
                        part: part || undefined,
                      }
                    : undefined,
                scrape: scrape.value || undefined,
                minimum_size_mib: size.value || undefined,
                media_type_folder:
                  mediaTypeFolder.value === 'settings' ? undefined : mediaTypeFolder.value === 'include',
                category_folders:
                  categoryFolders.value === 'settings' ? undefined : categoryFolders.value === 'include',
                skip_previously_organized: skipOrganized.value || undefined,
                mode: mode.value,
                additional_sources: props.additionalEntries?.map((entry) => ({
                  source: sourceFor(entry),
                  directory: entry.kind === 'directory',
                })),
              },
            },
          })
        }
      } else if (review.value) {
        const job = await api({ type: 'execute_storage_transfer', args: { review: review.value, confirmed: true } })
        props.onSaved?.(job)
      } else {
        review.value = await api({
          type: 'preview_storage_transfer',
          args: {
            request: {
              source,
              target: {
                root_id: target.value.id,
                root_revision: target.value.revision,
                directory: directory.value,
                name: name.value.trim(),
              },
              mode: mode.value,
            },
          },
        })
      }
    } catch (error) {
      failure.value = error
      review.value = null
      organization.value = null
    } finally {
      busy.value = false
    }
  }

  function close() {
    if (!busy.value) props.onClose?.()
  }

  const fields: { [Key in keyof TransferDraft]: { value: TransferDraft[Key] } } = {
    rootId,
    directory,
    organize,
    chooseTitle,
    useHistory,
    scrape,
    minimumSize,
    mediaTypeFolder,
    categoryFolders,
    skipOrganized,
    kind,
    query,
    mediaId,
    episodeGroup,
    season,
    episodePattern,
    episodeOffset,
    episodeRange,
    episodePart,
    name,
    mode,
  }

  function update<Key extends keyof TransferDraft>(key: Key, value: TransferDraft[Key]) {
    const field: { value: TransferDraft[Key] } = fields[key]
    field.value = value
  }

  const renderContent = () => {
    const language = locale.value
    const current = review.value
    const plan = organization.value
    const destination = target.value
    const folder = props.entry.kind === 'directory'
    return createElement(TransferOperation, {
      title: batch.value
        ? t('storageOrganizeSelected', { count: 1 + (props.additionalEntries?.length ?? 0) })
        : t(folder ? 'storageTransferFolder' : 'storageTransfer'),
      draft: {
        rootId: rootId.value,
        directory: directory.value,
        organize: organize.value,
        chooseTitle: chooseTitle.value,
        useHistory: useHistory.value,
        scrape: scrape.value,
        minimumSize: minimumSize.value,
        mediaTypeFolder: mediaTypeFolder.value,
        categoryFolders: categoryFolders.value,
        skipOrganized: skipOrganized.value,
        kind: kind.value,
        query: query.value,
        mediaId: mediaId.value,
        episodeGroup: episodeGroup.value,
        season: season.value,
        episodePattern: episodePattern.value,
        episodeOffset: episodeOffset.value,
        episodeRange: episodeRange.value,
        episodePart: episodePart.value,
        name: name.value,
        mode: mode.value,
      },
      update,
      routes: props.destinations.map((root) => ({ id: root.id, label: props.rootLabel(root) })),
      destination,
      modes: transferModes.value.map((id) => ({ id, label: t(transferLabels[id]) })),
      sourcePaths: [props.entry, ...(props.additionalEntries ?? [])].map((entry) => entry.path),
      batch: batch.value,
      historyAvailable: !!props.historyIds?.length,
      folder,
      matches: matches.value,
      result: current
        ? [destination?.path, current.request.target.directory, current.request.target.name]
            .filter(Boolean)
            .join(' / ') +
          ' · ' +
          storageSize(current.size, language)
        : '',
      organization: plan
        ? {
            entries: plan.transfers.map(({ revision, request }) => ({
              id: revision,
              source: request.source.path,
              target: [request.target.directory, request.target.name].filter(Boolean).join(' / '),
            })),
            skipped: plan.skipped_paths,
          }
        : null,
      find: searchTitles,
      suggestEpisodePattern,
      busy: busy.value,
      ready:
        !!destination &&
        (organize.value
          ? validSize.value && validSeason.value && (!chooseTitle.value || !!mediaId.value)
          : !!name.value.trim()) &&
        plan?.transfers.length !== 0,
      error: failure.value ? errorMessage(failure.value) : '',
      submit,
      submitLabel: t(
        organize.value
          ? plan
            ? mode.value === 'copy'
              ? 'storageOrganizeCopy'
              : transferLabels[mode.value]
            : 'storageOrganizeReview'
          : current
            ? transferLabels[mode.value]
            : 'storageTransferReview',
      ),
      cancel: close,
      cancelLabel: t('cancel'),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default TransferDialog
