// Keep native paths for I/O. Only shorten drive-letter paths for display,
// including the extended form returned by Windows after canonicalization.
export function displayPath(path: string) {
  const drive = path.replace(/^\\\\\?\\(?=[a-z]:\\)/i, '')
  return /^[a-z]:[\\/]/i.test(drive) ? drive.replaceAll('\\', '/') : path
}
