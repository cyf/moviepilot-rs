import { Button, Checkbox, Field, Input, Select, Spinner, Textarea } from '@fluentui/react-components'
import { useLayoutEffect, useRef, useState } from 'react'
import { emptyFacts } from '@/features/classification/facts'
import { api, desktop, errorMessage } from '@/shared/api/client'
import { DEFAULT_NAMING, type NamingPreviewRequest, type NamingRules } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './naming.css'

const variables = [
  ['category, category_name, category_path', 'classificationPath'],
  ['title, en_title, original_title, name, en_name', 'namingTitleVariables'],
  ['overview', 'namingOverviewVariable'],
  ['year, tmdbid, kind, type', 'namingIdentityVariables'],
  ['imdbid, doubanid, bangumiid, anilistid, media_id, media_source, vote_average', 'namingProviderVariables'],
  ['original_name, fileExt, multiple_files', 'namingFileVariables'],
  ['season, season_fmt, episode, season_episode', 'namingEpisodeVariables'],
  ['season_number, episode_numbers', 'namingNumericVariables'],
  ['videoFormat, resourceType, proper', 'namingQualityVariables'],
  ['part, effect, releaseGroup, videoCodec, audioCodec, webSource, fps', 'namingReleaseVariables'],
  ['title_year, edition, resource_term, videoBit', 'namingEditionVariables'],
  ['season_year, episode_title, episode_date, total_episodes, actors, directors, writers', 'namingCatalogVariables'],
  ['collection_name, collection_id', 'namingCollectionVariables'],
] as const
const fields = {
  movie: 'movieNaming',
  tv: 'tvNaming',
  unrecognized_tv: 'unknownTvNaming',
} satisfies Record<keyof NamingRules, TranslationKey>
const examples = {
  movie: { label: 'movies', filename: 'Example.2026.1080p.WEB-DL.mkv' },
  tv: { label: 'tv', filename: 'Example.S01E02-E03.1080p.WEB-DL.mkv' },
  unknown: { label: 'namingUnknownExample', filename: 'Unrecognized.mkv' },
} as const
type Example = keyof typeof examples

export function Naming({
  rules,
  update,
  t,
}: {
  rules: NamingRules
  update: (rules: NamingRules) => void
  t: (key: TranslationKey) => string
}) {
  const [sample, setSample] = useState<Example>('movie')
  const [title, setTitle] = useState('Example')
  const [year, setYear] = useState('2026')
  const [filename, setFilename] = useState<string>(examples.movie.filename)
  const [multiple, setMultiple] = useState(false)
  const [path, setPath] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>()
  const generation = useRef(0)
  const output = useRef<HTMLOutputElement>(null)
  const signature = JSON.stringify(rules)

  useLayoutEffect(() => {
    setPath('')
    setError(undefined)
    setBusy(false)
    return () => {
      generation.current++
    }
  }, [signature, sample, title, year, filename, multiple])

  useLayoutEffect(() => {
    if (path) output.current?.scrollIntoView({ block: 'nearest' })
  }, [path])

  async function preview() {
    const current = ++generation.current
    setBusy(true)
    setError(undefined)
    setPath('')
    const request: NamingPreviewRequest = {
      rules,
      media: {
        facts: emptyFacts(),
        id: 42,
        kind: sample === 'movie' ? 'movie' : 'tv',
        title,
        original_title: title,
        aliases: [],
        original_language: null,
        imdb_id: null,
        year,
        overview: '',
        poster: null,
        backdrop: null,
        rating: 0,
      },
      filename,
      multiple_files: multiple,
    }
    try {
      const result = await api({ type: 'preview_naming', args: { request } })
      if (current === generation.current) setPath(result)
    } catch (error) {
      if (current === generation.current) setError(error)
    } finally {
      if (current === generation.current) setBusy(false)
    }
  }

  return (
    <section className="settings-section naming-settings" aria-labelledby="naming-rules-heading">
      <div className="naming-heading">
        <h2 id="naming-rules-heading">{t('namingRules')}</h2>
        <Button type="button" appearance="subtle" onClick={() => update({ ...DEFAULT_NAMING })}>
          {t('resetNaming')}
        </Button>
      </div>
      <p className="naming-hint">{t('namingHint')}</p>
      <div className="naming-fields">
        {(Object.keys(fields) as (keyof NamingRules)[]).map((field) => (
          <Field key={field} label={t(fields[field])}>
            <Textarea
              value={rules[field]}
              rows={field === 'unrecognized_tv' ? 2 : 3}
              onChange={(_, data) => update({ ...rules, [field]: data.value })}
              maxLength={4096}
              required
              spellCheck={false}
            />
          </Field>
        ))}
      </div>
      <details className="naming-variables">
        <summary>{t('namingVariables')}</summary>
        <p className="naming-hint">{t('namingSyntax')}</p>
        <code>{'{{ title }}{% if year %} ({{ year }}){% endif %}{{ fileExt }}'}</code>
        <table>
          <tbody>
            {variables.map(([names, key]) => (
              <tr key={key}>
                <th scope="row">
                  <code>{names}</code>
                </th>
                <td>{t(key)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </details>
      <div className="naming-preview">
        <h3>{t('namingExample')}</h3>
        <div className="naming-example-fields">
          <Field label={t('namingExampleType')}>
            <Select
              value={sample}
              onChange={(_, data) => {
                const value = data.value as Example
                setSample(value)
                setFilename(examples[value].filename)
              }}
            >
              {(Object.keys(examples) as Example[]).map((value) => (
                <option key={value} value={value}>
                  {t(examples[value].label)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('year')}>
            <Input value={year} maxLength={10} onChange={(_, data) => setYear(data.value)} />
          </Field>
          <Field label={t('namingExampleTitle')}>
            <Input value={title} maxLength={150} onChange={(_, data) => setTitle(data.value)} />
          </Field>
          <Field label={t('namingExampleFilename')}>
            <Input
              value={filename}
              maxLength={1024}
              spellCheck={false}
              onChange={(_, data) => setFilename(data.value)}
            />
          </Field>
        </div>
        <Checkbox
          label={t('namingMultiple')}
          checked={multiple}
          onChange={(_, data) => setMultiple(data.checked === true)}
        />
        <div>
          <Button
            type="button"
            disabled={busy || !desktop}
            icon={busy ? <Spinner size="tiny" /> : undefined}
            onClick={() => void preview()}
          >
            {t('previewNaming')}
          </Button>
        </div>
        {!!error && (
          <p role="alert" className="modal-error">
            {errorMessage(error)}
          </p>
        )}
        {path && (
          <output ref={output} className="naming-output" aria-live="polite">
            <strong>{t('namingResult')}</strong>
            <code>{path}</code>
          </output>
        )}
      </div>
    </section>
  )
}
