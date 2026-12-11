import { execFileSync } from 'node:child_process'
import { join } from 'node:path'
import { workspaceRoot } from '../../../tools/workspace/paths.mjs'
import { setCefCachePath, stageCefRuntime } from './cef-runtime.ts'

setCefCachePath()
const cargoOptions = { cwd: workspaceRoot, windowsHide: true } as const
execFileSync(
  'cargo',
  [
    'build',
    '--locked',
    '-p',
    'moviepilot-cli',
    '-p',
    'moviepilot-desktop',
    '-p',
    'moviepilot-core',
    '--features',
    'moviepilot-desktop/custom-protocol',
    '--bins',
    '--example',
    'native_fixture',
  ],
  { ...cargoOptions, stdio: 'inherit' },
)
const { target_directory: target, build_directory: build = target } = JSON.parse(
  execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1'], cargoOptions).toString(),
)
stageCefRuntime(join(target, 'debug'), join(build, 'debug'), 'libcef.dll')
await import('../tests/native/smoke.mjs')
