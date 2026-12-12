import { execFileSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import cli from '@tauri-apps/cli'
import { installerName } from '../../../tools/package/name.mjs'
import { workspaceRoot } from '../../../tools/workspace/paths.mjs'
import { cefFrameworkPath, setCefCachePath, stageCefFramework, stageCefRuntime } from './cef-runtime.ts'

// Tauri's own cargo command sets this to the same cache. Setting it first keeps the
// CEF build script's environment identical across the companion build and the app build.
setCefCachePath()

// Tauri supports explicit project paths; no conventional host-directory name is required.
process.env.TAURI_APP_PATH = fileURLToPath(new URL('../native/', import.meta.url))
process.env.TAURI_FRONTEND_PATH = fileURLToPath(new URL('../', import.meta.url))

const args = process.argv.slice(2)
const cargoArgs = { cwd: workspaceRoot, windowsHide: true }
const packageType = process.env.MOVIEPILOT_PACKAGE ?? 'full'

function selection() {
  const options = args.slice(0, args.includes('--') ? args.indexOf('--') : args.length)
  const targetOption = options.indexOf('--target')
  const target =
    (targetOption < 0 ? options.find((arg) => arg.startsWith('--target='))?.slice(9) : options[targetOption + 1]) ??
    process.env.CARGO_BUILD_TARGET
  const release = args[0] === 'dev' ? options.includes('--release') : !options.includes('--debug')
  return { options, target, release }
}

function prepareCompanions() {
  const { options, target, release } = selection()
  const bundle = args[0] === 'build' && !options.includes('--no-bundle') && packageType !== 'graphic-only'
  const universal = target === 'universal-apple-darwin'
  const targets = universal ? ['aarch64-apple-darwin', 'x86_64-apple-darwin'] : [target]
  const { target_directory: output, build_directory: buildOutput = output } = JSON.parse(
    execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1'], cargoArgs),
  )
  const staged = join(output, 'moviepilot', 'bundle', release ? 'release' : 'debug')
  const companions = ['mpc', 'mpd']
  for (const buildTarget of targets) {
    // One resolve for the client, daemon, and GUI. A separate desktop invocation enables
    // extra features on shared crates such as serde, and Cargo then rebuilds those crates.
    const build = ['build', '--locked', '-p', 'moviepilot-cli', '-p', 'moviepilot-desktop', '--bins']
    if (release) build.push('--release')
    if (args[0] === 'build' || release) build.push('--features', 'moviepilot-desktop/custom-protocol')
    if (buildTarget) build.push('--target', buildTarget)
    execFileSync('cargo', build, { ...cargoArgs, stdio: 'inherit' })
    const profile = release ? 'release' : 'debug'
    const artifacts = join(output, buildTarget ?? '', profile)
    const buildArtifacts = join(buildOutput, buildTarget ?? '', profile)
    if (buildTarget?.includes('windows') ?? process.platform === 'win32') {
      stageCefRuntime(artifacts, buildArtifacts, 'libcef.dll')
    } else if (buildTarget?.includes('linux') ?? process.platform === 'linux') {
      stageCefRuntime(artifacts, buildArtifacts, 'libcef.so')
    } else if (!universal && (buildTarget?.includes('darwin') ?? process.platform === 'darwin')) {
      stageCefFramework(artifacts, buildTarget)
    }
    if (!bundle) continue
    const triple = buildTarget ?? /^host: (\S+)$/m.exec(execFileSync('rustc', ['-vV'], cargoArgs).toString())?.[1]
    if (!triple) throw Error('Could not determine the Rust target triple.')
    const extension = triple.includes('windows') ? '.exe' : ''
    mkdirSync(staged, { recursive: true })
    for (const name of companions) {
      copyFileSync(join(artifacts, `${name}${extension}`), join(staged, `${name}-${triple}${extension}`))
    }
  }
  if (bundle && universal) {
    for (const name of companions) {
      execFileSync(
        'lipo',
        [
          '-create',
          ...targets.map((triple) => join(staged, `${name}-${triple}`)),
          '-output',
          join(staged, `${name}-${target}`),
        ],
        { ...cargoArgs, stdio: 'inherit' },
      )
    }
  }
  if (bundle) {
    const config = { bundle: { externalBin: companions.map((name) => join(staged, name)) } }
    const framework =
      !universal && (target?.includes('darwin') ?? process.platform === 'darwin') ? cefFrameworkPath(target) : undefined
    if (framework) config.bundle.macOS = { frameworks: [framework] }
    args.splice(options.length, 0, '--config', JSON.stringify(config))
  }
}

function renameInstallers() {
  const { options, target, release } = selection()
  if (args[0] !== 'build' || options.includes('--no-bundle') || options.includes('--help') || options.includes('-h'))
    return
  const output = JSON.parse(
    execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1'], cargoArgs),
  ).target_directory
  const bundle = join(output, target ?? '', release ? 'release' : 'debug', 'bundle')
  if (!existsSync(bundle)) return
  const product = JSON.parse(
    readFileSync(fileURLToPath(new URL('../native/tauri.conf.json', import.meta.url)), 'utf8'),
  ).productName
  for (const folder of readdirSync(bundle)) {
    const directory = join(bundle, folder)
    if (!statSync(directory).isDirectory()) continue
    for (const file of readdirSync(directory)) {
      const renamed = installerName(file, folder, packageType, product)
      if (renamed && renamed !== file) renameSync(join(directory, file), join(directory, renamed))
    }
  }
}

try {
  if (['build', 'dev'].includes(args[0]) && !args.includes('--help') && !args.includes('-h')) prepareCompanions()
  await cli.run(args, 'pnpm tauri')
  renameInstallers()
} catch (error) {
  cli.logError(error.message)
  process.exitCode = 1
}
