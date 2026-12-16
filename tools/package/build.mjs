import { execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync, renameSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { workspaceRoot } from '../workspace/paths.mjs'
import { structureFromTriple } from './name.mjs'

const types = ['minimal', 'full', 'graphic-only']
const type = process.argv[2]
const extra = process.argv.slice(3)
if (!types.includes(type)) {
  process.stderr.write(`Usage: node tools/package/build.mjs <${types.join('|')}> [build args]\n`)
  process.exitCode = 1
} else if (type === 'minimal') {
  packageMinimal(extra)
} else {
  execFileSync(process.execPath, [join(workspaceRoot, 'apps/desktop/tools/tauri.mjs'), 'build', ...extra], {
    cwd: workspaceRoot,
    stdio: 'inherit',
    env: { ...process.env, MOVIEPILOT_PACKAGE: type },
    windowsHide: true,
  })
}

function packageMinimal(args) {
  const targetFlag = args.indexOf('--target')
  const target =
    (targetFlag < 0 ? args.find((arg) => arg.startsWith('--target='))?.slice(9) : args[targetFlag + 1]) ??
    process.env.CARGO_BUILD_TARGET
  const release = !args.includes('--debug')
  const build = ['build', '--locked', '-p', 'moviepilot-cli', '--bins']
  if (release) build.push('--release')
  if (target) build.push('--target', target)
  execFileSync('cargo', build, { cwd: workspaceRoot, stdio: 'inherit', windowsHide: true })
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
  const archive = join(bundle, `moviepilot-${version}-minimal-${structureFromTriple(triple)}.zip`)
  const pending = `${archive}.${process.pid}.tmp`
  const tar =
    process.platform === 'win32'
      ? join(process.env.SystemRoot ?? 'C:/Windows', 'System32', 'tar.exe')
      : process.platform === 'linux'
        ? 'bsdtar'
        : 'tar'
  try {
    execFileSync(
      tar,
      [
        '--format',
        'zip',
        '--exclude',
        '__pycache__',
        '-cf',
        pending,
        '-C',
        artifacts,
        `mpc${extension}`,
        `mpd${extension}`,
        '-C',
        join(workspaceRoot, 'packages'),
        'compat/bridge',
      ],
      { stdio: 'inherit', windowsHide: true },
    )
    renameSync(pending, archive)
  } finally {
    rmSync(pending, { force: true })
  }
  process.stdout.write(`${archive}\n`)
}
