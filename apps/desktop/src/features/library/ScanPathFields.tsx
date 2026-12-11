import { Button, Field, Input } from '@fluentui/react-components'
import { AddRegular, DismissRegular } from '@fluentui/react-icons'
import type { PathMapping } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './scan-paths.css'

export function ScanPathFields({
  paths,
  change,
  t,
}: {
  paths: readonly PathMapping[]
  change: (paths: PathMapping[]) => void
  t: (key: TranslationKey, params?: Record<string, number>) => string
}) {
  const update = (index: number, side: keyof PathMapping, value: string) =>
    change(paths.map((path, row) => (row === index ? { ...path, [side]: value } : path)))
  return (
    <section className="scan-paths full-width">
      <h3>{t('serverScanPaths')}</h3>
      {paths.map(({ local, remote }, index) => (
        <div className="scan-path-row" key={index}>
          <Field label={t('serverScanLocalPath')}>
            <Input required maxLength={4096} value={local} onChange={(_, { value }) => update(index, 'local', value)} />
          </Field>
          <Field label={t('serverScanPath')}>
            <Input
              required
              maxLength={4096}
              value={remote}
              onChange={(_, { value }) => update(index, 'remote', value)}
            />
          </Field>
          <Button
            type="button"
            appearance="subtle"
            icon={<DismissRegular />}
            aria-label={t('serverRemoveScanPath', { row: index + 1 })}
            onClick={() => change(paths.filter((_, row) => row !== index))}
          />
        </div>
      ))}
      <Button
        type="button"
        appearance="subtle"
        icon={<AddRegular />}
        disabled={paths.length >= 32}
        onClick={() => change([...paths, { local: '', remote: '' }])}
      >
        {t('serverAddScanPath')}
      </Button>
    </section>
  )
}
