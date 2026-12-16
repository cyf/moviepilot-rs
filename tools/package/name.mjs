const archNames = { x64: 'x64', amd64: 'x64', arm64: 'arm64', aarch64: 'arm64', i686: 'x86' }
const folderSystems = {
  nsis: 'windows',
  msi: 'windows',
  deb: 'linux',
  rpm: 'linux',
  appimage: 'linux',
  dmg: 'macos',
  macos: 'macos',
}

export function structureFromTriple(triple) {
  const system = triple.includes('windows') ? 'windows' : triple.includes('apple') ? 'macos' : 'linux'
  const arch = triple.startsWith('aarch64')
    ? 'arm64'
    : triple.startsWith('x86_64')
      ? 'x64'
      : triple.startsWith('i686')
        ? 'x86'
        : triple === 'universal-apple-darwin'
          ? 'universal'
          : triple
  const libc = system === 'linux' ? (triple.includes('-musl') ? '-musl' : '-gnu') : ''
  return `${system}-${arch}${libc}`
}

// Tauri names installers from the product, for example mpg_0.1.0_x64-setup.exe.
// The package name carries the edition and target; the programs inside stay mpg, mpc, and mpd.
export function installerName(fileName, folder, type, product) {
  const matched = new RegExp(
    `^${product.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}_(\\d+\\.\\d+\\.\\d+(?:[-+][0-9A-Za-z.-]+)?)_(.+)$`,
    'i',
  ).exec(fileName)
  if (!matched) return null
  const system = folderSystems[folder]
  if (!system) return null
  const archToken = matched[2].split(/[-_.]/)[0]
  const arch = archNames[archToken]
  if (!arch) return null
  let tail = matched[2].slice(archToken.length)
  if (tail.startsWith('-') || tail.startsWith('_')) tail = tail.slice(1)
  const separator = tail.startsWith('.') ? '' : '-'
  return `moviepilot-${matched[1]}-${type}-${system}-${arch}${separator}${tail}`
}
