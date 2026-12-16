const archNames = {
  x64: 'x64',
  x86_64: 'x64',
  amd64: 'x64',
  arm64: 'arm64',
  aarch64: 'arm64',
  i386: 'x86',
  i686: 'x86',
  universal: 'universal',
}
const folderSystems = {
  nsis: 'windows',
  msi: 'windows',
  deb: 'linux',
  rpm: 'linux',
  appimage: 'linux',
  pacman: 'linux',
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
  const system = folderSystems[folder]
  if (!system) return null
  const escapedProduct = product.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const version = '(\\d+\\.\\d+\\.\\d+(?:[-+][0-9A-Za-z.-]+)?)'
  const match =
    folder === 'rpm'
      ? new RegExp(`^${escapedProduct}-${version}-[^.]+\\.(.+\\.rpm)$`, 'i').exec(fileName)
      : new RegExp(`^${escapedProduct}_${version}_(.+)$`, 'i').exec(fileName)
  if (!match) return null
  const archToken = /^(x86_64|[A-Za-z0-9]+)/.exec(match[2])?.[0]
  if (!archToken) return null
  const arch = archNames[archToken]
  if (!arch) return null
  let tail = match[2].slice(archToken.length)
  if (tail.startsWith('-') || tail.startsWith('_')) tail = tail.slice(1)
  const separator = tail.startsWith('.') ? '' : '-'
  const libc = system === 'linux' ? '-gnu' : ''
  return `moviepilot-${match[1]}-${type}-${system}-${arch}${libc}${separator}${tail}`
}
