import type { StorageRoot } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'

export function storageRootLabel(root: StorageRoot, t: (key: TranslationKey) => string): string {
  const labels = {
    remote: 'storageRemote',
    library: 'storageLibrary',
    intake: 'storageIntake',
    downloads: 'storageDownloads',
  } as const
  return [t(labels[root.kind]), root.name, displayPath(root.path)].filter(Boolean).join(' · ')
}

export function storageTransferDestinations(roots: StorageRoot[]): StorageRoot[] {
  return roots.filter(
    (root) =>
      root.available &&
      !root.read_only &&
      (root.kind !== 'remote' ||
        ['webdav:', 'smb:', 'rclone:', 'alist:', 'alistgo:', 'alipan:', 'u115:'].some((prefix) =>
          root.id.startsWith(prefix),
        )),
  )
}

export function storageSize(value: number, locale: string): string {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB']
  let amount = value
  let index = 0
  while (amount >= 1024 && index < units.length - 1) {
    amount /= 1024
    index++
  }
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(amount)} ${units[index]}`
}
