import { execFileSync } from 'node:child_process'
import { chmodSync, copyFileSync, cpSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { workspaceRoot } from '../workspace/paths.mjs'

const templates = join(workspaceRoot, 'tools', 'package', 'install')
const bridge = join(workspaceRoot, 'packages', 'compat', 'bridge')

export function buildInstaller(edition: string, target: string, version: string, artifacts: string, output: string) {
  if (target.includes('windows')) {
    const compiler = process.env.MAKENSIS ?? 'makensis'
    execFileSync(
      compiler,
      [`/DOUTPUT=${output}-setup.exe`, `/DPAYLOAD=${artifacts}`, `/DBRIDGE=${bridge}`, 'headless.nsi'],
      { cwd: templates, stdio: 'inherit' },
    )
    return
  }

  const staging = mkdtempSync(join(tmpdir(), 'moviepilot-installer-'))
  try {
    if (edition === 'headless') {
      cpSync(bridge, join(staging, 'bridge'), { recursive: true, filter: (path) => basename(path) !== '__pycache__' })
    }
    if (target.includes('apple')) {
      macInstaller(edition, version, artifacts, output, staging)
    } else {
      linuxInstaller(target, version, artifacts, output, staging)
    }
  } finally {
    rmSync(staging, { recursive: true, force: true })
  }
}

function macInstaller(edition: string, version: string, artifacts: string, output: string, staging: string) {
  const headless = edition === 'headless'
  const client = edition === 'client'
  const run = (program: string, args: string[]) => execFileSync(program, args, { stdio: 'inherit' })
  const root = join(staging, 'root')
  const scripts = join(staging, 'scripts')
  const app = join(artifacts, 'bundle', 'macos', 'MoviePilot.app')
  const identifier = `org.moviepilot.${edition}`
  const installLocation = headless ? '/usr/local/bin' : edition === 'full' ? '/' : '/Applications'
  const componentArgs = [
    '--identifier',
    identifier,
    '--version',
    version,
    '--install-location',
    installLocation,
    '--root',
    root,
  ]
  mkdirSync(root)
  if (headless) {
    for (const executable of ['mpc', 'mpd', 'mp-install']) {
      copyFileSync(join(artifacts, executable), join(root, executable))
    }
    cpSync(join(staging, 'bridge'), join(root, 'compat', 'bridge'), { recursive: true })
  } else {
    const apps = client ? root : join(root, 'Applications')
    mkdirSync(apps, { recursive: true })
    run('ditto', [app, join(apps, 'MoviePilot.app')])
    if (!client) {
      const binaries = join(root, 'usr', 'local', 'bin')
      mkdirSync(binaries, { recursive: true })
      for (const name of ['mpc', 'mpd']) {
        symlinkSync(`/Applications/MoviePilot.app/Contents/MacOS/${name}`, join(binaries, name))
      }
    }
    const components = join(staging, 'Components.plist')
    const bundlePath = client ? 'MoviePilot.app' : 'Applications/MoviePilot.app'
    writeFileSync(
      components,
      `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><array><dict>
  <key>RootRelativeBundlePath</key><string>${bundlePath}</string>
  <key>BundleIsRelocatable</key><false/>
</dict></array></plist>
`,
    )
    componentArgs.push('--component-plist', components)
  }
  if (!client) {
    mkdirSync(scripts)
    const installer = headless ? '/usr/local/bin/mp-install' : '/Applications/MoviePilot.app/Contents/MacOS/mp-install'
    const postinstall = join(scripts, 'postinstall')
    writeFileSync(postinstall, `#!/bin/sh\nset -eu\nexec "${installer}" install\n`)
    chmodSync(postinstall, 0o755)
    componentArgs.push('--scripts', scripts)
  }
  const component = join(staging, 'payload.pkg')
  const distribution = join(staging, 'Distribution')
  run('pkgbuild', [...componentArgs, component])
  writeFileSync(
    distribution,
    `<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
  <title>MoviePilot${client ? ' Client' : headless ? ' Headless' : ''}</title>
  <options customize="never" require-scripts="${!client}"/>
  <domains enable_anywhere="false" enable_localSystem="${!client}" enable_currentUserHome="${client}"/>
  <choices-outline><line choice="payload"/></choices-outline>
  <choice id="payload" visible="false"><pkg-ref id="${identifier}"/></choice>
  <pkg-ref id="${identifier}" version="${version}">payload.pkg</pkg-ref>
</installer-gui-script>
`,
  )
  run('productbuild', ['--distribution', distribution, '--package-path', staging, `${output}.pkg`])
}

function linuxInstaller(target: string, version: string, artifacts: string, output: string, staging: string) {
  const config = join(staging, 'package.json')
  const arm = target.startsWith('aarch64')
  const musl = target.endsWith('-musl')
  const postinstall = join(templates, 'posix-install.sh')
  const programs = ['mpc', 'mpd', 'mp-install'].map((name) => ({
    src: join(artifacts, name),
    dst: `/usr/bin/${name}`,
    file_info: { mode: 493 },
  }))
  const packagers = musl ? ['apk', 'ipk'] : ['deb', 'rpm']
  for (const packager of packagers) {
    // APK version suffixes place the prerelease number directly after the label.
    const packageVersion = packager === 'apk' ? version.replace(/-(alpha|beta|pre|rc)\.(\d+)$/, '-$1$2') : version
    writeFileSync(
      config,
      JSON.stringify({
        name: 'movie-pilot',
        arch: arm ? 'arm64' : 'amd64',
        platform: 'linux',
        version: packageVersion,
        maintainer: 'MoviePilot',
        description: 'MoviePilot headless media automation daemon',
        license: 'GPL-3.0-or-later',
        contents: [
          ...programs,
          { src: join(staging, 'bridge'), dst: '/usr/lib/MoviePilot/compat/bridge', type: 'tree' },
        ],
        scripts: {
          postinstall,
          preremove: join(templates, 'linux-remove.sh'),
        },
        apk: { scripts: { postupgrade: postinstall } },
        ipk: { arch: arm ? 'aarch64_generic' : 'x86_64' },
        overrides: {
          apk: { scripts: { preremove: join(templates, 'apk-remove.sh') } },
          ipk: { depends: ['shadow-groupadd', 'shadow-useradd'] },
        },
      }),
    )
    execFileSync('nfpm', ['package', '--config', config, '--packager', packager, '--target', `${output}.${packager}`], {
      stdio: 'inherit',
    })
  }
}
