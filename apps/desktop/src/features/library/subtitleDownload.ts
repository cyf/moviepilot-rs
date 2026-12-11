import type { SubtitleDownload } from '@/shared/api/generated'

export function saveSubtitle(response: SubtitleDownload) {
  const bytes = Uint8Array.from(atob(response.content_base64), (character) => character.charCodeAt(0))
  const url = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }))
  const link = document.createElement('a')
  link.href = url
  link.download = response.file_name
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
