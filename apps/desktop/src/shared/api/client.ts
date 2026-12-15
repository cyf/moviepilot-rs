import { invoke, isTauri } from '@tauri-apps/api/core'
import type { AppError, CommandRequest, CommandResults } from '@/shared/api/generated'
import { localizedError } from '@/shared/i18n'

export const desktop = isTauri()
let serverGeneration = 0
export function setServerGeneration(generation: number) {
  serverGeneration = generation
}
export function currentServerGeneration() {
  return serverGeneration
}
export function invokeServer<T>(name: string, args: Record<string, unknown>): Promise<T> {
  return invoke(name, { ...args, generation: serverGeneration })
}
export function api<T extends CommandRequest>(command: T): Promise<CommandResults[T['type']]> {
  if (!desktop)
    return Promise.reject({
      code: 'desktop_required',
      message: 'Launch the desktop app with pnpm desktop to use the Rust engine.',
      retryable: false,
    } satisfies AppError)
  return invokeServer('execute', { command })
}
export function errorMessage(error: unknown): string {
  if (typeof error === 'object' && error && 'code' in error) {
    return localizedError(String(error.code), 'message' in error ? String(error.message) : String(error))
  }
  if (typeof error === 'object' && error && 'message' in error) return String(error.message)
  return String(error)
}
