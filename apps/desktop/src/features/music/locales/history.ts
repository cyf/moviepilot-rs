import type { TranslationKey } from '@/shared/i18n'

export const musicSubscriptionHistoryErrorKeys: Record<string, TranslationKey> = {
  music_subscription_history_changed: 'musicSubscriptionCompletionStale',
  music_subscription_history_not_found: 'musicSubscriptionCompletionNotFound',
  music_subscription_history_confirmation: 'musicSubscriptionCompletionConfirmation',
  music_subscription_restore_conflict: 'musicSubscriptionCompletionConflict',
  music_subscription_history_query: 'musicSubscriptionCompletionQuery',
}
