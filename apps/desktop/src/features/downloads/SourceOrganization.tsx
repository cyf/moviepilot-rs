import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  Button,
  Checkbox,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Select,
} from '@fluentui/react-components'
import { AddRegular, DeleteRegular } from '@fluentui/react-icons'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type {
  ClassificationCategory,
  SourceDirectory,
  SourceDirectoryPolicy,
  SourceOrganizationMode,
  SourceOrganizationPreview,
  TorrentSettings,
} from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'

type Translate = (key: TranslationKey) => string

function CategorySelect({
  label,
  automatic,
  value,
  categories,
  select,
}: {
  label: string
  automatic: string
  value: string | null
  categories: ClassificationCategory[]
  select: (value: string) => void
}) {
  return (
    <Field label={label}>
      <Select value={value ?? ''} onChange={(_, { value }) => select(value)}>
        <option value="">{automatic}</option>
        {categories.map(({ id, name }) => (
          <option value={id} key={id}>
            {name}
          </option>
        ))}
      </Select>
    </Field>
  )
}

function SourceDirectoryFields({
  entry,
  categories,
  update,
  remove,
  t,
}: {
  entry: SourceDirectory
  categories: ClassificationCategory[]
  update: (changes: Partial<SourceDirectory>) => void
  remove: () => void
  t: Translate
}) {
  const [priorityDraft, setPriorityDraft] = useState<string | null>(null)
  return (
    <div className="source-directory torrent-field-group">
      <div className="torrent-columns">
        <Field label={t('sourceDirectoryName')}>
          <Input maxLength={100} value={entry.name} onChange={(_, { value }) => update({ name: value })} />
        </Field>
        <Field label={t('sourcePriority')}>
          <Input
            type="number"
            min={-100000}
            max={100000}
            step={1}
            value={priorityDraft ?? String(entry.priority)}
            onBlur={() => setPriorityDraft(null)}
            onChange={(_, { value }) => {
              setPriorityDraft(value)
              if (value !== '') update({ priority: Number(value) })
            }}
          />
        </Field>
      </div>
      <Field label={t('sourceDirectoryPath')}>
        <Input
          maxLength={4096}
          spellCheck={false}
          value={entry.path}
          onChange={(_, { value }) => update({ path: value })}
        />
      </Field>
      <div className="torrent-columns">
        <Field label={t('sourceKind')}>
          <Select
            value={entry.media_kind ?? ''}
            onChange={(_, { value }) =>
              update({
                media_kind: value || null,
                category_id: categories.some(
                  ({ id, media_kind }) => id === entry.category_id && (!value || media_kind === value),
                )
                  ? entry.category_id
                  : null,
              })
            }
          >
            <option value="">{t('sourceAnyType')}</option>
            <option value="movie">{t('sourceMovie')}</option>
            <option value="tv">{t('sourceTv')}</option>
            <option value="music">{t('sourceMusic')}</option>
          </Select>
        </Field>
        <CategorySelect
          label={t('sourceCategory')}
          automatic={t('sourceAnyCategory')}
          value={entry.category_id}
          categories={categories.filter(({ media_kind }) => !entry.media_kind || media_kind === entry.media_kind)}
          select={(value) => update({ category_id: value || null })}
        />
      </div>
      <div className="torrent-action-group source-directory-options">
        <Checkbox
          label={t('sourceEnabled')}
          checked={entry.enabled}
          onChange={(_, { checked }) => update({ enabled: checked === true })}
        />
        <Checkbox
          label={t('sourceTypeFolder')}
          checked={entry.type_folder}
          onChange={(_, { checked }) => update({ type_folder: checked === true })}
        />
        <Checkbox
          label={t('sourceCategoryFolder')}
          checked={entry.category_folder}
          onChange={(_, { checked }) => update({ category_folder: checked === true })}
        />
      </div>
      <Button appearance="subtle" icon={<DeleteRegular />} onClick={remove}>
        {t('sourceRemove')}
      </Button>
    </div>
  )
}

export function SourceOrganization({
  current,
  downloaderId,
  disabled,
  setBusy,
  accept,
  changed,
  t,
}: {
  current: TorrentSettings
  downloaderId: string
  disabled: boolean
  setBusy: (value: boolean) => void
  accept: (value: SourceOrganizationPreview) => void
  changed: () => void
  t: Translate
}) {
  const [policy, setPolicy] = useState<SourceDirectoryPolicy | null>(null)
  const [categories, setCategories] = useState<ClassificationCategory[]>([])
  const [mode, setMode] = useState<SourceOrganizationMode>('recognize')
  const [kind, setKind] = useState('')
  const [mediaId, setMediaId] = useState('')
  const [category, setCategory] = useState('')
  const [path, setPath] = useState(current.save_path)
  const [rename, setRename] = useState(false)
  const [failure, setFailure] = useState<unknown>(null)
  const [saved, setSaved] = useState(false)
  const [dirty, setDirty] = useState(false)
  const [directoriesOpen, setDirectoriesOpen] = useState(false)
  const renameHint = useId()
  const active = useRef(false)
  const inFlight = useRef(false)
  const needsMedia = mode === 'recognize' || rename
  const applicable = categories.filter(({ media_kind }) => media_kind === (mode === 'music' ? 'music' : kind))

  const run = useCallback(
    async (operation: () => Promise<void>) => {
      if (inFlight.current) return
      inFlight.current = true
      setBusy(true)
      setFailure(null)
      try {
        await operation()
      } catch (error) {
        if (active.current) setFailure(error)
      } finally {
        inFlight.current = false
        if (active.current) setBusy(false)
      }
    },
    [setBusy],
  )

  const load = useCallback(
    () =>
      run(async () => {
        const [directories, classification] = await Promise.all([
          api({ type: 'source_directories', args: { downloader_id: downloaderId } }),
          api({ type: 'classification_library' }),
        ])
        if (!active.current) return
        setPolicy(directories)
        setCategories(classification.state.policy.categories.filter(({ enabled }) => enabled))
      }),
    [downloaderId, run],
  )

  useEffect(() => {
    active.current = true
    void load()
    return () => {
      active.current = false
    }
  }, [load])

  function editDirectories(directories: SourceDirectory[]) {
    if (!policy) return
    changed()
    setPolicy({ ...policy, directories })
    setDirty(true)
    setSaved(false)
  }

  function addDirectory() {
    if (!policy || policy.directories.length >= 64) return
    editDirectories([
      ...policy.directories,
      {
        id: '',
        name: '',
        path: '',
        enabled: true,
        priority: 0,
        media_kind: null,
        category_id: null,
        type_folder: false,
        category_folder: false,
      },
    ])
  }

  function save() {
    if (!policy || disabled || !dirty) return
    setSaved(false)
    void run(async () => {
      const result = await api({ type: 'save_source_directories', args: { downloader_id: downloaderId, policy } })
      if (!active.current) return
      setPolicy(result)
      setDirty(false)
      setSaved(true)
    })
  }

  function preview() {
    if (disabled || !policy || (mode !== 'manual' && dirty)) return
    void run(async () => {
      const result = await api({
        type: 'preview_source_organization',
        args: {
          request: {
            hash: current.download.hash,
            downloader_id: downloaderId,
            revision: current.revision,
            mode,
            target_path: mode === 'manual' ? path.trim() : null,
            media_id: needsMedia && mediaId ? Number(mediaId) : null,
            media_kind: needsMedia && kind ? kind : null,
            category_id:
              (needsMedia || mode === 'music') && applicable.some(({ id }) => id === category) ? category : null,
            smart_rename: rename,
          },
        },
      })
      if (active.current) accept(result)
      else if (result.review) await api({ type: 'discard_torrent_settings', args: { review_id: result.review.id } })
    })
  }

  return (
    <section aria-label={t('sourceTitle')} className="source-editor">
      {failure != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(failure)}</MessageBarBody>
        </MessageBar>
      )}
      {!policy && !disabled && <Button onClick={() => void load()}>{t('torrentSettingsReload')}</Button>}
      {policy && (
        <>
          <fieldset className="torrent-fields" disabled={disabled}>
            <Field label={t('sourceMode')}>
              <Select
                value={mode}
                onChange={(_, { value }) => {
                  if (value !== 'recognize' && value !== 'music' && value !== 'manual') return
                  changed()
                  setMode(value)
                  if (value === 'music') setRename(false)
                }}
              >
                <option value="recognize">{t('sourceRecognize')}</option>
                <option value="music">{t('sourceMusic')}</option>
                <option value="manual" disabled={!current.capabilities.includes('save_path')}>
                  {t('sourceManual')}
                </option>
              </Select>
            </Field>
            {mode === 'manual' && (
              <Field label={t('sourcePath')}>
                <Input
                  maxLength={4096}
                  spellCheck={false}
                  value={path}
                  onChange={(_, { value }) => {
                    changed()
                    setPath(value)
                  }}
                />
              </Field>
            )}
            {mode === 'music' && <p className="torrent-secondary">{t('sourceMusicHint')}</p>}
            <div className="torrent-field-group">
              <Checkbox
                label={t('sourceRename')}
                checked={rename}
                disabled={!current.capabilities.includes('rename_root') || mode === 'music'}
                aria-describedby={renameHint}
                onChange={(_, { checked }) => {
                  changed()
                  setRename(checked === true)
                }}
              />
              <p className="torrent-secondary" id={renameHint}>
                {t('sourceRenameHint')}
              </p>
            </div>
            {needsMedia && (
              <div className="torrent-field-group">
                <div className="torrent-columns">
                  <Field label={t('sourceKind')}>
                    <Select
                      value={kind}
                      onChange={(_, { value }) => {
                        changed()
                        setKind(value)
                      }}
                    >
                      <option value="">{t('sourceAuto')}</option>
                      <option value="movie">{t('sourceMovie')}</option>
                      <option value="tv">{t('sourceTv')}</option>
                    </Select>
                  </Field>
                  <Field label={t('sourceMediaId')}>
                    <Input
                      type="number"
                      min={1}
                      max={4294967295}
                      step={1}
                      value={mediaId}
                      onChange={(_, { value }) => {
                        changed()
                        setMediaId(value)
                      }}
                    />
                  </Field>
                </div>
                <p className="torrent-secondary">{t('sourceMediaHint')}</p>
              </div>
            )}
            {(needsMedia || mode === 'music') && (
              <CategorySelect
                label={t('sourceCategory')}
                automatic={t('sourcePolicyCategory')}
                categories={applicable}
                value={applicable.some(({ id }) => id === category) ? category : ''}
                select={(value) => {
                  changed()
                  setCategory(value)
                }}
              />
            )}
            <Accordion
              collapsible
              className="source-directories"
              openItems={directoriesOpen ? ['directories'] : []}
              onToggle={(_, { openItems }) => setDirectoriesOpen(openItems.includes('directories'))}
            >
              <AccordionItem value="directories">
                <AccordionHeader as="h3" size="small">
                  {t('sourceDirectories')}
                </AccordionHeader>
                <AccordionPanel aria-hidden={!directoriesOpen} inert={!directoriesOpen}>
                  <p className="torrent-secondary">{t('sourceDirectoriesHint')}</p>
                  {policy.directories.map((entry, index) => (
                    <SourceDirectoryFields
                      key={entry.id || index}
                      entry={entry}
                      categories={categories}
                      update={(changes) =>
                        editDirectories(
                          policy.directories.map((item, pos) => (pos === index ? { ...item, ...changes } : item)),
                        )
                      }
                      remove={() => editDirectories(policy.directories.filter((_, pos) => pos !== index))}
                      t={t}
                    />
                  ))}
                  <div className="torrent-action-group">
                    <Button icon={<AddRegular />} disabled={policy.directories.length >= 64} onClick={addDirectory}>
                      {t('sourceAdd')}
                    </Button>
                    <Button disabled={!dirty} onClick={save}>
                      {t('sourceSave')}
                    </Button>
                  </div>
                  {saved && (
                    <p role="status" className="torrent-secondary">
                      {t('sourceSaved')}
                    </p>
                  )}
                </AccordionPanel>
              </AccordionItem>
            </Accordion>
          </fieldset>
          <div className="torrent-action-group">
            <Button appearance="primary" disabled={disabled || (mode !== 'manual' && dirty)} onClick={preview}>
              {t('sourcePreview')}
            </Button>
          </div>
        </>
      )}
    </section>
  )
}
