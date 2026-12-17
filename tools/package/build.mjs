import { execFileSync } from 'node:child_process'
import { mkdirSync, readdirSync, readFileSync, renameSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { workspaceRoot } from '../workspace/paths.mjs'
import { buildInstaller } from './install.ts'
import { structureFromTriple } from './name.mjs'

const types = ['headless', 'client', 'full']
const type = process.argv[2]
const extra = process.argv.slice(3)
if (!types.includes(type)) {
  process.stderr.write(`Usage: node tools/package/build.mjs <${types.join('|')}> [build args]\n`)
  process.exitCode = 1
} else if (type === 'headless') {
  packageHeadless(extra)
} else {
  packageDesktop(type, extra)
}

function layout(edition, args) {
  const targetFlag = args.indexOf('--target')
  const target =
    (targetFlag < 0 ? args.find((arg) => arg.startsWith('--target='))?.slice(9) : args[targetFlag + 1]) ??
    process.env.CARGO_BUILD_TARGET
  const release = !args.includes('--debug')
  const output = JSON.parse(
    execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1'], {
      cwd: workspaceRoot,
      windowsHide: true,
    }),
  ).target_directory
  const triple = target ?? /^host: (\S+)$/m.exec(execFileSync('rustc', ['-vV'], { windowsHide: true }).toString())?.[1]
  if (!triple) throw Error('Could not determine the Rust target triple.')
  const extension = triple.includes('windows') ? '.exe' : ''
  const artifacts = join(output, target ?? '', release ? 'release' : 'debug')
  const bundle = join(artifacts, 'bundle')
  mkdirSync(bundle, { recursive: true })
  const version = JSON.parse(readFileSync(join(workspaceRoot, 'apps/desktop/native/tauri.conf.json'), 'utf8')).version
  return {
    target,
    triple,
    release,
    extension,
    artifacts,
    bundle,
    version,
    output: join(bundle, `moviepilot-${version}-${edition}-${structureFromTriple(triple)}`),
  }
}

function packageHeadless(args) {
  const { target, triple, release, extension, artifacts, output, version } = layout('headless', args)
  const build = ['build', '--locked', '-p', 'moviepilot-cli', '--bins']
  if (release) build.push('--release')
  if (target) build.push('--target', target)
  execFileSync('cargo', build, { cwd: workspaceRoot, stdio: 'inherit', windowsHide: true })
  zip(output, [
    '-C',
    artifacts,
    `mpc${extension}`,
    `mpd${extension}`,
    '-C',
    join(workspaceRoot, 'packages'),
    'compat/bridge',
  ])
  buildInstaller('headless', triple, version, artifacts, output)
}

function packageDesktop(edition, args) {
  const { triple, artifacts, bundle, version, output } = layout(edition, args)
  const options = { cwd: workspaceRoot, stdio: 'inherit', env: { ...process.env, MOVIEPILOT_PACKAGE: edition } }
  if (args.includes('--bundles') || args.some((arg) => arg.startsWith('--bundles=')) || args.includes('--no-bundle')) {
    throw new Error(
      'Package editions select their own installer and ZIP formats. Use the Tauri command for custom bundles.',
    )
  }
  const windows = triple.includes('windows')
  const macos = triple.includes('apple')
  const bundleTypes = windows ? 'nsis' : macos ? 'app' : edition === 'full' ? 'deb,rpm,appimage' : 'appimage'
  execFileSync(
    process.execPath,
    [join(workspaceRoot, 'apps/desktop/tools/tauri.mjs'), 'build', ...args, '--bundles', bundleTypes],
    options,
  )
  if (macos) {
    buildInstaller(edition, triple, version, artifacts, output)
    execFileSync(
      'ditto',
      ['-c', '-k', '--keepParent', join(bundle, 'macos', 'MoviePilot.app'), `${output}.zip`],
      options,
    )
  } else if (windows) {
    const executableNames = edition === 'full' ? ['mpg.exe', 'mpc.exe', 'mpd.exe'] : ['mpg.exe']
    const cef = readdirSync(artifacts).filter((name) =>
      /\.(dll|pak|dat|bin)$|^vk_swiftshader_icd\.json$|^locales$/i.test(name),
    )
    const bridge = edition === 'full' ? ['-C', join(workspaceRoot, 'packages'), 'compat/bridge'] : []
    zip(output, ['-C', artifacts, ...executableNames, ...cef, ...bridge])
  } else {
    const appimage = join(bundle, 'appimage')
    const candidates = readdirSync(appimage).filter(
      (name) => name === `moviepilot-${version}-${edition}-${structureFromTriple(triple)}.AppImage`,
    )
    if (candidates.length !== 1) throw new Error(`Expected one ${edition} AppImage in ${appimage}.`)
    const companions =
      edition === 'full' ? ['-C', artifacts, 'mpc', 'mpd', '-C', join(workspaceRoot, 'packages'), 'compat/bridge'] : []
    zip(output, ['-C', appimage, candidates[0], ...companions])
  }
}

function zip(output, entries) {
  const archive = `${output}.zip`
  const pending = `${archive}.${process.pid}.tmp`
  const tar =
    process.platform === 'win32'
      ? join(process.env.SystemRoot ?? 'C:/Windows', 'System32', 'tar.exe')
      : process.platform === 'linux'
        ? 'bsdtar'
        : 'tar'
  try {
    execFileSync(tar, ['--format', 'zip', '--exclude', '__pycache__', '-cf', pending, ...entries], {
      stdio: 'inherit',
      windowsHide: true,
    })
    renameSync(pending, archive)
  } finally {
    rmSync(pending, { force: true })
  }
  process.stdout.write(`${archive}\n`)
}
