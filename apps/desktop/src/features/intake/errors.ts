import { errorMessage } from '@/shared/api/client'
import { intakeErrorKeys } from './locales/messages'

export function intakeError(error: unknown, translate: (key: string) => string): string {
  const code = error && typeof error === 'object' && 'code' in error ? String(error.code) : ''
  return intakeErrorKeys[code] ? translate(intakeErrorKeys[code]) : errorMessage(error)
}
