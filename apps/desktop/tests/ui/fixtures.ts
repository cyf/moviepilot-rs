import { randomBytes } from 'node:crypto'
import type {
  CommandRequest,
  DownloadTask,
  Job,
  LibraryFile,
  LibraryItem,
  Media,
  ReleaseRecognition,
  Settings,
  Subscription,
} from '../../src/shared/api/generated'

// Keep fixture dispatch and captured requests aligned with the Rust command boundary.
// Commands without arguments still support destructuring beside commands with arguments.
type WithOptionalArgs<Request> = Request extends { args: unknown } ? Request : Request & { args?: never }

export type FixtureCommand = WithOptionalArgs<CommandRequest>
export type CommandPayload = { command: FixtureCommand }
export type CommandArgs<Name extends FixtureCommand['type']> = Extract<FixtureCommand, { type: Name }>['args']

// Earlier persisted fixtures intentionally omit fields introduced with serde defaults.
// Model that compatibility explicitly while keeping the data they exercise typed.
type Defaulted<Type, Keys extends keyof Type> = Omit<Type, Keys> & Partial<Pick<Type, Keys>>

export type FixtureMedia = Defaulted<Media, 'imdb_id' | 'facts' | 'original_language'>
export type FixtureRecognition = Defaulted<ReleaseRecognition, 'rule_priority' | 'rule_facts'>
export type FixtureJob = Defaulted<Job, 'title' | 'detail' | 'localized_detail' | 'created_at' | 'subscription_search'>
export type FixtureSettings = Partial<Settings> & Pick<Settings, 'language' | 'theme' | 'path_mappings'>
export type FixtureDownloadTask = Partial<DownloadTask> &
  Pick<DownloadTask, 'id' | 'release_id' | 'release_title' | 'state' | 'progress' | 'created_at' | 'library_item_ids'>
export type FixtureLibraryFile = Omit<LibraryFile, 'recognition'> & { recognition: FixtureRecognition }
export type FixtureLibraryItem = Omit<
  Defaulted<LibraryItem, 'classification' | 'location'>,
  'media' | 'recognition'
> & {
  media: FixtureMedia
  recognition: FixtureRecognition | null
}
export type FixtureSubscription = Omit<
  Defaulted<
    Subscription,
    | 'downloader_id'
    | 'search_imdb'
    | 'category_id'
    | 'custom_words'
    | 'download_directory'
    | 'revision'
    | 'text_match_mode'
    | 'interval_minutes'
    | 'source_policy'
    | 'season'
    | 'start_episode'
    | 'end_episode'
    | 'quality'
    | 'episode_policy'
    | 'completion_policy'
  >,
  'media'
> & { media: FixtureMedia }

export function fixturePassword() {
  return randomBytes(32).toString('base64url')
}
